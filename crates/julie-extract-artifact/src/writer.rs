use std::{
    collections::{HashMap, HashSet},
    path::Path,
    time::{Duration, Instant},
};

use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior, params};

use crate::metadata::{ArtifactMetadata, initialize_metadata};
use crate::model::{
    ArtifactCapabilitySnapshot, ArtifactFile, FileStatus, ReferenceSiteConflicts,
    RevisionChangeKind, RevisionInput, RowCounts, WriteMode, WriteOperation, WritePhaseDurations,
    WriteResult,
};
use crate::reports::RowDomainCounts;
use crate::schema::{
    EXTRACT_CONTRACT_VERSION, SQLITE_SCHEMA_VERSION, create_bulk_load_triggers, create_schema,
    create_secondary_indexes, drop_bulk_load_triggers, drop_secondary_indexes,
};

mod capabilities;
mod rows;
mod spool;

pub use capabilities::capability_snapshot_matches;
pub use spool::{
    ArtifactFileSpool, ArtifactFileSpoolIter, ArtifactFileSpoolReader, ArtifactSpoolError,
    ArtifactSpoolResult, SpoolFileHeader,
};

use rows::{
    ChildRowInserters, FileRowInserters, ParentBinding, SymbolLookup, is_preserved_failure,
    is_preserved_failure_update, replace_parse_diagnostics, update_failed_preserved_file,
};

pub type ArtifactWriteResult<T> = Result<T, ArtifactWriteError>;

const SQLITE_STATEMENT_CACHE_CAPACITY: usize = 160;
/// Minimum spooled file count on a populated `scan --force` to use the
/// transactional drop-indexes / bulk-clear / parallel-index-rebuild rewrite
/// instead of per-file live-indexed DELETE + INSERT. Small scans stay on the
/// live-indexed path so micro-updates pay no DDL rebuild overhead.
const FORCE_BULK_REWRITE_THRESHOLD: usize = 64;
type ProducerGeneration = (String, String, String);

#[derive(Clone)]
struct StagedFullRebuild {
    expected_artifact_id: String,
    expected_producer_generation: ProducerGeneration,
}

#[derive(Debug)]
pub enum ArtifactWriteError {
    Sqlite(rusqlite::Error),
    Spool(ArtifactSpoolError),
    DataLossGuard {
        path: String,
        existing_symbols: i64,
        reason: String,
    },
    SnapshotMissingSpooledPath {
        path: String,
    },
    SpoolMissingSnapshotPaths {
        spooled_paths: usize,
        snapshot_paths: usize,
    },
    ForeignKeyViolation {
        table: String,
        parent: String,
    },
    BulkLoadRestoreFailed {
        write_error: Box<ArtifactWriteError>,
        restore_error: rusqlite::Error,
    },
    JournalRestoreFailedAfterCommit {
        source: rusqlite::Error,
    },
    WriterPoisoned {
        reason: String,
    },
    IndexLevelConflict {
        recorded: String,
        staged: String,
    },
    ProducerGenerationChanged,
    ArtifactIdentityChanged {
        expected: String,
        found: Option<String>,
    },
    FullRebuildRequiresForce,
    IncompleteProducerRefresh {
        path: String,
    },
    StreamAborted {
        reason: String,
    },
}

impl ArtifactWriteError {
    /// True when the write's transaction durably committed before this error
    /// arose (post-commit journal restoration failure): the artifact carries
    /// the new revision and must not be discarded or blindly retried.
    pub fn committed(&self) -> bool {
        matches!(
            self,
            ArtifactWriteError::JournalRestoreFailedAfterCommit { .. }
        )
    }
}

impl std::fmt::Display for ArtifactWriteError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ArtifactWriteError::Sqlite(error) => write!(f, "{error}"),
            ArtifactWriteError::Spool(error) => write!(f, "{error}"),
            ArtifactWriteError::DataLossGuard {
                path,
                existing_symbols,
                reason,
            } => write!(
                f,
                "refusing to replace {path}: {reason}; existing symbol rows: {existing_symbols}"
            ),
            ArtifactWriteError::SnapshotMissingSpooledPath { path } => write!(
                f,
                "spooled scan file {path} was not present in the current snapshot path set"
            ),
            ArtifactWriteError::SpoolMissingSnapshotPaths {
                spooled_paths,
                snapshot_paths,
            } => write!(
                f,
                "spooled scan carried {spooled_paths} distinct files but the snapshot lists \
                 {snapshot_paths} paths; the spool is missing snapshot files (truncated spool)"
            ),
            ArtifactWriteError::ForeignKeyViolation { table, parent } => write!(
                f,
                "bulk load left a foreign key unsatisfied: {table} references missing {parent}"
            ),
            ArtifactWriteError::BulkLoadRestoreFailed {
                write_error,
                restore_error,
            } => write!(
                f,
                "{write_error}; restoring durable journal settings after the failed bulk load \
                 also failed: {restore_error}; this writer no longer accepts writes"
            ),
            ArtifactWriteError::JournalRestoreFailedAfterCommit { source } => write!(
                f,
                "the revision committed durably, but restoring the journal afterwards failed: \
                 {source}; reopen the artifact instead of discarding or retrying the write"
            ),
            ArtifactWriteError::WriterPoisoned { reason } => {
                write!(f, "this writer refuses further writes: {reason}")
            }
            ArtifactWriteError::IndexLevelConflict { recorded, staged } => write!(
                f,
                "refusing to write a '{staged}'-level scan: the artifact records index_level \
                 '{recorded}' (a concurrent scan established it after this scan chose its level); \
                 rebuild into a fresh artifact to change level"
            ),
            ArtifactWriteError::ProducerGenerationChanged => {
                write!(
                    f,
                    "artifact producer generation changed while preparing the write"
                )
            }
            ArtifactWriteError::ArtifactIdentityChanged { expected, found } => write!(
                f,
                "artifact identity changed while preparing the write: expected {expected}, found {}",
                found.as_deref().unwrap_or("missing")
            ),
            ArtifactWriteError::FullRebuildRequiresForce => {
                write!(f, "a staged full artifact rebuild requires a Force scan")
            }
            ArtifactWriteError::IncompleteProducerRefresh { path } => write!(
                f,
                "force scan could not complete a producer generation refresh because {path} was not fully indexed"
            ),
            ArtifactWriteError::StreamAborted { reason } => write!(
                f,
                "streaming artifact write aborted before completion: {reason}"
            ),
        }
    }
}

impl std::error::Error for ArtifactWriteError {}

impl From<rusqlite::Error> for ArtifactWriteError {
    fn from(value: rusqlite::Error) -> Self {
        ArtifactWriteError::Sqlite(value)
    }
}

impl From<ArtifactSpoolError> for ArtifactWriteError {
    fn from(value: ArtifactSpoolError) -> Self {
        ArtifactWriteError::Spool(value)
    }
}

/// Stopwatch over the disjoint segments of [`WritePhaseDurations`]. Each `lap`
/// closes the segment that has been running and starts the next one, so the
/// recorded segments partition the write instead of overlapping.
struct PhaseClock {
    segment_started: Instant,
    phases: WritePhaseDurations,
}

impl PhaseClock {
    fn start() -> Self {
        Self {
            segment_started: Instant::now(),
            phases: WritePhaseDurations::default(),
        }
    }

    fn lap(&mut self, slot: impl FnOnce(&mut WritePhaseDurations) -> &mut Duration) {
        let now = Instant::now();
        *slot(&mut self.phases) += now - self.segment_started;
        self.segment_started = now;
    }

    fn finish(self) -> WritePhaseDurations {
        self.phases
    }
}

pub struct ArtifactWriter {
    connection: Option<Connection>,
    metadata: ArtifactMetadata,
    expected_producer_generation: Option<ProducerGeneration>,
    staged_full_rebuild: Option<StagedFullRebuild>,
    staged_capability_snapshot: Option<ArtifactCapabilitySnapshot>,
    /// Extraction level recorded into `artifact_metadata.index_level` by scan
    /// writes. Staged by the CLI once per scan; `None` writes nothing, which
    /// preserves whatever the artifact already records (absent = full).
    staged_index_level: Option<String>,
    last_capability_rows_written: RowDomainCounts,
    /// Set when `open_path` found an on-disk artifact with no `files` rows and
    /// no extraction history. Consumed by the first write, so only that write
    /// may bulk-load and a second scan through the same writer sees a live
    /// artifact.
    bulk_load_eligible: bool,
    /// Set when a bulk-load journal restoration failed: the connection may be
    /// left with `foreign_keys=OFF` and a `MEMORY` journal, so every later
    /// write must fail fast instead of running without durability/enforcement.
    poisoned: Option<String>,
    /// Test seam consumed by [`Self::journal_restore`]: forces the next journal
    /// restoration to fail, because a real pragma failure needs conditions
    /// (I/O error, process death) integration tests cannot stage.
    journal_restore_failure_injection: Option<String>,
}

impl ArtifactWriter {
    pub fn open_in_memory(metadata: ArtifactMetadata) -> rusqlite::Result<Self> {
        let connection = Connection::open_in_memory()?;
        connection.set_prepared_statement_cache_capacity(SQLITE_STATEMENT_CACHE_CAPACITY);
        create_schema(&connection)?;
        initialize_metadata(&connection, &metadata)?;
        Ok(Self {
            connection: Some(connection),
            metadata,
            expected_producer_generation: None,
            staged_full_rebuild: None,
            staged_capability_snapshot: None,
            staged_index_level: None,
            last_capability_rows_written: RowDomainCounts::default(),
            // An in-memory artifact has no journal file and no promote step, so
            // the bulk-load trade (durability for speed) buys nothing here.
            bulk_load_eligible: false,
            poisoned: None,
            journal_restore_failure_injection: None,
        })
    }

    pub fn open_path(path: impl AsRef<Path>, metadata: ArtifactMetadata) -> rusqlite::Result<Self> {
        let path = path.as_ref();
        let mut connection = Connection::open(path)?;
        connection.set_prepared_statement_cache_capacity(SQLITE_STATEMENT_CACHE_CAPACITY);
        let page_count: i64 =
            connection.pragma_query_value(None, "page_count", |row| row.get(0))?;
        if page_count == 0 {
            connection.pragma_update(None, "page_size", 8_192)?;
        }
        connection.pragma_update(None, "journal_mode", "WAL")?;
        connection.pragma_update(None, "synchronous", "NORMAL")?;
        connection.pragma_update(None, "temp_store", "MEMORY")?;
        connection.pragma_update(None, "cache_size", crate::memory::bulk_cache_size_kib())?;
        if page_count == 0 {
            // Wrap initial DDL + metadata bootstrap in one transaction instead of
            // 70+ implicit autocommit transactions.
            let transaction =
                connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
            create_schema(&transaction)?;
            if metadata_row_count(&transaction)? == 0 {
                initialize_metadata(&transaction, &metadata)?;
            }
            transaction.commit()?;
        } else {
            create_schema(&connection)?;
            if metadata_row_count(&connection)? == 0 {
                let transaction =
                    connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
                if metadata_row_count(&transaction)? == 0 {
                    initialize_metadata(&transaction, &metadata)?;
                }
                transaction.commit()?;
            }
        }
        let bulk_load_eligible = artifact_is_unwritten(&connection)?;
        Ok(Self {
            connection: Some(connection),
            metadata,
            expected_producer_generation: None,
            staged_full_rebuild: None,
            staged_capability_snapshot: None,
            staged_index_level: None,
            last_capability_rows_written: RowDomainCounts::default(),
            bulk_load_eligible,
            poisoned: None,
            journal_restore_failure_injection: None,
        })
    }

