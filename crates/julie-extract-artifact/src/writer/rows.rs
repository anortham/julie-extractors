use std::collections::{HashMap, HashSet};
use std::hash::{BuildHasherDefault, Hasher};

/// Fast non-cryptographic hasher for internal per-file ID lookup tables.
/// Row IDs are already deterministic blake3/md5 hashes, so SipHash-1-3 DoS
/// resistance buys nothing while burning CPU across millions of probes.
#[derive(Default)]
struct FastHasher(u64);

impl Hasher for FastHasher {
    #[inline]
    fn finish(&self) -> u64 {
        self.0
    }

    #[inline]
    fn write(&mut self, bytes: &[u8]) {
        const K: u64 = 0x517c_c1b7_2722_0a95;
        let mut h = self.0;
        let (chunks, remainder) = bytes.as_chunks::<8>();
        for &chunk in chunks {
            let word = u64::from_ne_bytes(chunk);
            h = (h.rotate_left(5) ^ word).wrapping_mul(K);
        }
        for &byte in remainder {
            h = (h.rotate_left(5) ^ u64::from(byte)).wrapping_mul(K);
        }
        self.0 = h;
    }
}

type FastBuildHasher = BuildHasherDefault<FastHasher>;
type FastHashSet<T> = HashSet<T, FastBuildHasher>;
type FastHashMap<K, V> = HashMap<K, V, FastBuildHasher>;

use rusqlite::{CachedStatement, ToSql, Transaction, limits::Limit, params, params_from_iter};

use crate::model::{
    ArtifactComplexityMetric, ArtifactFile, ArtifactIdentifier, ArtifactLiteral,
    ArtifactPendingRelationship, ArtifactRelationship, ArtifactSourceRegion,
    ArtifactStructuralFact, ArtifactSymbol, ArtifactSymbolAnnotation, ArtifactTypeArgument,
    ArtifactTypeFact, FileStatus, ReferenceSiteConflictFile, ReferenceSiteConflictSite,
    ReferenceSiteConflicts, RevisionChangeKind, RowCounts,
};

use super::ExistingFile;

/// How many conflicting files and per-file sites the write result samples for the
/// report. A pathological producer must not turn one warning per site into a
/// multi-megabyte report; `total`/`files_affected` still carry the true counts.
const MAX_REPORTED_CONFLICT_FILES: usize = 32;
const MAX_REPORTED_CONFLICT_SITES_PER_FILE: usize = 5;

#[cfg(test)]
pub(super) mod writer_prepare_metrics {
    use std::sync::atomic::{AtomicUsize, Ordering};

    static FILE_ROW_INSERTER_PREPARES: AtomicUsize = AtomicUsize::new(0);
    static CHILD_ROW_INSERTER_PREPARES: AtomicUsize = AtomicUsize::new(0);

    pub(in crate::writer) fn reset() {
        FILE_ROW_INSERTER_PREPARES.store(0, Ordering::SeqCst);
        CHILD_ROW_INSERTER_PREPARES.store(0, Ordering::SeqCst);
    }

    pub(in crate::writer) fn record_file_row_inserter_prepare() {
        FILE_ROW_INSERTER_PREPARES.fetch_add(1, Ordering::SeqCst);
    }

    pub(in crate::writer) fn record_child_row_inserter_prepare() {
        CHILD_ROW_INSERTER_PREPARES.fetch_add(1, Ordering::SeqCst);
    }

    pub(in crate::writer) fn file_row_inserter_prepares() -> usize {
        FILE_ROW_INSERTER_PREPARES.load(Ordering::SeqCst)
    }

    pub(in crate::writer) fn child_row_inserter_prepares() -> usize {
        CHILD_ROW_INSERTER_PREPARES.load(Ordering::SeqCst)
    }
}

/// Maximum rows per multi-row `INSERT` across the high-volume row families.
/// 64 rows reaches essentially the same SQLite per-row throughput as 256 while
/// batching typical 64–255 row files instead of falling back to single-row
/// inserts. Each table's effective chunk is clamped to `variable_limit / cols`,
/// so a low runtime limit (the writer-contract test sets 64) is always honored.
const SYMBOL_MAX_CHUNK: usize = 64;
const SYMBOL_ANNOTATION_MAX_CHUNK: usize = 64;
const REFERENCE_SITE_MAX_CHUNK: usize = 64;
const IDENTIFIER_MAX_CHUNK: usize = 64;
const RELATIONSHIP_MAX_CHUNK: usize = 64;
const PENDING_RELATIONSHIP_MAX_CHUNK: usize = 64;
const TYPE_FACT_MAX_CHUNK: usize = 64;
const LITERAL_MAX_CHUNK: usize = 64;
const STRUCTURAL_FACT_MAX_CHUNK: usize = 64;
const SOURCE_REGION_MAX_CHUNK: usize = 64;
const COMPLEXITY_METRIC_MAX_CHUNK: usize = 64;

pub(super) struct FileRowInserters<'tx> {
    files: CachedStatement<'tx>,
    revision_file_changes: CachedStatement<'tx>,
    symbols: CachedStatement<'tx>,
    symbols_multi: CachedStatement<'tx>,
    symbol_chunk: usize,
    symbol_parent_update: CachedStatement<'tx>,
}

impl<'tx> FileRowInserters<'tx> {
    pub(super) fn prepare(tx: &'tx Transaction<'_>) -> rusqlite::Result<Self> {
        let symbol_chunk = chunk_size_for_columns(tx, SYMBOL_MAX_CHUNK, 30)?;
        let inserters = Self {
            files: tx.prepare_cached(
                "INSERT INTO files
                 (file_id, path, language, content_hash, content_bytes, line_count, indexed_at,
                  last_revision_id, status, metadata_json)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
            )?,
            revision_file_changes: tx.prepare_cached(
                "INSERT INTO revision_file_changes (revision_id, file_id, path, change_kind)
                 VALUES (?1, ?2, ?3, ?4)",
            )?,
            symbols: tx.prepare_cached(
                "INSERT INTO symbols
                 (symbol_id, file_id, path, language, name, kind, signature, doc_comment,
                  visibility, parent_symbol_id, start_line, start_column, end_line, end_column,
                  start_byte, end_byte, body_start_line, body_start_column, body_end_line,
                  body_end_column, body_start_byte, body_end_byte, body_hash, semantic_group,
                  confidence, content_type, is_test, test_container, test_lifecycle, metadata_json)
                 VALUES
                 (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17,
                  ?18, ?19, ?20, ?21, ?22, ?23, ?24, ?25, ?26, ?27, ?28, ?29, ?30)",
            )?,
            symbols_multi: tx.prepare_cached(&symbols_multi_insert_sql(symbol_chunk))?,
            symbol_chunk,
            symbol_parent_update: tx
                .prepare_cached("UPDATE symbols SET parent_symbol_id = ?1 WHERE symbol_id = ?2")?,
        };
        #[cfg(test)]
        writer_prepare_metrics::record_file_row_inserter_prepare();
        Ok(inserters)
    }

    pub(super) fn insert_file(
        &mut self,
        revision_id: i64,
        file: &ArtifactFile,
    ) -> rusqlite::Result<()> {
        insert_file_row(&mut self.files, revision_id, file)
    }

    pub(super) fn insert_revision_file_change(
        &mut self,
        revision_id: i64,
        file_id: &str,
        path: &str,
        change_kind: RevisionChangeKind,
    ) -> rusqlite::Result<i64> {
        insert_revision_file_change_row(
            &mut self.revision_file_changes,
            revision_id,
            file_id,
            path,
            change_kind,
        )
    }

    pub(super) fn insert_symbols(
        &mut self,
        file: &ArtifactFile,
        parents: ParentBinding,
    ) -> rusqlite::Result<i64> {
        let lookup = match parents {
            ParentBinding::ResolvedInFile => Some(SymbolLookup::from_file(file)),
            ParentBinding::Deferred => None,
        };
        self.insert_symbols_with_lookup(file, lookup.as_ref())
    }

    pub(super) fn insert_symbols_with_lookup(
        &mut self,
        file: &ArtifactFile,
        parent_lookup: Option<&SymbolLookup<'_>>,
    ) -> rusqlite::Result<i64> {
        insert_symbol_rows(
            &mut self.symbols,
            &mut self.symbols_multi,
            self.symbol_chunk,
            file,
            parent_lookup,
        )
    }

    pub(super) fn update_symbol_parents<'a>(
        &mut self,
        files: impl IntoIterator<Item = &'a ArtifactFile>,
    ) -> rusqlite::Result<()> {
        update_symbol_parent_rows(&mut self.symbol_parent_update, files)
    }
}

pub(super) struct ChildRowInserters<'tx> {
    symbol_annotations: CachedStatement<'tx>,
    symbol_annotations_multi: CachedStatement<'tx>,
    symbol_annotation_chunk: usize,
    reference_sites: CachedStatement<'tx>,
    reference_sites_multi: CachedStatement<'tx>,
    reference_site_chunk: usize,
    identifiers: CachedStatement<'tx>,
    identifiers_multi: CachedStatement<'tx>,
    identifier_chunk: usize,
    relationships: CachedStatement<'tx>,
    relationships_multi: CachedStatement<'tx>,
    relationship_chunk: usize,
    pending_relationships: CachedStatement<'tx>,
    pending_relationships_multi: CachedStatement<'tx>,
    pending_relationship_chunk: usize,
    type_facts: CachedStatement<'tx>,
    type_facts_multi: CachedStatement<'tx>,
    type_fact_chunk: usize,
    type_argument_usages: CachedStatement<'tx>,
    type_arguments: CachedStatement<'tx>,
    literals: CachedStatement<'tx>,
    literals_multi: CachedStatement<'tx>,
    literal_chunk: usize,
    source_regions: CachedStatement<'tx>,
    source_regions_multi: CachedStatement<'tx>,
    source_region_chunk: usize,
    structural_facts: CachedStatement<'tx>,
    structural_facts_multi: CachedStatement<'tx>,
    structural_fact_chunk: usize,
    complexity_metrics: CachedStatement<'tx>,
    complexity_metrics_multi: CachedStatement<'tx>,
    complexity_metric_chunk: usize,
    parse_diagnostics: CachedStatement<'tx>,
    file_row_counts: CachedStatement<'tx>,
    reference_site_conflicts: ReferenceSiteConflicts,
    identifier_sites: bool,
}

