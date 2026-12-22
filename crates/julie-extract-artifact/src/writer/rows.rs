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
    ArtifactTypeArgumentUsage, ArtifactTypeFact, FileStatus, ReferenceSiteConflictFile,
    ReferenceSiteConflictSite, ReferenceSiteConflicts, RevisionChangeKind, RowCounts,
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

/// Two-tier multi-row `INSERT` chunking across all fact tables:
/// - `MAX_CHUNK` (128) handles high-volume files with minimal SQLite round-trips.
/// - `SMALL_CHUNK` (16) catches medium files and tails that would otherwise drop
///   to single-row inserts.
///
/// File-constant columns (`file_id`, `path`, `language`) are bound ONCE as
/// `?1`, `?2`, `?3` and reused across every row tuple in the multi-row
/// statement, eliminating redundant `SQLITE_TRANSIENT` copies in `rusqlite`.
/// Each chunk size is clamped against `SQLITE_LIMIT_VARIABLE_NUMBER`.
const LARGE_CHUNK: usize = 128;
const SMALL_CHUNK: usize = 16;

struct TieredStmt<'tx> {
    single: CachedStatement<'tx>,
    small: Option<(CachedStatement<'tx>, usize)>,
    large: CachedStatement<'tx>,
    large_chunk: usize,
}

impl<'tx> TieredStmt<'tx> {
    fn prepare(
        tx: &'tx Transaction<'_>,
        insert_prefix: &str,
        shared_cols: usize,
        per_row_cols: usize,
    ) -> rusqlite::Result<Self> {
        let large_chunk =
            chunk_size_for_shared_columns(tx, LARGE_CHUNK, shared_cols, per_row_cols)?;
        let single_sql = multi_row_insert_shared_sql(insert_prefix, shared_cols, per_row_cols, 1);
        let large_sql =
            multi_row_insert_shared_sql(insert_prefix, shared_cols, per_row_cols, large_chunk);
        let small = if large_chunk > SMALL_CHUNK {
            let small_sql =
                multi_row_insert_shared_sql(insert_prefix, shared_cols, per_row_cols, SMALL_CHUNK);
            Some((tx.prepare_cached(&small_sql)?, SMALL_CHUNK))
        } else {
            None
        };
        Ok(Self {
            single: tx.prepare_cached(&single_sql)?,
            small,
            large: tx.prepare_cached(&large_sql)?,
            large_chunk,
        })
    }
}

pub(super) struct FileRowInserters<'tx> {
    files: CachedStatement<'tx>,
    revision_file_changes: CachedStatement<'tx>,
    symbols: TieredStmt<'tx>,
    symbol_parent_update: CachedStatement<'tx>,
}

const SYMBOLS_INSERT_PREFIX: &str = "INSERT INTO symbols
 (file_id, path, language, symbol_id, name, kind, signature, doc_comment,
  visibility, parent_symbol_id, start_line, start_column, end_line, end_column,
  start_byte, end_byte, body_start_line, body_start_column, body_end_line,
  body_end_column, body_start_byte, body_end_byte, body_hash, semantic_group,
  confidence, content_type, is_test, test_container, test_lifecycle, metadata_json)";

impl<'tx> FileRowInserters<'tx> {
    pub(super) fn prepare(tx: &'tx Transaction<'_>) -> rusqlite::Result<Self> {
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
            symbols: TieredStmt::prepare(tx, SYMBOLS_INSERT_PREFIX, 3, 27)?,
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
        insert_symbol_rows(&mut self.symbols, file, parent_lookup)
    }

    pub(super) fn update_symbol_parents<'a>(
        &mut self,
        files: impl IntoIterator<Item = &'a ArtifactFile>,
    ) -> rusqlite::Result<()> {
        update_symbol_parent_rows(&mut self.symbol_parent_update, files)
    }
}

const SYMBOL_ANNOTATIONS_INSERT_PREFIX: &str = "INSERT INTO symbol_annotations
 (annotation_id, symbol_id, annotation, annotation_key, raw_text, carrier, metadata_json)";

const REFERENCE_SITES_INSERT_PREFIX: &str = "INSERT OR IGNORE INTO reference_sites
 (file_id, path, language, reference_site_id, containing_symbol_id,
  start_line, start_column, end_line, end_column, start_byte, end_byte,
  is_exact, provenance)";