    /// True while this writer may still take the fresh-artifact bulk-load path:
    /// it opened an empty on-disk artifact and has not written yet.
    pub fn bulk_load_eligible(&self) -> bool {
        self.bulk_load_eligible
    }

    /// Reads the eligibility and clears it, so bulk load can fire at most once
    /// per opened artifact and never on a write that follows another.
    fn take_bulk_load_eligibility(&mut self) -> bool {
        std::mem::replace(&mut self.bulk_load_eligible, false)
    }

    #[doc(hidden)]
    pub fn inject_journal_restore_failure(&mut self, message: &str) {
        self.journal_restore_failure_injection = Some(message.to_string());
    }

    fn ensure_not_poisoned(&self) -> ArtifactWriteResult<()> {
        match &self.poisoned {
            Some(reason) => Err(ArtifactWriteError::WriterPoisoned {
                reason: reason.clone(),
            }),
            None => Ok(()),
        }
    }

    fn ensure_full_rebuild_requires_force(&self) -> ArtifactWriteResult<()> {
        if self.staged_full_rebuild.is_some() {
            Err(ArtifactWriteError::FullRebuildRequiresForce)
        } else {
            Ok(())
        }
    }

    fn journal_restore(&mut self, bulk_load: bool) -> rusqlite::Result<()> {
        if let Some(message) = self.journal_restore_failure_injection.take() {
            return Err(rusqlite::Error::SqliteFailure(
                rusqlite::ffi::Error::new(rusqlite::ffi::SQLITE_IOERR),
                Some(message),
            ));
        }
        finish_journal(self.conn(), bulk_load)
    }

    fn conn(&self) -> &Connection {
        self.connection.as_ref().expect("artifact writer is closed")
    }

    /// The success path restores the durable journal itself; a failed write
    /// rolled back to the empty artifact, so restore here. A restore that
    /// itself fails leaves the connection non-durable with enforcement off, so
    /// poison the writer and surface both errors.
    fn restore_after_failed_bulk_load(
        &mut self,
        write_error: ArtifactWriteError,
    ) -> ArtifactWriteError {
        match self.journal_restore(true) {
            Ok(()) => write_error,
            Err(restore_error) => {
                self.poisoned = Some(format!(
                    "durable journal restoration failed after a failed bulk load: {restore_error}"
                ));
                ArtifactWriteError::BulkLoadRestoreFailed {
                    write_error: Box::new(write_error),
                    restore_error,
                }
            }
        }
    }

    /// Post-commit journal restoration. The revision is already durable, so a
    /// failure here must not read as a failed write: surface the distinct
    /// committed-write variant, and poison the writer when the bulk-load
    /// pragmas could not be restored (the connection would otherwise keep
    /// accepting non-durable writes with enforcement off).
    fn finish_journal_after_commit(&mut self, bulk_load: bool) -> ArtifactWriteResult<()> {
        match self.journal_restore(bulk_load) {
            Ok(()) => Ok(()),
            Err(source) => {
                if bulk_load {
                    self.poisoned = Some(format!(
                        "durable journal restoration failed after a committed bulk load: {source}"
                    ));
                }
                Err(ArtifactWriteError::JournalRestoreFailedAfterCommit { source })
            }
        }
    }

    pub fn connection(&self) -> &Connection {
        self.conn()
    }

    pub fn into_connection(mut self) -> Connection {
        let conn = self.connection.take().expect("artifact writer is closed");
        let _ = checkpoint_wal(&conn);
        conn
    }

    /// Checkpoints the WAL and closes the database connection.
    pub fn close(mut self) -> rusqlite::Result<()> {
        if let Some(conn) = self.connection.take() {
            checkpoint_wal(&conn)?;
            conn.close().map_err(|(_, err)| err)?;
        }
        Ok(())
    }

    pub fn stage_capability_snapshot(&mut self, snapshot: ArtifactCapabilitySnapshot) {
        self.staged_capability_snapshot = Some(snapshot);
        self.last_capability_rows_written = RowDomainCounts::default();
    }

    /// Stage the original artifact identity for a transactional different-root replacement.
    /// The next write must be a Force scan; its transaction clears the old artifact and writes the
    /// target metadata and scan together.
    pub fn stage_full_rebuild(&mut self, expected_original: &ArtifactMetadata) {
        self.staged_full_rebuild = Some(StagedFullRebuild {
            expected_artifact_id: expected_original.artifact_id.clone(),
            expected_producer_generation: producer_generation(expected_original),
        });
    }

    pub fn stage_index_level(&mut self, level: &str) {
        self.staged_index_level = Some(level.to_string());
    }

    /// Stage the generation observed before extraction; only a Force scan may replace it.
    pub fn expect_producer_generation(&mut self, metadata: &ArtifactMetadata) {
        self.expected_producer_generation = Some(producer_generation(metadata));
    }

    pub fn last_capability_rows_written(&self) -> RowDomainCounts {
        self.last_capability_rows_written.clone()
    }

    pub fn sync_capability_snapshot(
        &mut self,
        snapshot: &ArtifactCapabilitySnapshot,
    ) -> ArtifactWriteResult<RowDomainCounts> {
        self.ensure_not_poisoned()?;
        self.ensure_full_rebuild_requires_force()?;
        let (expected, target) = self.producer_generation_precondition();
        let expected_artifact_id = self.metadata.artifact_id.clone();
        let tx = self
            .connection
            .as_mut()
            .expect("artifact writer is closed")
            .transaction()?;
        verify_artifact_write_preconditions(&tx, &expected, &target, &expected_artifact_id, false)?;
        let counts = capabilities::sync_capability_snapshot_in_tx(&tx, snapshot)?;
        tx.commit()?;
        self.last_capability_rows_written = counts.clone();
        Ok(counts)
    }

    fn staged_capability_snapshot(&mut self) -> Option<ArtifactCapabilitySnapshot> {
        self.last_capability_rows_written = RowDomainCounts::default();
        self.staged_capability_snapshot.take()
    }

    fn producer_generation_precondition(&self) -> (ProducerGeneration, ProducerGeneration) {
        (
            self.expected_producer_generation
                .clone()
                .unwrap_or_else(|| producer_generation(&self.metadata)),
            producer_generation(&self.metadata),
        )
    }

    fn is_producer_generation_change(&self) -> bool {
        self.expected_producer_generation
            .as_ref()
            .is_some_and(|expected| expected != &producer_generation(&self.metadata))
    }

    fn accept_staged_producer_generation(&mut self) {
        self.expected_producer_generation = Some(producer_generation(&self.metadata));
    }

    pub fn write_scan(
        &mut self,
        revision: RevisionInput,
        files: &[ArtifactFile],
    ) -> ArtifactWriteResult<WriteResult> {
        debug_assert_eq!(revision.operation, WriteOperation::Scan);
        self.write_scan_snapshot(revision, files)
    }

    /// Streams extracted files directly into a fresh-artifact bulk load without
    /// spooling to disk. Any `Err(reason)` item aborts and rolls back the
    /// transaction cleanly so a producer panic or watchdog abort never commits
    /// a partial artifact. `on_stream_drained` runs once all files have been
    /// inserted and before secondary index creation begins.
    pub fn write_scan_stream(
        &mut self,
        revision: RevisionInput,
        files: impl IntoIterator<Item = Result<ArtifactFile, String>>,
        on_stream_drained: impl FnOnce(),
    ) -> ArtifactWriteResult<WriteResult> {
        debug_assert_eq!(revision.operation, WriteOperation::Scan);
        self.ensure_full_rebuild_mode(&revision)?;
        self.write_scan_with_bulk_load(|writer, bulk_load| {
            writer.write_scan_stream_in_mode(revision, files, bulk_load, on_stream_drained)
        })
    }

    pub fn write_scan_spooled(
        &mut self,
        revision: RevisionInput,
        snapshot_paths: &[String],
        spool: &mut ArtifactFileSpool,
    ) -> ArtifactWriteResult<WriteResult> {
        debug_assert_eq!(revision.operation, WriteOperation::Scan);
        let spool_finish_started = Instant::now();
        spool.finish()?;
        let spool_finish = spool_finish_started.elapsed();
        let mut result = self.write_scan_spooled_snapshot(revision, snapshot_paths, &[], spool)?;
        result.phases.plan += spool_finish;
        Ok(result)
    }

    pub fn write_scan_spooled_preserving_missing_paths(
        &mut self,
        revision: RevisionInput,
        snapshot_paths: &[String],
        preserved_missing_paths: &[String],
        spool: &mut ArtifactFileSpool,
    ) -> ArtifactWriteResult<WriteResult> {
        debug_assert_eq!(revision.operation, WriteOperation::Scan);
        let spool_finish_started = Instant::now();
        spool.finish()?;
        let spool_finish = spool_finish_started.elapsed();
        let mut result = self.write_scan_spooled_snapshot(
            revision,
            snapshot_paths,
            preserved_missing_paths,
            spool,
        )?;
        result.phases.plan += spool_finish;
        Ok(result)
    }

    pub fn write_update(
        &mut self,
        revision: RevisionInput,
        file: &ArtifactFile,
    ) -> ArtifactWriteResult<WriteResult> {
        debug_assert_eq!(revision.operation, WriteOperation::Update);
        self.write_files(revision, std::slice::from_ref(file))
    }

    pub fn delete_file(
        &mut self,
        revision: RevisionInput,
        path: &str,
    ) -> ArtifactWriteResult<WriteResult> {
        debug_assert_eq!(revision.operation, WriteOperation::Delete);
        self.remove_file_rows(revision, path, RevisionChangeKind::Deleted)
    }

    pub fn remove_unsupported_file(
        &mut self,
        revision: RevisionInput,
        path: &str,
    ) -> ArtifactWriteResult<WriteResult> {
        debug_assert_eq!(revision.operation, WriteOperation::Update);
        self.remove_file_rows(revision, path, RevisionChangeKind::Unsupported)
    }