impl<'tx> ChildRowInserters<'tx> {
    /// `staged_level` is the level a scan is about to record; without one the
    /// artifact's recorded level applies. The `references` level gives an
    /// identifier a `reference_sites` row only when a relationship or a pending
    /// relationship shares its site.
    pub(super) fn prepare(
        tx: &'tx Transaction<'_>,
        staged_level: Option<&str>,
    ) -> rusqlite::Result<Self> {
        let level = match staged_level {
            Some(level) => Some(level.to_string()),
            None => crate::metadata::read_index_level(tx)?,
        };
        let symbol_annotation_chunk = chunk_size_for_columns(tx, SYMBOL_ANNOTATION_MAX_CHUNK, 7)?;
        let reference_site_chunk = chunk_size_for_columns(tx, REFERENCE_SITE_MAX_CHUNK, 13)?;
        let identifier_chunk = chunk_size_for_columns(tx, IDENTIFIER_MAX_CHUNK, 17)?;
        let relationship_chunk = chunk_size_for_columns(tx, RELATIONSHIP_MAX_CHUNK, 15)?;
        let pending_relationship_chunk =
            chunk_size_for_columns(tx, PENDING_RELATIONSHIP_MAX_CHUNK, 20)?;
        let type_fact_chunk = chunk_size_for_columns(tx, TYPE_FACT_MAX_CHUNK, 8)?;
        let literal_chunk = chunk_size_for_columns(tx, LITERAL_MAX_CHUNK, 17)?;
        let structural_fact_chunk = structural_fact_chunk_size(tx)?;
        let source_region_chunk = source_region_chunk_size(tx)?;
        let complexity_metric_chunk = complexity_metric_chunk_size(tx)?;
        let inserters = Self {
            symbol_annotations: tx.prepare_cached(
                "INSERT INTO symbol_annotations
                 (annotation_id, symbol_id, annotation, annotation_key, raw_text, carrier,
                  metadata_json)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            )?,
            symbol_annotations_multi: tx.prepare_cached(&symbol_annotations_multi_insert_sql(
                symbol_annotation_chunk,
            ))?,
            symbol_annotation_chunk,
            reference_sites: tx.prepare_cached(
                "INSERT OR IGNORE INTO reference_sites
                 (reference_site_id, file_id, path, language, containing_symbol_id,
                  start_line, start_column, end_line, end_column, start_byte, end_byte,
                  is_exact, provenance)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)",
            )?,
            reference_sites_multi: tx
                .prepare_cached(&reference_sites_multi_insert_sql(reference_site_chunk))?,
            reference_site_chunk,
            identifiers: tx.prepare_cached(
                "INSERT INTO identifiers
                 (identifier_id, reference_site_id, file_id, path, language, name, kind,
                  containing_symbol_id, start_line, start_column, end_line,
                  end_column, start_byte, end_byte, confidence, code_context, metadata_json)
                 VALUES
                 (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16,
                  ?17)",
            )?,
            identifiers_multi: tx
                .prepare_cached(&identifiers_multi_insert_sql(identifier_chunk))?,
            identifier_chunk,
            relationships: tx.prepare_cached(
                "INSERT INTO relationships
                 (relationship_id, reference_site_id, from_symbol_id, to_symbol_id, file_id, path,
                  kind, start_line, start_column, end_line, end_column, start_byte, end_byte,
                  confidence, metadata_json)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15)",
            )?,
            relationships_multi: tx
                .prepare_cached(&relationships_multi_insert_sql(relationship_chunk))?,
            relationship_chunk,
            pending_relationships: tx.prepare_cached(
                "INSERT INTO pending_relationships
                 (pending_relationship_id, reference_site_id, from_symbol_id,
                  caller_scope_symbol_id, file_id, path, kind, target_display_name,
                  target_terminal_name, target_receiver,
                  target_namespace_json, target_import_context, start_line, start_column,
                  end_line, end_column, start_byte, end_byte, confidence, metadata_json)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15,
                         ?16, ?17, ?18, ?19, ?20)",
            )?,
            pending_relationships_multi: tx.prepare_cached(
                &pending_relationships_multi_insert_sql(pending_relationship_chunk),
            )?,
            pending_relationship_chunk,
            type_facts: tx.prepare_cached(
                "INSERT INTO type_facts
                 (type_fact_id, symbol_id, language, resolved_type, generic_params_json,
                  constraints_json, is_inferred, metadata_json)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            )?,
            type_facts_multi: tx.prepare_cached(&type_facts_multi_insert_sql(type_fact_chunk))?,
            type_fact_chunk,
            type_argument_usages: tx.prepare_cached(
                "INSERT INTO type_argument_usages
                 (usage_id, identifier_id, file_id, path, language, metadata_json)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            )?,
            type_arguments: tx.prepare_cached(
                "INSERT INTO type_arguments
                 (type_argument_id, usage_id, parent_type_argument_id, ordinal, type_name)
                 VALUES (?1, ?2, ?3, ?4, ?5)",
            )?,
            literals: tx.prepare_cached(
                "INSERT INTO literals
                 (literal_id, file_id, path, language, literal_text, kind, carrier, arg_position,
                  containing_symbol_id, start_line, start_column, end_line, end_column, start_byte,
                  end_byte, confidence, metadata_json)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16,
                         ?17)",
            )?,
            literals_multi: tx.prepare_cached(&literals_multi_insert_sql(literal_chunk))?,
            literal_chunk,
            source_regions: tx.prepare_cached(
                "INSERT INTO source_regions
                 (source_region_id, file_id, path, language, kind, containing_symbol_id,
                  start_line, start_column, end_line, end_column, start_byte, end_byte,
                  metadata_json)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)",
            )?,
            source_regions_multi: tx
                .prepare_cached(&source_regions_multi_insert_sql(source_region_chunk))?,
            source_region_chunk,
            structural_facts: tx.prepare_cached(
                "INSERT INTO structural_facts
                 (structural_fact_id, file_id, path, language, pattern_id, capture_name,
                  node_kind, containing_symbol_id, start_line, start_column, end_line,
                  end_column, start_byte, end_byte, confidence, metadata_json)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16)",
            )?,
            structural_facts_multi: tx
                .prepare_cached(&structural_facts_multi_insert_sql(structural_fact_chunk))?,
            structural_fact_chunk,
            complexity_metrics: tx.prepare_cached(
                "INSERT INTO complexity_metrics
                 (complexity_metric_id, file_id, path, language, scope, symbol_id, algorithm_id,
                  covered_lines, covered_bytes, decision_count, loop_count, max_nesting_depth,
                  parameter_count, start_line, start_column, end_line, end_column, start_byte,
                  end_byte, metadata_json)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16,
                         ?17, ?18, ?19, ?20)",
            )?,
            complexity_metrics_multi: tx.prepare_cached(&complexity_metrics_multi_insert_sql(
                complexity_metric_chunk,
            ))?,
            complexity_metric_chunk,
            parse_diagnostics: tx.prepare_cached(
                "INSERT INTO parse_diagnostics
                 (diagnostic_id, file_id, path, language, kind, message, start_line, start_column,
                  end_line, end_column, start_byte, end_byte, metadata_json)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)",
            )?,
            file_row_counts: tx.prepare_cached(
                "INSERT OR REPLACE INTO file_row_counts
                 (file_id, symbols, symbol_annotations, reference_sites, identifiers,
                  relationships, pending_relationships, type_facts, type_argument_usages,
                  type_arguments, literals, source_regions, structural_facts,
                  complexity_metrics, parse_diagnostics)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15)",
            )?,
            reference_site_conflicts: ReferenceSiteConflicts::default(),
            identifier_sites: level.as_deref() != Some("references"),
        };
        #[cfg(test)]
        writer_prepare_metrics::record_child_row_inserter_prepare();
        Ok(inserters)
    }

    pub(super) fn take_reference_site_conflicts(&mut self) -> ReferenceSiteConflicts {
        std::mem::take(&mut self.reference_site_conflicts)
    }

    pub(super) fn insert_child_rows(
        &mut self,
        file: &ArtifactFile,
        counts: &mut RowCounts,
    ) -> rusqlite::Result<()> {
        let symbol_lookup = SymbolLookup::from_file(file);
        self.insert_child_rows_with_lookup(file, &symbol_lookup, counts)
    }

    pub(super) fn insert_child_rows_with_lookup(
        &mut self,
        file: &ArtifactFile,
        symbol_lookup: &SymbolLookup<'_>,
        counts: &mut RowCounts,
    ) -> rusqlite::Result<()> {
        let symbol_annotations = insert_symbol_annotations(
            &mut self.symbol_annotations,
            &mut self.symbol_annotations_multi,
            self.symbol_annotation_chunk,
            file,
            symbol_lookup,
        )?;
        let shared_sites = (!self.identifier_sites).then(|| shared_site_ids(file, symbol_lookup));
        let reference_sites = insert_reference_sites(
            &mut self.reference_sites,
            &mut self.reference_sites_multi,
            self.reference_site_chunk,
            file,
            symbol_lookup,
            &mut self.reference_site_conflicts,
            shared_sites.as_ref(),
        )?;
        let identifiers = insert_identifiers(
            &mut self.identifiers,
            &mut self.identifiers_multi,
            self.identifier_chunk,
            file,
            symbol_lookup,
            shared_sites.as_ref(),
        )?;
        let relationships = insert_relationships(
            &mut self.relationships,
            &mut self.relationships_multi,
            self.relationship_chunk,
            file,
            symbol_lookup,
        )?;
        let pending_relationships = insert_pending_relationships(
            &mut self.pending_relationships,
            &mut self.pending_relationships_multi,
            self.pending_relationship_chunk,
            file,
            symbol_lookup,
        )?;
        let type_facts = insert_type_facts(
            &mut self.type_facts,
            &mut self.type_facts_multi,
            self.type_fact_chunk,
            file,
            symbol_lookup,
        )?;
        let mut type_argument_usages = 0i64;
        let mut type_arguments = 0i64;
        if !file.type_argument_usages.is_empty() {
            let identifier_lookup = IdentifierLookup::from_file(file);
            type_argument_usages = insert_type_argument_usages(
                &mut self.type_argument_usages,
                file,
                &identifier_lookup,
            )?;
            if !file.type_arguments.is_empty() {
                let usage_lookup = TypeArgumentUsageLookup::from_file(file, &identifier_lookup);
                type_arguments = insert_type_arguments(
                    &mut self.type_arguments,
                    &file.type_arguments,
                    &usage_lookup,
                )?;
            }
        }
        let literals = insert_literals(
            &mut self.literals,
            &mut self.literals_multi,
            self.literal_chunk,
            file,
            symbol_lookup,
        )?;
        let source_regions = insert_source_regions(
            &mut self.source_regions,
            &mut self.source_regions_multi,
            self.source_region_chunk,
            file,
            symbol_lookup,
        )?;
        let structural_facts = insert_structural_facts(
            &mut self.structural_facts,
            &mut self.structural_facts_multi,
            self.structural_fact_chunk,
            file,
            symbol_lookup,
        )?;
        let complexity_metrics = insert_complexity_metrics(
            &mut self.complexity_metrics,
            &mut self.complexity_metrics_multi,
            self.complexity_metric_chunk,
            file,
            symbol_lookup,
        )?;
        let parse_diagnostics = insert_parse_diagnostics_rows(&mut self.parse_diagnostics, file)?;

        self.file_row_counts.execute(params![
            file.file_id,
            file.symbols.len() as i64,
            symbol_annotations,
            reference_sites,
            identifiers,
            relationships,
            pending_relationships,
            type_facts,
            type_argument_usages,
            type_arguments,
            literals,
            source_regions,
            structural_facts,
            complexity_metrics,
            parse_diagnostics,
        ])?;

        counts.symbol_annotations += symbol_annotations;
        counts.reference_sites += reference_sites;
        counts.identifiers += identifiers;
        counts.relationships += relationships;
        counts.pending_relationships += pending_relationships;
        counts.type_facts += type_facts;
        counts.type_argument_usages += type_argument_usages;
        counts.type_arguments += type_arguments;
        counts.literals += literals;
        counts.source_regions += source_regions;
        counts.structural_facts += structural_facts;
        counts.complexity_metrics += complexity_metrics;
        counts.parse_diagnostics += parse_diagnostics;
        Ok(())
    }
}

