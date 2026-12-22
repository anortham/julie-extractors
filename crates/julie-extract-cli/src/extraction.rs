use std::collections::HashSet;
#[cfg(test)]
use std::collections::{HashMap, VecDeque};
use std::fs;
use std::path::Path;
#[cfg(test)]
use std::path::PathBuf;
use std::string::FromUtf8Error;
#[cfg(test)]
use std::sync::{LazyLock, RwLock};
#[cfg(test)]
use std::time::SystemTime;

use julie_extract_artifact::model::{
    ArtifactComplexityMetric, ArtifactFile, ArtifactIdentifier, ArtifactLiteral,
    ArtifactParseDiagnostic, ArtifactPendingRelationship, ArtifactRelationship,
    ArtifactSourceRegion, ArtifactStructuralFact, ArtifactSymbol, ArtifactSymbolAnnotation,
    ArtifactTypeArgument, ArtifactTypeArgumentUsage, ArtifactTypeFact, FileStatus,
    ReferenceSiteProvenance,
};
use julie_extractors::language_policy::classify_literals_by_carrier;
use julie_extractors::{
    ComplexityMetric, ExtractionLevel, ExtractionResults, Literal, NormalizedSpan,
    ParseDiagnosticKind, PendingRelationship, SourceRegion, StructuralFact,
    StructuredPendingRelationship, TypeArgument, TypeArgumentUsage, TypeInfo,
    extract_canonical_for_language_at, extract_canonical_with_language_at,
};
use serde::Serialize;
use serde_json::Value;

use crate::paths::FileTarget;

/// Number of extraction workers for a requested `--jobs` value.
///
/// `0` resolves to four fifths of the available cores, at least one, so a scan
/// leaves headroom for the artifact writer and the rest of the machine. Any
/// other value is used as given.
pub(crate) fn effective_extraction_workers(requested_jobs: usize) -> usize {
    if requested_jobs != 0 {
        return requested_jobs;
    }
    let available = std::thread::available_parallelism().map_or(1, |count| count.get());
    default_workers_for(available)
}

pub(crate) fn default_workers_for(available_cores: usize) -> usize {
    (available_cores * 4 / 5).max(1)
}