    fn remove_file_rows(
        &mut self,
        revision: RevisionInput,
        path: &str,
        change_kind: RevisionChangeKind,
    ) -> ArtifactWriteResult<WriteResult> {
        self.ensure_not_poisoned()?;
        self.ensure_full_rebuild_requires_force()?;
        // A single-file write never bulk-loads, and it leaves rows behind, so it
        // must also spend the eligibility a later scan through this writer would
        // otherwise inherit.
        self.take_bulk_load_eligibility();
        let mut clock = PhaseClock::start();
        let capability_snapshot = self.staged_capability_snapshot();
        let (expected, target) = self.producer_generation_precondition();
        let expected_artifact_id = self.metadata.artifact_id.clone();
        let tx = self
            .connection
            .as_mut()
            .expect("artifact writer is closed")
            .transaction()?;
        verify_artifact_write_preconditions(&tx, &expected, &target, &expected_artifact_id, false)?;
        let existing = load_existing_file(&tx, path)?;
        let Some(existing) = existing else {
            clock.lap(|phases| &mut phases.plan);
            tx.commit()?;
            clock.lap(|phases| &mut phases.commit);
            self.last_capability_rows_written = RowDomainCounts::default();
            return Ok(WriteResult {
                transactions_committed: 1,
                phases: clock.finish(),
                ..WriteResult::default()
            });
        };
        let capability_rows_written = capabilities::sync_optional_capability_snapshot_in_tx(
            &tx,
            capability_snapshot.as_ref(),
        )?;

        let parent_revision_id = current_revision_id(&tx)?;
        let revision_id = insert_revision(&tx, parent_revision_id, &revision)?;
        write_metadata(&tx, &self.metadata)?;
        delete_file_rows(&tx, &existing.file_id, path)?;

        clock.lap(|phases| &mut phases.plan);

        let row_counts = RowCounts {
            revision_file_changes: insert_revision_file_change(
                &tx,
                revision_id,
                &existing.file_id,
                path,
                change_kind,
            )?,
            ..RowCounts::default()
        };
        clock.lap(|phases| &mut phases.file_symbol_insert);

        finalize_revision_counts(&tx, revision_id, &row_counts, &capability_rows_written)?;
        tx.commit()?;
        clock.lap(|phases| &mut phases.commit);
        self.last_capability_rows_written = capability_rows_written;

        Ok(WriteResult {
            revision_id: Some(revision_id),
            rows_written: row_counts,
            files_changed: 1,
            files_deleted: 1,
            files_skipped: 0,
            transactions_committed: 1,
            reference_site_conflicts: ReferenceSiteConflicts::default(),
            phases: clock.finish(),
        })
    }

    fn write_files(
        &mut self,
        revision: RevisionInput,
        files: &[ArtifactFile],
    ) -> ArtifactWriteResult<WriteResult> {
        self.ensure_not_poisoned()?;
        self.ensure_full_rebuild_requires_force()?;
        // A single-file write never bulk-loads, and it leaves rows behind, so it
        // must also spend the eligibility a later scan through this writer would
        // otherwise inherit.
        self.take_bulk_load_eligibility();
        let mut clock = PhaseClock::start();
        let capability_snapshot = self.staged_capability_snapshot();
        let (expected, target) = self.producer_generation_precondition();
        let expected_artifact_id = self.metadata.artifact_id.clone();
        let tx = self
            .connection
            .as_mut()
            .expect("artifact writer is closed")
            .transaction()?;
        verify_artifact_write_preconditions(&tx, &expected, &target, &expected_artifact_id, false)?;
        let capability_rows_written = capabilities::sync_optional_capability_snapshot_in_tx(
            &tx,
            capability_snapshot.as_ref(),
        )?;
        let mut planned = Vec::new();
        let mut files_skipped = 0;
        let skip_unchanged_content = revision.mode != Some(WriteMode::Force);

        for file in files {
            let existing = load_existing_file(&tx, &file.path)?;
            if skip_unchanged_content
                && existing
                    .as_ref()
                    .is_some_and(|row| row.content_hash == file.content_hash)
            {
                files_skipped += 1;
                continue;
            }

            ensure_data_loss_guard(&tx, file)?;
            let change_kind = match file.status {
                FileStatus::Unsupported => RevisionChangeKind::Unsupported,
                FileStatus::Indexed | FileStatus::FailedPreserved => {
                    if existing.is_some() {
                        RevisionChangeKind::Updated
                    } else {
                        RevisionChangeKind::Inserted
                    }
                }
            };
            planned.push((file, existing, change_kind));
        }

        if planned.is_empty() && !capability_rows_written.has_rows() {
            clock.lap(|phases| &mut phases.plan);
            tx.commit()?;
            clock.lap(|phases| &mut phases.commit);
            self.last_capability_rows_written = capability_rows_written;
            return Ok(WriteResult {
                files_skipped,
                transactions_committed: 1,
                phases: clock.finish(),
                ..WriteResult::default()
            });
        }

        let parent_revision_id = current_revision_id(&tx)?;
        let revision_id = insert_revision(&tx, parent_revision_id, &revision)?;
        write_metadata(&tx, &self.metadata)?;
        let mut row_counts = RowCounts::default();

        clock.lap(|phases| &mut phases.plan);

        for (file, existing, _) in &planned {
            if let Some(existing) = existing {
                delete_file_rows(&tx, &existing.file_id, &file.path)?;
            }
        }

        {
            let mut file_row_inserters = FileRowInserters::prepare(&tx)?;
            for (file, _, change_kind) in &planned {
                file_row_inserters.insert_file(revision_id, file)?;
                row_counts.files += 1;
                row_counts.revision_file_changes += file_row_inserters
                    .insert_revision_file_change(
                        revision_id,
                        &file.file_id,
                        &file.path,
                        *change_kind,
                    )?;
            }

            for (file, _, _) in &planned {
                row_counts.symbols +=
                    file_row_inserters.insert_symbols(file, ParentBinding::Deferred)?;
            }
            file_row_inserters.update_symbol_parents(planned.iter().map(|(file, _, _)| *file))?;
        }
        clock.lap(|phases| &mut phases.file_symbol_insert);

        let reference_site_conflicts = {
            let mut child_row_inserters =
                ChildRowInserters::prepare(&tx, self.staged_index_level.as_deref())?;
            for (file, _, _) in &planned {
                child_row_inserters.insert_child_rows(file, &mut row_counts)?;
            }
            child_row_inserters.take_reference_site_conflicts()
        };
        clock.lap(|phases| &mut phases.child_rows);

        finalize_revision_counts(&tx, revision_id, &row_counts, &capability_rows_written)?;
        tx.commit()?;
        clock.lap(|phases| &mut phases.commit);
        self.last_capability_rows_written = capability_rows_written;

        Ok(WriteResult {
            revision_id: Some(revision_id),
            files_changed: files.len() - files_skipped,
            files_deleted: 0,
            files_skipped,
            rows_written: row_counts,
            transactions_committed: 1,
            reference_site_conflicts,
            phases: clock.finish(),
        })
    }

    fn write_scan_stream_in_mode(
        &mut self,
        revision: RevisionInput,
        files: impl IntoIterator<Item = Result<ArtifactFile, String>>,
        bulk_load: bool,
        on_stream_drained: impl FnOnce(),
    ) -> ArtifactWriteResult<WriteResult> {
        if !bulk_load {
            let collected = files
                .into_iter()
                .collect::<Result<Vec<_>, _>>()
                .map_err(|reason| ArtifactWriteError::StreamAborted { reason })?;
            on_stream_drained();
            return self.write_scan_snapshot_in_mode(revision, &collected, false);
        }

        let mut clock = PhaseClock::start();
        let capability_snapshot = self.staged_capability_snapshot();
        let allow_generation_change =
            revision.operation == WriteOperation::Scan && revision.mode == Some(WriteMode::Force);
        let target = producer_generation(&self.metadata);
        let (expected, _) = self.producer_generation_precondition();
        let expected_artifact_id = self.metadata.artifact_id.clone();

        let tx = self
            .connection
            .as_mut()
            .expect("artifact writer is closed")
            .unchecked_transaction()?;
        verify_artifact_write_preconditions(
            &tx,
            &expected,
            &target,
            &expected_artifact_id,
            allow_generation_change,
        )?;
        tx.pragma_update(None, "defer_foreign_keys", "ON")?;
        drop_secondary_indexes(&tx)?;
        drop_bulk_load_triggers(&tx)?;
        let capability_rows_written = capabilities::sync_optional_capability_snapshot_in_tx(
            &tx,
            capability_snapshot.as_ref(),
        )?;
        clock.lap(|phases| &mut phases.plan);

        let mut row_counts = RowCounts::default();
        let mut files_written = 0usize;
        let mut revision_id: Option<i64> = None;

        let mut reference_site_conflicts = {
            let mut file_row_inserters = FileRowInserters::prepare(&tx)?;
            let mut child_row_inserters =
                ChildRowInserters::prepare(&tx, self.staged_index_level.as_deref())?;

            for item in files {
                let file = item.map_err(|reason| ArtifactWriteError::StreamAborted { reason })?;
                let rev_id = match revision_id {
                    Some(id) => id,
                    None => {
                        let parent_revision_id = current_revision_id(&tx)?;
                        let id = insert_revision(&tx, parent_revision_id, &revision)?;
                        write_metadata(&tx, &self.metadata)?;
                        establish_staged_index_level(&tx, self.staged_index_level.as_deref())?;
                        revision_id = Some(id);
                        id
                    }
                };

                let change_kind = match file.status {
                    FileStatus::Unsupported => RevisionChangeKind::Unsupported,
                    FileStatus::Indexed | FileStatus::FailedPreserved => {
                        RevisionChangeKind::Inserted
                    }
                };
                file_row_inserters.insert_file(rev_id, &file)?;
                row_counts.files += 1;
                row_counts.revision_file_changes += file_row_inserters
                    .insert_revision_file_change(rev_id, &file.file_id, &file.path, change_kind)?;
                let symbol_lookup = if file.status != FileStatus::Unsupported {
                    let symbol_lookup = SymbolLookup::from_file(&file);
                    row_counts.symbols += file_row_inserters
                        .insert_symbols_with_lookup(&file, Some(&symbol_lookup))?;
                    symbol_lookup
                } else {
                    SymbolLookup::from_file(&file)
                };
                child_row_inserters.insert_child_rows_with_lookup(
                    &file,
                    &symbol_lookup,
                    &mut row_counts,
                )?;
                files_written += 1;
            }
            child_row_inserters.take_reference_site_conflicts()
        };
        on_stream_drained();
        reference_site_conflicts
            .files
            .sort_by(|left, right| left.path.cmp(&right.path));
        clock.lap(|phases| &mut phases.child_rows);

        if files_written == 0 && capability_rows_written.has_rows() {
            let parent_revision_id = current_revision_id(&tx)?;
            let id = insert_revision(&tx, parent_revision_id, &revision)?;
            write_metadata(&tx, &self.metadata)?;
            establish_staged_index_level(&tx, self.staged_index_level.as_deref())?;
            revision_id = Some(id);
        }

        if let Some(id) = revision_id {
            finalize_revision_counts(&tx, id, &row_counts, &capability_rows_written)?;
        }

        build_bulk_load_indexes(&tx)?;
        clock.lap(|phases| &mut phases.index_build);
        verify_foreign_keys(&tx)?;
        clock.lap(|phases| &mut phases.foreign_key_check);
        tx.commit()?;
        clock.lap(|phases| &mut phases.commit);
        self.finish_journal_after_commit(true)?;
        clock.lap(|phases| &mut phases.wal_checkpoint);
        self.last_capability_rows_written = capability_rows_written;

        Ok(WriteResult {
            revision_id,
            files_changed: files_written,
            files_deleted: 0,
            files_skipped: 0,
            rows_written: row_counts,
            transactions_committed: 1,
            reference_site_conflicts,
            phases: clock.finish(),
        })
    }