fn insert_file_row(
    stmt: &mut CachedStatement<'_>,
    revision_id: i64,
    file: &ArtifactFile,
) -> rusqlite::Result<()> {
    stmt.execute(params![
        file.file_id,
        file.path,
        file.language,
        file.content_hash,
        file.content_bytes,
        file.line_count,
        file.indexed_at,
        revision_id,
        file.status.as_str(),
        file.metadata_json,
    ])?;
    Ok(())
}

pub(super) fn insert_revision_file_change_row(
    stmt: &mut CachedStatement<'_>,
    revision_id: i64,
    file_id: &str,
    path: &str,
    change_kind: RevisionChangeKind,
) -> rusqlite::Result<i64> {
    stmt.execute(params![revision_id, file_id, path, change_kind.as_str()])?;
    Ok(1)
}

pub(super) fn is_preserved_failure(file: &ArtifactFile) -> bool {
    file.status == FileStatus::FailedPreserved
}

pub(super) fn is_preserved_failure_update(
    file: &ArtifactFile,
    existing: Option<&ExistingFile>,
) -> bool {
    is_preserved_failure(file) && existing.is_some()
}

pub(super) fn update_failed_preserved_file(
    tx: &Transaction<'_>,
    revision_id: i64,
    file: &ArtifactFile,
    existing_file_id: &str,
) -> rusqlite::Result<()> {
    tx.execute(
        "UPDATE files
         SET language = ?1,
             content_hash = ?2,
             content_bytes = ?3,
             line_count = ?4,
             indexed_at = ?5,
             last_revision_id = ?6,
             status = ?7,
             metadata_json = ?8
         WHERE file_id = ?9",
        params![
            file.language,
            file.content_hash,
            file.content_bytes,
            file.line_count,
            file.indexed_at,
            revision_id,
            file.status.as_str(),
            file.metadata_json,
            existing_file_id,
        ],
    )?;
    Ok(())
}

pub(super) fn replace_parse_diagnostics(
    tx: &Transaction<'_>,
    file: &ArtifactFile,
    existing_file_id: &str,
) -> rusqlite::Result<i64> {
    tx.execute(
        "DELETE FROM parse_diagnostics WHERE file_id = ?1 OR path = ?2",
        params![existing_file_id, file.path],
    )?;
    let inserted = insert_parse_diagnostics_for_file_id(tx, file, existing_file_id)?;
    tx.execute(
        "INSERT INTO file_row_counts (file_id, parse_diagnostics)
         VALUES (?1, ?2)
         ON CONFLICT(file_id) DO UPDATE SET parse_diagnostics = excluded.parse_diagnostics",
        params![existing_file_id, inserted],
    )?;
    Ok(inserted)
}

fn insert_symbol_rows(
    single: &mut CachedStatement<'_>,
    multi: &mut CachedStatement<'_>,
    chunk_size: usize,
    file: &ArtifactFile,
    parent_lookup: Option<&SymbolLookup<'_>>,
) -> rusqlite::Result<i64> {
    let mut chunk_rows: Vec<&ArtifactSymbol> = Vec::with_capacity(chunk_size.min(SYMBOL_MAX_CHUNK));
    let mut chunk_parents: Vec<Option<&str>> = Vec::with_capacity(chunk_size.min(SYMBOL_MAX_CHUNK));

    for symbol in &file.symbols {
        let parent = parent_lookup
            .and_then(|lookup| valid_symbol_id(lookup, symbol.parent_symbol_id.as_deref()));
        chunk_rows.push(symbol);
        chunk_parents.push(parent);
        if chunk_rows.len() == chunk_size {
            flush_symbol_chunk(multi, file, &chunk_rows, &chunk_parents)?;
            chunk_rows.clear();
            chunk_parents.clear();
        }
    }

    for (symbol, parent) in chunk_rows.into_iter().zip(chunk_parents) {
        single.execute(params![
            symbol.symbol_id,
            file.file_id,
            file.path,
            file.language,
            symbol.name,
            symbol.kind,
            symbol.signature,
            symbol.doc_comment,
            symbol.visibility,
            parent,
            symbol.start_line,
            symbol.start_column,
            symbol.end_line,
            symbol.end_column,
            symbol.start_byte,
            symbol.end_byte,
            symbol.body_start_line,
            symbol.body_start_column,
            symbol.body_end_line,
            symbol.body_end_column,
            symbol.body_start_byte,
            symbol.body_end_byte,
            symbol.body_hash,
            symbol.semantic_group,
            symbol.confidence,
            symbol.content_type,
            symbol.is_test,
            symbol.test_container,
            symbol.test_lifecycle,
            symbol.metadata_json,
        ])?;
    }

    Ok(file.symbols.len() as i64)
}

fn update_symbol_parent_rows<'a>(
    parent_update: &mut CachedStatement<'_>,
    files: impl IntoIterator<Item = &'a ArtifactFile>,
) -> rusqlite::Result<()> {
    for file in files {
        let symbol_lookup = SymbolLookup::from_file(file);
        for symbol in &file.symbols {
            if let Some(parent_symbol_id) = symbol.parent_symbol_id.as_deref()
                && symbol_lookup.contains(parent_symbol_id)
            {
                parent_update.execute(params![parent_symbol_id, symbol.symbol_id])?;
            }
        }
    }
    Ok(())
}

fn insert_symbol_annotations(
    single: &mut CachedStatement<'_>,
    multi: &mut CachedStatement<'_>,
    chunk_size: usize,
    file: &ArtifactFile,
    symbol_lookup: &SymbolLookup<'_>,
) -> rusqlite::Result<i64> {
    let mut inserted = 0i64;
    let mut chunk_rows: Vec<&ArtifactSymbolAnnotation> =
        Vec::with_capacity(chunk_size.min(SYMBOL_ANNOTATION_MAX_CHUNK));
    for annotation in &file.symbol_annotations {
        if !symbol_lookup.contains(&annotation.symbol_id) {
            continue;
        }
        chunk_rows.push(annotation);
        if chunk_rows.len() == chunk_size {
            let mut params: Vec<&dyn ToSql> = Vec::with_capacity(chunk_rows.len() * 7);
            for a in &chunk_rows {
                params.push(&a.annotation_id);
                params.push(&a.symbol_id);
                params.push(&a.annotation);
                params.push(&a.annotation_key);
                params.push(&a.raw_text);
                params.push(&a.carrier);
                params.push(&a.metadata_json);
            }
            multi.execute(params_from_iter(params))?;
            inserted += chunk_rows.len() as i64;
            chunk_rows.clear();
        }
    }
    for annotation in chunk_rows {
        single.execute(params![
            annotation.annotation_id,
            annotation.symbol_id,
            annotation.annotation,
            annotation.annotation_key,
            annotation.raw_text,
            annotation.carrier,
            annotation.metadata_json,
        ])?;
        inserted += 1;
    }
    Ok(inserted)
}