const IDENTIFIERS_INSERT_PREFIX: &str = "INSERT INTO identifiers
 (file_id, path, language, identifier_id, reference_site_id, name, kind,
  containing_symbol_id, start_line, start_column, end_line,
  end_column, start_byte, end_byte, confidence, code_context, metadata_json)";

const RELATIONSHIPS_INSERT_PREFIX: &str = "INSERT INTO relationships
 (file_id, path, relationship_id, reference_site_id, from_symbol_id, to_symbol_id,
  kind, start_line, start_column, end_line, end_column, start_byte, end_byte,
  confidence, metadata_json)";

const PENDING_RELATIONSHIPS_INSERT_PREFIX: &str = "INSERT INTO pending_relationships
 (file_id, path, pending_relationship_id, reference_site_id, from_symbol_id,
  caller_scope_symbol_id, kind, target_display_name, target_terminal_name,
  target_receiver, target_namespace_json, target_import_context, start_line,
  start_column, end_line, end_column, start_byte, end_byte, confidence, metadata_json)";

const TYPE_FACTS_INSERT_PREFIX: &str = "INSERT INTO type_facts
 (language, type_fact_id, symbol_id, resolved_type, generic_params_json,
  constraints_json, is_inferred, metadata_json)";

const TYPE_ARGUMENT_USAGES_INSERT_PREFIX: &str = "INSERT INTO type_argument_usages
 (file_id, path, language, usage_id, identifier_id, metadata_json)";

const TYPE_ARGUMENTS_INSERT_PREFIX: &str = "INSERT INTO type_arguments
 (type_argument_id, usage_id, parent_type_argument_id, ordinal, type_name)";

const LITERALS_INSERT_PREFIX: &str = "INSERT INTO literals
 (file_id, path, language, literal_id, literal_text, kind, carrier, arg_position,
  containing_symbol_id, start_line, start_column, end_line, end_column, start_byte,
  end_byte, confidence, metadata_json)";

const SOURCE_REGIONS_INSERT_PREFIX: &str = "INSERT INTO source_regions
 (file_id, path, language, source_region_id, kind, containing_symbol_id,
  start_line, start_column, end_line, end_column, start_byte, end_byte,
  metadata_json)";

const STRUCTURAL_FACTS_INSERT_PREFIX: &str = "INSERT INTO structural_facts
 (file_id, path, language, structural_fact_id, pattern_id, capture_name,
  node_kind, containing_symbol_id, start_line, start_column, end_line,
  end_column, start_byte, end_byte, confidence, metadata_json)";

const COMPLEXITY_METRICS_INSERT_PREFIX: &str = "INSERT INTO complexity_metrics
 (file_id, path, language, complexity_metric_id, scope, symbol_id, algorithm_id,
  covered_lines, covered_bytes, decision_count, loop_count, max_nesting_depth,
  parameter_count, start_line, start_column, end_line, end_column, start_byte,
  end_byte, metadata_json)";