    fn write_scan_snapshot(
        &mut self,
        revision: RevisionInput,
        files: &[ArtifactFile],
    ) -> ArtifactWriteResult<WriteResult> {
        self.ensure_full_rebuild_mode(&revision)?;
        self.write_scan_with_bulk_load(|writer, bulk_load| {
            writer.write_scan_snapshot_in_mode(revision, files, bulk_load)
        })
    }

    fn write_scan_snapshot_in_mode(
        &mut self,
        revision: RevisionInput,
        files: &[ArtifactFile],
        bulk_load: bool,
    ) -> ArtifactWriteResult<WriteResult> {
        let mut clock = PhaseClock::start();
        let capability_snapshot = self.staged_capability_snapshot();
        let allow_generation_change =
            revision.operation == WriteOperation::Scan && revision.mode == Some(WriteMode::Force);
        let staged_full_rebuild = self.staged_full_rebuild.clone();
        let target = producer_generation(&self.metadata);
        let (expected, expected_artifact_id) = match &staged_full_rebuild {
            Some(staged) => (
                staged.expected_producer_generation.clone(),
                staged.expected_artifact_id.clone(),
            ),
            None => {
                let (expected, _) = self.producer_generation_precondition();
                (expected, self.metadata.artifact_id.clone())
            }
        };
        let producer_generation_change = if staged_full_rebuild.is_some() {
            expected != target
        } else {
            self.is_producer_generation_change()
        };
        let tx = self
            .connection
            .as_mut()
            .expect("artifact writer is closed")
            .transaction()?;
        verify_artifact_write_preconditions(
            &tx,
            &expected,
            &target,
            &expected_artifact_id,
            allow_generation_change,
        )?;
        if staged_full_rebuild.is_some() {
            clear_artifact_for_full_rebuild(&tx)?;
        }
        if bulk_load {
            drop_secondary_indexes(&tx)?;
            drop_bulk_load_triggers(&tx)?;
        }
        let capability_rows_written = capabilities::sync_optional_capability_snapshot_in_tx(
            &tx,
            capability_snapshot.as_ref(),
        )?;
        let mut planned = Vec::new();
        let mut files_skipped = 0;
        let skip_unchanged_content = revision.mode != Some(WriteMode::Force);
        let snapshot_paths = files
            .iter()
            .map(|file| file.path.as_str())
            .collect::<HashSet<_>>();
        let deleted = load_existing_files(&tx)?
            .into_iter()
            .filter(|existing| !snapshot_paths.contains(existing.path.as_str()))
            .collect::<Vec<_>>();

        for file in files {
            let existing = load_existing_file(&tx, &file.path)?;
            if revision.mode == Some(WriteMode::Force)
                && producer_generation_change
                && file.status == FileStatus::FailedPreserved
            {
                return Err(ArtifactWriteError::IncompleteProducerRefresh {
                    path: file.path.clone(),
                });
            }
            if skip_unchanged_content
                && existing
                    .as_ref()
                    .is_some_and(|row| row.content_hash == file.content_hash)
            {
                files_skipped += 1;
                continue;
            }

            if file.status != FileStatus::FailedPreserved {
                ensure_data_loss_guard(&tx, file)?;
            }
            let change_kind = match file.status {
                FileStatus::Unsupported => RevisionChangeKind::Unsupported,
                FileStatus::Indexed | FileStatus::FailedPreserved => {
                    if existing.is_some() {
                        RevisionChangeKind::Updated
                    } else {
                        RevisionChangeKind::Inserted
                    }
                }
            };
            planned.push((file, existing, change_kind));
        }

        if planned.is_empty()
            && deleted.is_empty()
            && !capability_rows_written.has_rows()
            && !producer_generation_change
            && staged_full_rebuild.is_none()
        {
            clock.lap(|phases| &mut phases.plan);
            if bulk_load {
                build_bulk_load_indexes(&tx)?;
                clock.lap(|phases| &mut phases.index_build);
                verify_foreign_keys(&tx)?;
                clock.lap(|phases| &mut phases.foreign_key_check);
            }
            tx.commit()?;
            clock.lap(|phases| &mut phases.commit);
            self.finish_journal_after_commit(bulk_load)?;
            clock.lap(|phases| &mut phases.wal_checkpoint);
            self.last_capability_rows_written = capability_rows_written;
            return Ok(WriteResult {
                files_skipped,
                transactions_committed: 1,
                phases: clock.finish(),
                ..WriteResult::default()
            });
        }

        let parent_revision_id = current_revision_id(&tx)?;
        let revision_id = insert_revision(&tx, parent_revision_id, &revision)?;
        write_metadata(&tx, &self.metadata)?;
        establish_staged_index_level(&tx, self.staged_index_level.as_deref())?;
        let mut row_counts = RowCounts::default();

        for (file, existing, _) in &planned {
            if is_preserved_failure_update(file, existing.as_ref()) {
                continue;
            }
            if let Some(existing) = existing {
                delete_file_rows(&tx, &existing.file_id, &file.path)?;
            }
        }

        let rewritten_files = planned
            .iter()
            .filter(|(file, existing, _)| !is_preserved_failure_update(file, existing.as_ref()))
            .map(|(file, _, _)| *file)
            .collect::<Vec<_>>();
        clock.lap(|phases| &mut phases.plan);

        {
            let mut file_row_inserters = FileRowInserters::prepare(&tx)?;
            for existing in &deleted {
                delete_file_rows(&tx, &existing.file_id, &existing.path)?;
                row_counts.revision_file_changes += file_row_inserters
                    .insert_revision_file_change(
                        revision_id,
                        &existing.file_id,
                        &existing.path,
                        RevisionChangeKind::Deleted,
                    )?;
            }

            for (file, existing, change_kind) in &planned {
                if let Some(existing) = existing.as_ref().filter(|_| is_preserved_failure(file)) {
                    update_failed_preserved_file(&tx, revision_id, file, &existing.file_id)?;
                    row_counts.files += 1;
                    row_counts.parse_diagnostics +=
                        replace_parse_diagnostics(&tx, file, &existing.file_id)?;
                } else {
                    file_row_inserters.insert_file(revision_id, file)?;
                    row_counts.files += 1;
                }
                row_counts.revision_file_changes += file_row_inserters
                    .insert_revision_file_change(
                        revision_id,
                        &file.file_id,
                        &file.path,
                        *change_kind,
                    )?;
            }

            if bulk_load {
                // During bulk load `foreign_keys = OFF` and `idx_symbols_pk` is dropped,
                // so bind parents inline instead of running `UPDATE symbols ... WHERE symbol_id = ?`,
                // which would otherwise scan the entire `symbols` table per parented row.
                for file in &rewritten_files {
                    row_counts.symbols +=
                        file_row_inserters.insert_symbols(file, ParentBinding::ResolvedInFile)?;
                }
            } else {
                for file in &rewritten_files {
                    row_counts.symbols +=
                        file_row_inserters.insert_symbols(file, ParentBinding::Deferred)?;
                }
                file_row_inserters.update_symbol_parents(rewritten_files.iter().copied())?;
            }
        }
        clock.lap(|phases| &mut phases.file_symbol_insert);

        let reference_site_conflicts = {
            let mut child_row_inserters =
                ChildRowInserters::prepare(&tx, self.staged_index_level.as_deref())?;
            for file in &rewritten_files {
                child_row_inserters.insert_child_rows(file, &mut row_counts)?;
            }
            child_row_inserters.take_reference_site_conflicts()
        };
        clock.lap(|phases| &mut phases.child_rows);

        finalize_revision_counts(&tx, revision_id, &row_counts, &capability_rows_written)?;
        if bulk_load {
            build_bulk_load_indexes(&tx)?;
            clock.lap(|phases| &mut phases.index_build);
            verify_foreign_keys(&tx)?;
            clock.lap(|phases| &mut phases.foreign_key_check);
        }
        tx.commit()?;
        clock.lap(|phases| &mut phases.commit);
        self.finish_journal_after_commit(bulk_load)?;
        clock.lap(|phases| &mut phases.wal_checkpoint);
        self.last_capability_rows_written = capability_rows_written;

        Ok(WriteResult {
            revision_id: Some(revision_id),
            files_changed: planned.len() + deleted.len(),
            files_deleted: deleted.len(),
            files_skipped,
            rows_written: row_counts,
            transactions_committed: 1,
            reference_site_conflicts,
            phases: clock.finish(),
        })
    }

    fn write_scan_spooled_snapshot(
        &mut self,
        revision: RevisionInput,
        snapshot_paths: &[String],
        preserved_missing_paths: &[String],
        spool: &ArtifactFileSpool,
    ) -> ArtifactWriteResult<WriteResult> {
        self.ensure_full_rebuild_mode(&revision)?;
        if !self.bulk_load_eligible
            && revision.operation == WriteOperation::Scan
            && revision.mode == Some(WriteMode::Force)
            && preserved_missing_paths.is_empty()
            && snapshot_paths.len() >= FORCE_BULK_REWRITE_THRESHOLD
            && spool_eligible_for_force_bulk_rewrite(spool, snapshot_paths)?
        {
            return self.write_scan_spooled_force_bulk_rewrite(revision, snapshot_paths, spool);
        }
        self.write_scan_with_bulk_load(|writer, bulk_load| {
            writer.write_scan_spooled_snapshot_in_mode(
                revision,
                snapshot_paths,
                preserved_missing_paths,
                spool,
                bulk_load,
            )
        })
    }

    /// Durable WAL-mode bulk rewrite for large `scan --force` operations on a
    /// populated artifact. Keeps `journal_mode = WAL` and `synchronous = NORMAL`
    /// so a mid-write crash rolls back cleanly to the previous artifact state,
    /// while dropping secondary indexes and bulk-clearing fact tables inside the
    /// transaction instead of running thousands of live-indexed per-file DELETEs.
    fn write_scan_spooled_force_bulk_rewrite(
        &mut self,
        revision: RevisionInput,
        snapshot_paths: &[String],
        spool: &ArtifactFileSpool,
    ) -> ArtifactWriteResult<WriteResult> {
        self.ensure_not_poisoned()?;
        let setup_started = Instant::now();
        begin_force_bulk_rewrite(self.conn())?;
        let setup_elapsed = setup_started.elapsed();
        let outcome =
            self.write_scan_spooled_force_bulk_rewrite_tx(revision, snapshot_paths, spool);
        let restore_result = end_force_bulk_rewrite(self.conn());
        match (outcome, restore_result) {
            (Ok(mut result), Ok(())) => {
                self.staged_full_rebuild = None;
                self.accept_staged_producer_generation();
                result.phases.plan += setup_elapsed;
                let cp_started = Instant::now();
                if let Err(source) = checkpoint_wal(self.conn()) {
                    return Err(ArtifactWriteError::JournalRestoreFailedAfterCommit { source });
                }
                result.phases.wal_checkpoint += cp_started.elapsed();
                Ok(result)
            }
            (Ok(_), Err(source)) => {
                if self.staged_full_rebuild.is_some() {
                    self.staged_full_rebuild = None;
                    self.accept_staged_producer_generation();
                }
                self.poisoned = Some(format!(
                    "foreign-key/pragma restoration failed after a committed force bulk rewrite: {source}"
                ));
                Err(ArtifactWriteError::JournalRestoreFailedAfterCommit { source })
            }
            (Err(write_error), Ok(())) => Err(write_error),
            (Err(write_error), Err(restore_error)) => {
                self.poisoned = Some(format!(
                    "foreign-key/pragma restoration failed after a failed force bulk rewrite: {restore_error}"
                ));
                Err(ArtifactWriteError::BulkLoadRestoreFailed {
                    write_error: Box::new(write_error),
                    restore_error,
                })
            }
        }
    }