fn symbol_annotations_multi_insert_sql(rows: usize) -> String {
    multi_row_insert_sql(
        "INSERT INTO symbol_annotations
         (annotation_id, symbol_id, annotation, annotation_key, raw_text, carrier, metadata_json)",
        "(?, ?, ?, ?, ?, ?, ?)",
        rows,
    )
}

/// The reference-site columns the identity guard compares, minus the ones that
/// are constant for every row of one file (`file_id`, `path`, `language`).
#[derive(Clone, Copy, PartialEq, Eq)]
struct SitePayload<'a> {
    containing_symbol_id: Option<&'a str>,
    start_line: Option<i64>,
    start_column: Option<i64>,
    end_line: Option<i64>,
    end_column: Option<i64>,
    start_byte: Option<i64>,
    end_byte: Option<i64>,
    is_exact: bool,
    provenance: &'static str,
}

impl SitePayload<'_> {
    fn diverging_fields(&self, other: &Self) -> Vec<&'static str> {
        let mut fields = Vec::new();
        let mut check = |diverges: bool, name: &'static str| {
            if diverges {
                fields.push(name);
            }
        };
        check(
            self.containing_symbol_id != other.containing_symbol_id,
            "containing_symbol_id",
        );
        check(self.start_line != other.start_line, "start_line");
        check(self.start_column != other.start_column, "start_column");
        check(self.end_line != other.end_line, "end_line");
        check(self.end_column != other.end_column, "end_column");
        check(self.start_byte != other.start_byte, "start_byte");
        check(self.end_byte != other.end_byte, "end_byte");
        check(self.is_exact != other.is_exact, "is_exact");
        check(self.provenance != other.provenance, "provenance");
        fields
    }
}

/// First-write-wins arbitration for one file's reference sites.
///
/// Returns `true` when the row must reach SQLite. A repeat of an identical
/// payload is skipped (the statement's `INSERT OR IGNORE` would drop it anyway);
/// a divergent repeat is skipped AND recorded, so the disagreement is reported
/// instead of aborting the import.
fn claim_reference_site<'a>(
    seen: &mut FastHashMap<&'a str, SitePayload<'a>>,
    conflicts: &mut ReferenceSiteConflicts,
    file: &ArtifactFile,
    reference_site_id: &'a str,
    payload: SitePayload<'a>,
) -> bool {
    let Some(existing) = seen.get(reference_site_id) else {
        seen.insert(reference_site_id, payload);
        return true;
    };
    let fields = existing.diverging_fields(&payload);
    if !fields.is_empty() {
        record_reference_site_conflict(conflicts, file, reference_site_id, fields);
    }
    false
}

fn record_reference_site_conflict(
    conflicts: &mut ReferenceSiteConflicts,
    file: &ArtifactFile,
    reference_site_id: &str,
    fields: Vec<&'static str>,
) {
    conflicts.total += 1;
    match conflicts
        .files
        .iter_mut()
        .find(|entry| entry.path == file.path)
    {
        Some(entry) => {
            entry.conflicts += 1;
            if entry.sites.len() < MAX_REPORTED_CONFLICT_SITES_PER_FILE {
                entry.sites.push(ReferenceSiteConflictSite {
                    reference_site_id: reference_site_id.to_string(),
                    fields,
                });
            }
        }
        None => {
            conflicts.files_affected += 1;
            if conflicts.files.len() < MAX_REPORTED_CONFLICT_FILES {
                conflicts.files.push(ReferenceSiteConflictFile {
                    path: file.path.clone(),
                    language: file.language.clone(),
                    conflicts: 1,
                    sites: vec![ReferenceSiteConflictSite {
                        reference_site_id: reference_site_id.to_string(),
                        fields,
                    }],
                });
            }
        }
    }
}

/// The sites of the file's relationships and pending relationships that are
/// written, which an identifier at the same place shares.
fn shared_site_ids<'f>(
    file: &'f ArtifactFile,
    symbol_lookup: &SymbolLookup<'_>,
) -> FastHashSet<&'f str> {
    let relationships = file
        .relationships
        .iter()
        .filter(|relationship| relationship_is_insertable(relationship, symbol_lookup))
        .map(|relationship| relationship.reference_site_id.as_str());
    let pending = file
        .pending_relationships
        .iter()
        .filter(|pending| pending_relationship_is_insertable(pending, symbol_lookup))
        .map(|pending| pending.reference_site_id.as_str());
    relationships.chain(pending).collect()
}

struct ReferenceSiteRow<'a> {
    reference_site_id: &'a str,
    payload: SitePayload<'a>,
}

fn push_reference_site<'a>(
    chunk: &mut Vec<ReferenceSiteRow<'a>>,
    inserted: &mut i64,
    multi: &mut CachedStatement<'_>,
    chunk_size: usize,
    file: &'a ArtifactFile,
    row: ReferenceSiteRow<'a>,
) -> rusqlite::Result<()> {
    chunk.push(row);
    if chunk.len() == chunk_size {
        *inserted += flush_reference_site_chunk(multi, file, chunk)?;
        chunk.clear();
    }
    Ok(())
}

/// `shared_sites`, when given, limits the identifier sites to those a
/// relationship or a pending relationship also writes.
fn insert_reference_sites(
    single: &mut CachedStatement<'_>,
    multi: &mut CachedStatement<'_>,
    chunk_size: usize,
    file: &ArtifactFile,
    symbol_lookup: &SymbolLookup<'_>,
    conflicts: &mut ReferenceSiteConflicts,
    shared_sites: Option<&FastHashSet<&str>>,
) -> rusqlite::Result<i64> {
    let mut inserted = 0i64;
    let estimated_sites =
        file.identifiers.len() + file.relationships.len() + file.pending_relationships.len();
    if estimated_sites == 0 {
        return Ok(0);
    }
    let mut seen: FastHashMap<&str, SitePayload<'_>> =
        FastHashMap::with_capacity_and_hasher(estimated_sites, FastBuildHasher::default());
    let mut chunk: Vec<ReferenceSiteRow<'_>> =
        Vec::with_capacity(chunk_size.min(REFERENCE_SITE_MAX_CHUNK));

    for identifier in &file.identifiers {
        if shared_sites
            .is_some_and(|shared| !shared.contains(identifier.reference_site_id.as_str()))
        {
            continue;
        }
        let span = identifier.site_is_exact.then_some((
            identifier.start_line,
            identifier.start_column,
            identifier.end_line,
            identifier.end_column,
            identifier.start_byte,
            identifier.end_byte,
        ));
        let payload = SitePayload {
            containing_symbol_id: valid_symbol_id(
                symbol_lookup,
                identifier.containing_symbol_id.as_deref(),
            ),
            start_line: span.map(|span| span.0),
            start_column: span.map(|span| span.1),
            end_line: span.map(|span| span.2),
            end_column: span.map(|span| span.3),
            start_byte: span.map(|span| span.4),
            end_byte: span.map(|span| span.5),
            is_exact: identifier.site_is_exact,
            provenance: identifier.site_provenance.as_str(),
        };
        let site_id = identifier.reference_site_id.as_str();
        if !claim_reference_site(&mut seen, conflicts, file, site_id, payload) {
            continue;
        }
        push_reference_site(
            &mut chunk,
            &mut inserted,
            multi,
            chunk_size,
            file,
            ReferenceSiteRow {
                reference_site_id: site_id,
                payload,
            },
        )?;
    }

    for relationship in &file.relationships {
        if !relationship_is_insertable(relationship, symbol_lookup) {
            continue;
        }
        let span = relationship.site_is_exact.then_some((
            relationship.start_line,
            relationship.start_column,
            relationship.end_line,
            relationship.end_column,
            relationship.start_byte,
            relationship.end_byte,
        ));
        let payload = SitePayload {
            containing_symbol_id: valid_symbol_id(
                symbol_lookup,
                Some(relationship.from_symbol_id.as_str()),
            ),
            start_line: span.and_then(|span| span.0),
            start_column: span.and_then(|span| span.1),
            end_line: span.and_then(|span| span.2),
            end_column: span.and_then(|span| span.3),
            start_byte: span.and_then(|span| span.4),
            end_byte: span.and_then(|span| span.5),
            is_exact: relationship.site_is_exact,
            provenance: relationship.site_provenance.as_str(),
        };
        let site_id = relationship.reference_site_id.as_str();
        if !claim_reference_site(&mut seen, conflicts, file, site_id, payload) {
            continue;
        }
        push_reference_site(
            &mut chunk,
            &mut inserted,
            multi,
            chunk_size,
            file,
            ReferenceSiteRow {
                reference_site_id: site_id,
                payload,
            },
        )?;
    }

    for pending in &file.pending_relationships {
        if !pending_relationship_is_insertable(pending, symbol_lookup) {
            continue;
        }
        let containing_symbol_id = pending
            .caller_scope_symbol_id
            .as_deref()
            .or(Some(pending.from_symbol_id.as_str()));
        let span = pending.site_is_exact.then_some((
            pending.start_line,
            pending.start_column,
            pending.end_line,
            pending.end_column,
            pending.start_byte,
            pending.end_byte,
        ));
        let payload = SitePayload {
            containing_symbol_id: valid_symbol_id(symbol_lookup, containing_symbol_id),
            start_line: span.map(|span| span.0),
            start_column: span.and_then(|span| span.1),
            end_line: span.and_then(|span| span.2),
            end_column: span.and_then(|span| span.3),
            start_byte: span.and_then(|span| span.4),
            end_byte: span.and_then(|span| span.5),
            is_exact: pending.site_is_exact,
            provenance: pending.site_provenance.as_str(),
        };
        let site_id = pending.reference_site_id.as_str();
        if !claim_reference_site(&mut seen, conflicts, file, site_id, payload) {
            continue;
        }
        push_reference_site(
            &mut chunk,
            &mut inserted,
            multi,
            chunk_size,
            file,
            ReferenceSiteRow {
                reference_site_id: site_id,
                payload,
            },
        )?;
    }

    for row in chunk {
        inserted += single.execute(params![
            row.reference_site_id,
            file.file_id,
            file.path,
            file.language,
            row.payload.containing_symbol_id,
            row.payload.start_line,
            row.payload.start_column,
            row.payload.end_line,
            row.payload.end_column,
            row.payload.start_byte,
            row.payload.end_byte,
            row.payload.is_exact,
            row.payload.provenance,
        ])? as i64;
    }

    Ok(inserted)
}