pub(super) struct ChildRowInserters<'tx> {
    symbol_annotations: TieredStmt<'tx>,
    reference_sites: TieredStmt<'tx>,
    identifiers: TieredStmt<'tx>,
    relationships: TieredStmt<'tx>,
    pending_relationships: TieredStmt<'tx>,
    type_facts: TieredStmt<'tx>,
    type_argument_usages: TieredStmt<'tx>,
    type_arguments: TieredStmt<'tx>,
    literals: TieredStmt<'tx>,
    source_regions: TieredStmt<'tx>,
    structural_facts: TieredStmt<'tx>,
    complexity_metrics: TieredStmt<'tx>,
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
        let inserters = Self {
            symbol_annotations: TieredStmt::prepare(tx, SYMBOL_ANNOTATIONS_INSERT_PREFIX, 0, 7)?,
            reference_sites: TieredStmt::prepare(tx, REFERENCE_SITES_INSERT_PREFIX, 3, 10)?,
            identifiers: TieredStmt::prepare(tx, IDENTIFIERS_INSERT_PREFIX, 3, 14)?,
            relationships: TieredStmt::prepare(tx, RELATIONSHIPS_INSERT_PREFIX, 2, 13)?,
            pending_relationships: TieredStmt::prepare(
                tx,
                PENDING_RELATIONSHIPS_INSERT_PREFIX,
                2,
                18,
            )?,
            type_facts: TieredStmt::prepare(tx, TYPE_FACTS_INSERT_PREFIX, 1, 7)?,
            type_argument_usages: TieredStmt::prepare(
                tx,
                TYPE_ARGUMENT_USAGES_INSERT_PREFIX,
                3,
                3,
            )?,
            type_arguments: TieredStmt::prepare(tx, TYPE_ARGUMENTS_INSERT_PREFIX, 0, 5)?,
            literals: TieredStmt::prepare(tx, LITERALS_INSERT_PREFIX, 3, 14)?,
            source_regions: TieredStmt::prepare(tx, SOURCE_REGIONS_INSERT_PREFIX, 3, 10)?,
            structural_facts: TieredStmt::prepare(tx, STRUCTURAL_FACTS_INSERT_PREFIX, 3, 13)?,
            complexity_metrics: TieredStmt::prepare(tx, COMPLEXITY_METRICS_INSERT_PREFIX, 3, 17)?,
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
        let symbol_annotations =
            insert_symbol_annotations(&mut self.symbol_annotations, file, symbol_lookup)?;
        let shared_sites = (!self.identifier_sites).then(|| shared_site_ids(file, symbol_lookup));
        let reference_sites = insert_reference_sites(
            &mut self.reference_sites,
            file,
            symbol_lookup,
            &mut self.reference_site_conflicts,
            shared_sites.as_ref(),
        )?;
        let identifiers = insert_identifiers(
            &mut self.identifiers,
            file,
            symbol_lookup,
            shared_sites.as_ref(),
        )?;
        let relationships = insert_relationships(&mut self.relationships, file, symbol_lookup)?;
        let pending_relationships =
            insert_pending_relationships(&mut self.pending_relationships, file, symbol_lookup)?;
        let type_facts = insert_type_facts(&mut self.type_facts, file, symbol_lookup)?;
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
        let literals = insert_literals(&mut self.literals, file, symbol_lookup)?;
        let source_regions = insert_source_regions(&mut self.source_regions, file, symbol_lookup)?;
        let structural_facts =
            insert_structural_facts(&mut self.structural_facts, file, symbol_lookup)?;
        let complexity_metrics =
            insert_complexity_metrics(&mut self.complexity_metrics, file, symbol_lookup)?;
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

/// Flushes buffered rows through a three-tier prepared statement set:
/// full `large` chunks, then `small` chunks for medium tails, then `single`.
/// Reuses one `Vec<&dyn ToSql>` param buffer across all executions.
fn execute_tiered<'a, Item, PushShared, PushRow>(
    tiered: &mut TieredStmt<'_>,
    items: &'a [Item],
    shared_cols: usize,
    per_row_cols: usize,
    push_shared: PushShared,
    push_row: PushRow,
) -> rusqlite::Result<i64>
where
    PushShared: Fn(&mut Vec<&'a dyn ToSql>),
    PushRow: Fn(&mut Vec<&'a dyn ToSql>, &'a Item),
{
    if items.is_empty() {
        return Ok(0);
    }
    let mut inserted = 0i64;
    let large_chunk = tiered.large_chunk;
    let max_batch = items.len().min(large_chunk);
    let mut params: Vec<&'a dyn ToSql> = Vec::with_capacity(shared_cols + max_batch * per_row_cols);

    let mut rest = items;
    while rest.len() >= large_chunk {
        let (chunk, next) = rest.split_at(large_chunk);
        params.clear();
        push_shared(&mut params);
        for item in chunk {
            push_row(&mut params, item);
        }
        inserted += tiered
            .large
            .execute(params_from_iter(params.iter().copied()))? as i64;
        rest = next;
    }

    if let Some((small_stmt, small_chunk)) = tiered.small.as_mut() {
        let small_chunk = *small_chunk;
        while rest.len() >= small_chunk {
            let (chunk, next) = rest.split_at(small_chunk);
            params.clear();
            push_shared(&mut params);
            for item in chunk {
                push_row(&mut params, item);
            }
            inserted += small_stmt.execute(params_from_iter(params.iter().copied()))? as i64;
            rest = next;
        }
    }

    for item in rest {
        params.clear();
        push_shared(&mut params);
        push_row(&mut params, item);
        inserted += tiered
            .single
            .execute(params_from_iter(params.iter().copied()))? as i64;
    }

    Ok(inserted)
}

fn push_file_lang<'a>(params: &mut Vec<&'a dyn ToSql>, file: &'a ArtifactFile) {
    params.push(&file.file_id);
    params.push(&file.path);
    params.push(&file.language);
}