    fn write_scan_spooled_force_bulk_rewrite_tx(
        &mut self,
        revision: RevisionInput,
        snapshot_paths: &[String],
        spool: &ArtifactFileSpool,
    ) -> ArtifactWriteResult<WriteResult> {
        let mut clock = PhaseClock::start();
        let capability_snapshot = self.staged_capability_snapshot();
        let staged_full_rebuild = self.staged_full_rebuild.clone();
        let target = producer_generation(&self.metadata);
        let (expected, expected_artifact_id) = match &staged_full_rebuild {
            Some(staged) => (
                staged.expected_producer_generation.clone(),
                staged.expected_artifact_id.clone(),
            ),
            None => {
                let (expected, _) = self.producer_generation_precondition();
                (expected, self.metadata.artifact_id.clone())
            }
        };

        let tx = self
            .connection
            .as_mut()
            .expect("artifact writer is closed")
            .unchecked_transaction()?;
        verify_artifact_write_preconditions(&tx, &expected, &target, &expected_artifact_id, true)?;

        let existing_by_path: HashMap<String, ExistingFile> = if staged_full_rebuild.is_some() {
            HashMap::new()
        } else {
            load_existing_files(&tx)?
                .into_iter()
                .map(|existing| (existing.path.clone(), existing))
                .collect()
        };

        drop_secondary_indexes(&tx)?;
        drop_bulk_load_triggers(&tx)?;
        if staged_full_rebuild.is_some() {
            clear_artifact_for_full_rebuild(&tx)?;
        } else {
            clear_fact_tables_for_force_rewrite(&tx)?;
        }

        let capability_rows_written = capabilities::sync_optional_capability_snapshot_in_tx(
            &tx,
            capability_snapshot.as_ref(),
        )?;
        let snapshot_set: HashSet<&str> = snapshot_paths.iter().map(String::as_str).collect();
        let deleted: Vec<&ExistingFile> = existing_by_path
            .values()
            .filter(|existing| !snapshot_set.contains(existing.path.as_str()))
            .collect();

        let parent_revision_id = current_revision_id(&tx)?;
        let revision_id = insert_revision(&tx, parent_revision_id, &revision)?;
        write_metadata(&tx, &self.metadata)?;
        establish_staged_index_level(&tx, self.staged_index_level.as_deref())?;
        let mut row_counts = RowCounts::default();
        clock.lap(|phases| &mut phases.plan);

        let mut files_written = 0usize;
        let reference_site_conflicts = {
            let mut file_row_inserters = FileRowInserters::prepare(&tx)?;
            let mut child_row_inserters =
                ChildRowInserters::prepare(&tx, self.staged_index_level.as_deref())?;
            let mut reader = spool.reader()?;
            while let Some(header) = reader.next_header() {
                let header = header?;
                let file = reader.read_file(header)?;
                let existing = existing_by_path.get(file.path.as_str());
                let change_kind = file_change_kind(&file, existing);
                file_row_inserters.insert_file(revision_id, &file)?;
                row_counts.files += 1;
                row_counts.revision_file_changes += file_row_inserters
                    .insert_revision_file_change(
                        revision_id,
                        &file.file_id,
                        &file.path,
                        change_kind,
                    )?;
                let symbol_lookup = if file.status != FileStatus::Unsupported {
                    let symbol_lookup = SymbolLookup::from_file(&file);
                    row_counts.symbols += file_row_inserters
                        .insert_symbols_with_lookup(&file, Some(&symbol_lookup))?;
                    symbol_lookup
                } else {
                    SymbolLookup::from_file(&file)
                };
                child_row_inserters.insert_child_rows_with_lookup(
                    &file,
                    &symbol_lookup,
                    &mut row_counts,
                )?;
                files_written += 1;
            }
            for existing in &deleted {
                row_counts.revision_file_changes += file_row_inserters
                    .insert_revision_file_change(
                        revision_id,
                        &existing.file_id,
                        &existing.path,
                        RevisionChangeKind::Deleted,
                    )?;
            }
            child_row_inserters.take_reference_site_conflicts()
        };
        clock.lap(|phases| &mut phases.child_rows);

        finalize_revision_counts(&tx, revision_id, &row_counts, &capability_rows_written)?;
        build_bulk_load_indexes(&tx)?;
        clock.lap(|phases| &mut phases.index_build);
        verify_foreign_keys(&tx)?;
        clock.lap(|phases| &mut phases.foreign_key_check);
        tx.commit()?;
        clock.lap(|phases| &mut phases.commit);
        self.last_capability_rows_written = capability_rows_written;

        Ok(WriteResult {
            revision_id: Some(revision_id),
            files_changed: files_written + deleted.len(),
            files_deleted: deleted.len(),
            files_skipped: 0,
            rows_written: row_counts,
            transactions_committed: 1,
            reference_site_conflicts,
            phases: clock.finish(),
        })
    }

    fn write_scan_with_bulk_load(
        &mut self,
        operation: impl FnOnce(&mut Self, bool) -> ArtifactWriteResult<WriteResult>,
    ) -> ArtifactWriteResult<WriteResult> {
        self.ensure_not_poisoned()?;
        let bulk_load = self.take_bulk_load_eligibility() && self.staged_full_rebuild.is_none();
        let bulk_setup_started = Instant::now();
        if bulk_load {
            begin_bulk_load(self.conn())?;
        }
        let bulk_setup = bulk_setup_started.elapsed();
        match operation(self, bulk_load) {
            Ok(mut result) => {
                self.staged_full_rebuild = None;
                self.accept_staged_producer_generation();
                result.phases.plan += bulk_setup;
                Ok(result)
            }
            Err(write_error) if write_error.committed() => {
                if self.staged_full_rebuild.is_some() {
                    self.staged_full_rebuild = None;
                    self.accept_staged_producer_generation();
                }
                Err(write_error)
            }
            Err(write_error) if bulk_load && !write_error.committed() => {
                Err(self.restore_after_failed_bulk_load(write_error))
            }
            Err(write_error) => Err(write_error),
        }
    }

    fn ensure_full_rebuild_mode(&self, revision: &RevisionInput) -> ArtifactWriteResult<()> {
        if self.staged_full_rebuild.is_some()
            && (revision.operation != WriteOperation::Scan
                || revision.mode != Some(WriteMode::Force))
        {
            return Err(ArtifactWriteError::FullRebuildRequiresForce);
        }
        Ok(())
    }