/// Build the bounded extraction pool, retrying once with one worker if needed.
pub(crate) fn select_extraction_pool<P, E>(
    requested_jobs: usize,
    mut build: impl FnMut(usize) -> Result<P, E>,
) -> Result<P, E> {
    build(requested_jobs).or_else(|error| {
        if requested_jobs == 1 {
            Err(error)
        } else {
            build(1)
        }
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ExtractFileErrorKind {
    Read,
    Extract,
    Serialize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ExtractFileError {
    pub kind: ExtractFileErrorKind,
    pub path: String,
    pub root_relative_path: String,
    pub message: String,
    pub content_hash: Option<String>,
    pub content_bytes: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SourceSnapshot {
    pub content: String,
    pub content_hash: String,
    pub content_bytes: i64,
    pub line_count: Option<i64>,
}

#[derive(Debug)]
enum SourceDecodeError {
    Utf8(FromUtf8Error),
    Utf16 {
        encoding: &'static str,
        message: String,
    },
}

#[cfg(test)]
const MAX_SNAPSHOT_CACHE_BYTES: usize = 64 * 1024 * 1024;
#[cfg(test)]
const MAX_SINGLE_CACHED_FILE_BYTES: usize = 16 * 1024 * 1024;
#[cfg(test)]
const MAX_SNAPSHOT_CACHE_ENTRIES: usize = 16_384;

#[cfg(test)]
struct CachedSnapshotEntry {
    snapshot: SourceSnapshot,
    mtime: Option<SystemTime>,
    size: u64,
    generation: u64,
}

#[cfg(test)]
struct SnapshotCache {
    entries: HashMap<PathBuf, CachedSnapshotEntry>,
    order: VecDeque<(PathBuf, u64)>,
    total_bytes: usize,
    next_generation: u64,
}

#[cfg(test)]
impl SnapshotCache {
    fn new() -> Self {
        Self {
            entries: HashMap::new(),
            order: VecDeque::new(),
            total_bytes: 0,
            next_generation: 0,
        }
    }

    fn insert(
        &mut self,
        path: PathBuf,
        snapshot: SourceSnapshot,
        mtime: Option<SystemTime>,
        size: u64,
    ) {
        let entry_bytes = snapshot.content.len();
        if entry_bytes > MAX_SINGLE_CACHED_FILE_BYTES {
            return;
        }
        if let Some(old) = self.entries.remove(&path) {
            self.total_bytes = self.total_bytes.saturating_sub(old.snapshot.content.len());
        }
        self.next_generation = self.next_generation.wrapping_add(1);
        let generation = self.next_generation;

        while self.total_bytes.saturating_add(entry_bytes) > MAX_SNAPSHOT_CACHE_BYTES
            || self.entries.len() >= MAX_SNAPSHOT_CACHE_ENTRIES
        {
            if let Some((old_path, old_gen)) = self.order.pop_front() {
                let matches_gen = self
                    .entries
                    .get(&old_path)
                    .is_some_and(|entry| entry.generation == old_gen);
                if matches_gen && let Some(removed) = self.entries.remove(&old_path) {
                    self.total_bytes = self
                        .total_bytes
                        .saturating_sub(removed.snapshot.content.len());
                }
            } else {
                break;
            }
        }
        self.total_bytes = self.total_bytes.saturating_add(entry_bytes);
        self.order.push_back((path.clone(), generation));
        self.entries.insert(
            path,
            CachedSnapshotEntry {
                snapshot,
                mtime,
                size,
                generation,
            },
        );
        if self.order.len() > self.entries.len().saturating_mul(2).saturating_add(512) {
            let entries = &self.entries;
            self.order
                .retain(|(p, q_gen)| entries.get(p).is_some_and(|e| e.generation == *q_gen));
        }
    }
}

#[cfg(test)]
static SNAPSHOT_CACHE: LazyLock<RwLock<SnapshotCache>> =
    LazyLock::new(|| RwLock::new(SnapshotCache::new()));

#[cfg(test)]
pub(crate) fn cache_snapshot(
    path: &Path,
    snapshot: SourceSnapshot,
    mtime: Option<SystemTime>,
    size: u64,
) {
    if let Ok(mut cache) = SNAPSHOT_CACHE.write() {
        cache.insert(path.to_path_buf(), snapshot, mtime, size);
    }
}

#[cfg(test)]
pub(crate) fn get_cached_snapshot_if_fresh(path: &Path) -> Option<SourceSnapshot> {
    let (snapshot, mtime, size) = {
        let cache = SNAPSHOT_CACHE.read().ok()?;
        let entry = cache.entries.get(path)?;
        (entry.snapshot.clone(), entry.mtime, entry.size)
    };
    let meta = std::fs::metadata(path).ok()?;
    if meta.len() != size {
        return None;
    }
    if meta.modified().ok() != mtime {
        return None;
    }
    Some(snapshot)
}

pub(crate) fn source_snapshot_from_bytes(
    target: &FileTarget,
    bytes: Vec<u8>,
) -> Result<SourceSnapshot, ExtractFileError> {
    let content_hash = content_hash_bytes(&bytes);
    let content_bytes = bytes.len() as i64;
    let content = decode_source_content(bytes)
        .map_err(|error| decode_error(target, error, &content_hash, content_bytes))?;

    Ok(SourceSnapshot {
        content_hash,
        content_bytes,
        line_count: Some(line_count(&content)),
        content,
    })
}

#[cfg(test)]
pub(crate) fn read_source_snapshot(
    target: &FileTarget,
) -> Result<SourceSnapshot, ExtractFileError> {
    if let Some(snapshot) = get_cached_snapshot_if_fresh(&target.absolute_path) {
        return Ok(snapshot);
    }
    let pre_mtime = target
        .absolute_path
        .metadata()
        .and_then(|m| m.modified())
        .ok();
    let bytes = fs::read(&target.absolute_path).map_err(|error| read_error(target, &error))?;
    let post_mtime = target
        .absolute_path
        .metadata()
        .and_then(|m| m.modified())
        .ok();
    let size = bytes.len() as u64;
    let snapshot = source_snapshot_from_bytes(target, bytes)?;
    if pre_mtime == post_mtime && post_mtime.is_some() {
        cache_snapshot(&target.absolute_path, snapshot.clone(), post_mtime, size);
    }
    Ok(snapshot)
}

pub(crate) fn read_source_snapshot_uncached(
    target: &FileTarget,
) -> Result<SourceSnapshot, ExtractFileError> {
    let bytes = fs::read(&target.absolute_path).map_err(|error| read_error(target, &error))?;
    source_snapshot_from_bytes(target, bytes)
}

pub(crate) fn read_source_identity(target: &FileTarget) -> Result<(String, u64), ExtractFileError> {
    #[cfg(test)]
    if let Some(snapshot) = get_cached_snapshot_if_fresh(&target.absolute_path) {
        return Ok((snapshot.content_hash, snapshot.content_bytes as u64));
    }
    let bytes = fs::read(&target.absolute_path).map_err(|error| read_error(target, &error))?;
    Ok((content_hash_bytes(&bytes), bytes.len() as u64))
}

pub(crate) fn read_error(target: &FileTarget, error: &std::io::Error) -> ExtractFileError {
    ExtractFileError {
        kind: ExtractFileErrorKind::Read,
        path: target.absolute_path.display().to_string(),
        root_relative_path: target.root_relative_path.clone(),
        message: format!("source file could not be read: {error}"),
        content_hash: None,
        content_bytes: None,
    }
}

fn decode_source_content(bytes: Vec<u8>) -> Result<String, SourceDecodeError> {
    if let Some(content_bytes) = bytes.strip_prefix(&[0xff, 0xfe]) {
        return decode_utf16_content("UTF-16LE", content_bytes, u16::from_le_bytes);
    }

    if let Some(content_bytes) = bytes.strip_prefix(&[0xfe, 0xff]) {
        return decode_utf16_content("UTF-16BE", content_bytes, u16::from_be_bytes);
    }

    String::from_utf8(bytes).map_err(SourceDecodeError::Utf8)
}

fn decode_utf16_content(
    encoding: &'static str,
    bytes: &[u8],
    decode_unit: fn([u8; 2]) -> u16,
) -> Result<String, SourceDecodeError> {
    let (chunks, remainder) = bytes.as_chunks::<2>();
    if !remainder.is_empty() {
        return Err(SourceDecodeError::Utf16 {
            encoding,
            message: "odd byte length after UTF-16 byte order mark".to_string(),
        });
    }

    let units = chunks.iter().copied().map(decode_unit).collect::<Vec<_>>();
    String::from_utf16(&units).map_err(|error| SourceDecodeError::Utf16 {
        encoding,
        message: error.to_string(),
    })
}

#[cfg(test)]
pub(crate) fn extract_artifact_file_from_snapshot(
    root: &Path,
    target: &FileTarget,
    language: String,
    indexed_at: String,
    snapshot: SourceSnapshot,
) -> Result<ArtifactFile, ExtractFileError> {
    extract_artifact_file_from_snapshot_at(
        root,
        target,
        language,
        indexed_at,
        snapshot,
        ExtractionLevel::Full,
    )
}

/// Extract artifact data from an in-memory snapshot.
///
/// Trusts the provided `language` argument without re-detecting from source content.
pub(crate) fn extract_artifact_file_from_snapshot_at(
    root: &Path,
    target: &FileTarget,
    language: String,
    indexed_at: String,
    snapshot: SourceSnapshot,
    level: ExtractionLevel,
) -> Result<ArtifactFile, ExtractFileError> {
    debug_assert!(
        !target.root_relative_path.contains('\\'),
        "target root_relative_path must use forward slashes"
    );
    let is_c_or_cpp_header = Path::new(&target.root_relative_path)
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("h"));
    let (resolved_language, mut results) = if is_c_or_cpp_header {
        let (detected, results) = catch_extraction_panic(target, &snapshot, || {
            extract_canonical_with_language_at(
                &target.root_relative_path,
                &snapshot.content,
                root,
                level,
            )
        })?;
        (detected.to_string(), results)
    } else {
        let results = catch_extraction_panic(target, &snapshot, || {
            extract_canonical_for_language_at(
                &language,
                &target.root_relative_path,
                &snapshot.content,
                root,
                level,
            )
        })?;
        (language, results)
    };
    classify_literals_by_carrier(&mut results.literals);

    map_results(target, resolved_language, indexed_at, &snapshot, results)
}

/// Build the `Extract`-kind error for a file, carrying the snapshot's hash/byte
/// context so a failed extraction still produces a faithful `FailedPreserved` row.
fn extract_error(
    target: &FileTarget,
    snapshot: &SourceSnapshot,
    message: String,
) -> ExtractFileError {
    ExtractFileError {
        kind: ExtractFileErrorKind::Extract,
        path: target.absolute_path.display().to_string(),
        root_relative_path: target.root_relative_path.clone(),
        message,
        content_hash: Some(snapshot.content_hash.clone()),
        content_bytes: Some(snapshot.content_bytes),
    }
}

/// Run a single file's extraction, converting both a returned error AND a panic
/// into an `ExtractFileError`. A panic in any extractor (e.g. an unguarded byte
/// slice) must degrade to one `FailedPreserved` row, never abort a whole-tree scan.
fn catch_extraction_panic<T, F, E>(
    target: &FileTarget,
    snapshot: &SourceSnapshot,
    extract: F,
) -> Result<T, ExtractFileError>
where
    F: FnOnce() -> Result<T, E>,
    E: std::fmt::Display,
{
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(extract)) {
        Ok(Ok(results)) => Ok(results),
        Ok(Err(error)) => Err(extract_error(target, snapshot, error.to_string())),
        Err(panic) => Err(extract_error(
            target,
            snapshot,
            format!("extractor panicked: {}", panic_message(panic)),
        )),
    }
}

fn panic_message(panic: Box<dyn std::any::Any + Send>) -> String {
    if let Some(message) = panic.downcast_ref::<&str>() {
        (*message).to_string()
    } else if let Some(message) = panic.downcast_ref::<String>() {
        message.clone()
    } else {
        "unknown panic".to_string()
    }
}

pub(crate) fn failed_artifact_file(
    target: &FileTarget,
    language: String,
    indexed_at: String,
    error: &ExtractFileError,
) -> ArtifactFile {
    let path = target.root_relative_path.clone();
    let content_hash = error.content_hash.clone().unwrap_or_else(|| {
        content_hash(&format!("{}:{}", error.root_relative_path, error.message))
    });
    let content_bytes = error.content_bytes.unwrap_or(0);
    ArtifactFile {
        file_id: stable_id("file", [&path]),
        path,
        language,
        content_hash,
        content_bytes,
        line_count: None,
        indexed_at,
        status: FileStatus::FailedPreserved,
        metadata_json: None,
        symbols: Vec::new(),
        symbol_annotations: Vec::new(),
        identifiers: Vec::new(),
        relationships: Vec::new(),
        pending_relationships: Vec::new(),
        type_facts: Vec::new(),
        type_argument_usages: Vec::new(),
        type_arguments: Vec::new(),
        literals: Vec::new(),
        source_regions: Vec::new(),
        structural_facts: Vec::new(),
        complexity_metrics: Vec::new(),
        parse_diagnostics: vec![failure_parse_diagnostic(target, error, content_bytes)],
    }
}

/// The `files.language` value carried by a file no extractor claims. The column
/// is `NOT NULL`, so the status is spelled in the language column rather than
/// left blank.
pub(crate) const UNSUPPORTED_FILE_LANGUAGE: &str = "unsupported";

/// The artifact row for a file the discovery walk reached and dropped because no
/// extractor claims its extension. The file is read for its content hash and
/// never decoded or parsed, so a binary file costs one read and produces no
/// language rows.
pub(crate) fn unsupported_artifact_file(
    target: &FileTarget,
    indexed_at: String,
) -> Result<ArtifactFile, ExtractFileError> {
    let (content_hash, content_bytes) = read_source_identity(target)?;
    let path = target.root_relative_path.clone();
    Ok(ArtifactFile {
        file_id: stable_id("file", [&path]),
        path,
        language: UNSUPPORTED_FILE_LANGUAGE.to_string(),
        content_hash,
        content_bytes: content_bytes as i64,
        line_count: None,
        indexed_at,
        status: FileStatus::Unsupported,
        metadata_json: None,
        symbols: Vec::new(),
        symbol_annotations: Vec::new(),
        identifiers: Vec::new(),
        relationships: Vec::new(),
        pending_relationships: Vec::new(),
        type_facts: Vec::new(),
        type_argument_usages: Vec::new(),
        type_arguments: Vec::new(),
        literals: Vec::new(),
        source_regions: Vec::new(),
        structural_facts: Vec::new(),
        complexity_metrics: Vec::new(),
        parse_diagnostics: Vec::new(),
    })
}

pub(crate) fn unchanged_artifact_file_from_identity(
    target: &FileTarget,
    language: String,
    indexed_at: String,
    content_hash: String,
    content_bytes: i64,
) -> ArtifactFile {
    let path = target.root_relative_path.clone();
    ArtifactFile {
        file_id: stable_id("file", [&path]),
        path,
        language,
        content_hash,
        content_bytes,
        line_count: None,
        indexed_at,
        status: FileStatus::Indexed,
        metadata_json: None,
        symbols: Vec::new(),
        symbol_annotations: Vec::new(),
        identifiers: Vec::new(),
        relationships: Vec::new(),
        pending_relationships: Vec::new(),
        type_facts: Vec::new(),
        type_argument_usages: Vec::new(),
        type_arguments: Vec::new(),
        literals: Vec::new(),
        source_regions: Vec::new(),
        structural_facts: Vec::new(),
        complexity_metrics: Vec::new(),
        parse_diagnostics: Vec::new(),
    }
}

fn map_results(
    target: &FileTarget,
    language: String,
    indexed_at: String,
    snapshot: &SourceSnapshot,
    results: ExtractionResults,
) -> Result<ArtifactFile, ExtractFileError> {
    let path = target.root_relative_path.clone();
    let file_id = stable_id("file", [&path]);
    let mut symbols = Vec::with_capacity(results.symbols.len());
    let mut symbol_annotations = Vec::new();

    for symbol in &results.symbols {
        symbols.push(ArtifactSymbol {
            symbol_id: symbol.id.clone(),
            name: symbol.name.clone(),
            kind: symbol.kind.to_string(),
            signature: symbol.signature.clone(),
            doc_comment: symbol.doc_comment.clone(),
            visibility: symbol
                .visibility
                .as_ref()
                .map(|visibility| visibility.as_storage_str().to_string()),
            parent_symbol_id: symbol.parent_id.clone(),
            start_line: i64::from(symbol.start_line),
            start_column: i64::from(symbol.start_column),
            end_line: i64::from(symbol.end_line),
            end_column: i64::from(symbol.end_column),
            start_byte: i64::from(symbol.start_byte),
            end_byte: i64::from(symbol.end_byte),
            body_start_line: symbol
                .body_span
                .as_ref()
                .map(|span| i64::from(span.start_line)),
            body_start_column: symbol
                .body_span
                .as_ref()
                .map(|span| i64::from(span.start_column)),
            body_end_line: symbol
                .body_span
                .as_ref()
                .map(|span| i64::from(span.end_line)),
            body_end_column: symbol
                .body_span
                .as_ref()
                .map(|span| i64::from(span.end_column)),
            body_start_byte: symbol
                .body_span
                .as_ref()
                .map(|span| i64::from(span.start_byte)),
            body_end_byte: symbol
                .body_span
                .as_ref()
                .map(|span| i64::from(span.end_byte)),
            body_hash: symbol.body_hash.clone(),
            semantic_group: symbol.semantic_group.clone(),
            confidence: symbol.confidence.map(f64::from),
            content_type: symbol.content_type.clone(),
            is_test: metadata_flag(&symbol.metadata, "is_test"),
            test_container: metadata_flag(&symbol.metadata, "test_container"),
            test_lifecycle: metadata_flag(&symbol.metadata, "test_lifecycle"),
            metadata_json: optional_metadata_json(&symbol.metadata, target)?,
        });

        for (index, annotation) in symbol.annotations.iter().enumerate() {
            let mut hasher = blake3::Hasher::new();
            hash_str_part(&mut hasher, symbol.id.as_str());
            hash_u32_part(&mut hasher, index as u32);
            hash_str_part(&mut hasher, annotation.annotation_key.as_str());
            hash_str_part(&mut hasher, annotation.raw_text.as_deref().unwrap_or(""));
            symbol_annotations.push(ArtifactSymbolAnnotation {
                annotation_id: finish_stable_id("symbol_annotation", hasher),
                symbol_id: symbol.id.clone(),
                annotation: annotation.annotation.clone(),
                annotation_key: annotation.annotation_key.clone(),
                raw_text: annotation.raw_text.clone(),
                carrier: annotation.carrier.clone(),
                metadata_json: None,
            });
        }
    }

    let mut type_infos = results.types.values().collect::<Vec<_>>();
    type_infos.sort_by(|left, right| left.symbol_id.cmp(&right.symbol_id));

    let identifiers = dedupe_by_id(map_identifiers(&results, target, &file_id)?, |identifier| {
        identifier.identifier_id.as_str()
    });
    let relationships = dedupe_by_id(
        map_relationships(&results, target, &file_id)?,
        |relationship| relationship.relationship_id.as_str(),
    );
    let pending_relationships = dedupe_by_id(
        map_pending_relationships(&results, target, &file_id)?,
        |pending| pending.pending_relationship_id.as_str(),
    );
    let type_facts = dedupe_by_id(map_type_facts(type_infos, target)?, |type_fact| {
        type_fact.type_fact_id.as_str()
    });
    let type_argument_usages = dedupe_by_id(
        map_type_argument_usages(&results.type_argument_usages),
        |usage| usage.usage_id.as_str(),
    );
    let type_arguments = dedupe_by_id(
        map_type_arguments(&results.type_argument_usages),
        |type_argument| type_argument.type_argument_id.as_str(),
    );
    let literals = dedupe_by_id(map_literals(&results.literals), |literal| {
        literal.literal_id.as_str()
    });
    let source_regions = dedupe_by_id(
        map_source_regions(&results.source_regions, target)?,
        |region| region.source_region_id.as_str(),
    );
    let structural_facts = dedupe_by_id(
        map_structural_facts(&results.structural_facts, target)?,
        |fact| fact.structural_fact_id.as_str(),
    );
    let complexity_metrics = dedupe_by_id(
        map_complexity_metrics(&results.complexity_metrics, target)?,
        |metric| metric.complexity_metric_id.as_str(),
    );
    let parse_diagnostics = dedupe_by_id(map_parse_diagnostics(&results, target), |diagnostic| {
        diagnostic.diagnostic_id.as_str()
    });

    Ok(ArtifactFile {
        file_id,
        path,
        language,
        content_hash: snapshot.content_hash.clone(),
        content_bytes: snapshot.content_bytes,
        line_count: snapshot.line_count,
        indexed_at,
        status: FileStatus::Indexed,
        metadata_json: None,
        symbols: dedupe_by_id(symbols, |symbol| symbol.symbol_id.as_str()),
        symbol_annotations: dedupe_by_id(symbol_annotations, |annotation| {
            annotation.annotation_id.as_str()
        }),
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
    })
}

#[derive(Default)]
struct FastIdHasher(u64);

impl std::hash::Hasher for FastIdHasher {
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

fn dedupe_by_id<T>(mut rows: Vec<T>, key: impl Fn(&T) -> &str) -> Vec<T> {
    if rows.len() <= 1 {
        return rows;
    }
    let keep: Vec<bool> = {
        let mut seen = HashSet::with_capacity_and_hasher(
            rows.len(),
            std::hash::BuildHasherDefault::<FastIdHasher>::default(),
        );
        rows.iter().map(|row| seen.insert(key(row))).collect()
    };
    if keep.iter().all(|&k| k) {
        return rows;
    }
    let mut keep_iter = keep.into_iter();
    rows.retain(|_| keep_iter.next().unwrap_or(false));
    rows
}

fn map_identifiers(
    results: &ExtractionResults,
    target: &FileTarget,
    file_id: &str,
) -> Result<Vec<ArtifactIdentifier>, ExtractFileError> {
    results
        .identifiers
        .iter()
        .map(|identifier| {
            let metadata_json = identifier_metadata_json(identifier, target)?;
            Ok(ArtifactIdentifier {
                identifier_id: identifier.id.clone(),
                reference_site_id: exact_reference_site_id(
                    file_id,
                    identifier.start_byte,
                    identifier.end_byte,
                ),
                name: identifier.name.clone(),
                kind: identifier.kind.to_string(),
                containing_symbol_id: identifier.containing_symbol_id.clone(),
                start_line: i64::from(identifier.start_line),
                start_column: i64::from(identifier.start_column),
                end_line: i64::from(identifier.end_line),
                end_column: i64::from(identifier.end_column),
                start_byte: i64::from(identifier.start_byte),
                end_byte: i64::from(identifier.end_byte),
                site_is_exact: true,
                site_provenance: ReferenceSiteProvenance::TargetToken,
                confidence: f64::from(identifier.confidence),
                code_context: None,
                metadata_json,
            })
        })
        .collect()
}

fn identifier_metadata_json(
    identifier: &julie_extractors::Identifier,
    target: &FileTarget,
) -> Result<Option<String>, ExtractFileError> {
    if identifier.receiver_type.is_none()
        && identifier
            .metadata
            .as_ref()
            .is_none_or(std::collections::HashMap::is_empty)
    {
        return Ok(None);
    }
    let drop_null_receiver = identifier
        .metadata
        .as_ref()
        .and_then(|m| m.get("receiver"))
        .is_some_and(Value::is_null);

    let mut entries: Vec<(&str, IdentifierMetaVal<'_>)> = Vec::with_capacity(
        usize::from(identifier.receiver_type.is_some())
            + identifier
                .metadata
                .as_ref()
                .map_or(0, std::collections::HashMap::len),
    );
    let mut has_receiver_type_override = false;
    if let Some(meta) = identifier.metadata.as_ref() {
        for (k, v) in meta {
            if drop_null_receiver && (k == "receiver" || k == "receiver_qualifier") {
                continue;
            }
            if k == "receiver_type" {
                has_receiver_type_override = true;
            }
            entries.push((k.as_str(), IdentifierMetaVal::Json(v)));
        }
    }
    if !has_receiver_type_override && let Some(rt) = identifier.receiver_type.as_deref() {
        entries.push(("receiver_type", IdentifierMetaVal::Str(rt)));
    }
    if entries.is_empty() {
        return Ok(None);
    }
    entries.sort_unstable_by_key(|(k, _)| *k);
    serde_json::to_string(&SortedEntries(&entries))
        .map(Some)
        .map_err(|error| serialization_error(target, error))
}

enum IdentifierMetaVal<'a> {
    Str(&'a str),
    Json(&'a Value),
}

impl Serialize for IdentifierMetaVal<'_> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self {
            Self::Str(s) => serializer.serialize_str(s),
            Self::Json(v) => v.serialize(serializer),
        }
    }
}

struct SortedEntries<'a, V>(&'a [(&'a str, V)]);

impl<V: Serialize> Serialize for SortedEntries<'_, V> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeMap;
        let mut map = serializer.serialize_map(Some(self.0.len()))?;
        for (k, v) in self.0 {
            map.serialize_entry(k, v)?;
        }
        map.end()
    }
}

fn optional_metadata_json(
    value: &Option<std::collections::HashMap<String, Value>>,
    target: &FileTarget,
) -> Result<Option<String>, ExtractFileError> {
    let Some(map) = value.as_ref() else {
        return Ok(None);
    };
    if map.is_empty() {
        return Ok(Some("{}".to_string()));
    }
    let mut entries: Vec<(&str, &Value)> = map.iter().map(|(k, v)| (k.as_str(), v)).collect();
    entries.sort_unstable_by_key(|(k, _)| *k);
    serde_json::to_string(&SortedEntries(&entries))
        .map(Some)
        .map_err(|error| serialization_error(target, error))
}

fn map_relationships(
    results: &ExtractionResults,
    target: &FileTarget,
    file_id: &str,
) -> Result<Vec<ArtifactRelationship>, ExtractFileError> {
    results
        .relationships
        .iter()
        .map(|relationship| {
            let span = relationship
                .span
                .as_ref()
                .filter(|_| relationship.reference_site_is_exact);
            let kind_str = relationship.kind.to_string();
            let relationship_id = relationship.span.as_ref().map_or_else(
                || relationship.id.clone(),
                |span| {
                    let mut hasher = blake3::Hasher::new();
                    hash_str_part(&mut hasher, &relationship.from_symbol_id);
                    hash_str_part(&mut hasher, &relationship.to_symbol_id);
                    hash_str_part(&mut hasher, &kind_str);
                    hash_u32_part(&mut hasher, span.start_line);
                    hash_u32_part(&mut hasher, span.start_column);
                    hash_u32_part(&mut hasher, span.end_line);
                    hash_u32_part(&mut hasher, span.end_column);
                    hash_u32_part(&mut hasher, span.start_byte);
                    hash_u32_part(&mut hasher, span.end_byte);
                    finish_stable_id("relationship", hasher)
                },
            );
            Ok(ArtifactRelationship {
                reference_site_id: reference_site_id(file_id, span, &relationship_id),
                relationship_id,
                from_symbol_id: relationship.from_symbol_id.clone(),
                to_symbol_id: relationship.to_symbol_id.clone(),
                kind: kind_str,
                start_line: Some(i64::from(
                    span.map_or(relationship.line_number, |span| span.start_line),
                )),
                start_column: span.map(|span| i64::from(span.start_column)),
                end_line: span.map(|span| i64::from(span.end_line)),
                end_column: span.map(|span| i64::from(span.end_column)),
                start_byte: span.map(|span| i64::from(span.start_byte)),
                end_byte: span.map(|span| i64::from(span.end_byte)),
                site_is_exact: span.is_some(),
                site_provenance: if span.is_some() {
                    ReferenceSiteProvenance::TargetToken
                } else {
                    ReferenceSiteProvenance::Spanless
                },
                confidence: f64::from(relationship.confidence),
                metadata_json: optional_metadata_json(&relationship.metadata, target)?,
            })
        })
        .collect()
}

fn map_pending_relationships(
    results: &ExtractionResults,
    target: &FileTarget,
    file_id: &str,
) -> Result<Vec<ArtifactPendingRelationship>, ExtractFileError> {
    if !results.structured_pending_relationships.is_empty() {
        return results
            .structured_pending_relationships
            .iter()
            .map(|pending| map_structured_pending(pending, target, file_id))
            .collect();
    }

    results
        .pending_relationships
        .iter()
        .map(|pending| map_legacy_pending(pending, file_id))
        .collect()
}

fn map_structured_pending(
    pending: &StructuredPendingRelationship,
    target: &FileTarget,
    file_id: &str,
) -> Result<ArtifactPendingRelationship, ExtractFileError> {
    let namespace_json = json_string(&pending.target.namespace_path, target)
        .map_err(|error| serialization_error(target, error))?;
    let span = pending
        .span
        .as_ref()
        .filter(|_| pending.reference_site_is_exact);
    let pending_relationship_id = pending_id(
        pending.pending.from_symbol_id.as_str(),
        pending.target.display_name.as_str(),
        pending.pending.kind.to_string().as_str(),
        pending.pending.line_number,
        pending.span.as_ref(),
    );
    Ok(ArtifactPendingRelationship {
        reference_site_id: reference_site_id(file_id, span, &pending_relationship_id),
        pending_relationship_id,
        from_symbol_id: pending.pending.from_symbol_id.clone(),
        caller_scope_symbol_id: pending.caller_scope_symbol_id.clone(),
        kind: pending.pending.kind.to_string(),
        target_display_name: pending.target.display_name.clone(),
        target_terminal_name: pending.target.terminal_name.clone(),
        target_receiver: pending.target.receiver.clone(),
        target_namespace_json: namespace_json,
        target_import_context: pending.target.import_context.clone(),
        start_line: span.map_or_else(
            || i64::from(pending.pending.line_number),
            |span| i64::from(span.start_line),
        ),
        start_column: span.map(|span| i64::from(span.start_column)),
        end_line: span.map(|span| i64::from(span.end_line)),
        end_column: span.map(|span| i64::from(span.end_column)),
        start_byte: span.map(|span| i64::from(span.start_byte)),
        end_byte: span.map(|span| i64::from(span.end_byte)),
        site_is_exact: span.is_some(),
        site_provenance: if span.is_some() {
            ReferenceSiteProvenance::TargetToken
        } else {
            ReferenceSiteProvenance::Spanless
        },
        confidence: f64::from(pending.pending.confidence),
        metadata_json: pending_metadata_json(pending),
    })
}

/// Pending `metadata_json`: the self-receiver type and the call-site arity,
/// when the extractor recorded them.
fn pending_metadata_json(pending: &StructuredPendingRelationship) -> Option<String> {
    let mut metadata = serde_json::Map::new();
    if let Some(receiver_type) = &pending.receiver_type {
        metadata.insert(
            "receiver_type".to_string(),
            serde_json::Value::String(receiver_type.clone()),
        );
    }
    if let Some(arity) = pending.target_arity {
        metadata.insert("arity".to_string(), serde_json::Value::from(arity));
    }
    (!metadata.is_empty()).then(|| serde_json::Value::Object(metadata).to_string())
}

fn map_legacy_pending(
    pending: &PendingRelationship,
    file_id: &str,
) -> Result<ArtifactPendingRelationship, ExtractFileError> {
    let pending_relationship_id = pending_id(
        pending.from_symbol_id.as_str(),
        pending.callee_name.as_str(),
        pending.kind.to_string().as_str(),
        pending.line_number,
        None,
    );
    Ok(ArtifactPendingRelationship {
        reference_site_id: reference_site_id(file_id, None, &pending_relationship_id),
        pending_relationship_id,
        from_symbol_id: pending.from_symbol_id.clone(),
        caller_scope_symbol_id: None,
        kind: pending.kind.to_string(),
        target_display_name: pending.callee_name.clone(),
        target_terminal_name: pending.callee_name.clone(),
        target_receiver: None,
        target_namespace_json: "[]".to_string(),
        target_import_context: None,
        start_line: i64::from(pending.line_number),
        start_column: None,
        end_line: None,
        end_column: None,
        start_byte: None,
        end_byte: None,
        site_is_exact: false,
        site_provenance: ReferenceSiteProvenance::Spanless,
        confidence: f64::from(pending.confidence),
        metadata_json: None,
    })
}

fn map_type_facts(
    type_infos: Vec<&TypeInfo>,
    target: &FileTarget,
) -> Result<Vec<ArtifactTypeFact>, ExtractFileError> {
    type_infos
        .into_iter()
        .map(|type_info| {
            Ok(ArtifactTypeFact {
                type_fact_id: stable_id("type_fact", [type_info.symbol_id.as_str()]),
                symbol_id: type_info.symbol_id.clone(),
                resolved_type: type_info.resolved_type.clone(),
                generic_params_json: optional_json(&type_info.generic_params, target)?,
                constraints_json: optional_json(&type_info.constraints, target)?,
                is_inferred: type_info.is_inferred,
                metadata_json: optional_metadata_json(&type_info.metadata, target)?,
            })
        })
        .collect()
}

fn map_type_argument_usages(usages: &[TypeArgumentUsage]) -> Vec<ArtifactTypeArgumentUsage> {
    usages
        .iter()
        .map(|usage| ArtifactTypeArgumentUsage {
            usage_id: type_argument_usage_id(usage),
            identifier_id: usage.identifier_id.clone(),
            metadata_json: None,
        })
        .collect()
}

fn map_type_arguments(usages: &[TypeArgumentUsage]) -> Vec<ArtifactTypeArgument> {
    let mut rows = Vec::new();
    for usage in usages {
        let usage_id = type_argument_usage_id(usage);
        push_type_arguments(&usage_id, None, Vec::new(), &usage.arguments, &mut rows);
    }
    rows
}

fn push_type_arguments(
    usage_id: &str,
    parent_type_argument_id: Option<String>,
    ordinal_path: Vec<String>,
    arguments: &[TypeArgument],
    rows: &mut Vec<ArtifactTypeArgument>,
) {
    for argument in arguments {
        let ordinal = argument.ordinal.to_string();
        let mut child_ordinal_path = ordinal_path.clone();
        child_ordinal_path.push(ordinal.clone());
        let path = child_ordinal_path.join(".");
        let parent_id = parent_type_argument_id.clone().unwrap_or_default();
        let type_argument_id = stable_id(
            "type_argument",
            [
                usage_id,
                parent_id.as_str(),
                path.as_str(),
                argument.type_name.as_str(),
            ],
        );
        rows.push(ArtifactTypeArgument {
            type_argument_id: type_argument_id.clone(),
            usage_id: usage_id.to_string(),
            parent_type_argument_id: parent_type_argument_id.clone(),
            ordinal: i64::from(argument.ordinal),
            type_name: argument.type_name.clone(),
        });
        push_type_arguments(
            usage_id,
            Some(type_argument_id),
            child_ordinal_path,
            &argument.children,
            rows,
        );
    }
}

fn map_literals(literals: &[Literal]) -> Vec<ArtifactLiteral> {
    literals
        .iter()
        .map(|literal| ArtifactLiteral {
            literal_id: literal.id.clone(),
            literal_text: literal.literal_text.clone(),
            kind: literal.kind.as_str().to_string(),
            carrier: literal.carrier.clone(),
            arg_position: i64::from(literal.arg_position),
            containing_symbol_id: literal.containing_symbol_id.clone(),
            start_line: i64::from(literal.start_line),
            start_column: i64::from(literal.start_column),
            end_line: i64::from(literal.end_line),
            end_column: i64::from(literal.end_column),
            start_byte: i64::from(literal.start_byte),
            end_byte: i64::from(literal.end_byte),
            confidence: f64::from(literal.confidence),
            metadata_json: None,
        })
        .collect()
}

fn map_source_regions(
    regions: &[SourceRegion],
    target: &FileTarget,
) -> Result<Vec<ArtifactSourceRegion>, ExtractFileError> {
    regions
        .iter()
        .map(|region| {
            Ok(ArtifactSourceRegion {
                source_region_id: region.id.clone(),
                kind: region.kind.as_str().to_string(),
                containing_symbol_id: region.containing_symbol_id.clone(),
                start_line: i64::from(region.start_line),
                start_column: i64::from(region.start_column),
                end_line: i64::from(region.end_line),
                end_column: i64::from(region.end_column),
                start_byte: i64::from(region.start_byte),
                end_byte: i64::from(region.end_byte),
                metadata_json: optional_metadata_json(&region.metadata, target)?,
            })
        })
        .collect()
}

fn map_structural_facts(
    facts: &[StructuralFact],
    target: &FileTarget,
) -> Result<Vec<ArtifactStructuralFact>, ExtractFileError> {
    facts
        .iter()
        .map(|fact| {
            Ok(ArtifactStructuralFact {
                structural_fact_id: fact.id.clone(),
                pattern_id: fact.pattern_id.clone(),
                capture_name: fact.capture_name.clone(),
                node_kind: fact.node_kind.clone(),
                containing_symbol_id: fact.containing_symbol_id.clone(),
                start_line: i64::from(fact.start_line),
                start_column: i64::from(fact.start_column),
                end_line: i64::from(fact.end_line),
                end_column: i64::from(fact.end_column),
                start_byte: i64::from(fact.start_byte),
                end_byte: i64::from(fact.end_byte),
                confidence: f64::from(fact.confidence),
                metadata_json: optional_metadata_json(&fact.metadata, target)?,
            })
        })
        .collect()
}

fn map_complexity_metrics(
    metrics: &[ComplexityMetric],
    target: &FileTarget,
) -> Result<Vec<ArtifactComplexityMetric>, ExtractFileError> {
    metrics
        .iter()
        .map(|metric| {
            Ok(ArtifactComplexityMetric {
                complexity_metric_id: metric.id.clone(),
                scope: metric.scope.clone(),
                symbol_id: metric.symbol_id.clone(),
                algorithm_id: metric.algorithm_id.clone(),
                covered_lines: i64::from(metric.covered_lines),
                covered_bytes: i64::from(metric.covered_bytes),
                decision_count: i64::from(metric.decision_count),
                loop_count: i64::from(metric.loop_count),
                max_nesting_depth: i64::from(metric.max_nesting_depth),
                parameter_count: metric.parameter_count.map(i64::from),
                start_line: i64::from(metric.start_line),
                start_column: i64::from(metric.start_column),
                end_line: i64::from(metric.end_line),
                end_column: i64::from(metric.end_column),
                start_byte: i64::from(metric.start_byte),
                end_byte: i64::from(metric.end_byte),
                metadata_json: optional_metadata_json(&metric.metadata, target)?,
            })
        })
        .collect()
}

fn map_parse_diagnostics(
    results: &ExtractionResults,
    target: &FileTarget,
) -> Vec<ArtifactParseDiagnostic> {
    results
        .parse_diagnostics
        .iter()
        .map(|diagnostic| {
            let kind = match diagnostic.kind {
                ParseDiagnosticKind::Error => "error",
                ParseDiagnosticKind::Missing => "missing",
                ParseDiagnosticKind::DepthTruncated => "depth_truncated",
            };
            let mut identity = vec![
                target.root_relative_path.clone(),
                kind.to_string(),
                diagnostic.start_line.to_string(),
                diagnostic.start_column.to_string(),
                diagnostic.end_line.to_string(),
                diagnostic.end_column.to_string(),
            ];
            // Only extend the identity when a message is present: an extractor
            // diagnostic can share a span with a tree one, and the two must not
            // collide on the primary key.
            if let Some(message) = &diagnostic.message {
                identity.push(message.clone());
            }

            ArtifactParseDiagnostic {
                diagnostic_id: stable_id("parse_diagnostic", identity),
                kind: kind.to_string(),
                message: diagnostic.message.clone(),
                start_line: i64::from(diagnostic.start_line),
                start_column: i64::from(diagnostic.start_column),
                end_line: i64::from(diagnostic.end_line),
                end_column: i64::from(diagnostic.end_column),
                start_byte: i64::from(diagnostic.start_byte),
                end_byte: i64::from(diagnostic.end_byte),
                metadata_json: None,
            }
        })
        .collect()
}

fn optional_json<T: Serialize>(
    value: &Option<T>,
    target: &FileTarget,
) -> Result<Option<String>, ExtractFileError> {
    value
        .as_ref()
        .map(|value| json_string(value, target).map_err(|error| serialization_error(target, error)))
        .transpose()
}

/// Serialize one artifact `metadata_json` cell in canonical (sorted-key) form.
///
/// Row metadata reaches this chokepoint from `HashMap`-backed extractor maps whose
/// iteration order reseeds per process, so serializing them directly makes two scans
/// of the same tree disagree byte-for-byte on rows that carry identical facts.
/// Routing through `serde_json::Value` sorts the keys because `serde_json::Map` is
/// BTreeMap-backed while the `preserve_order` feature stays off — the workspace uses
/// resolver 2, so tree-sitter's build-dependency copy of that feature does not unify
/// into this graph. Downstream row-equivalence proofs compare this text directly.
fn json_string<T: Serialize>(value: &T, _target: &FileTarget) -> Result<String, serde_json::Error> {
    serde_json::to_string(&serde_json::to_value(value)?)
}

fn metadata_flag(metadata: &Option<std::collections::HashMap<String, Value>>, key: &str) -> bool {
    metadata
        .as_ref()
        .and_then(|metadata| metadata.get(key))
        .and_then(Value::as_bool)
        .unwrap_or(false)
}

fn serialization_error(target: &FileTarget, error: serde_json::Error) -> ExtractFileError {
    ExtractFileError {
        kind: ExtractFileErrorKind::Serialize,
        path: target.absolute_path.display().to_string(),
        root_relative_path: target.root_relative_path.clone(),
        message: format!("extraction row metadata could not be serialized: {error}"),
        content_hash: None,
        content_bytes: None,
    }
}

fn exact_reference_site_id(file_id: &str, start_byte: u32, end_byte: u32) -> String {
    let mut hasher = blake3::Hasher::new();
    hash_str_part(&mut hasher, file_id);
    hash_u32_part(&mut hasher, start_byte);
    hash_u32_part(&mut hasher, end_byte);
    finish_stable_id("reference_site", hasher)
}

fn reference_site_id(
    file_id: &str,
    span: Option<&NormalizedSpan>,
    row_specific_id: &str,
) -> String {
    span.map_or_else(
        || stable_id("reference_site_spanless", [file_id, row_specific_id]),
        |span| exact_reference_site_id(file_id, span.start_byte, span.end_byte),
    )
}

fn pending_id(
    from_symbol_id: &str,
    target_name: &str,
    kind: &str,
    line_number: u32,
    span: Option<&NormalizedSpan>,
) -> String {
    let mut hasher = blake3::Hasher::new();
    hash_str_part(&mut hasher, from_symbol_id);
    hash_str_part(&mut hasher, target_name);
    hash_str_part(&mut hasher, kind);
    hash_u32_part(&mut hasher, line_number);
    if let Some(span) = span {
        hash_u32_part(&mut hasher, span.start_byte);
        hash_u32_part(&mut hasher, span.start_column);
        hash_u32_part(&mut hasher, span.end_byte);
        hash_u32_part(&mut hasher, span.end_line);
        hash_u32_part(&mut hasher, span.end_column);
    }
    finish_stable_id("pending_relationship", hasher)
}

fn type_argument_usage_id(usage: &TypeArgumentUsage) -> String {
    stable_id("type_argument_usage", [usage.identifier_id.as_str()])
}

fn content_hash(content: &str) -> String {
    content_hash_bytes(content.as_bytes())
}

pub(crate) fn content_hash_bytes(content: &[u8]) -> String {
    format!("blake3:{}", blake3::hash(content).to_hex())
}

fn line_count(content: &str) -> i64 {
    if content.is_empty() {
        0
    } else {
        content.lines().count() as i64
    }
}

#[inline]
fn hash_str_part(hasher: &mut blake3::Hasher, part: &str) {
    hasher.update(part.as_bytes());
    hasher.update(b"\x1f");
}

#[inline]
fn hash_u32_part(hasher: &mut blake3::Hasher, mut value: u32) {
    // Format decimal digits on the stack to avoid heap-allocating a String per integer field.
    let mut buf = [0u8; 11];
    let mut pos = 10;
    buf[pos] = b'\x1f';
    if value == 0 {
        pos -= 1;
        buf[pos] = b'0';
    } else {
        while value > 0 {
            pos -= 1;
            buf[pos] = b'0' + (value % 10) as u8;
            value /= 10;
        }
    }
    hasher.update(&buf[pos..]);
}

#[inline]
fn finish_stable_id(prefix: &str, hasher: blake3::Hasher) -> String {
    let hex = hasher.finalize().to_hex();
    let mut out = String::with_capacity(prefix.len() + 1 + 32);
    out.push_str(prefix);
    out.push('-');
    out.push_str(&hex.as_str()[..32]);
    out
}

fn stable_id<I, S>(prefix: &str, parts: I) -> String
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    let mut hasher = blake3::Hasher::new();
    for part in parts {
        hash_str_part(&mut hasher, part.as_ref());
    }
    finish_stable_id(prefix, hasher)
}

fn decode_error(
    target: &FileTarget,
    error: SourceDecodeError,
    content_hash: &str,
    content_bytes: i64,
) -> ExtractFileError {
    match error {
        SourceDecodeError::Utf8(error) => utf8_error(target, error, content_hash, content_bytes),
        SourceDecodeError::Utf16 { encoding, message } => ExtractFileError {
            kind: ExtractFileErrorKind::Read,
            path: target.absolute_path.display().to_string(),
            root_relative_path: target.root_relative_path.clone(),
            message: format!("source file could not be read as {encoding}: {message}"),
            content_hash: Some(content_hash.to_string()),
            content_bytes: Some(content_bytes),
        },
    }
}

fn utf8_error(
    target: &FileTarget,
    error: FromUtf8Error,
    content_hash: &str,
    content_bytes: i64,
) -> ExtractFileError {
    ExtractFileError {
        kind: ExtractFileErrorKind::Read,
        path: target.absolute_path.display().to_string(),
        root_relative_path: target.root_relative_path.clone(),
        message: format!("source file could not be read as UTF-8: {error}"),
        content_hash: Some(content_hash.to_string()),
        content_bytes: Some(content_bytes),
    }
}

fn failure_parse_diagnostic(
    target: &FileTarget,
    error: &ExtractFileError,
    content_bytes: i64,
) -> ArtifactParseDiagnostic {
    ArtifactParseDiagnostic {
        diagnostic_id: stable_id(
            "parse_diagnostic",
            [
                target.root_relative_path.as_str(),
                "error",
                "1",
                "0",
                error.message.as_str(),
            ],
        ),
        kind: "error".to_string(),
        message: Some(error.message.clone()),
        start_line: 1,
        start_column: 0,
        end_line: 1,
        end_column: 0,
        start_byte: 0,
        end_byte: content_bytes,
        metadata_json: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use julie_extractors::extract_canonical_at;
    use julie_extractors::{Identifier, IdentifierKind};

    #[test]
    fn default_workers_leave_one_fifth_of_the_cores_free_with_a_floor_of_one() {
        assert_eq!(default_workers_for(1), 1);
        assert_eq!(default_workers_for(2), 1);
        assert_eq!(default_workers_for(4), 3);
        assert_eq!(default_workers_for(5), 4);
        assert_eq!(default_workers_for(24), 19);
        assert_eq!(default_workers_for(128), 102);
    }

    #[test]
    fn explicit_jobs_are_used_as_given() {
        assert_eq!(effective_extraction_workers(1), 1);
        assert_eq!(effective_extraction_workers(7), 7);
        assert!(effective_extraction_workers(0) >= 1);
    }

    use std::sync::Mutex;

    static PANIC_HOOK_LOCK: Mutex<()> = Mutex::new(());

    fn sample_target() -> FileTarget {
        FileTarget {
            absolute_path: std::path::PathBuf::from("/tmp/test/x.rs"),
            root_relative_path: "x.rs".to_string(),
        }
    }

    fn sample_snapshot() -> SourceSnapshot {
        SourceSnapshot {
            content: String::new(),
            content_hash: "blake3:deadbeef".to_string(),
            content_bytes: 0,
            line_count: Some(0),
        }
    }

    fn span_at(start_byte: u32, start_column: u32) -> NormalizedSpan {
        NormalizedSpan {
            start_line: 5,
            start_column,
            end_line: 5,
            end_column: start_column + 3,
            start_byte,
            end_byte: start_byte + 3,
        }
    }

    #[test]
    fn exact_reference_site_id_depends_only_on_file_and_byte_span() {
        let span = span_at(40, 11);

        assert_eq!(
            reference_site_id("file-a", Some(&span), "identifier-a"),
            reference_site_id("file-a", Some(&span), "relationship-b")
        );
    }

    #[test]
    fn reference_site_id_keeps_same_line_occurrences_and_spanless_rows_distinct() {
        assert_ne!(
            reference_site_id("file-a", Some(&span_at(40, 11)), "identifier-a"),
            reference_site_id("file-a", Some(&span_at(48, 19)), "identifier-b")
        );
        assert_ne!(
            reference_site_id("file-a", None, "relationship-a"),
            reference_site_id("file-a", None, "relationship-b")
        );
    }

    /// Invariant: a spanless pending row keeps the historical
    /// (from, name, kind, line) identity, so two spanless occurrences with the
    /// same key still dedup to one id (no regression for legacy/spanless rows).
    #[test]
    fn pending_id_without_span_is_stable_and_dedups() {
        let a = pending_id("from#1", "bar", "calls", 5, None);
        let b = pending_id("from#1", "bar", "calls", 5, None);
        assert_eq!(a, b, "spanless ids for the same key must be identical");
    }

    #[test]
    fn pending_id_distinguishes_context_spans_with_a_shared_start() {
        let inner = span_at(20, 10);
        let outer = NormalizedSpan {
            end_byte: 40,
            end_column: 30,
            ..inner
        };
        assert_ne!(
            pending_id("caller", "external", "calls", 5, Some(&inner)),
            pending_id("caller", "external", "calls", 5, Some(&outer))
        );
    }

    /// Invariant: adding a span never collides with the spanless id, and two
    /// same-line occurrences with different byte offsets get distinct ids —
    /// the property the occurrence-distinct row test relies on.
    #[test]
    fn pending_id_with_distinct_spans_is_occurrence_distinct() {
        let spanless = pending_id("from#1", "bar", "calls", 5, None);
        let first = pending_id("from#1", "bar", "calls", 5, Some(&span_at(40, 11)));
        let second = pending_id("from#1", "bar", "calls", 5, Some(&span_at(48, 19)));

        assert_ne!(
            spanless, first,
            "spanned id must not collide with the spanless id"
        );
        assert_ne!(
            first, second,
            "two same-line occurrences must produce distinct ids"
        );

        // Same span twice is deterministic (stable id).
        let first_again = pending_id("from#1", "bar", "calls", 5, Some(&span_at(40, 11)));
        assert_eq!(first, first_again, "same span must yield the same id");
    }

    fn utf16le_bom_bytes(content: &str) -> Vec<u8> {
        let mut bytes = vec![0xff, 0xfe];
        for unit in content.encode_utf16() {
            bytes.extend_from_slice(&unit.to_le_bytes());
        }
        bytes
    }

    #[test]
    fn read_source_snapshot_decodes_utf16le_bom_source() {
        let temp_dir = tempfile::tempdir().expect("temp dir");
        let path = temp_dir.path().join("dbo.SqlCommandType.sql");
        let source = "MERGE dbo.SqlCommandType;\nSELECT N'run';\n";
        let bytes = utf16le_bom_bytes(source);
        fs::write(&path, &bytes).expect("write UTF-16LE fixture");

        let target = FileTarget {
            absolute_path: path,
            root_relative_path: "dbo.SqlCommandType.sql".to_string(),
        };

        let snapshot = read_source_snapshot(&target).expect("UTF-16LE source should decode");

        assert_eq!(snapshot.content, source);
        assert_eq!(snapshot.content_bytes, bytes.len() as i64);
        assert_eq!(snapshot.content_hash, content_hash_bytes(&bytes));
        assert_eq!(snapshot.line_count, Some(2));
    }

    #[test]
    fn catch_extraction_panic_converts_panic_into_failed_extract_error() {
        let _hook_lock = PANIC_HOOK_LOCK.lock().unwrap();
        // Suppress the default panic hook so the deliberately-induced panic does not
        // print a backtrace line to the test output.
        let previous_hook = std::panic::take_hook();
        std::panic::set_hook(Box::new(|_| {}));
        let result = catch_extraction_panic(
            &sample_target(),
            &sample_snapshot(),
            || -> Result<ExtractionResults, String> { panic!("boom in extractor") },
        );
        std::panic::set_hook(previous_hook);

        let error = result.expect_err("a panicking extractor must produce an error, not unwind");
        assert_eq!(error.kind, ExtractFileErrorKind::Extract);
        assert!(
            error.message.contains("boom in extractor"),
            "panic payload should be surfaced, got: {}",
            error.message
        );
        assert_eq!(error.content_hash.as_deref(), Some("blake3:deadbeef"));
        assert_eq!(error.root_relative_path, "x.rs");
    }

    #[test]
    fn catch_extraction_panic_maps_returned_error() {
        let error = catch_extraction_panic(&sample_target(), &sample_snapshot(), || {
            Err::<ExtractionResults, String>("parse exploded".to_string())
        })
        .expect_err("a returned Err must map to an ExtractFileError");
        assert_eq!(error.kind, ExtractFileErrorKind::Extract);
        assert!(error.message.contains("parse exploded"));
    }

    #[test]
    fn catch_extraction_panic_passes_through_success() {
        let results = catch_extraction_panic(&sample_target(), &sample_snapshot(), || {
            Ok::<ExtractionResults, String>(ExtractionResults::empty())
        })
        .expect("successful extraction must pass through unchanged");
        assert!(results.symbols.is_empty());
    }

    #[test]
    fn fsharp_artifact_mapping_preserves_literals() {
        let source = "module Literals =\n  let answer = 42\n";
        let target = FileTarget {
            absolute_path: std::path::PathBuf::from("/tmp/test/Literals.fs"),
            root_relative_path: "Literals.fs".to_string(),
        };
        let snapshot = SourceSnapshot {
            content: source.to_string(),
            content_hash: content_hash_bytes(source.as_bytes()),
            content_bytes: source.len() as i64,
            line_count: Some(2),
        };

        let canonical = extract_canonical_at(
            &target.root_relative_path,
            source,
            std::path::Path::new("/tmp/test"),
            ExtractionLevel::Full,
        )
        .expect("F# canonical extraction should succeed");
        assert_eq!(canonical.literals.len(), 1);

        let artifact = extract_artifact_file_from_snapshot_at(
            std::path::Path::new("/tmp/test"),
            &target,
            "fsharp".to_string(),
            "2026-08-30T00:00:00Z".to_string(),
            snapshot,
            ExtractionLevel::Full,
        )
        .expect("F# extraction should map to an artifact");

        assert_eq!(artifact.literals.len(), 1);
        assert_eq!(artifact.literals[0].literal_text, "42");
    }

    #[test]
    fn map_results_dedupes_structural_facts_by_id_before_artifact_write() {
        let mut results = ExtractionResults::empty();
        let fact = StructuralFact {
            id: "structural-fact:duplicate".to_string(),
            file_path: "x.rs".to_string(),
            language: "rust".to_string(),
            pattern_id: "review.duplicate.v1".to_string(),
            capture_name: "first".to_string(),
            node_kind: "identifier".to_string(),
            containing_symbol_id: None,
            start_line: 1,
            start_column: 0,
            end_line: 1,
            end_column: 1,
            start_byte: 0,
            end_byte: 1,
            confidence: 1.0,
            metadata: None,
        };
        results.structural_facts.push(fact.clone());

        let mut duplicate = fact;
        duplicate.capture_name = "second".to_string();
        results.structural_facts.push(duplicate);

        let artifact = map_results(
            &sample_target(),
            "rust".to_string(),
            "2026-07-04T00:00:00Z".to_string(),
            &sample_snapshot(),
            results,
        )
        .expect("mapping duplicate structural fact ids should not fail");

        assert_eq!(
            artifact.structural_facts.len(),
            1,
            "CLI artifact mapping must dedupe structural facts before writer insertion"
        );
        assert_eq!(
            artifact.structural_facts[0].structural_fact_id,
            "structural-fact:duplicate"
        );
    }

    #[test]
    fn map_results_dedupes_repeated_evidence_for_the_same_reference_occurrence() {
        let source = "fn local() {} fn caller() { local(); external(); }";
        let mut results = extract_canonical_for_language_at(
            "rust",
            "x.rs",
            source,
            Path::new("."),
            ExtractionLevel::Full,
        )
        .unwrap();
        results.relationships.extend(results.relationships.clone());
        results
            .structured_pending_relationships
            .extend(results.structured_pending_relationships.clone());
        let snapshot = SourceSnapshot {
            content: source.to_string(),
            content_hash: content_hash(source),
            content_bytes: source.len() as i64,
            line_count: Some(1),
        };
        let artifact = map_results(
            &sample_target(),
            "rust".to_string(),
            "2026-09-27T00:00:00Z".to_string(),
            &snapshot,
            results,
        )
        .unwrap();

        assert_eq!(artifact.relationships.len(), 1);
        assert_eq!(artifact.pending_relationships.len(), 1);
    }

    fn call_identifier(name: &str, start_byte: u32) -> Identifier {
        Identifier {
            id: format!("identifier:{name}"),
            name: name.to_string(),
            kind: IdentifierKind::Call,
            language: "rust".to_string(),
            file_path: "x.rs".to_string(),
            start_line: 1,
            start_column: start_byte,
            end_line: 1,
            end_column: start_byte + name.len() as u32,
            start_byte,
            end_byte: start_byte + name.len() as u32,
            containing_symbol_id: None,
            target_symbol_id: None,
            confidence: 1.0,
            receiver_type: None,
            code_context: None,
            metadata: None,
        }
    }

    fn mapped_metadata_json(identifier: Identifier) -> Option<String> {
        let mut results = ExtractionResults::empty();
        results.identifiers.push(identifier);
        let rows = map_identifiers(&results, &sample_target(), "file-1")
            .expect("identifier mapping should succeed");
        rows[0].metadata_json.clone()
    }

    #[test]
    fn extractor_identifier_metadata_reaches_the_artifact() {
        let mut identifier = call_identifier("run", 8);
        identifier.metadata = Some(HashMap::from([
            (
                "qml_binding".to_string(),
                Value::String("width".to_string()),
            ),
            (
                "receiver".to_string(),
                Value::String("Rectangle".to_string()),
            ),
        ]));

        let metadata_json = mapped_metadata_json(identifier)
            .expect("extractor metadata must reach the artifact row");
        let metadata: Value =
            serde_json::from_str(&metadata_json).expect("metadata_json parses as JSON");

        assert_eq!(metadata["qml_binding"], Value::String("width".to_string()));
        assert_eq!(metadata["receiver"], Value::String("Rectangle".to_string()));
    }

    #[test]
    fn extractor_null_receiver_suppresses_receiver_and_qualifier() {
        let mut identifier = call_identifier("info", 13);
        identifier.metadata = Some(HashMap::from([
            ("receiver".to_string(), Value::Null),
            (
                "receiver_qualifier".to_string(),
                Value::String("ignored".to_string()),
            ),
        ]));

        assert_eq!(mapped_metadata_json(identifier.clone()), None);
        identifier.receiver_type = Some("Thing".to_string());
        assert_eq!(
            mapped_metadata_json(identifier).as_deref(),
            Some(r#"{"receiver_type":"Thing"}"#)
        );
    }

    #[test]
    fn identifier_without_metadata_stays_without_metadata() {
        assert_eq!(
            mapped_metadata_json(call_identifier("run", 8)).as_deref(),
            None
        );
    }

    #[test]
    fn snapshot_cache_replacement_updates_bytes() {
        let mut cache = SnapshotCache::new();
        let path = PathBuf::from("/test/file.rs");
        let snap1 = SourceSnapshot {
            content_hash: "hash1".to_string(),
            content_bytes: 100,
            line_count: Some(1),
            content: "a".repeat(100),
        };
        cache.insert(path.clone(), snap1, None, 100);
        assert_eq!(cache.total_bytes, 100);

        // Replace with 200 byte snapshot
        let snap2 = SourceSnapshot {
            content_hash: "hash2".to_string(),
            content_bytes: 200,
            line_count: Some(1),
            content: "b".repeat(200),
        };
        cache.insert(path.clone(), snap2, None, 200);
        assert_eq!(cache.total_bytes, 200);
        assert_eq!(cache.entries.len(), 1);
    }

    #[test]
    fn snapshot_cache_bounds_empty_and_small_file_entries() {
        let mut cache = SnapshotCache::new();
        for i in 0..(MAX_SNAPSHOT_CACHE_ENTRIES + 100) {
            let path = PathBuf::from(format!("/test/empty_{i}.rs"));
            let snap = SourceSnapshot {
                content_hash: format!("hash_{i}"),
                content_bytes: 0,
                line_count: Some(0),
                content: String::new(),
            };
            cache.insert(path, snap, None, 0);
        }
        assert!(
            cache.entries.len() <= MAX_SNAPSHOT_CACHE_ENTRIES,
            "cache entries must be bounded by MAX_SNAPSHOT_CACHE_ENTRIES"
        );
    }

    #[test]
    fn snapshot_cache_repeated_replacements_remain_bounded() {
        let mut cache = SnapshotCache::new();
        let path = PathBuf::from("/test/file.rs");
        for i in 0..2000 {
            let snap = SourceSnapshot {
                content_hash: format!("hash_{i}"),
                content_bytes: 10,
                line_count: Some(1),
                content: "0123456789".to_string(),
            };
            cache.insert(path.clone(), snap, None, 10);
        }
        assert_eq!(cache.entries.len(), 1);
        assert_eq!(cache.total_bytes, 10);
        assert!(
            cache.order.len() <= 600,
            "order queue must be periodically compacted during repeated replacements, got {}",
            cache.order.len()
        );
    }
}