fn push_file_path<'a>(params: &mut Vec<&'a dyn ToSql>, file: &'a ArtifactFile) {
    params.push(&file.file_id);
    params.push(&file.path);
}

fn insert_symbol_rows(
    tiered: &mut TieredStmt<'_>,
    file: &ArtifactFile,
    parent_lookup: Option<&SymbolLookup<'_>>,
) -> rusqlite::Result<i64> {
    if file.symbols.is_empty() {
        return Ok(0);
    }
    let rows: Vec<(&ArtifactSymbol, Option<&str>)> = file
        .symbols
        .iter()
        .map(|symbol| {
            let parent = parent_lookup
                .and_then(|lookup| valid_symbol_id(lookup, symbol.parent_symbol_id.as_deref()));
            (symbol, parent)
        })
        .collect();
    execute_tiered(
        tiered,
        &rows,
        3,
        27,
        |params| push_file_lang(params, file),
        |params, (symbol, parent)| {
            params.push(&symbol.symbol_id);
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
    )?;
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
    tiered: &mut TieredStmt<'_>,
    file: &ArtifactFile,
    symbol_lookup: &SymbolLookup<'_>,
) -> rusqlite::Result<i64> {
    if file.symbol_annotations.is_empty() {
        return Ok(0);
    }
    let rows: Vec<&ArtifactSymbolAnnotation> = file
        .symbol_annotations
        .iter()
        .filter(|a| symbol_lookup.contains(&a.symbol_id))
        .collect();
    execute_tiered(
        tiered,
        &rows,
        0,
        7,
        |_| {},
        |params, a| {
            params.push(&a.annotation_id);
            params.push(&a.symbol_id);
            params.push(&a.annotation);
            params.push(&a.annotation_key);
            params.push(&a.raw_text);
            params.push(&a.carrier);
            params.push(&a.metadata_json);
        },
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

/// `shared_sites`, when given, limits the identifier sites to those a
/// relationship or a pending relationship also writes.
fn insert_reference_sites(
    tiered: &mut TieredStmt<'_>,
    file: &ArtifactFile,
    symbol_lookup: &SymbolLookup<'_>,
    conflicts: &mut ReferenceSiteConflicts,
    shared_sites: Option<&FastHashSet<&str>>,
) -> rusqlite::Result<i64> {
    let estimated_sites =
        file.identifiers.len() + file.relationships.len() + file.pending_relationships.len();
    if estimated_sites == 0 {
        return Ok(0);
    }
    let mut seen: FastHashMap<&str, SitePayload<'_>> =
        FastHashMap::with_capacity_and_hasher(estimated_sites, FastBuildHasher::default());
    let mut rows: Vec<ReferenceSiteRow<'_>> = Vec::with_capacity(estimated_sites);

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
        if claim_reference_site(&mut seen, conflicts, file, site_id, payload) {
            rows.push(ReferenceSiteRow {
                reference_site_id: site_id,
                payload,
            });
        }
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
        if claim_reference_site(&mut seen, conflicts, file, site_id, payload) {
            rows.push(ReferenceSiteRow {
                reference_site_id: site_id,
                payload,
            });
        }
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
        if claim_reference_site(&mut seen, conflicts, file, site_id, payload) {
            rows.push(ReferenceSiteRow {
                reference_site_id: site_id,
                payload,
            });
        }
    }

    execute_tiered(
        tiered,
        &rows,
        3,
        10,
        |params| push_file_lang(params, file),
        |params, row| {
            params.push(&row.reference_site_id);
            params.push(&row.payload.containing_symbol_id);
            params.push(&row.payload.start_line);
            params.push(&row.payload.start_column);
            params.push(&row.payload.end_line);
            params.push(&row.payload.end_column);
            params.push(&row.payload.start_byte);
            params.push(&row.payload.end_byte);
            params.push(&row.payload.is_exact);
            params.push(&row.payload.provenance);
        },
    )
}

fn insert_identifiers(
    tiered: &mut TieredStmt<'_>,
    file: &ArtifactFile,
    symbol_lookup: &SymbolLookup<'_>,
    shared_sites: Option<&FastHashSet<&str>>,
) -> rusqlite::Result<i64> {
    if file.identifiers.is_empty() {
        return Ok(0);
    }
    // Every symbol row of this file exists before its child rows are written, so the FK binds
    // inline; the second UPDATE pass older revisions ran cost one extra statement per identifier
    // plus double index maintenance on idx_identifiers_containing.
    let rows: Vec<(&ArtifactIdentifier, Option<&str>, Option<&str>)> = file
        .identifiers
        .iter()
        .map(|identifier| {
            let containing =
                valid_symbol_id(symbol_lookup, identifier.containing_symbol_id.as_deref());
            let site = identifier.reference_site_id.as_str();
            let site = shared_sites
                .is_none_or(|shared| shared.contains(site))
                .then_some(site);
            (identifier, site, containing)
        })
        .collect();
    execute_tiered(
        tiered,
        &rows,
        3,
        14,
        |params| push_file_lang(params, file),
        |params, (identifier, site, containing)| {
            params.push(&identifier.identifier_id);
            params.push(site);
            params.push(&identifier.name);
            params.push(&identifier.kind);
            params.push(containing);
            params.push(&identifier.start_line);
            params.push(&identifier.start_column);
            params.push(&identifier.end_line);
            params.push(&identifier.end_column);
            params.push(&identifier.start_byte);
            params.push(&identifier.end_byte);
            params.push(&identifier.confidence);
            params.push(&identifier.code_context);
            params.push(&identifier.metadata_json);
        },
    )?;
    Ok(file.identifiers.len() as i64)
}

fn insert_relationships(
    tiered: &mut TieredStmt<'_>,
    file: &ArtifactFile,
    symbol_lookup: &SymbolLookup<'_>,
) -> rusqlite::Result<i64> {
    if file.relationships.is_empty() {
        return Ok(0);
    }
    let rows: Vec<&ArtifactRelationship> = file
        .relationships
        .iter()
        .filter(|r| relationship_is_insertable(r, symbol_lookup))
        .collect();
    execute_tiered(
        tiered,
        &rows,
        2,
        13,
        |params| push_file_path(params, file),
        |params, r| {
            params.push(&r.relationship_id);
            params.push(&r.reference_site_id);
            params.push(&r.from_symbol_id);
            params.push(&r.to_symbol_id);
            params.push(&r.kind);
            params.push(&r.start_line);
            params.push(&r.start_column);
            params.push(&r.end_line);
            params.push(&r.end_column);
            params.push(&r.start_byte);
            params.push(&r.end_byte);
            params.push(&r.confidence);
            params.push(&r.metadata_json);
        },
    )
}

fn insert_pending_relationships(
    tiered: &mut TieredStmt<'_>,
    file: &ArtifactFile,
    symbol_lookup: &SymbolLookup<'_>,
) -> rusqlite::Result<i64> {
    if file.pending_relationships.is_empty() {
        return Ok(0);
    }
    let rows: Vec<(&ArtifactPendingRelationship, Option<&str>)> = file
        .pending_relationships
        .iter()
        .filter(|pending| pending_relationship_is_insertable(pending, symbol_lookup))
        .map(|pending| {
            let caller_scope =
                valid_symbol_id(symbol_lookup, pending.caller_scope_symbol_id.as_deref());
            (pending, caller_scope)
        })
        .collect();
    execute_tiered(
        tiered,
        &rows,
        2,
        18,
        |params| push_file_path(params, file),
        |params, (pending, caller_scope)| {
            params.push(&pending.pending_relationship_id);
            params.push(&pending.reference_site_id);
            params.push(&pending.from_symbol_id);
            params.push(caller_scope);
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
    tiered: &mut TieredStmt<'_>,
    file: &ArtifactFile,
    symbol_lookup: &SymbolLookup<'_>,
) -> rusqlite::Result<i64> {
    if file.type_facts.is_empty() {
        return Ok(0);
    }
    let rows: Vec<(&ArtifactTypeFact, i64)> = file
        .type_facts
        .iter()
        .filter(|fact| symbol_lookup.contains(&fact.symbol_id))
        .map(|fact| (fact, fact.is_inferred as i64))
        .collect();
    execute_tiered(
        tiered,
        &rows,
        1,
        7,
        |params| params.push(&file.language),
        |params, (fact, inferred)| {
            params.push(&fact.type_fact_id);
            params.push(&fact.symbol_id);
            params.push(&fact.resolved_type);
            params.push(&fact.generic_params_json);
            params.push(&fact.constraints_json);
            params.push(inferred);
            params.push(&fact.metadata_json);
        },
    )
}

fn insert_type_argument_usages(
    tiered: &mut TieredStmt<'_>,
    file: &ArtifactFile,
    identifier_lookup: &IdentifierLookup,
) -> rusqlite::Result<i64> {
    if file.type_argument_usages.is_empty() {
        return Ok(0);
    }
    let rows: Vec<&ArtifactTypeArgumentUsage> = file
        .type_argument_usages
        .iter()
        .filter(|usage| identifier_lookup.contains(&usage.identifier_id))
        .collect();
    execute_tiered(
        tiered,
        &rows,
        3,
        3,
        |params| push_file_lang(params, file),
        |params, usage| {
            params.push(&usage.usage_id);
            params.push(&usage.identifier_id);
            params.push(&usage.metadata_json);
        },
    )
}

fn insert_type_arguments(
    tiered: &mut TieredStmt<'_>,
    arguments: &[ArtifactTypeArgument],
    usage_lookup: &TypeArgumentUsageLookup,
) -> rusqlite::Result<i64> {
    if arguments.is_empty() {
        return Ok(0);
    }
    let rows: Vec<&ArtifactTypeArgument> = arguments
        .iter()
        .filter(|argument| usage_lookup.contains(&argument.usage_id))
        .collect();
    execute_tiered(
        tiered,
        &rows,
        0,
        5,
        |_| {},
        |params, argument| {
            params.push(&argument.type_argument_id);
            params.push(&argument.usage_id);
            params.push(&argument.parent_type_argument_id);
            params.push(&argument.ordinal);
            params.push(&argument.type_name);
        },
    )
}

fn insert_literals(
    tiered: &mut TieredStmt<'_>,
    file: &ArtifactFile,
    symbol_lookup: &SymbolLookup<'_>,
) -> rusqlite::Result<i64> {
    if file.literals.is_empty() {
        return Ok(0);
    }
    let rows: Vec<(&ArtifactLiteral, Option<&str>)> = file
        .literals
        .iter()
        .map(|literal| {
            let valid_id = valid_symbol_id(symbol_lookup, literal.containing_symbol_id.as_deref());
            (literal, valid_id)
        })
        .collect();
    execute_tiered(
        tiered,
        &rows,
        3,
        14,
        |params| push_file_lang(params, file),
        |params, (literal, valid_id)| {
            params.push(&literal.literal_id);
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
    )?;
    Ok(file.literals.len() as i64)
}

fn insert_source_regions(
    tiered: &mut TieredStmt<'_>,
    file: &ArtifactFile,
    symbol_lookup: &SymbolLookup<'_>,
) -> rusqlite::Result<i64> {
    if file.source_regions.is_empty() {
        return Ok(0);
    }
    let rows: Vec<(&ArtifactSourceRegion, Option<&str>)> = file
        .source_regions
        .iter()
        .map(|region| {
            let valid_id = valid_symbol_id(symbol_lookup, region.containing_symbol_id.as_deref());
            (region, valid_id)
        })
        .collect();
    execute_tiered(
        tiered,
        &rows,
        3,
        10,
        |params| push_file_lang(params, file),
        |params, (region, valid_id)| {
            params.push(&region.source_region_id);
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

fn insert_structural_facts(
    tiered: &mut TieredStmt<'_>,
    file: &ArtifactFile,
    symbol_lookup: &SymbolLookup<'_>,
) -> rusqlite::Result<i64> {
    if file.structural_facts.is_empty() {
        return Ok(0);
    }
    let mut seen_ids: FastHashSet<&str> = FastHashSet::with_capacity_and_hasher(
        file.structural_facts.len(),
        FastBuildHasher::default(),
    );
    let mut rows: Vec<(&ArtifactStructuralFact, Option<&str>)> =
        Vec::with_capacity(file.structural_facts.len());
    for fact in &file.structural_facts {
        if !seen_ids.insert(fact.structural_fact_id.as_str()) {
            continue;
        }
        let valid_id = valid_symbol_id(symbol_lookup, fact.containing_symbol_id.as_deref());
        rows.push((fact, valid_id));
    }
    execute_tiered(
        tiered,
        &rows,
        3,
        13,
        |params| push_file_lang(params, file),
        |params, (fact, valid_id)| {
            params.push(&fact.structural_fact_id);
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

fn insert_complexity_metrics(
    tiered: &mut TieredStmt<'_>,
    file: &ArtifactFile,
    symbol_lookup: &SymbolLookup<'_>,
) -> rusqlite::Result<i64> {
    if file.complexity_metrics.is_empty() {
        return Ok(0);
    }
    let rows: Vec<(&ArtifactComplexityMetric, Option<&str>)> = file
        .complexity_metrics
        .iter()
        .map(|metric| {
            let valid_id = valid_symbol_id(symbol_lookup, metric.symbol_id.as_deref());
            (metric, valid_id)
        })
        .collect();
    execute_tiered(
        tiered,
        &rows,
        3,
        17,
        |params| push_file_lang(params, file),
        |params, (metric, valid_id)| {
            params.push(&metric.complexity_metric_id);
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

/// Rows per multi-row chunk for a table with `shared_cols` constant prefix
/// parameters and `per_row_cols` varying parameters per row, clamped so the
/// total host-parameter count never exceeds `SQLITE_LIMIT_VARIABLE_NUMBER`.
fn chunk_size_for_shared_columns(
    tx: &Transaction<'_>,
    max_chunk: usize,
    shared_cols: usize,
    per_row_cols: usize,
) -> rusqlite::Result<usize> {
    let min_vars = (shared_cols + per_row_cols) as i32;
    let limit = tx.limit(Limit::SQLITE_LIMIT_VARIABLE_NUMBER)?.max(min_vars) as usize;
    Ok(max_chunk
        .min((limit.saturating_sub(shared_cols)) / per_row_cols)
        .max(1))
}

/// Builds a multi-row `INSERT ... VALUES ...` statement where slots `1..=shared_cols`
/// are bound once and reused across every row tuple, and each row binds its own
/// `per_row_cols` sequential parameters starting at `shared_cols + 1`.
fn multi_row_insert_shared_sql(
    prefix: &str,
    shared_cols: usize,
    per_row_cols: usize,
    rows: usize,
) -> String {
    use std::fmt::Write;
    let mut sql =
        String::with_capacity(prefix.len() + 8 + rows * (4 + (shared_cols + per_row_cols) * 6));
    sql.push_str(prefix);
    sql.push_str(" VALUES ");
    let mut next_param = shared_cols + 1;
    for row in 0..rows {
        if row > 0 {
            sql.push_str(", ");
        }
        sql.push('(');
        let mut first = true;
        for shared in 1..=shared_cols {
            if !first {
                sql.push_str(", ");
            }
            let _ = write!(sql, "?{shared}");
            first = false;
        }
        for _ in 0..per_row_cols {
            if !first {
                sql.push_str(", ");
            }
            let _ = write!(sql, "?{next_param}");
            next_param += 1;
            first = false;
        }
        sql.push(')');
    }
    sql
}

fn insert_parse_diagnostics_for_file_id(
    tx: &Transaction<'_>,
    file: &ArtifactFile,
    file_id: &str,
) -> rusqlite::Result<i64> {
    if file.parse_diagnostics.is_empty() {
        return Ok(0);
    }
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
    if file.parse_diagnostics.is_empty() {
        return Ok(0);
    }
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