    fn write_scan_spooled_snapshot_in_mode(
        &mut self,
        revision: RevisionInput,
        snapshot_paths: &[String],
        preserved_missing_paths: &[String],
        spool: &ArtifactFileSpool,
        bulk_load: bool,
    ) -> ArtifactWriteResult<WriteResult> {
        let mut clock = PhaseClock::start();
        let capability_snapshot = self.staged_capability_snapshot();
        let allow_generation_change =
            revision.operation == WriteOperation::Scan && revision.mode == Some(WriteMode::Force);
        let staged_full_rebuild = self.staged_full_rebuild.clone();
        let target = producer_generation(&self.metadata);
        let (expected, expected_artifact_id) = match &staged_full_rebuild {
            Some(staged) => (
                staged.expected_producer_generation.clone(),
                staged.expected_artifact_id.clone(),
            ),
            None => {
                let (expected, _) = self.producer_generation_precondition();
                (expected, self.metadata.artifact_id.clone())
            }
        };
        let producer_generation_change = if staged_full_rebuild.is_some() {
            expected != target
        } else {
            self.is_producer_generation_change()
        };
        let tx = self
            .connection
            .as_mut()
            .expect("artifact writer is closed")
            .unchecked_transaction()?;
        verify_artifact_write_preconditions(
            &tx,
            &expected,
            &target,
            &expected_artifact_id,
            allow_generation_change,
        )?;
        if staged_full_rebuild.is_some() {
            clear_artifact_for_full_rebuild(&tx)?;
        }
        // Symbol parent FKs can point to symbols inserted later in the same spooled transaction.
        // Defer validation until commit while keeping connection-level foreign_keys ON so
        // ON DELETE CASCADE/SET NULL actions still run during rewrites and snapshot deletes.
        tx.pragma_update(None, "defer_foreign_keys", "ON")?;
        if bulk_load {
            drop_secondary_indexes(&tx)?;
            drop_bulk_load_triggers(&tx)?;
        }
        let capability_rows_written = capabilities::sync_optional_capability_snapshot_in_tx(
            &tx,
            capability_snapshot.as_ref(),
        )?;
        let snapshot_paths = snapshot_paths
            .iter()
            .map(String::as_str)
            .collect::<HashSet<_>>();
        if revision.mode == Some(WriteMode::Force)
            && producer_generation_change
            && !preserved_missing_paths.is_empty()
        {
            return Err(ArtifactWriteError::IncompleteProducerRefresh {
                path: preserved_missing_paths[0].clone(),
            });
        }
        let skip_unchanged_content = revision.mode != Some(WriteMode::Force);
        let mut planned_files: HashMap<String, Option<ExistingFile>> = HashMap::new();
        let mut files_skipped = 0;
        let mut rewritten_file_ids = HashSet::new();
        let mut spooled_paths: HashSet<String> = HashSet::new();

        let mut reader = spool.reader()?;
        while let Some(header) = reader.next_header() {
            let header = header?;
            if !snapshot_paths.contains(header.path.as_str()) {
                return Err(ArtifactWriteError::SnapshotMissingSpooledPath {
                    path: header.path.clone(),
                });
            }
            let file = header.into_file_without_child_rows();
            spooled_paths.insert(file.path.clone());
            let existing = load_existing_file(&tx, &file.path)?;
            if revision.mode == Some(WriteMode::Force)
                && producer_generation_change
                && file.status == FileStatus::FailedPreserved
            {
                return Err(ArtifactWriteError::IncompleteProducerRefresh { path: file.path });
            }
            if skip_unchanged_content
                && existing
                    .as_ref()
                    .is_some_and(|row| row.content_hash == file.content_hash)
            {
                files_skipped += 1;
                continue;
            }

            if file.status != FileStatus::FailedPreserved {
                ensure_data_loss_guard(&tx, &file)?;
            }
            // Files that will be rewritten (everything except preserved-failure updates) supply the
            // hook's NEW names. This mirrors pass B's else-branch selection exactly.
            if !is_preserved_failure_update(&file, existing.as_ref()) {
                rewritten_file_ids.insert(file.file_id.clone());
            }
            // Carry the existing-file lookup forward; pass B reuses it instead of re-SELECTing.
            // Nothing mutates a planned path's `files` row between here and its insert in pass B,
            // so the value stays valid (per-file deletes happen immediately before each re-insert).
            planned_files.insert(file.path, existing);
        }

        // Every spooled path is in the snapshot (checked above), so a distinct-count
        // mismatch means snapshot paths never reached the spool — a truncated spool
        // that would otherwise commit an artifact silently missing those files.
        if spooled_paths.len() != snapshot_paths.len() {
            return Err(ArtifactWriteError::SpoolMissingSnapshotPaths {
                spooled_paths: spooled_paths.len(),
                snapshot_paths: snapshot_paths.len(),
            });
        }

        let deleted = load_existing_files(&tx)?
            .into_iter()
            .filter(|existing| {
                !snapshot_paths.contains(existing.path.as_str())
                    && !path_is_preserved_missing(&existing.path, preserved_missing_paths)
            })
            .collect::<Vec<_>>();

        if planned_files.is_empty()
            && deleted.is_empty()
            && !capability_rows_written.has_rows()
            && !producer_generation_change
            && staged_full_rebuild.is_none()
        {
            clock.lap(|phases| &mut phases.plan);
            if bulk_load {
                build_bulk_load_indexes(&tx)?;
                clock.lap(|phases| &mut phases.index_build);
                verify_foreign_keys(&tx)?;
                clock.lap(|phases| &mut phases.foreign_key_check);
            }
            tx.commit()?;
            clock.lap(|phases| &mut phases.commit);
            self.finish_journal_after_commit(bulk_load)?;
            clock.lap(|phases| &mut phases.wal_checkpoint);
            self.last_capability_rows_written = capability_rows_written;
            return Ok(WriteResult {
                files_skipped,
                transactions_committed: 1,
                phases: clock.finish(),
                ..WriteResult::default()
            });
        }

        let parent_revision_id = current_revision_id(&tx)?;
        let revision_id = insert_revision(&tx, parent_revision_id, &revision)?;
        write_metadata(&tx, &self.metadata)?;
        establish_staged_index_level(&tx, self.staged_index_level.as_deref())?;
        let mut row_counts = RowCounts::default();
        clock.lap(|phases| &mut phases.plan);

        {
            let mut file_row_inserters = FileRowInserters::prepare(&tx)?;
            let mut reader = spool.reader()?;
            // The `files` row, its symbols, and its parse diagnostics all travel in the header,
            // so this pass skips every body frame too.
            while let Some(header) = reader.next_header() {
                let file = header?.into_file_without_child_rows();
                let Some(existing) = planned_files.get(file.path.as_str()) else {
                    continue;
                };
                let existing = existing.as_ref();

                let change_kind = file_change_kind(&file, existing);
                if is_preserved_failure_update(&file, existing) {
                    if let Some(existing) = existing {
                        update_failed_preserved_file(&tx, revision_id, &file, &existing.file_id)?;
                        row_counts.files += 1;
                        row_counts.parse_diagnostics +=
                            replace_parse_diagnostics(&tx, &file, &existing.file_id)?;
                    }
                } else {
                    if let Some(existing) = existing {
                        delete_file_rows(&tx, &existing.file_id, &file.path)?;
                    }
                    file_row_inserters.insert_file(revision_id, &file)?;
                    row_counts.files += 1;
                    row_counts.symbols +=
                        file_row_inserters.insert_symbols(&file, ParentBinding::ResolvedInFile)?;
                }
                row_counts.revision_file_changes += file_row_inserters
                    .insert_revision_file_change(
                        revision_id,
                        &file.file_id,
                        &file.path,
                        change_kind,
                    )?;
            }

            for existing in &deleted {
                delete_file_rows(&tx, &existing.file_id, &existing.path)?;
                row_counts.revision_file_changes += file_row_inserters
                    .insert_revision_file_change(
                        revision_id,
                        &existing.file_id,
                        &existing.path,
                        RevisionChangeKind::Deleted,
                    )?;
            }
        }
        clock.lap(|phases| &mut phases.file_symbol_insert);

        let reference_site_conflicts = {
            let mut child_row_inserters =
                ChildRowInserters::prepare(&tx, self.staged_index_level.as_deref())?;
            let mut reader = spool.reader()?;
            while let Some(header) = reader.next_header() {
                let header = header?;
                if !rewritten_file_ids.contains(&header.file_id) {
                    continue;
                }
                let file = reader.read_file(header)?;
                child_row_inserters.insert_child_rows(&file, &mut row_counts)?;
            }
            child_row_inserters.take_reference_site_conflicts()
        };
        clock.lap(|phases| &mut phases.child_rows);

        finalize_revision_counts(&tx, revision_id, &row_counts, &capability_rows_written)?;
        if bulk_load {
            build_bulk_load_indexes(&tx)?;
            clock.lap(|phases| &mut phases.index_build);
            verify_foreign_keys(&tx)?;
            clock.lap(|phases| &mut phases.foreign_key_check);
        }
        tx.commit()?;
        clock.lap(|phases| &mut phases.commit);
        self.finish_journal_after_commit(bulk_load)?;
        clock.lap(|phases| &mut phases.wal_checkpoint);
        self.last_capability_rows_written = capability_rows_written;

        Ok(WriteResult {
            revision_id: Some(revision_id),
            files_changed: planned_files.len() + deleted.len(),
            files_deleted: deleted.len(),
            files_skipped,
            rows_written: row_counts,
            transactions_committed: 1,
            reference_site_conflicts,
            phases: clock.finish(),
        })
    }
}

impl Drop for ArtifactWriter {
    fn drop(&mut self) {
        let Some(conn) = self.connection.take() else {
            return;
        };
        if !std::thread::panicking() {
            let _ = checkpoint_wal(&conn);
        }
    }
}

struct ExistingFile {
    file_id: String,
    path: String,
    content_hash: String,
}

fn metadata_row_count(connection: &Connection) -> rusqlite::Result<i64> {
    connection.query_row("SELECT COUNT(*) FROM artifact_metadata", [], |row| {
        row.get(0)
    })
}

fn clear_fact_tables_for_force_rewrite(tx: &Transaction<'_>) -> rusqlite::Result<()> {
    tx.execute_batch(
        "DELETE FROM type_arguments;
         DELETE FROM type_argument_usages;
         DELETE FROM identifiers;
         DELETE FROM relationships;
         DELETE FROM pending_relationships;
         DELETE FROM reference_sites;
         DELETE FROM literals;
         DELETE FROM source_regions;
         DELETE FROM structural_facts;
         DELETE FROM complexity_metrics;
         DELETE FROM parse_diagnostics;
         DELETE FROM file_row_counts;
         DELETE FROM symbol_annotations;
         DELETE FROM type_facts;
         DELETE FROM symbols;
         DELETE FROM files;",
    )
}

fn spool_eligible_for_force_bulk_rewrite(
    spool: &ArtifactFileSpool,
    snapshot_paths: &[String],
) -> ArtifactWriteResult<bool> {
    let snapshot_set: HashSet<&str> = snapshot_paths.iter().map(String::as_str).collect();
    let mut spooled_paths: HashSet<String> = HashSet::with_capacity(snapshot_paths.len());
    let mut reader = spool.reader()?;
    while let Some(header) = reader.next_header() {
        let header = header?;
        if header.status == FileStatus::FailedPreserved {
            return Ok(false);
        }
        if !snapshot_set.contains(header.path.as_str()) {
            return Ok(false);
        }
        if !spooled_paths.insert(header.path) {
            return Ok(false);
        }
    }
    Ok(spooled_paths.len() == snapshot_set.len())
}

fn temp_dir_is_writable() -> bool {
    use std::sync::atomic::{AtomicU64, Ordering};
    static PROBE_COUNTER: AtomicU64 = AtomicU64::new(0);
    let dir = std::env::temp_dir();
    let seq = PROBE_COUNTER.fetch_add(1, Ordering::Relaxed);
    let probe = dir.join(format!(
        ".julie-sqlite-tmp-probe-{}-{seq}",
        std::process::id()
    ));
    match std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&probe)
    {
        Ok(file) => {
            drop(file);
            let _ = std::fs::remove_file(&probe);
            true
        }
        Err(_) => false,
    }
}

fn enable_parallel_file_temp_store_if_available(connection: &Connection) -> rusqlite::Result<bool> {
    if !temp_dir_is_writable() {
        return Ok(false);
    }
    // SQLite's `sqlite3VdbeSorterInit` forces `nWorker = 0` whenever
    // `sqlite3TempInMemory(db)` is true (`temp_store = MEMORY`) and disables
    // the contiguous PMA arena allocator. Use `temp_store = FILE` only around
    // `CREATE INDEX` when the system temp directory is usable so statement
    // journals during row inserts stay in memory while `PRAGMA threads`
    // parallelizes index sorts.
    connection.pragma_update(None, "temp_store", "FILE")?;
    let threads = std::thread::available_parallelism()
        .map_or(8, |count| count.get().min(8))
        .max(1) as i64;
    connection.pragma_update(None, "threads", threads)?;
    Ok(true)
}

fn begin_force_bulk_rewrite(connection: &Connection) -> rusqlite::Result<()> {
    connection.pragma_update(None, "foreign_keys", "OFF")?;
    Ok(())
}

fn end_force_bulk_rewrite(connection: &Connection) -> rusqlite::Result<()> {
    connection.pragma_update(None, "threads", 0)?;
    connection.pragma_update(None, "temp_store", "MEMORY")?;
    connection.pragma_update(None, "cache_size", crate::memory::bulk_cache_size_kib())?;
    connection.pragma_update(None, "foreign_keys", "ON")?;
    Ok(())
}

fn clear_artifact_for_full_rebuild(tx: &Transaction<'_>) -> rusqlite::Result<()> {
    tx.execute_batch(
        "DELETE FROM type_arguments;
         DELETE FROM type_argument_usages;
         DELETE FROM identifiers;
         DELETE FROM relationships;
         DELETE FROM pending_relationships;
         DELETE FROM reference_sites;
         DELETE FROM literals;
         DELETE FROM source_regions;
         DELETE FROM structural_facts;
         DELETE FROM complexity_metrics;
         DELETE FROM parse_diagnostics;
         DELETE FROM file_row_counts;
         DELETE FROM symbol_annotations;
         DELETE FROM type_facts;
         DELETE FROM symbols;
         DELETE FROM revision_file_changes;
         DELETE FROM files;
         DELETE FROM extraction_revisions;
         DELETE FROM artifact_metadata;
         DELETE FROM parser_inventory;
         DELETE FROM language_capability_fixtures;
         DELETE FROM language_capability_gaps;
         DELETE FROM language_capabilities;",
    )
}