fn insert_identifiers(
    single: &mut CachedStatement<'_>,
    multi: &mut CachedStatement<'_>,
    chunk_size: usize,
    file: &ArtifactFile,
    symbol_lookup: &SymbolLookup<'_>,
    shared_sites: Option<&FastHashSet<&str>>,
) -> rusqlite::Result<i64> {
    // Every symbol row of this file exists before its child rows are written, so the FK binds
    // inline; the second UPDATE pass older revisions ran cost one extra statement per identifier
    // plus double index maintenance on idx_identifiers_containing.
    let mut chunk_rows: Vec<&ArtifactIdentifier> =
        Vec::with_capacity(chunk_size.min(IDENTIFIER_MAX_CHUNK));
    let mut chunk_sites: Vec<Option<&str>> =
        Vec::with_capacity(chunk_size.min(IDENTIFIER_MAX_CHUNK));
    let mut chunk_valid: Vec<Option<&str>> =
        Vec::with_capacity(chunk_size.min(IDENTIFIER_MAX_CHUNK));

    for identifier in &file.identifiers {
        let containing = valid_symbol_id(symbol_lookup, identifier.containing_symbol_id.as_deref());
        let site = identifier.reference_site_id.as_str();
        let site = shared_sites
            .is_none_or(|shared| shared.contains(site))
            .then_some(site);
        chunk_rows.push(identifier);
        chunk_sites.push(site);
        chunk_valid.push(containing);
        if chunk_rows.len() == chunk_size {
            flush_identifier_chunk(multi, file, &chunk_rows, &chunk_sites, &chunk_valid)?;
            chunk_rows.clear();
            chunk_sites.clear();
            chunk_valid.clear();
        }
    }

    for ((identifier, site), containing) in chunk_rows.into_iter().zip(chunk_sites).zip(chunk_valid)
    {
        single.execute(params![
            identifier.identifier_id,
            site,
            file.file_id,
            file.path,
            file.language,
            identifier.name,
            identifier.kind,
            containing,
            identifier.start_line,
            identifier.start_column,
            identifier.end_line,
            identifier.end_column,
            identifier.start_byte,
            identifier.end_byte,
            identifier.confidence,
            identifier.code_context,
            identifier.metadata_json,
        ])?;
    }

    Ok(file.identifiers.len() as i64)
}

fn insert_relationships(
    single: &mut CachedStatement<'_>,
    multi: &mut CachedStatement<'_>,
    chunk_size: usize,
    file: &ArtifactFile,
    symbol_lookup: &SymbolLookup<'_>,
) -> rusqlite::Result<i64> {
    let mut inserted = 0i64;
    let mut chunk_rows: Vec<&ArtifactRelationship> =
        Vec::with_capacity(chunk_size.min(RELATIONSHIP_MAX_CHUNK));
    for relationship in &file.relationships {
        if !relationship_is_insertable(relationship, symbol_lookup) {
            continue;
        }
        chunk_rows.push(relationship);
        if chunk_rows.len() == chunk_size {
            let mut params: Vec<&dyn ToSql> = Vec::with_capacity(chunk_rows.len() * 15);
            for r in &chunk_rows {
                params.push(&r.relationship_id);
                params.push(&r.reference_site_id);
                params.push(&r.from_symbol_id);
                params.push(&r.to_symbol_id);
                params.push(&file.file_id);
                params.push(&file.path);
                params.push(&r.kind);
                params.push(&r.start_line);
                params.push(&r.start_column);
                params.push(&r.end_line);
                params.push(&r.end_column);
                params.push(&r.start_byte);
                params.push(&r.end_byte);
                params.push(&r.confidence);
                params.push(&r.metadata_json);
            }
            multi.execute(params_from_iter(params))?;
            inserted += chunk_rows.len() as i64;
            chunk_rows.clear();
        }
    }
    for relationship in chunk_rows {
        single.execute(params![
            relationship.relationship_id,
            relationship.reference_site_id,
            relationship.from_symbol_id,
            relationship.to_symbol_id,
            file.file_id,
            file.path,
            relationship.kind,
            relationship.start_line,
            relationship.start_column,
            relationship.end_line,
            relationship.end_column,
            relationship.start_byte,
            relationship.end_byte,
            relationship.confidence,
            relationship.metadata_json,
        ])?;
        inserted += 1;
    }
    Ok(inserted)
}

fn relationships_multi_insert_sql(rows: usize) -> String {
    multi_row_insert_sql(
        "INSERT INTO relationships
         (relationship_id, reference_site_id, from_symbol_id, to_symbol_id, file_id, path,
          kind, start_line, start_column, end_line, end_column, start_byte, end_byte,
          confidence, metadata_json)",
        "(?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
        rows,
    )
}

fn insert_pending_relationships(
    single: &mut CachedStatement<'_>,
    multi: &mut CachedStatement<'_>,
    chunk_size: usize,
    file: &ArtifactFile,
    symbol_lookup: &SymbolLookup<'_>,
) -> rusqlite::Result<i64> {
    let mut inserted = 0i64;
    let mut chunk_rows: Vec<&ArtifactPendingRelationship> =
        Vec::with_capacity(chunk_size.min(PENDING_RELATIONSHIP_MAX_CHUNK));
    let mut chunk_valid: Vec<Option<&str>> =
        Vec::with_capacity(chunk_size.min(PENDING_RELATIONSHIP_MAX_CHUNK));

    for pending in &file.pending_relationships {
        if !pending_relationship_is_insertable(pending, symbol_lookup) {
            continue;
        }
        let caller_scope =
            valid_symbol_id(symbol_lookup, pending.caller_scope_symbol_id.as_deref());
        chunk_rows.push(pending);
        chunk_valid.push(caller_scope);
        if chunk_rows.len() == chunk_size {
            flush_pending_relationship_chunk(multi, file, &chunk_rows, &chunk_valid)?;
            inserted += chunk_size as i64;
            chunk_rows.clear();
            chunk_valid.clear();
        }
    }

    for (pending, caller_scope) in chunk_rows.into_iter().zip(chunk_valid) {
        single.execute(params![
            pending.pending_relationship_id,
            pending.reference_site_id,
            pending.from_symbol_id,
            caller_scope,
            file.file_id,
            file.path,
            pending.kind,
            pending.target_display_name,
            pending.target_terminal_name,
            pending.target_receiver,
            pending.target_namespace_json,
            pending.target_import_context,
            pending.start_line,
            pending.start_column,
            pending.end_line,
            pending.end_column,
            pending.start_byte,
            pending.end_byte,
            pending.confidence,
            pending.metadata_json,
        ])?;
        inserted += 1;
    }
    Ok(inserted)
}

fn relationship_is_insertable(
    relationship: &ArtifactRelationship,
    symbol_lookup: &SymbolLookup<'_>,
) -> bool {
    symbol_lookup.contains(&relationship.from_symbol_id)
        && symbol_lookup.contains(&relationship.to_symbol_id)
}

fn pending_relationship_is_insertable(
    pending: &ArtifactPendingRelationship,
    symbol_lookup: &SymbolLookup<'_>,
) -> bool {
    symbol_lookup.contains(&pending.from_symbol_id)
}