fn producer_generation(metadata: &ArtifactMetadata) -> ProducerGeneration {
    (
        metadata.binary_version.clone(),
        metadata.parser_inventory_fingerprint.clone(),
        metadata.capability_snapshot_fingerprint.clone(),
    )
}

fn stored_producer_generation(tx: &Transaction<'_>) -> rusqlite::Result<ProducerGeneration> {
    tx.query_row(
        "SELECT \
            COALESCE((SELECT value FROM artifact_metadata WHERE key = 'binary_version'), ''), \
            COALESCE((SELECT value FROM artifact_metadata WHERE key = 'parser_inventory_fingerprint'), ''), \
            COALESCE((SELECT value FROM artifact_metadata WHERE key = 'capability_snapshot_fingerprint'), '')",
        [],
        |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
    )
}

fn stored_artifact_id(tx: &Transaction<'_>) -> rusqlite::Result<Option<String>> {
    tx.query_row(
        "SELECT value FROM artifact_metadata WHERE key = 'artifact_id'",
        [],
        |row| row.get(0),
    )
    .optional()
}

fn verify_artifact_write_preconditions(
    tx: &Transaction<'_>,
    expected: &ProducerGeneration,
    target: &ProducerGeneration,
    expected_artifact_id: &str,
    allow_generation_change: bool,
) -> ArtifactWriteResult<()> {
    let found = stored_artifact_id(tx)?;
    if found.as_deref() != Some(expected_artifact_id) {
        return Err(ArtifactWriteError::ArtifactIdentityChanged {
            expected: expected_artifact_id.to_string(),
            found,
        });
    }
    if (!allow_generation_change && expected != target)
        || stored_producer_generation(tx)? != *expected
    {
        return Err(ArtifactWriteError::ProducerGenerationChanged);
    }
    Ok(())
}

fn write_metadata(tx: &Transaction<'_>, metadata: &ArtifactMetadata) -> rusqlite::Result<()> {
    let mut statement = tx.prepare(
        "INSERT INTO artifact_metadata (key, value) VALUES (?1, ?2) \
         ON CONFLICT(key) DO UPDATE SET value = excluded.value",
    )?;

    for (key, value) in metadata.rows() {
        statement.execute(params![key, value])?;
    }

    Ok(())
}

/// Establish the staged `index_level` inside the write transaction. The level was decided before
/// this transaction began — possibly before the artifact existed — so a concurrent scan may have
/// committed a different level since. The key is written once and never updated: a mismatch aborts
/// the whole write rather than stamping one level over rows planned under another.
fn establish_staged_index_level(
    tx: &Transaction<'_>,
    staged: Option<&str>,
) -> ArtifactWriteResult<()> {
    let Some(staged) = staged else {
        return Ok(());
    };
    match crate::metadata::read_index_level(tx)? {
        Some(recorded) if recorded == staged => Ok(()),
        Some(recorded) => Err(ArtifactWriteError::IndexLevelConflict {
            recorded,
            staged: staged.to_string(),
        }),
        None => Ok(crate::metadata::write_index_level(tx, staged)?),
    }
}

fn load_existing_file(tx: &Transaction<'_>, path: &str) -> rusqlite::Result<Option<ExistingFile>> {
    let mut stmt = tx.prepare_cached("SELECT file_id, content_hash FROM files WHERE path = ?1")?;
    stmt.query_row([path], |row| {
        Ok(ExistingFile {
            file_id: row.get(0)?,
            path: path.to_string(),
            content_hash: row.get(1)?,
        })
    })
    .optional()
}

fn load_existing_files(tx: &Transaction<'_>) -> rusqlite::Result<Vec<ExistingFile>> {
    let mut statement = tx.prepare_cached("SELECT file_id, path, content_hash FROM files")?;
    statement
        .query_map([], |row| {
            Ok(ExistingFile {
                file_id: row.get(0)?,
                path: row.get(1)?,
                content_hash: row.get(2)?,
            })
        })?
        .collect()
}

fn path_is_preserved_missing(path: &str, preserved_missing_paths: &[String]) -> bool {
    preserved_missing_paths.iter().any(|prefix| {
        prefix == "."
            || prefix.is_empty()
            || path == prefix
            || path
                .strip_prefix(prefix)
                .is_some_and(|suffix| suffix.starts_with('/'))
    })
}

fn current_revision_id(tx: &Transaction<'_>) -> rusqlite::Result<Option<i64>> {
    tx.query_row(
        "SELECT MAX(revision_id) FROM extraction_revisions",
        [],
        |row| row.get(0),
    )
}

fn insert_revision(
    tx: &Transaction<'_>,
    parent_revision_id: Option<i64>,
    revision: &RevisionInput,
) -> rusqlite::Result<i64> {
    tx.execute(
        "INSERT INTO extraction_revisions
         (parent_revision_id, operation, mode, started_at, completed_at, binary_version,
          extract_contract_version, sqlite_schema_version, input_root, counts_json)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, '{}')",
        params![
            parent_revision_id,
            revision.operation.as_str(),
            revision.mode.map(|mode| mode.as_str()),
            revision.started_at,
            revision.completed_at,
            revision.binary_version,
            EXTRACT_CONTRACT_VERSION,
            SQLITE_SCHEMA_VERSION,
            revision.input_root,
        ],
    )?;
    Ok(tx.last_insert_rowid())
}

fn finalize_revision_counts(
    tx: &Transaction<'_>,
    revision_id: i64,
    row_counts: &RowCounts,
    capability_rows_written: &RowDomainCounts,
) -> rusqlite::Result<()> {
    let revision_counts = revision_counts_with_capabilities(row_counts, capability_rows_written);
    update_revision_counts(tx, revision_id, &revision_counts)
}

fn update_revision_counts(
    tx: &Transaction<'_>,
    revision_id: i64,
    row_counts: &RowDomainCounts,
) -> rusqlite::Result<()> {
    let counts_json = serde_json::to_string(row_counts)
        .map_err(|source| rusqlite::Error::ToSqlConversionFailure(Box::new(source)))?;
    tx.execute(
        "UPDATE extraction_revisions SET counts_json = ?1 WHERE revision_id = ?2",
        params![counts_json, revision_id],
    )?;
    Ok(())
}

fn checkpoint_wal(connection: &Connection) -> rusqlite::Result<()> {
    connection.execute_batch("PRAGMA wal_checkpoint(TRUNCATE)")?;
    Ok(())
}

/// A true first build: no `files` rows AND no `extraction_revisions` history.
/// An artifact whose files were all deleted by a later scan is still a live,
/// served artifact — bulk-loading it would swap the durable journal out from
/// under real data, so files-empty alone is not enough.
fn artifact_is_unwritten(connection: &Connection) -> rusqlite::Result<bool> {
    let has_history: bool = connection.query_row(
        "SELECT EXISTS (SELECT 1 FROM files) OR EXISTS (SELECT 1 FROM extraction_revisions)",
        [],
        |row| row.get(0),
    )?;
    Ok(!has_history)
}

/// Trades durability for throughput while filling an EMPTY on-disk artifact.
///
/// Safe only because there is nothing to lose: the artifact holds no rows, and
/// code-kb consumes fresh builds under promote-not-merge, so a torn `.rebuild` is
/// discarded rather than served. `MEMORY` (not `OFF`) keeps the rollback journal
/// working, so an error inside the write still rolls back cleanly to the empty
/// artifact — only a process death mid-write leaves a torn file. On a fresh
/// artifact that journal stays tiny: every page the write touches is new, and
/// SQLite journals only pages that existed before the transaction.
///
/// The win is avoiding the WAL: a WAL-mode bulk load writes the whole artifact
/// to the WAL and then copies all of it back into the database at checkpoint.
fn begin_bulk_load(connection: &Connection) -> rusqlite::Result<()> {
    connection.pragma_update(None, "locking_mode", "EXCLUSIVE")?;
    connection.pragma_update(None, "journal_mode", "MEMORY")?;
    connection.pragma_update(None, "synchronous", "OFF")?;
    // Enforcement is restored before the write is allowed to commit, by a whole-database
    // `foreign_key_check` — see `verify_foreign_keys`. Turning it off for the insert passes is
    // what lets every secondary index stay deferred: SQLite settles a DEFERRED foreign key from
    // the parent side too, searching each referencing child table on every parent-row INSERT, and
    // with the indexes dropped each of those searches is a full table scan. `symbols` is its own
    // child through `parent_symbol_id`, so that scan ran over the table being filled.
    //
    // Safe only on this path: the bulk-load gate guarantees a fresh artifact, so no row is ever
    // deleted or rewritten during the write and no ON DELETE CASCADE / SET NULL action is owed.
    connection.pragma_update(None, "foreign_keys", "OFF")?;
    Ok(())
}

/// Builds secondary indexes and triggers at the end of a bulk load.
///
/// Switches to `temp_store = FILE` and `PRAGMA threads` strictly for the
/// `CREATE INDEX` batch so statement journals during row inserts remain in
/// `MEMORY`. With `temp_store = FILE`, SQLite sizes each sorter PMA from
/// `cache_size` (capped at `SQLITE_MAX_PMASZ`). Capping `cache_size` to 16 MiB
/// during `CREATE INDEX` flushes dirty table pages early into the OS page cache
/// and lets worker threads sort multiple PMAs in parallel.
///
/// If file-backed sorting fails while the transaction is still active (e.g., a
/// long Windows `TMP` path, read-only temp dir, or full `/tmp`), this drops any
/// partial indexes inside the transaction and retries under `temp_store = MEMORY`.
/// If SQLite already rolled back the transaction (`tx.is_autocommit()`), the
/// original error is returned immediately so no DDL runs in autocommit mode.
fn build_bulk_load_indexes(tx: &Transaction<'_>) -> rusqlite::Result<()> {
    const INDEX_BUILD_CACHE_KIB: i64 = -16_384;
    let bulk_cache = crate::memory::bulk_cache_size_kib();
    let using_file_temp_store = enable_parallel_file_temp_store_if_available(tx)?;
    if using_file_temp_store && bulk_cache < INDEX_BUILD_CACHE_KIB {
        tx.pragma_update(None, "cache_size", INDEX_BUILD_CACHE_KIB)?;
    }
    if let Err(err) = create_secondary_indexes(tx) {
        if !using_file_temp_store || tx.is_autocommit() {
            return Err(err);
        }
        let _ = drop_secondary_indexes(tx);
        tx.pragma_update(None, "threads", 0)?;
        tx.pragma_update(None, "temp_store", "MEMORY")?;
        tx.pragma_update(None, "cache_size", bulk_cache)?;
        create_secondary_indexes(tx)?;
    } else if using_file_temp_store {
        tx.pragma_update(None, "threads", 0)?;
        tx.pragma_update(None, "temp_store", "MEMORY")?;
        tx.pragma_update(None, "cache_size", bulk_cache)?;
    }
    create_bulk_load_triggers(tx)?;
    Ok(())
}

/// Validates the foreign keys on a fresh bulk load that are not already
/// guaranteed by construction in `rows.rs`.
///
/// On a fresh artifact (`bulk_load == true`), `rows.rs` inserts every `files`,
/// `symbols`, `reference_sites`, `identifiers`, `type_argument_usages`, and
/// `extraction_revisions` parent row before or alongside its children and
/// filters/nulls every `file_id`, `symbol_id`, `containing_symbol_id`,
/// `parent_symbol_id`, `from_symbol_id`, `to_symbol_id`, `caller_scope_symbol_id`,
/// `reference_site_id`, `identifier_id`, and `usage_id` against the owning
/// file's inserted parent sets. Only three small tables carry FKs not checked
/// in-memory (`type_arguments.parent_type_argument_id`,
/// `language_capability_fixtures.language`, `language_capability_gaps.language`).
/// Checking those explicitly avoids ~12M redundant B-tree lookups across the
/// multi-million-row child tables while preserving exact FK violation errors.
fn verify_foreign_keys(tx: &Transaction<'_>) -> ArtifactWriteResult<()> {
    for table in [
        "type_arguments",
        "language_capability_fixtures",
        "language_capability_gaps",
    ] {
        let sql = format!("PRAGMA foreign_key_check({table})");
        let mut statement = tx.prepare(&sql)?;
        let mut rows = statement.query([])?;
        if let Some(row) = rows.next()? {
            return Err(ArtifactWriteError::ForeignKeyViolation {
                table: row.get::<_, Option<String>>(0)?.unwrap_or_default(),
                parent: row.get::<_, Option<String>>(2)?.unwrap_or_default(),
            });
        }
    }
    Ok(())
}

/// Restores the durable settings `open_path` established, so a bulk-loaded
/// artifact is indistinguishable from one the incremental path wrote.
fn end_bulk_load(connection: &Connection) -> rusqlite::Result<()> {
    connection.pragma_update(None, "threads", 0)?;
    connection.pragma_update(None, "temp_store", "MEMORY")?;
    connection.pragma_update(None, "cache_size", crate::memory::bulk_cache_size_kib())?;
    connection.pragma_update(None, "foreign_keys", "ON")?;
    connection.pragma_update(None, "synchronous", "NORMAL")?;
    connection.pragma_update(None, "locking_mode", "NORMAL")?;
    connection.pragma_update(None, "journal_mode", "WAL")?;
    // SQLite releases an EXCLUSIVE lock only on the next read/write access after
    // switching locking_mode back to NORMAL.
    connection.query_row("SELECT 1 FROM sqlite_master LIMIT 1", [], |_| Ok(()))?;
    Ok(())
}

/// Leaves a committed artifact with an empty WAL and the durable journal.
///
/// A bulk load wrote straight into the database file, so there is no WAL to
/// checkpoint — and asking for one right after re-entering WAL mode fails with
/// `SQLITE_LOCKED` because the mode change has not yet initialized a WAL to
/// truncate.
fn finish_journal(connection: &Connection, bulk_load: bool) -> rusqlite::Result<()> {
    if bulk_load {
        end_bulk_load(connection)
    } else {
        checkpoint_wal(connection)
    }
}

fn revision_counts_with_capabilities(
    row_counts: &RowCounts,
    capability_rows_written: &RowDomainCounts,
) -> RowDomainCounts {
    let mut counts = RowDomainCounts::from(row_counts);
    counts.add_counts(capability_rows_written);
    counts
}

fn ensure_data_loss_guard(tx: &Transaction<'_>, file: &ArtifactFile) -> ArtifactWriteResult<()> {
    if file.status != FileStatus::FailedPreserved {
        return Ok(());
    }

    let existing_symbols: i64 = tx.query_row(
        "SELECT COUNT(*) FROM symbols WHERE path = ?1",
        [file.path.as_str()],
        |row| row.get(0),
    )?;
    if existing_symbols == 0 {
        return Ok(());
    }

    Err(ArtifactWriteError::DataLossGuard {
        path: file.path.clone(),
        existing_symbols,
        reason: "parser/read failure evidence".to_string(),
    })
}

fn delete_file_rows(tx: &Transaction<'_>, file_id: &str, path: &str) -> rusqlite::Result<()> {
    // Delete leaf child tables before `symbols` / `files` so `ON DELETE SET NULL`
    // cascades from `symbols` don't rewrite child indexes right before those rows are deleted.
    let target_file_ids: Vec<String> = {
        let mut stmt =
            tx.prepare_cached("SELECT file_id FROM files WHERE file_id = ?1 OR path = ?2")?;
        stmt.query_map(params![file_id, path], |row| row.get(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?
    };
    for fid in &target_file_ids {
        for sql in [
            "DELETE FROM type_argument_usages WHERE file_id = ?1",
            "DELETE FROM identifiers WHERE file_id = ?1",
            "DELETE FROM relationships WHERE file_id = ?1",
            "DELETE FROM pending_relationships WHERE file_id = ?1",
            "DELETE FROM reference_sites WHERE file_id = ?1",
            "DELETE FROM literals WHERE file_id = ?1",
            "DELETE FROM source_regions WHERE file_id = ?1",
            "DELETE FROM structural_facts WHERE file_id = ?1",
            "DELETE FROM complexity_metrics WHERE file_id = ?1",
            "DELETE FROM parse_diagnostics WHERE file_id = ?1",
            "DELETE FROM file_row_counts WHERE file_id = ?1",
            "DELETE FROM files WHERE file_id = ?1",
        ] {
            let mut stmt = tx.prepare_cached(sql)?;
            stmt.execute([fid.as_str()])?;
        }
    }
    Ok(())
}

fn insert_revision_file_change(
    tx: &Transaction<'_>,
    revision_id: i64,
    file_id: &str,
    path: &str,
    change_kind: RevisionChangeKind,
) -> rusqlite::Result<i64> {
    let mut stmt = tx.prepare_cached(
        "INSERT INTO revision_file_changes (revision_id, file_id, path, change_kind)
         VALUES (?1, ?2, ?3, ?4)",
    )?;
    rows::insert_revision_file_change_row(&mut stmt, revision_id, file_id, path, change_kind)
}

fn file_change_kind(file: &ArtifactFile, existing: Option<&ExistingFile>) -> RevisionChangeKind {
    match file.status {
        FileStatus::Unsupported => RevisionChangeKind::Unsupported,
        FileStatus::Indexed | FileStatus::FailedPreserved => {
            if existing.is_some() {
                RevisionChangeKind::Updated
            } else {
                RevisionChangeKind::Inserted
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{
        ArtifactIdentifier, ArtifactPendingRelationship, ArtifactSymbol, ArtifactTypeFact,
    };

    #[test]
    fn scan_prepares_batch_statement_sets_once_per_transaction() {
        rows::writer_prepare_metrics::reset();
        let mut writer = ArtifactWriter::open_in_memory(test_metadata()).unwrap();
        let files = (0..5).map(test_file_with_child_rows).collect::<Vec<_>>();

        let result = writer.write_scan(test_revision(), &files).unwrap();

        assert_eq!(result.transactions_committed, 1);
        assert_eq!(result.rows_written.files, 5);
        assert_eq!(result.rows_written.symbols, 15);
        assert_eq!(result.rows_written.reference_sites, 15);
        assert_eq!(result.rows_written.identifiers, 10);
        assert_eq!(result.rows_written.pending_relationships, 5);
        assert_eq!(result.rows_written.type_facts, 5);
        assert_eq!(
            rows::writer_prepare_metrics::file_row_inserter_prepares(),
            1
        );
        assert_eq!(
            rows::writer_prepare_metrics::child_row_inserter_prepares(),
            1
        );
    }

    fn test_metadata() -> ArtifactMetadata {
        ArtifactMetadata {
            artifact_id: "artifact-writer-test".to_string(),
            root_path: "/repo".to_string(),
            binary_version: "julie-extract 0.1.0".to_string(),
            hash_algorithm: "blake3".to_string(),
            parser_inventory_fingerprint: "sha256:parser".to_string(),
            capability_snapshot_fingerprint: "sha256:cap".to_string(),
            created_at: "2026-05-31T19:20:00Z".to_string(),
            updated_at: "2026-05-31T19:20:00Z".to_string(),
        }
    }

    fn test_revision() -> RevisionInput {
        RevisionInput {
            operation: WriteOperation::Scan,
            mode: Some(WriteMode::Incremental),
            started_at: "2026-05-31T19:20:00Z".to_string(),
            completed_at: "2026-05-31T19:20:01Z".to_string(),
            binary_version: "julie-extract 0.1.0".to_string(),
            input_root: Some("/repo".to_string()),
        }
    }

    fn test_file_with_child_rows(index: usize) -> ArtifactFile {
        let mut file = test_file_with_symbols(index, 3);
        file.identifiers = (0..2)
            .map(|identifier_index| ArtifactIdentifier {
                identifier_id: format!("file-{index}-identifier-{identifier_index}"),
                reference_site_id: format!("file-{index}-identifier-site-{identifier_index}"),
                name: format!("identifier_{index}_{identifier_index}"),
                containing_symbol_id: Some(format!("file-{index}-symbol-0")),
                start_line: (identifier_index + 1) as i64,
                end_line: (identifier_index + 1) as i64,
                start_byte: (identifier_index * 8) as i64,
                end_byte: (identifier_index * 8 + 4) as i64,
                ..ArtifactIdentifier::default()
            })
            .collect();
        file.pending_relationships = vec![ArtifactPendingRelationship {
            pending_relationship_id: format!("file-{index}-pending"),
            reference_site_id: format!("file-{index}-pending-site"),
            from_symbol_id: format!("file-{index}-symbol-0"),
            caller_scope_symbol_id: Some(format!("file-{index}-symbol-0")),
            target_display_name: "externalTarget".to_string(),
            target_terminal_name: "externalTarget".to_string(),
            start_line: 1,
            ..ArtifactPendingRelationship::default()
        }];
        file.type_facts = vec![ArtifactTypeFact {
            type_fact_id: format!("file-{index}-type"),
            symbol_id: format!("file-{index}-symbol-0"),
            resolved_type: "Type".to_string(),
            generic_params_json: None,
            constraints_json: None,
            is_inferred: true,
            metadata_json: None,
        }];
        file
    }

    fn test_file_with_symbols(index: usize, symbol_count: usize) -> ArtifactFile {
        ArtifactFile {
            file_id: format!("file-{index}"),
            path: format!("src/file_{index}.rs"),
            language: "rust".to_string(),
            content_hash: format!("hash-{index}"),
            content_bytes: 64,
            line_count: Some(6),
            indexed_at: "2026-05-31T19:20:00Z".to_string(),
            status: FileStatus::Indexed,
            metadata_json: None,
            symbols: (0..symbol_count)
                .map(|symbol_index| ArtifactSymbol {
                    symbol_id: format!("file-{index}-symbol-{symbol_index}"),
                    name: format!("symbol_{index}_{symbol_index}"),
                    kind: "function".to_string(),
                    start_line: (symbol_index + 1) as i64,
                    end_line: (symbol_index + 1) as i64,
                    start_byte: (symbol_index * 8) as i64,
                    end_byte: (symbol_index * 8 + 4) as i64,
                    ..ArtifactSymbol::default()
                })
                .collect(),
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
}