fn insert_type_facts(
    single: &mut CachedStatement<'_>,
    multi: &mut CachedStatement<'_>,
    chunk_size: usize,
    file: &ArtifactFile,
    symbol_lookup: &SymbolLookup<'_>,
) -> rusqlite::Result<i64> {
    let mut inserted = 0i64;
    let mut chunk_rows: Vec<&ArtifactTypeFact> =
        Vec::with_capacity(chunk_size.min(TYPE_FACT_MAX_CHUNK));
    let mut chunk_inferred: Vec<i64> = Vec::with_capacity(chunk_size.min(TYPE_FACT_MAX_CHUNK));
    for fact in &file.type_facts {
        if !symbol_lookup.contains(&fact.symbol_id) {
            continue;
        }
        chunk_rows.push(fact);
        chunk_inferred.push(fact.is_inferred as i64);
        if chunk_rows.len() == chunk_size {
            let mut params: Vec<&dyn ToSql> = Vec::with_capacity(chunk_rows.len() * 8);
            for (f, inf) in chunk_rows.iter().zip(&chunk_inferred) {
                params.push(&f.type_fact_id);
                params.push(&f.symbol_id);
                params.push(&file.language);
                params.push(&f.resolved_type);
                params.push(&f.generic_params_json);
                params.push(&f.constraints_json);
                params.push(inf);
                params.push(&f.metadata_json);
            }
            multi.execute(params_from_iter(params))?;
            inserted += chunk_rows.len() as i64;
            chunk_rows.clear();
            chunk_inferred.clear();
        }
    }
    for (fact, inferred) in chunk_rows.into_iter().zip(chunk_inferred) {
        single.execute(params![
            fact.type_fact_id,
            fact.symbol_id,
            file.language,
            fact.resolved_type,
            fact.generic_params_json,
            fact.constraints_json,
            inferred,
            fact.metadata_json,
        ])?;
        inserted += 1;
    }
    Ok(inserted)
}

fn type_facts_multi_insert_sql(rows: usize) -> String {
    multi_row_insert_sql(
        "INSERT INTO type_facts
         (type_fact_id, symbol_id, language, resolved_type, generic_params_json,
          constraints_json, is_inferred, metadata_json)",
        "(?, ?, ?, ?, ?, ?, ?, ?)",
        rows,
    )
}

fn insert_type_argument_usages(
    stmt: &mut CachedStatement<'_>,
    file: &ArtifactFile,
    identifier_lookup: &IdentifierLookup,
) -> rusqlite::Result<i64> {
    let mut inserted = 0;
    for usage in &file.type_argument_usages {
        if !identifier_lookup.contains(&usage.identifier_id) {
            continue;
        }
        stmt.execute(params![
            usage.usage_id,
            usage.identifier_id,
            file.file_id,
            file.path,
            file.language,
            usage.metadata_json,
        ])?;
        inserted += 1;
    }
    Ok(inserted)
}

fn insert_type_arguments(
    stmt: &mut CachedStatement<'_>,
    arguments: &[ArtifactTypeArgument],
    usage_lookup: &TypeArgumentUsageLookup,
) -> rusqlite::Result<i64> {
    let mut inserted = 0;
    for argument in arguments {
        if !usage_lookup.contains(&argument.usage_id) {
            continue;
        }
        stmt.execute(params![
            argument.type_argument_id,
            argument.usage_id,
            argument.parent_type_argument_id,
            argument.ordinal,
            argument.type_name,
        ])?;
        inserted += 1;
    }
    Ok(inserted)
}

fn insert_literals(
    single: &mut CachedStatement<'_>,
    multi: &mut CachedStatement<'_>,
    chunk_size: usize,
    file: &ArtifactFile,
    symbol_lookup: &SymbolLookup<'_>,
) -> rusqlite::Result<i64> {
    let mut chunk_rows: Vec<&ArtifactLiteral> =
        Vec::with_capacity(chunk_size.min(LITERAL_MAX_CHUNK));
    let mut chunk_valid: Vec<Option<&str>> = Vec::with_capacity(chunk_size.min(LITERAL_MAX_CHUNK));

    for literal in &file.literals {
        let valid_id = valid_symbol_id(symbol_lookup, literal.containing_symbol_id.as_deref());
        chunk_rows.push(literal);
        chunk_valid.push(valid_id);
        if chunk_rows.len() == chunk_size {
            flush_literal_chunk(multi, file, &chunk_rows, &chunk_valid)?;
            chunk_rows.clear();
            chunk_valid.clear();
        }
    }

    for (literal, valid_id) in chunk_rows.into_iter().zip(chunk_valid) {
        single.execute(params![
            literal.literal_id,
            file.file_id,
            file.path,
            file.language,
            literal.literal_text,
            literal.kind,
            literal.carrier,
            literal.arg_position,
            valid_id,
            literal.start_line,
            literal.start_column,
            literal.end_line,
            literal.end_column,
            literal.start_byte,
            literal.end_byte,
            literal.confidence,
            literal.metadata_json,
        ])?;
    }
    Ok(file.literals.len() as i64)
}

fn insert_source_regions(
    single: &mut CachedStatement<'_>,
    multi: &mut CachedStatement<'_>,
    chunk_size: usize,
    file: &ArtifactFile,
    symbol_lookup: &SymbolLookup<'_>,
) -> rusqlite::Result<i64> {
    let mut inserted = 0i64;
    let mut chunk_rows: Vec<&ArtifactSourceRegion> = Vec::with_capacity(256);
    let mut chunk_valid: Vec<Option<&str>> = Vec::with_capacity(256);

    for region in &file.source_regions {
        let valid_id = valid_symbol_id(symbol_lookup, region.containing_symbol_id.as_deref());
        chunk_rows.push(region);
        chunk_valid.push(valid_id);
        if chunk_rows.len() == chunk_size {
            flush_source_region_chunk(multi, file, &chunk_rows, &chunk_valid)?;
            inserted += chunk_size as i64;
            chunk_rows.clear();
            chunk_valid.clear();
        }
    }

    for (region, valid_id) in chunk_rows.into_iter().zip(chunk_valid) {
        single.execute(params![
            region.source_region_id,
            file.file_id,
            file.path,
            file.language,
            region.kind,
            valid_id,
            region.start_line,
            region.start_column,
            region.end_line,
            region.end_column,
            region.start_byte,
            region.end_byte,
            region.metadata_json,
        ])?;
        inserted += 1;
    }
    Ok(inserted)
}

fn insert_structural_facts(
    single: &mut CachedStatement<'_>,
    multi: &mut CachedStatement<'_>,
    chunk_size: usize,
    file: &ArtifactFile,
    symbol_lookup: &SymbolLookup<'_>,
) -> rusqlite::Result<i64> {
    let mut inserted = 0i64;
    let mut seen_ids: HashSet<&str> = HashSet::new();
    // Buffer capacity is bounded independently of the flush threshold so a
    // large runtime chunk size does not trigger a huge per-file allocation.
    let mut chunk_facts: Vec<&ArtifactStructuralFact> = Vec::with_capacity(256);
    let mut chunk_valid_ids: Vec<Option<&str>> = Vec::with_capacity(256);

    for fact in &file.structural_facts {
        if !seen_ids.insert(fact.structural_fact_id.as_str()) {
            continue;
        }
        let valid_id = valid_symbol_id(symbol_lookup, fact.containing_symbol_id.as_deref());
        chunk_facts.push(fact);
        chunk_valid_ids.push(valid_id);
        if chunk_facts.len() == chunk_size {
            flush_structural_fact_chunk(multi, file, &chunk_facts, &chunk_valid_ids)?;
            inserted += chunk_size as i64;
            chunk_facts.clear();
            chunk_valid_ids.clear();
        }
    }

    // Tail smaller than a full chunk: reuse the cached single-row statement so
    // no variable-length SQL is compiled. Small files never hit the multi-row
    // path, so they pay no overhead.
    for (fact, valid_id) in chunk_facts.into_iter().zip(chunk_valid_ids) {
        single.execute(params![
            fact.structural_fact_id,
            file.file_id,
            file.path,
            file.language,
            fact.pattern_id,
            fact.capture_name,
            fact.node_kind,
            valid_id,
            fact.start_line,
            fact.start_column,
            fact.end_line,
            fact.end_column,
            fact.start_byte,
            fact.end_byte,
            fact.confidence,
            fact.metadata_json,
        ])?;
        inserted += 1;
    }
    Ok(inserted)
}

/// Generic full-chunk flush: builds one `Vec<&dyn ToSql>` of
/// `chunk.len() * columns_per_row` references (no per-row boxing or per-row
/// allocation) and executes the cached multi-row statement once. `push_params`
/// references the row's fields and the pre-computed `valid_id` (stored in the
/// caller's buffer, which outlives this call), so the `&dyn ToSql` pointers
/// stay valid for the execute.
///
/// A single lifetime `'a` unifies the row, file, and `valid_id` references so
/// they can coexist in one invariant `Vec<&'a dyn ToSql>`. Indexing (rather
/// than `.iter()`) keeps the borrows at `'a` instead of the loop's local
/// lifetime.
fn flush_chunk<'a, R, F>(
    multi: &mut CachedStatement<'_>,
    file: &'a ArtifactFile,
    chunk_rows: &[&'a R],
    chunk_valid: &'a [Option<&'a str>],
    columns_per_row: usize,
    push_params: F,
) -> rusqlite::Result<()>
where
    F: Fn(&mut Vec<&'a dyn ToSql>, &'a R, &'a ArtifactFile, &'a Option<&'a str>),
{
    debug_assert_eq!(chunk_rows.len(), chunk_valid.len());
    let mut params: Vec<&'a dyn ToSql> = Vec::with_capacity(chunk_rows.len() * columns_per_row);
    for index in 0..chunk_rows.len() {
        push_params(&mut params, chunk_rows[index], file, &chunk_valid[index]);
    }
    multi.execute(params_from_iter(params))?;
    Ok(())
}

fn flush_symbol_chunk(
    multi: &mut CachedStatement<'_>,
    file: &ArtifactFile,
    chunk_rows: &[&ArtifactSymbol],
    chunk_parents: &[Option<&str>],
) -> rusqlite::Result<()> {
    flush_chunk(
        multi,
        file,
        chunk_rows,
        chunk_parents,
        30,
        |params, symbol, file, parent| {
            params.push(&symbol.symbol_id);
            params.push(&file.file_id);
            params.push(&file.path);
            params.push(&file.language);
            params.push(&symbol.name);
            params.push(&symbol.kind);
            params.push(&symbol.signature);
            params.push(&symbol.doc_comment);
            params.push(&symbol.visibility);
            params.push(parent);
            params.push(&symbol.start_line);
            params.push(&symbol.start_column);
            params.push(&symbol.end_line);
            params.push(&symbol.end_column);
            params.push(&symbol.start_byte);
            params.push(&symbol.end_byte);
            params.push(&symbol.body_start_line);
            params.push(&symbol.body_start_column);
            params.push(&symbol.body_end_line);
            params.push(&symbol.body_end_column);
            params.push(&symbol.body_start_byte);
            params.push(&symbol.body_end_byte);
            params.push(&symbol.body_hash);
            params.push(&symbol.semantic_group);
            params.push(&symbol.confidence);
            params.push(&symbol.content_type);
            params.push(&symbol.is_test);
            params.push(&symbol.test_container);
            params.push(&symbol.test_lifecycle);
            params.push(&symbol.metadata_json);
        },
    )
}

fn flush_reference_site_chunk<'a>(
    multi: &mut CachedStatement<'_>,
    file: &'a ArtifactFile,
    chunk: &'a [ReferenceSiteRow<'a>],
) -> rusqlite::Result<i64> {
    let mut params: Vec<&'a dyn ToSql> = Vec::with_capacity(chunk.len() * 13);
    for row in chunk {
        params.push(&row.reference_site_id);
        params.push(&file.file_id);
        params.push(&file.path);
        params.push(&file.language);
        params.push(&row.payload.containing_symbol_id);
        params.push(&row.payload.start_line);
        params.push(&row.payload.start_column);
        params.push(&row.payload.end_line);
        params.push(&row.payload.end_column);
        params.push(&row.payload.start_byte);
        params.push(&row.payload.end_byte);
        params.push(&row.payload.is_exact);
        params.push(&row.payload.provenance);
    }
    Ok(multi.execute(params_from_iter(params))? as i64)
}

fn flush_identifier_chunk<'a>(
    multi: &mut CachedStatement<'_>,
    file: &'a ArtifactFile,
    chunk_rows: &[&'a ArtifactIdentifier],
    chunk_sites: &'a [Option<&'a str>],
    chunk_valid: &'a [Option<&'a str>],
) -> rusqlite::Result<()> {
    let mut params: Vec<&'a dyn ToSql> = Vec::with_capacity(chunk_rows.len() * 17);
    for index in 0..chunk_rows.len() {
        let identifier = chunk_rows[index];
        params.push(&identifier.identifier_id);
        params.push(&chunk_sites[index]);
        params.push(&file.file_id);
        params.push(&file.path);
        params.push(&file.language);
        params.push(&identifier.name);
        params.push(&identifier.kind);
        params.push(&chunk_valid[index]);
        params.push(&identifier.start_line);
        params.push(&identifier.start_column);
        params.push(&identifier.end_line);
        params.push(&identifier.end_column);
        params.push(&identifier.start_byte);
        params.push(&identifier.end_byte);
        params.push(&identifier.confidence);
        params.push(&identifier.code_context);
        params.push(&identifier.metadata_json);
    }
    multi.execute(params_from_iter(params))?;
    Ok(())
}

fn flush_pending_relationship_chunk(
    multi: &mut CachedStatement<'_>,
    file: &ArtifactFile,
    chunk_rows: &[&ArtifactPendingRelationship],
    chunk_valid: &[Option<&str>],
) -> rusqlite::Result<()> {
    flush_chunk(
        multi,
        file,
        chunk_rows,
        chunk_valid,
        20,
        |params, pending, file, caller_scope| {
            params.push(&pending.pending_relationship_id);
            params.push(&pending.reference_site_id);
            params.push(&pending.from_symbol_id);
            params.push(caller_scope);
            params.push(&file.file_id);
            params.push(&file.path);
            params.push(&pending.kind);
            params.push(&pending.target_display_name);
            params.push(&pending.target_terminal_name);
            params.push(&pending.target_receiver);
            params.push(&pending.target_namespace_json);
            params.push(&pending.target_import_context);
            params.push(&pending.start_line);
            params.push(&pending.start_column);
            params.push(&pending.end_line);
            params.push(&pending.end_column);
            params.push(&pending.start_byte);
            params.push(&pending.end_byte);
            params.push(&pending.confidence);
            params.push(&pending.metadata_json);
        },
    )
}

fn flush_literal_chunk(
    multi: &mut CachedStatement<'_>,
    file: &ArtifactFile,
    chunk_rows: &[&ArtifactLiteral],
    chunk_valid: &[Option<&str>],
) -> rusqlite::Result<()> {
    flush_chunk(
        multi,
        file,
        chunk_rows,
        chunk_valid,
        17,
        |params, literal, file, valid_id| {
            params.push(&literal.literal_id);
            params.push(&file.file_id);
            params.push(&file.path);
            params.push(&file.language);
            params.push(&literal.literal_text);
            params.push(&literal.kind);
            params.push(&literal.carrier);
            params.push(&literal.arg_position);
            params.push(valid_id);
            params.push(&literal.start_line);
            params.push(&literal.start_column);
            params.push(&literal.end_line);
            params.push(&literal.end_column);
            params.push(&literal.start_byte);
            params.push(&literal.end_byte);
            params.push(&literal.confidence);
            params.push(&literal.metadata_json);
        },
    )
}

fn flush_structural_fact_chunk(
    multi: &mut CachedStatement<'_>,
    file: &ArtifactFile,
    chunk_facts: &[&ArtifactStructuralFact],
    chunk_valid_ids: &[Option<&str>],
) -> rusqlite::Result<()> {
    flush_chunk(
        multi,
        file,
        chunk_facts,
        chunk_valid_ids,
        16,
        |params, fact, file, valid_id| {
            params.push(&fact.structural_fact_id);
            params.push(&file.file_id);
            params.push(&file.path);
            params.push(&file.language);
            params.push(&fact.pattern_id);
            params.push(&fact.capture_name);
            params.push(&fact.node_kind);
            params.push(valid_id);
            params.push(&fact.start_line);
            params.push(&fact.start_column);
            params.push(&fact.end_line);
            params.push(&fact.end_column);
            params.push(&fact.start_byte);
            params.push(&fact.end_byte);
            params.push(&fact.confidence);
            params.push(&fact.metadata_json);
        },
    )
}

fn flush_source_region_chunk(
    multi: &mut CachedStatement<'_>,
    file: &ArtifactFile,
    chunk_rows: &[&ArtifactSourceRegion],
    chunk_valid: &[Option<&str>],
) -> rusqlite::Result<()> {
    flush_chunk(
        multi,
        file,
        chunk_rows,
        chunk_valid,
        13,
        |params, region, file, valid_id| {
            params.push(&region.source_region_id);
            params.push(&file.file_id);
            params.push(&file.path);
            params.push(&file.language);
            params.push(&region.kind);
            params.push(valid_id);
            params.push(&region.start_line);
            params.push(&region.start_column);
            params.push(&region.end_line);
            params.push(&region.end_column);
            params.push(&region.start_byte);
            params.push(&region.end_byte);
            params.push(&region.metadata_json);
        },
    )
}

fn flush_complexity_metric_chunk(
    multi: &mut CachedStatement<'_>,
    file: &ArtifactFile,
    chunk_rows: &[&ArtifactComplexityMetric],
    chunk_valid: &[Option<&str>],
) -> rusqlite::Result<()> {
    flush_chunk(
        multi,
        file,
        chunk_rows,
        chunk_valid,
        20,
        |params, metric, file, valid_id| {
            params.push(&metric.complexity_metric_id);
            params.push(&file.file_id);
            params.push(&file.path);
            params.push(&file.language);
            params.push(&metric.scope);
            params.push(valid_id);
            params.push(&metric.algorithm_id);
            params.push(&metric.covered_lines);
            params.push(&metric.covered_bytes);
            params.push(&metric.decision_count);
            params.push(&metric.loop_count);
            params.push(&metric.max_nesting_depth);
            params.push(&metric.parameter_count);
            params.push(&metric.start_line);
            params.push(&metric.start_column);
            params.push(&metric.end_line);
            params.push(&metric.end_column);
            params.push(&metric.start_byte);
            params.push(&metric.end_byte);
            params.push(&metric.metadata_json);
        },
    )
}

fn structural_fact_chunk_size(tx: &Transaction<'_>) -> rusqlite::Result<usize> {
    chunk_size_for_columns(tx, STRUCTURAL_FACT_MAX_CHUNK, 16)
}

fn source_region_chunk_size(tx: &Transaction<'_>) -> rusqlite::Result<usize> {
    chunk_size_for_columns(tx, SOURCE_REGION_MAX_CHUNK, 13)
}

fn complexity_metric_chunk_size(tx: &Transaction<'_>) -> rusqlite::Result<usize> {
    chunk_size_for_columns(tx, COMPLEXITY_METRIC_MAX_CHUNK, 20)
}

/// Rows per multi-row chunk for a table with `columns_per_row` columns, capped
/// so a full chunk never exceeds the runtime host-parameter limit. `max(1)`
/// keeps at least one row when the limit is pathologically low.
fn chunk_size_for_columns(
    tx: &Transaction<'_>,
    max_chunk: usize,
    columns_per_row: usize,
) -> rusqlite::Result<usize> {
    let limit = tx
        .limit(Limit::SQLITE_LIMIT_VARIABLE_NUMBER)?
        .max(columns_per_row as i32) as usize;
    Ok(max_chunk.min(limit / columns_per_row).max(1))
}

fn symbols_multi_insert_sql(rows: usize) -> String {
    multi_row_insert_sql(
        "INSERT INTO symbols
         (symbol_id, file_id, path, language, name, kind, signature, doc_comment,
          visibility, parent_symbol_id, start_line, start_column, end_line, end_column,
          start_byte, end_byte, body_start_line, body_start_column, body_end_line,
          body_end_column, body_start_byte, body_end_byte, body_hash, semantic_group,
          confidence, content_type, is_test, test_container, test_lifecycle, metadata_json)",
        "(?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
        rows,
    )
}

fn reference_sites_multi_insert_sql(rows: usize) -> String {
    multi_row_insert_sql(
        "INSERT OR IGNORE INTO reference_sites
         (reference_site_id, file_id, path, language, containing_symbol_id,
          start_line, start_column, end_line, end_column, start_byte, end_byte,
          is_exact, provenance)",
        "(?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
        rows,
    )
}

fn identifiers_multi_insert_sql(rows: usize) -> String {
    multi_row_insert_sql(
        "INSERT INTO identifiers
         (identifier_id, reference_site_id, file_id, path, language, name, kind,
          containing_symbol_id, start_line, start_column, end_line,
          end_column, start_byte, end_byte, confidence, code_context, metadata_json)",
        "(?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
        rows,
    )
}

fn pending_relationships_multi_insert_sql(rows: usize) -> String {
    multi_row_insert_sql(
        "INSERT INTO pending_relationships
         (pending_relationship_id, reference_site_id, from_symbol_id,
          caller_scope_symbol_id, file_id, path, kind, target_display_name,
          target_terminal_name, target_receiver,
          target_namespace_json, target_import_context, start_line, start_column,
          end_line, end_column, start_byte, end_byte, confidence, metadata_json)",
        "(?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
        rows,
    )
}

fn literals_multi_insert_sql(rows: usize) -> String {
    multi_row_insert_sql(
        "INSERT INTO literals
         (literal_id, file_id, path, language, literal_text, kind, carrier, arg_position,
          containing_symbol_id, start_line, start_column, end_line, end_column, start_byte,
          end_byte, confidence, metadata_json)",
        "(?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
        rows,
    )
}

fn structural_facts_multi_insert_sql(rows: usize) -> String {
    multi_row_insert_sql(
        "INSERT INTO structural_facts
         (structural_fact_id, file_id, path, language, pattern_id, capture_name,
          node_kind, containing_symbol_id, start_line, start_column, end_line,
          end_column, start_byte, end_byte, confidence, metadata_json)",
        "(?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
        rows,
    )
}

fn source_regions_multi_insert_sql(rows: usize) -> String {
    multi_row_insert_sql(
        "INSERT INTO source_regions
         (source_region_id, file_id, path, language, kind, containing_symbol_id,
          start_line, start_column, end_line, end_column, start_byte, end_byte,
          metadata_json)",
        "(?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
        rows,
    )
}

fn complexity_metrics_multi_insert_sql(rows: usize) -> String {
    multi_row_insert_sql(
        "INSERT INTO complexity_metrics
         (complexity_metric_id, file_id, path, language, scope, symbol_id, algorithm_id,
          covered_lines, covered_bytes, decision_count, loop_count, max_nesting_depth,
          parameter_count, start_line, start_column, end_line, end_column, start_byte,
          end_byte, metadata_json)",
        "(?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
        rows,
    )
}

fn multi_row_insert_sql(prefix: &str, group: &str, rows: usize) -> String {
    let groups = std::iter::repeat_n(group, rows)
        .collect::<Vec<_>>()
        .join(", ");
    format!("{prefix} VALUES {groups}")
}

fn insert_complexity_metrics(
    single: &mut CachedStatement<'_>,
    multi: &mut CachedStatement<'_>,
    chunk_size: usize,
    file: &ArtifactFile,
    symbol_lookup: &SymbolLookup<'_>,
) -> rusqlite::Result<i64> {
    let mut inserted = 0i64;
    let mut chunk_rows: Vec<&ArtifactComplexityMetric> = Vec::with_capacity(256);
    let mut chunk_valid: Vec<Option<&str>> = Vec::with_capacity(256);

    for metric in &file.complexity_metrics {
        let valid_id = valid_symbol_id(symbol_lookup, metric.symbol_id.as_deref());
        chunk_rows.push(metric);
        chunk_valid.push(valid_id);
        if chunk_rows.len() == chunk_size {
            flush_complexity_metric_chunk(multi, file, &chunk_rows, &chunk_valid)?;
            inserted += chunk_size as i64;
            chunk_rows.clear();
            chunk_valid.clear();
        }
    }

    for (metric, valid_id) in chunk_rows.into_iter().zip(chunk_valid) {
        single.execute(params![
            metric.complexity_metric_id,
            file.file_id,
            file.path,
            file.language,
            metric.scope,
            valid_id,
            metric.algorithm_id,
            metric.covered_lines,
            metric.covered_bytes,
            metric.decision_count,
            metric.loop_count,
            metric.max_nesting_depth,
            metric.parameter_count,
            metric.start_line,
            metric.start_column,
            metric.end_line,
            metric.end_column,
            metric.start_byte,
            metric.end_byte,
            metric.metadata_json,
        ])?;
        inserted += 1;
    }
    Ok(inserted)
}

fn insert_parse_diagnostics_for_file_id(
    tx: &Transaction<'_>,
    file: &ArtifactFile,
    file_id: &str,
) -> rusqlite::Result<i64> {
    let mut stmt = tx.prepare_cached(
        "INSERT INTO parse_diagnostics
         (diagnostic_id, file_id, path, language, kind, message, start_line, start_column,
          end_line, end_column, start_byte, end_byte, metadata_json)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)",
    )?;
    for diagnostic in &file.parse_diagnostics {
        stmt.execute(params![
            diagnostic.diagnostic_id,
            file_id,
            file.path,
            file.language,
            diagnostic.kind,
            diagnostic.message,
            diagnostic.start_line,
            diagnostic.start_column,
            diagnostic.end_line,
            diagnostic.end_column,
            diagnostic.start_byte,
            diagnostic.end_byte,
            diagnostic.metadata_json,
        ])?;
    }
    Ok(file.parse_diagnostics.len() as i64)
}

fn insert_parse_diagnostics_rows(
    stmt: &mut CachedStatement<'_>,
    file: &ArtifactFile,
) -> rusqlite::Result<i64> {
    for diagnostic in &file.parse_diagnostics {
        stmt.execute(params![
            diagnostic.diagnostic_id,
            file.file_id,
            file.path,
            file.language,
            diagnostic.kind,
            diagnostic.message,
            diagnostic.start_line,
            diagnostic.start_column,
            diagnostic.end_line,
            diagnostic.end_column,
            diagnostic.start_byte,
            diagnostic.end_byte,
            diagnostic.metadata_json,
        ])?;
    }
    Ok(file.parse_diagnostics.len() as i64)
}

/// The symbol ids one file owns.
///
/// Extraction-table rows resolve their symbol FKs against the file they were
/// extracted from and nothing else, so extracting a file in isolation writes the
/// same rows as extracting it beside the whole repository. Cross-file targets are
/// the resolution store's job, not the extraction pass's.
pub(super) struct SymbolLookup<'a> {
    ids: FastHashSet<&'a str>,
}

impl<'a> SymbolLookup<'a> {
    pub(super) fn from_file(file: &'a ArtifactFile) -> Self {
        let mut ids =
            FastHashSet::with_capacity_and_hasher(file.symbols.len(), FastBuildHasher::default());
        for symbol in &file.symbols {
            ids.insert(symbol.symbol_id.as_str());
        }
        Self { ids }
    }

    fn contains(&self, symbol_id: &str) -> bool {
        self.ids.contains(symbol_id)
    }
}

/// Whether `insert_symbols` binds `parent_symbol_id` as it writes each row.
///
/// A file may list a child before its parent, so inline binding needs a
/// transaction that defers foreign keys (the spooled path). Elsewhere the column
/// binds NULL and `update_symbol_parents` fills it once every symbol row exists.
pub(super) enum ParentBinding {
    Deferred,
    ResolvedInFile,
}

fn valid_symbol_id<'a>(
    symbol_lookup: &SymbolLookup<'_>,
    symbol_id: Option<&'a str>,
) -> Option<&'a str> {
    symbol_id.filter(|symbol_id| symbol_lookup.contains(symbol_id))
}

struct IdentifierLookup<'a> {
    ids: FastHashSet<&'a str>,
}

impl<'a> IdentifierLookup<'a> {
    fn from_file(file: &'a ArtifactFile) -> Self {
        let mut ids = FastHashSet::with_capacity_and_hasher(
            file.identifiers.len(),
            FastBuildHasher::default(),
        );
        for identifier in &file.identifiers {
            ids.insert(identifier.identifier_id.as_str());
        }
        Self { ids }
    }

    fn contains(&self, identifier_id: &str) -> bool {
        self.ids.contains(identifier_id)
    }
}

struct TypeArgumentUsageLookup<'a> {
    ids: FastHashSet<&'a str>,
}

impl<'a> TypeArgumentUsageLookup<'a> {
    fn from_file(file: &'a ArtifactFile, identifier_lookup: &IdentifierLookup<'_>) -> Self {
        let mut ids = FastHashSet::with_capacity_and_hasher(
            file.type_argument_usages.len(),
            FastBuildHasher::default(),
        );
        for usage in &file.type_argument_usages {
            if identifier_lookup.contains(&usage.identifier_id) {
                ids.insert(usage.usage_id.as_str());
            }
        }
        Self { ids }
    }

    fn contains(&self, usage_id: &str) -> bool {
        self.ids.contains(usage_id)
    }
}
