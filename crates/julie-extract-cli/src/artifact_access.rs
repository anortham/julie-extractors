use std::collections::{BTreeMap, HashMap};
use std::path::Path;

use julie_extract_artifact::metadata::{
    ArtifactMetadata, KEY_INDEX_LEVEL, REQUIRED_METADATA_KEYS, RebindMetadata, apply_rebind,
    read_metadata,
};
use julie_extract_artifact::reports::{
    ArtifactReport, ReportCode, ReportCounts, ReportDiagnostic, ReportFileRows, RowDomainCounts,
};
use julie_extract_artifact::schema::{EXTRACT_CONTRACT_VERSION, SQLITE_SCHEMA_VERSION};
use rusqlite::{Connection, OpenFlags, params};
use serde_json::json;

use crate::capability_snapshot::current_capability_fingerprints;
use crate::paths::recorded_path_matches;
use crate::reports::{CommandError, command_error, diagnostic, display_path};

/// Whether the caller opens the artifact to read it or to write into it.
///
/// A write into an artifact older than this binary's schema is unsafe no matter
/// what the caller asked for: `CREATE TABLE IF NOT EXISTS` leaves the older DDL
/// in place while the writer upserts `sqlite_schema_version` to the current
/// value, so the artifact ends up stamped new with an old shape and columns the
/// current code never writes again. Reads of an older artifact are merely
/// degraded, which is why `--strict-schema` still governs them.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum ArtifactAccess {
    Read,
    Write,
    Force,
}

pub(crate) struct OpenArtifact {
    pub(crate) connection: Connection,
    pub(crate) report: ArtifactReport,
    pub(crate) write_metadata: ArtifactMetadata,
    /// The recorded `index_level` metadata value, `"full"` when absent.
    pub(crate) index_level: String,
    /// Whether any extraction revision has committed. An artifact with no
    /// history has not fixed its level yet — a scan may still choose one.
    pub(crate) has_extraction_history: bool,
}

pub(crate) struct OpenInfoArtifact {
    connection: Connection,
    pub(crate) report: ArtifactReport,
    pub(crate) warnings: Vec<ReportDiagnostic>,
}

pub(crate) struct ExistingArtifact {
    pub(crate) connection: Connection,
    pub(crate) report: ArtifactReport,
    pub(crate) write_metadata: ArtifactMetadata,
    /// The recorded `index_level` metadata value, `"full"` when absent.
    pub(crate) index_level: String,
    /// Content hash recorded for the target file when queried by single-file `update`.
    pub(crate) existing_file_hash: Option<String>,
}

#[derive(Debug, Clone)]
pub(crate) struct ExistingFileEntry {
    pub(crate) content_hash: String,
    pub(crate) language: String,
    pub(crate) status: String,
}

/// Upper bound for memory-mapped I/O on read-only artifact connections. SQLite
/// only maps up to the file size, so a large cap is lazy virtual address space
/// and never allocates the full amount resident. The GLM review flagged the
/// absence of `mmap_size` on reader paths; this bounds scan I/O for
/// large artifacts without changing the writer.
const READER_MMAP_SIZE_BYTES: i64 = 1024 * 1024 * 1024;

fn apply_reader_pragmas(connection: &Connection, db_path: &Path) -> Result<(), CommandError> {
    connection
        .pragma_update(None, "mmap_size", READER_MMAP_SIZE_BYTES)
        .map_err(|error| {
            command_error(
                1,
                ReportCode::DbOpenFailed,
                format!("could not apply reader mmap_size pragma: {error}"),
                Some(display_path(db_path)),
                None,
                false,
                json!({}),
            )
        })?;
    Ok(())
}

pub(crate) fn artifact_report_from_connection(
    db: &Path,
    connection: &Connection,
) -> Result<ArtifactReport, CommandError> {
    let metadata = read_metadata(connection).map_err(|error| {
        command_error(
            3,
            ReportCode::SchemaIncompatible,
            format!("artifact metadata could not be read: {error}"),
            Some(display_path(db)),
            None,
            false,
            json!({}),
        )
    })?;
    artifact_report(db, &metadata)
}

pub(crate) fn open_artifact(
    db_path: &Path,
    strict_schema: bool,
    access: ArtifactAccess,
) -> Result<OpenArtifact, CommandError> {
    // For write-capable operations (`scan`, `update`, `force`), prefer a
    // read-write handle (falling back to read-only if the file is OS-protected)
    // so that closing the handle on a zero-write `NoChange` path lets SQLite's
    // `sqlite3WalClose` unlink any empty `-wal`/`-shm` sidecars cleanly.
    let connection = match access {
        ArtifactAccess::Write | ArtifactAccess::Force => {
            Connection::open_with_flags(db_path, OpenFlags::SQLITE_OPEN_READ_WRITE)
                .or_else(|_| Connection::open_with_flags(db_path, OpenFlags::SQLITE_OPEN_READ_ONLY))
        }
        ArtifactAccess::Read => {
            Connection::open_with_flags(db_path, OpenFlags::SQLITE_OPEN_READ_ONLY)
        }
    }
    .map_err(|error| {
        command_error(
            1,
            ReportCode::DbOpenFailed,
            format!("could not open SQLite artifact: {error}"),
            Some(display_path(db_path)),
            None,
            true,
            json!({}),
        )
    })?;
    apply_reader_pragmas(&connection, db_path)?;
    let metadata = read_metadata(&connection).map_err(|error| {
        command_error(
            3,
            ReportCode::SchemaIncompatible,
            format!("artifact metadata could not be read: {error}"),
            Some(display_path(db_path)),
            None,
            false,
            json!({}),
        )
    })?;
    check_versions(&metadata, strict_schema, access)?;
    let write_metadata = artifact_metadata_from_rows(&metadata)?;
    if access == ArtifactAccess::Write {
        check_producer_generation(&write_metadata, db_path)?;
    }
    let report = artifact_report(db_path, &metadata)?;
    let index_level = report.index_level.clone();
    let has_extraction_history = connection
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM extraction_revisions)",
            [],
            |row| row.get::<_, bool>(0),
        )
        .map_err(|error| {
            command_error(
                3,
                ReportCode::SchemaIncompatible,
                format!("artifact extraction history could not be read: {error}"),
                Some(display_path(db_path)),
                None,
                false,
                json!({}),
            )
        })?;
    Ok(OpenArtifact {
        connection,
        report,
        write_metadata,
        index_level,
        has_extraction_history,
    })
}

pub(crate) fn open_artifact_for_info(
    db_path: &Path,
    strict_schema: bool,
) -> Result<OpenInfoArtifact, CommandError> {
    let connection = Connection::open_with_flags(db_path, OpenFlags::SQLITE_OPEN_READ_ONLY)
        .map_err(|error| {
            command_error(
                1,
                ReportCode::DbOpenFailed,
                format!("could not open SQLite artifact: {error}"),
                Some(display_path(db_path)),
                None,
                true,
                json!({}),
            )
        })?;
    apply_reader_pragmas(&connection, db_path)?;
    // The connection owns one read snapshot until the info report is complete.
    connection
        .execute_batch("BEGIN DEFERRED")
        .map_err(|error| {
            command_error(
                1,
                ReportCode::DbOpenFailed,
                format!("could not start artifact read: {error}"),
                Some(display_path(db_path)),
                None,
                true,
                json!({}),
            )
        })?;
    let metadata = read_metadata(&connection).map_err(|error| {
        command_error(
            3,
            ReportCode::SchemaIncompatible,
            format!("artifact metadata could not be read: {error}"),
            Some(display_path(db_path)),
            None,
            false,
            json!({}),
        )
    })?;
    check_versions(&metadata, strict_schema, ArtifactAccess::Read)?;
    let report = artifact_report(db_path, &metadata)?;
    let warnings = missing_metadata_warnings(&metadata);
    Ok(OpenInfoArtifact {
        connection,
        report,
        warnings,
    })
}

pub(crate) fn load_existing_content_hashes(
    connection: &Connection,
) -> Result<HashMap<String, ExistingFileEntry>, CommandError> {
    let mut statement = connection
        .prepare("SELECT path, content_hash, language, status FROM files")
        .map_err(|error| {
            command_error(
                3,
                ReportCode::SchemaIncompatible,
                format!("existing file hashes could not be prepared: {error}"),
                None,
                None,
                false,
                json!({}),
            )
        })?;
    let rows = statement
        .query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                ExistingFileEntry {
                    content_hash: row.get::<_, String>(1)?,
                    language: row.get::<_, String>(2)?,
                    status: row.get::<_, String>(3)?,
                },
            ))
        })
        .map_err(|error| {
            command_error(
                3,
                ReportCode::SchemaIncompatible,
                format!("existing file hashes could not be read: {error}"),
                None,
                None,
                false,
                json!({}),
            )
        })?;

    let mut hashes = HashMap::new();
    for row in rows {
        let (path, entry) = row.map_err(|error| {
            command_error(
                3,
                ReportCode::SchemaIncompatible,
                format!("existing file hash row could not be read: {error}"),
                None,
                None,
                false,
                json!({}),
            )
        })?;
        hashes.insert(path, entry);
    }
    Ok(hashes)
}

pub(crate) fn existing_artifact_for_root(
    db_path: &Path,
    strict_schema: bool,
    root: &Path,
) -> Result<Option<ExistingArtifact>, CommandError> {
    existing_artifact_for_root_and_path(db_path, strict_schema, root, None)
}

pub(crate) fn existing_artifact_for_root_file(
    db_path: &Path,
    strict_schema: bool,
    root: &Path,
    root_relative_path: &str,
) -> Result<Option<ExistingArtifact>, CommandError> {
    existing_artifact_for_root_and_path(db_path, strict_schema, root, Some(root_relative_path))
}

fn existing_artifact_for_root_and_path(
    db_path: &Path,
    strict_schema: bool,
    root: &Path,
    root_relative_path: Option<&str>,
) -> Result<Option<ExistingArtifact>, CommandError> {
    if !db_path.exists() {
        return Ok(None);
    }

    let artifact = open_artifact(db_path, strict_schema, ArtifactAccess::Write)?;
    if !recorded_path_matches(&artifact.report.root_path, root) {
        return Err(command_error(
            3,
            ReportCode::RootMismatch,
            "artifact root does not match requested root",
            Some(display_path(db_path)),
            None,
            false,
            json!({
                "artifact_root": artifact.report.root_path,
                "requested_root": display_path(root),
            }),
        ));
    }

    let existing_file_hash = root_relative_path.and_then(|path| {
        artifact
            .connection
            .query_row(
                "SELECT content_hash FROM files WHERE path = ?1 AND status = 'indexed'",
                params![path],
                |row| row.get::<_, String>(0),
            )
            .ok()
    });

    Ok(Some(ExistingArtifact {
        connection: artifact.connection,
        report: artifact.report,
        write_metadata: artifact.write_metadata,
        index_level: artifact.index_level,
        existing_file_hash,
    }))
}

pub(crate) fn open_artifact_for_root(
    db_path: &Path,
    strict_schema: bool,
    root: &Path,
) -> Result<OpenArtifact, CommandError> {
    let artifact = open_artifact(db_path, strict_schema, ArtifactAccess::Write)?;
    if !recorded_path_matches(&artifact.report.root_path, root) {
        return Err(command_error(
            3,
            ReportCode::RootMismatch,
            "artifact root does not match requested root",
            Some(display_path(db_path)),
            None,
            false,
            json!({
                "artifact_root": artifact.report.root_path,
                "requested_root": display_path(root),
            }),
        ));
    }
    Ok(artifact)
}

/// Open an artifact for `rebind`: the version gate every other verb runs, plus
/// the two refusals a retarget needs, and deliberately NOT the `RootMismatch`
/// gate — pointing the artifact at a different root is what the verb is for.
///
/// The capability-fingerprint gate runs BEFORE the committed-revision gate: an
/// artifact built by a different extractor is the more fundamental refusal, and
/// a shell that fails both should name that reason rather than the emptier one.
pub(crate) fn open_artifact_for_rebind(
    db_path: &Path,
    strict_schema: bool,
) -> Result<OpenArtifact, CommandError> {
    let artifact = open_artifact(db_path, strict_schema, ArtifactAccess::Write)?;
    if latest_revision_id(&artifact.connection).is_none() {
        return Err(command_error(
            3,
            ReportCode::NoCommittedRevision,
            "artifact carries no committed extraction revision",
            Some(display_path(db_path)),
            None,
            true,
            json!({"action": "julie-extract scan"}),
        ));
    }
    Ok(artifact)
}

/// Commit a rebind's metadata retarget in ONE transaction.
///
/// Atomicity is the whole point: an interrupted rebind must leave the artifact
/// either fully retargeted or metadata-identical, never half-renamed with a
/// stale identity.
///
/// The transaction re-verifies the identity the caller validated, because
/// validation ran on a separate inspection connection that is already closed. Under the
/// staging protocol nothing can interleave between the two phases; a direct CLI
/// caller racing a scan, a second rebind, or a path replacement can, and this
/// write would then clobber the newer state and stamp `rebound_from_*`
/// provenance naming an identity the artifact no longer carried.
///
/// The connection opens READ_WRITE without `SQLITE_OPEN_CREATE` for the same
/// reason: an artifact that vanished between the phases must fail as
/// `db_open_failed`, not be re-created as an empty database carrying six
/// metadata rows and nothing else.
pub(crate) fn write_rebind(
    db_path: &Path,
    rebind: &RebindMetadata<'_>,
) -> Result<(), CommandError> {
    let write_failed = |error: rusqlite::Error| {
        command_error(
            1,
            ReportCode::DbWriteFailed,
            format!("artifact rebind write failed: {error}"),
            Some(display_path(db_path)),
            None,
            true,
            json!({}),
        )
    };

    let connection = Connection::open_with_flags(db_path, OpenFlags::SQLITE_OPEN_READ_WRITE)
        .map_err(|error| {
            command_error(
                1,
                ReportCode::DbOpenFailed,
                format!("could not open SQLite artifact for rebind: {error}"),
                Some(display_path(db_path)),
                None,
                true,
                json!({}),
            )
        })?;
    let transaction = connection.unchecked_transaction().map_err(write_failed)?;
    check_validated_identity(&transaction, db_path, rebind)?;
    let metadata = read_metadata(&transaction).map_err(write_failed)?;
    check_versions(&metadata, false, ArtifactAccess::Write)?;
    check_producer_generation(&artifact_metadata_from_rows(&metadata)?, db_path)?;
    apply_rebind(&transaction, rebind).map_err(write_failed)?;
    transaction.commit().map_err(write_failed)
}

/// Refuse the write unless the artifact still records the identity `rebind`
/// was validated against. Returning without committing drops the transaction,
/// which rolls back.
fn check_validated_identity(
    connection: &Connection,
    db_path: &Path,
    rebind: &RebindMetadata<'_>,
) -> Result<(), CommandError> {
    let reread_failed = |key: &str, error: rusqlite::Error| {
        command_error(
            1,
            ReportCode::DbWriteFailed,
            format!("artifact {key} could not be re-read for the rebind write: {error}"),
            Some(display_path(db_path)),
            None,
            true,
            json!({}),
        )
    };
    let found_root_path = recorded_metadata_value(connection, "root_path")
        .map_err(|error| reread_failed("root_path", error))?;
    let found_artifact_id = recorded_metadata_value(connection, "artifact_id")
        .map_err(|error| reread_failed("artifact_id", error))?;

    if found_root_path.as_deref() == Some(rebind.previous_root)
        && found_artifact_id.as_deref() == Some(rebind.previous_artifact_id)
    {
        return Ok(());
    }

    Err(command_error(
        1,
        ReportCode::ArtifactChanged,
        "artifact changed while rebind was validating",
        Some(display_path(db_path)),
        None,
        true,
        json!({
            "expected_root_path": rebind.previous_root,
            "found_root_path": found_root_path,
            "expected_artifact_id": rebind.previous_artifact_id,
            "found_artifact_id": found_artifact_id,
        }),
    ))
}

fn recorded_metadata_value(connection: &Connection, key: &str) -> rusqlite::Result<Option<String>> {
    connection
        .query_row(
            "SELECT value FROM artifact_metadata WHERE key = ?1",
            params![key],
            |row| row.get::<_, String>(0),
        )
        .map(Some)
        .or_else(|error| match error {
            rusqlite::Error::QueryReturnedNoRows => Ok(None),
            other => Err(other),
        })
}

fn check_versions(
    metadata: &BTreeMap<String, String>,
    strict_schema: bool,
    access: ArtifactAccess,
) -> Result<(), CommandError> {
    let sqlite_schema_version = metadata_i64(metadata, "sqlite_schema_version")?;
    let schema_version = metadata_i64(metadata, "schema_version")?;
    let extract_contract_version = metadata_i64(metadata, "extract_contract_version")?;

    if sqlite_schema_version > SQLITE_SCHEMA_VERSION || schema_version > SQLITE_SCHEMA_VERSION {
        return Err(command_error(
            3,
            ReportCode::SchemaIncompatible,
            "artifact schema version is newer than this binary supports",
            None,
            None,
            false,
            json!({
                "supported_sqlite_schema_version": SQLITE_SCHEMA_VERSION,
                "artifact_sqlite_schema_version": sqlite_schema_version,
                "artifact_schema_version": schema_version,
            }),
        ));
    }
    if (strict_schema || access != ArtifactAccess::Read)
        && (sqlite_schema_version != SQLITE_SCHEMA_VERSION
            || schema_version != SQLITE_SCHEMA_VERSION)
    {
        return Err(command_error(
            3,
            ReportCode::SchemaMigrationRequired,
            "artifact schema migration is required",
            None,
            None,
            true,
            json!({
                "required_sqlite_schema_version": SQLITE_SCHEMA_VERSION,
                "artifact_sqlite_schema_version": sqlite_schema_version,
                "artifact_schema_version": schema_version,
            }),
        ));
    }
    if extract_contract_version != EXTRACT_CONTRACT_VERSION {
        return Err(command_error(
            3,
            ReportCode::ContractIncompatible,
            "artifact extraction contract version is incompatible",
            None,
            None,
            false,
            json!({
                "supported_extract_contract_version": EXTRACT_CONTRACT_VERSION,
                "artifact_extract_contract_version": extract_contract_version,
            }),
        ));
    }
    Ok(())
}

pub(crate) fn producer_generation_matches(metadata: &ArtifactMetadata) -> bool {
    let (parser_inventory_fingerprint, capability_snapshot_fingerprint) =
        current_capability_fingerprints();
    metadata.binary_version == env!("CARGO_PKG_VERSION")
        && metadata.parser_inventory_fingerprint == parser_inventory_fingerprint
        && metadata.capability_snapshot_fingerprint == capability_snapshot_fingerprint
}

fn check_producer_generation(
    metadata: &ArtifactMetadata,
    db_path: &Path,
) -> Result<(), CommandError> {
    if producer_generation_matches(metadata) {
        return Ok(());
    }
    let (parser_inventory_fingerprint, capability_snapshot_fingerprint) =
        current_capability_fingerprints();
    Err(command_error(
        3,
        ReportCode::FingerprintMismatch,
        "artifact producer generation does not match this binary; rebuild with `julie-extract scan --force`",
        Some(display_path(db_path)),
        None,
        true,
        json!({
            "artifact_binary_version": metadata.binary_version,
            "expected_binary_version": env!("CARGO_PKG_VERSION"),
            "artifact_parser_inventory_fingerprint": metadata.parser_inventory_fingerprint,
            "expected_parser_inventory_fingerprint": parser_inventory_fingerprint,
            "artifact_capability_snapshot_fingerprint": metadata.capability_snapshot_fingerprint,
            "expected_capability_snapshot_fingerprint": capability_snapshot_fingerprint,
            "action": "julie-extract scan --force",
        }),
    ))
}

fn artifact_report(
    db_path: &Path,
    metadata: &BTreeMap<String, String>,
) -> Result<ArtifactReport, CommandError> {
    Ok(ArtifactReport {
        db_path: display_path(db_path),
        root_path: metadata_string(metadata, "root_path")?,
        artifact_id: metadata_string(metadata, "artifact_id")?,
        schema_version: metadata_i64(metadata, "schema_version")?,
        extract_contract_version: metadata_i64(metadata, "extract_contract_version")?,
        sqlite_schema_version: metadata_i64(metadata, "sqlite_schema_version")?,
        hash_algorithm: metadata_string(metadata, "hash_algorithm")?,
        parser_inventory_fingerprint: metadata_string(metadata, "parser_inventory_fingerprint")?,
        capability_snapshot_fingerprint: metadata_string(
            metadata,
            "capability_snapshot_fingerprint",
        )?,
        index_level: metadata
            .get(KEY_INDEX_LEVEL)
            .cloned()
            .unwrap_or_else(|| "full".to_string()),
    })
}

fn artifact_metadata_from_rows(
    metadata: &BTreeMap<String, String>,
) -> Result<ArtifactMetadata, CommandError> {
    Ok(ArtifactMetadata {
        artifact_id: metadata_string(metadata, "artifact_id")?,
        root_path: metadata_string(metadata, "root_path")?,
        binary_version: metadata_string(metadata, "binary_version")?,
        hash_algorithm: metadata_string(metadata, "hash_algorithm")?,
        parser_inventory_fingerprint: metadata_string(metadata, "parser_inventory_fingerprint")?,
        capability_snapshot_fingerprint: metadata_string(
            metadata,
            "capability_snapshot_fingerprint",
        )?,
        created_at: metadata_string(metadata, "created_at")?,
        updated_at: metadata_string(metadata, "updated_at")?,
    })
}

fn missing_metadata_warnings(metadata: &BTreeMap<String, String>) -> Vec<ReportDiagnostic> {
    REQUIRED_METADATA_KEYS
        .iter()
        .filter(|key| !metadata.contains_key(**key))
        .map(|key| {
            diagnostic(
                ReportCode::MetadataMissing,
                format!("artifact is missing metadata key {key}"),
                None,
                None,
                true,
                json!({"missing_key": key}),
            )
        })
        .collect()
}

fn metadata_string(
    metadata: &BTreeMap<String, String>,
    key: &'static str,
) -> Result<String, CommandError> {
    metadata.get(key).cloned().ok_or_else(|| {
        command_error(
            3,
            ReportCode::SchemaIncompatible,
            format!("artifact is missing metadata key {key}"),
            None,
            None,
            false,
            json!({"missing_key": key}),
        )
    })
}

fn metadata_i64(
    metadata: &BTreeMap<String, String>,
    key: &'static str,
) -> Result<i64, CommandError> {
    let value = metadata_string(metadata, key)?;
    value.parse::<i64>().map_err(|error| {
        command_error(
            3,
            ReportCode::SchemaIncompatible,
            format!("artifact metadata key {key} is not an integer: {error}"),
            None,
            None,
            false,
            json!({"key": key, "value": value}),
        )
    })
}

impl OpenInfoArtifact {
    pub(crate) fn read_counts(
        &self,
        json: bool,
    ) -> Result<(Option<i64>, ReportCounts), CommandError> {
        let latest_revision = self.read_domain(query_latest_revision_id(&self.connection))?;
        let totals = if json && has_file_row_counts_table(&self.connection) {
            // Prepare (without executing) every public fact table & attribution
            // query (~0.2 ms) so a corrupted v9 artifact missing a table or column
            // still fails with `schema_incompatible` instead of silently trusting
            // the materialized `file_row_counts` summary.
            for (sql, _) in ATTRIBUTION_COUNT_QUERIES {
                self.read_domain(self.connection.prepare(sql).map(|_| ()))?;
            }
            self.read_domain(query_table_totals_from_materialized(&self.connection))?
        } else {
            query_table_totals(|sql| {
                if json {
                    self.read_domain(self.connection.query_row(sql, [], |row| row.get(0)))
                } else {
                    self.read_domain(self.connection.prepare(sql).map(|_| 0))
                }
            })?
        };
        let mut counts = ReportCounts {
            totals,
            ..ReportCounts::default()
        };
        if json {
            counts.file_rows = self
                .read_domain(file_row_attribution(&self.connection, None))?
                .rows;
        }
        Ok((latest_revision, counts))
    }

    fn read_domain<T: Default>(&self, result: rusqlite::Result<T>) -> Result<T, CommandError> {
        if self.report.sqlite_schema_version < SQLITE_SCHEMA_VERSION
            || self.report.schema_version < SQLITE_SCHEMA_VERSION
        {
            return Ok(result.unwrap_or_default());
        }
        result.map_err(|error| {
            command_error(
                3,
                ReportCode::SchemaIncompatible,
                format!("artifact report could not be read: {error}"),
                Some(self.report.db_path.clone()),
                None,
                false,
                json!({}),
            )
        })
    }
}

pub(crate) fn table_totals(connection: &Connection, json: bool) -> RowDomainCounts {
    if !json {
        return RowDomainCounts::default();
    }
    if has_file_row_counts_table(connection) {
        return query_table_totals_from_materialized(connection).unwrap_or_default();
    }
    query_table_totals(|sql| {
        Ok(connection
            .query_row(sql, [], |row| row.get(0))
            .unwrap_or_default())
    })
    .unwrap_or_default()
}

fn has_file_row_counts_table(connection: &Connection) -> bool {
    connection
        .query_row(
            "SELECT EXISTS (SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'file_row_counts')",
            [],
            |row| row.get::<_, bool>(0),
        )
        .unwrap_or(false)
}

fn query_table_totals_from_materialized(
    connection: &Connection,
) -> rusqlite::Result<RowDomainCounts> {
    let count = |table: &str| -> rusqlite::Result<i64> {
        connection.query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |row| {
            row.get(0)
        })
    };
    let (
        symbols,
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
    ) = connection.query_row(
        "SELECT
            COALESCE(SUM(symbols), 0),
            COALESCE(SUM(symbol_annotations), 0),
            COALESCE(SUM(reference_sites), 0),
            COALESCE(SUM(identifiers), 0),
            COALESCE(SUM(relationships), 0),
            COALESCE(SUM(pending_relationships), 0),
            COALESCE(SUM(type_facts), 0),
            COALESCE(SUM(type_argument_usages), 0),
            COALESCE(SUM(type_arguments), 0),
            COALESCE(SUM(literals), 0),
            COALESCE(SUM(source_regions), 0),
            COALESCE(SUM(structural_facts), 0),
            COALESCE(SUM(complexity_metrics), 0),
            COALESCE(SUM(parse_diagnostics), 0)
         FROM file_row_counts",
        [],
        |row| {
            Ok((
                row.get(0)?,
                row.get(1)?,
                row.get(2)?,
                row.get(3)?,
                row.get(4)?,
                row.get(5)?,
                row.get(6)?,
                row.get(7)?,
                row.get(8)?,
                row.get(9)?,
                row.get(10)?,
                row.get(11)?,
                row.get(12)?,
                row.get(13)?,
            ))
        },
    )?;

    Ok(RowDomainCounts {
        artifact_metadata: count("artifact_metadata")?,
        parser_inventory: count("parser_inventory")?,
        language_capabilities: count("language_capabilities")?,
        language_capability_fixtures: count("language_capability_fixtures")?,
        language_capability_gaps: count("language_capability_gaps")?,
        extraction_revisions: count("extraction_revisions")?,
        revision_file_changes: count("revision_file_changes")?,
        files: count("files")?,
        symbols,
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
    })
}

fn query_table_totals(
    query: impl Fn(&str) -> Result<i64, CommandError>,
) -> Result<RowDomainCounts, CommandError> {
    let count = |table: &str| query(&format!("SELECT COUNT(*) FROM {table}"));
    Ok(RowDomainCounts {
        artifact_metadata: count("artifact_metadata")?,
        parser_inventory: count("parser_inventory")?,
        language_capabilities: count("language_capabilities")?,
        language_capability_fixtures: count("language_capability_fixtures")?,
        language_capability_gaps: count("language_capability_gaps")?,
        extraction_revisions: count("extraction_revisions")?,
        revision_file_changes: count("revision_file_changes")?,
        files: count("files")?,
        symbols: count("symbols")?,
        symbol_annotations: count("symbol_annotations")?,
        reference_sites: count("reference_sites")?,
        identifiers: count("identifiers")?,
        relationships: count("relationships")?,
        pending_relationships: count("pending_relationships")?,
        type_facts: count("type_facts")?,
        type_argument_usages: count("type_argument_usages")?,
        type_arguments: count("type_arguments")?,
        literals: count("literals")?,
        source_regions: count("source_regions")?,
        structural_facts: count("structural_facts")?,
        complexity_metrics: count("complexity_metrics")?,
        parse_diagnostics: count("parse_diagnostics")?,
    })
}

#[derive(Debug, Default)]
pub(crate) struct FileRowAttribution {
    pub(crate) rows: Vec<ReportFileRows>,
    pub(crate) truncated: bool,
}

#[derive(Debug)]
struct FileRowAccumulator {
    path: String,
    language: String,
    status: String,
    rows: RowDomainCounts,
}

type CountSetter = fn(&mut RowDomainCounts, i64);
type CountQuery = (&'static str, CountSetter);

pub(crate) const SCAN_REPORT_FILE_ROW_LIMIT: usize = 20;

/// Populates `file_row_attribution` for `scan` only when the output format is JSON.
///
/// Human / text mode reports ignore `file_rows` and `file_rows_truncated`, so running
/// the 14 `GROUP BY file_id` queries on text scans is skipped.
pub(crate) fn scan_file_row_attribution(connection: &Connection, json: bool) -> FileRowAttribution {
    if !json {
        return FileRowAttribution::default();
    }
    file_row_attribution(connection, Some(SCAN_REPORT_FILE_ROW_LIMIT)).unwrap_or_default()
}

#[cfg(test)]
pub(crate) static ATTRIBUTION_GROUP_BY_QUERY_COUNT: std::sync::atomic::AtomicUsize =
    std::sync::atomic::AtomicUsize::new(0);

#[cfg(test)]
pub(crate) static ATTRIBUTION_CALL_COUNT: std::sync::atomic::AtomicUsize =
    std::sync::atomic::AtomicUsize::new(0);

#[cfg(test)]
pub(crate) static SCAN_ATTRIBUTION_TEST_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

const SYMBOL_ANNOTATIONS_ATTRIBUTION_SQL: &str = "SELECT s.file_id, COUNT(*)
             FROM symbol_annotations a
             CROSS JOIN symbols s ON s.symbol_id = a.symbol_id
             GROUP BY s.file_id";

const TYPE_FACTS_ATTRIBUTION_SQL: &str = "SELECT s.file_id, COUNT(*)
             FROM type_facts t
             CROSS JOIN symbols s ON s.symbol_id = t.symbol_id
             GROUP BY s.file_id";

const ATTRIBUTION_COUNT_QUERIES: [CountQuery; 14] = [
    (
        "SELECT file_id, COUNT(*) FROM symbols GROUP BY file_id",
        set_symbols,
    ),
    (SYMBOL_ANNOTATIONS_ATTRIBUTION_SQL, set_symbol_annotations),
    (
        "SELECT file_id, COUNT(*) FROM reference_sites GROUP BY file_id",
        set_reference_sites,
    ),
    (
        "SELECT file_id, COUNT(*) FROM identifiers GROUP BY file_id",
        set_identifiers,
    ),
    (
        "SELECT file_id, COUNT(*) FROM relationships GROUP BY file_id",
        set_relationships,
    ),
    (
        "SELECT file_id, COUNT(*) FROM pending_relationships GROUP BY file_id",
        set_pending_relationships,
    ),
    (TYPE_FACTS_ATTRIBUTION_SQL, set_type_facts),
    (
        "SELECT file_id, COUNT(*) FROM type_argument_usages GROUP BY file_id",
        set_type_argument_usages,
    ),
    (
        "SELECT u.file_id, COUNT(*)
         FROM type_arguments a
         JOIN type_argument_usages u ON u.usage_id = a.usage_id
         GROUP BY u.file_id",
        set_type_arguments,
    ),
    (
        "SELECT file_id, COUNT(*) FROM literals GROUP BY file_id",
        set_literals,
    ),
    (
        "SELECT file_id, COUNT(*) FROM source_regions GROUP BY file_id",
        set_source_regions,
    ),
    (
        "SELECT file_id, COUNT(*) FROM structural_facts GROUP BY file_id",
        set_structural_facts,
    ),
    (
        "SELECT file_id, COUNT(*) FROM complexity_metrics GROUP BY file_id",
        set_complexity_metrics,
    ),
    (
        "SELECT file_id, COUNT(*) FROM parse_diagnostics GROUP BY file_id",
        set_parse_diagnostics,
    ),
];

fn file_row_attribution(
    connection: &Connection,
    limit: Option<usize>,
) -> rusqlite::Result<FileRowAttribution> {
    #[cfg(test)]
    ATTRIBUTION_CALL_COUNT.fetch_add(1, std::sync::atomic::Ordering::SeqCst);

    if has_file_row_counts_table(connection) {
        return file_row_attribution_from_materialized(connection, limit);
    }

    let mut files = file_row_accumulators(connection)?;

    for (sql, setter) in ATTRIBUTION_COUNT_QUERIES {
        #[cfg(test)]
        ATTRIBUTION_GROUP_BY_QUERY_COUNT.fetch_add(1, std::sync::atomic::Ordering::SeqCst);

        add_grouped_counts(connection, sql, &mut files, setter)?;
    }

    let mut rows = files
        .into_values()
        .map(|file| {
            let total_rows = file_attributed_total(&file.rows);
            ReportFileRows {
                path: file.path,
                language: file.language,
                status: file.status,
                total_rows,
                rows: file.rows,
            }
        })
        .collect::<Vec<_>>();
    let by_size = |left: &ReportFileRows, right: &ReportFileRows| {
        right
            .total_rows
            .cmp(&left.total_rows)
            .then_with(|| left.path.cmp(&right.path))
    };
    let limit = limit.unwrap_or(rows.len());
    let truncated = rows.len() > limit;
    if truncated {
        rows.select_nth_unstable_by(limit, by_size);
        rows.truncate(limit);
    }
    rows.sort_unstable_by(by_size);
    Ok(FileRowAttribution { rows, truncated })
}

fn file_row_attribution_from_materialized(
    connection: &Connection,
    limit: Option<usize>,
) -> rusqlite::Result<FileRowAttribution> {
    let mut stmt = connection.prepare(
        "SELECT f.path, f.language, f.status,
                COALESCE(c.symbols, 0),
                COALESCE(c.symbol_annotations, 0),
                COALESCE(c.reference_sites, 0),
                COALESCE(c.identifiers, 0),
                COALESCE(c.relationships, 0),
                COALESCE(c.pending_relationships, 0),
                COALESCE(c.type_facts, 0),
                COALESCE(c.type_argument_usages, 0),
                COALESCE(c.type_arguments, 0),
                COALESCE(c.literals, 0),
                COALESCE(c.source_regions, 0),
                COALESCE(c.structural_facts, 0),
                COALESCE(c.complexity_metrics, 0),
                COALESCE(c.parse_diagnostics, 0)
         FROM files f
         LEFT JOIN file_row_counts c ON c.file_id = f.file_id",
    )?;
    let mut rows = stmt
        .query_map([], |row| {
            let domain = RowDomainCounts {
                files: 1,
                symbols: row.get(3)?,
                symbol_annotations: row.get(4)?,
                reference_sites: row.get(5)?,
                identifiers: row.get(6)?,
                relationships: row.get(7)?,
                pending_relationships: row.get(8)?,
                type_facts: row.get(9)?,
                type_argument_usages: row.get(10)?,
                type_arguments: row.get(11)?,
                literals: row.get(12)?,
                source_regions: row.get(13)?,
                structural_facts: row.get(14)?,
                complexity_metrics: row.get(15)?,
                parse_diagnostics: row.get(16)?,
                ..RowDomainCounts::default()
            };
            let total_rows = file_attributed_total(&domain);
            Ok(ReportFileRows {
                path: row.get(0)?,
                language: row.get(1)?,
                status: row.get(2)?,
                total_rows,
                rows: domain,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;

    let by_size = |left: &ReportFileRows, right: &ReportFileRows| {
        right
            .total_rows
            .cmp(&left.total_rows)
            .then_with(|| left.path.cmp(&right.path))
    };
    let limit = limit.unwrap_or(rows.len());
    let truncated = rows.len() > limit;
    if truncated {
        rows.select_nth_unstable_by(limit, by_size);
        rows.truncate(limit);
    }
    rows.sort_unstable_by(by_size);
    Ok(FileRowAttribution { rows, truncated })
}

fn file_row_accumulators(
    connection: &Connection,
) -> rusqlite::Result<HashMap<String, FileRowAccumulator>> {
    let mut stmt = connection.prepare("SELECT file_id, path, language, status FROM files")?;
    let mut rows = stmt.query([])?;
    let mut files = HashMap::new();
    while let Some(row) = rows.next()? {
        let file_id: String = row.get(0)?;
        files.insert(
            file_id,
            FileRowAccumulator {
                path: row.get(1)?,
                language: row.get(2)?,
                status: row.get(3)?,
                rows: RowDomainCounts {
                    files: 1,
                    ..RowDomainCounts::default()
                },
            },
        );
    }
    Ok(files)
}

fn add_grouped_counts(
    connection: &Connection,
    sql: &str,
    files: &mut HashMap<String, FileRowAccumulator>,
    setter: fn(&mut RowDomainCounts, i64),
) -> rusqlite::Result<()> {
    let mut stmt = connection.prepare(sql)?;
    let mut rows = stmt.query([])?;
    while let Some(row) = rows.next()? {
        let file_id = row.get_ref(0)?.as_str()?;
        let count: i64 = row.get(1)?;
        if let Some(file) = files.get_mut(file_id) {
            setter(&mut file.rows, count);
        }
    }
    Ok(())
}

fn file_attributed_total(rows: &RowDomainCounts) -> i64 {
    rows.files
        + rows.symbols
        + rows.symbol_annotations
        + rows.reference_sites
        + rows.identifiers
        + rows.relationships
        + rows.pending_relationships
        + rows.type_facts
        + rows.type_argument_usages
        + rows.type_arguments
        + rows.literals
        + rows.source_regions
        + rows.structural_facts
        + rows.complexity_metrics
        + rows.parse_diagnostics
}

fn set_symbols(rows: &mut RowDomainCounts, count: i64) {
    rows.symbols = count;
}

fn set_symbol_annotations(rows: &mut RowDomainCounts, count: i64) {
    rows.symbol_annotations = count;
}

fn set_reference_sites(rows: &mut RowDomainCounts, count: i64) {
    rows.reference_sites = count;
}

fn set_identifiers(rows: &mut RowDomainCounts, count: i64) {
    rows.identifiers = count;
}

fn set_relationships(rows: &mut RowDomainCounts, count: i64) {
    rows.relationships = count;
}

fn set_pending_relationships(rows: &mut RowDomainCounts, count: i64) {
    rows.pending_relationships = count;
}

fn set_type_facts(rows: &mut RowDomainCounts, count: i64) {
    rows.type_facts = count;
}

fn set_type_argument_usages(rows: &mut RowDomainCounts, count: i64) {
    rows.type_argument_usages = count;
}

fn set_type_arguments(rows: &mut RowDomainCounts, count: i64) {
    rows.type_arguments = count;
}

fn set_literals(rows: &mut RowDomainCounts, count: i64) {
    rows.literals = count;
}

fn set_source_regions(rows: &mut RowDomainCounts, count: i64) {
    rows.source_regions = count;
}

fn set_structural_facts(rows: &mut RowDomainCounts, count: i64) {
    rows.structural_facts = count;
}

fn set_complexity_metrics(rows: &mut RowDomainCounts, count: i64) {
    rows.complexity_metrics = count;
}

fn set_parse_diagnostics(rows: &mut RowDomainCounts, count: i64) {
    rows.parse_diagnostics = count;
}

pub(crate) fn latest_revision_id(connection: &Connection) -> Option<i64> {
    query_latest_revision_id(connection).unwrap_or_default()
}

fn query_latest_revision_id(connection: &Connection) -> rusqlite::Result<Option<i64>> {
    connection.query_row(
        "SELECT MAX(revision_id) FROM extraction_revisions",
        [],
        |row| row.get(0),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    use julie_extract_artifact::metadata::{initialize_metadata, read_metadata};
    use julie_extract_artifact::schema::create_schema;
    use tempfile::TempDir;

    const VALIDATED_ROOT: &str = "/staging/checkout-a";
    const VALIDATED_ARTIFACT_ID: &str = "artifact-1111111111111111111111111111aaaa";
    const NEW_ROOT: &str = "/staging/checkout-b";
    const NEW_ARTIFACT_ID: &str = "artifact-2222222222222222222222222222bbbb";
    const REBOUND_AT: &str = "2026-08-05T00:00:00Z";

    fn seed_artifact(db_path: &Path) {
        let (parser_inventory_fingerprint, capability_snapshot_fingerprint) =
            current_capability_fingerprints();
        let mut connection = Connection::open(db_path).unwrap();
        connection
            .pragma_update(None, "foreign_keys", true)
            .unwrap();
        let transaction = connection.transaction().unwrap();
        create_schema(&transaction).unwrap();
        initialize_metadata(
            &transaction,
            &ArtifactMetadata {
                artifact_id: VALIDATED_ARTIFACT_ID.to_string(),
                root_path: VALIDATED_ROOT.to_string(),
                binary_version: env!("CARGO_PKG_VERSION").to_string(),
                hash_algorithm: "blake3".to_string(),
                parser_inventory_fingerprint,
                capability_snapshot_fingerprint,
                created_at: "2026-08-04T00:00:00Z".to_string(),
                updated_at: "2026-08-04T00:00:00Z".to_string(),
            },
        )
        .unwrap();
        transaction.commit().unwrap();
    }

    fn set_metadata(db_path: &Path, key: &str, value: &str) {
        let connection = Connection::open(db_path).unwrap();
        connection
            .execute(
                "INSERT INTO artifact_metadata (key, value) VALUES (?1, ?2) \
                 ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                params![key, value],
            )
            .unwrap();
    }

    fn validated_rebind() -> RebindMetadata<'static> {
        RebindMetadata {
            previous_root: VALIDATED_ROOT,
            previous_artifact_id: VALIDATED_ARTIFACT_ID,
            new_root: NEW_ROOT,
            new_artifact_id: NEW_ARTIFACT_ID,
            rebound_at: REBOUND_AT,
        }
    }

    fn metadata_rows(db_path: &Path) -> BTreeMap<String, String> {
        read_metadata(&Connection::open(db_path).unwrap()).unwrap()
    }

    #[test]
    fn info_reads_one_snapshot_across_concurrent_commits() {
        let _guard = SCAN_ATTRIBUTION_TEST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let temp = TempDir::new().unwrap();
        let db = temp.path().join("artifact.sqlite");
        seed_artifact(&db);
        let writer = Connection::open(&db).unwrap();
        writer.pragma_update(None, "journal_mode", "WAL").unwrap();
        let before = table_totals(&writer, true);
        let reader = open_artifact_for_info(&db, true)
            .unwrap_or_else(|error| panic!("{}", error.diagnostic.message));

        set_metadata(&db, "concurrent_change", "committed");

        assert_eq!(
            table_totals(&writer, true).artifact_metadata,
            before.artifact_metadata + 1
        );
        assert_eq!(
            reader
                .read_counts(true)
                .unwrap_or_else(|error| panic!("{}", error.diagnostic.message))
                .1
                .totals,
            before
        );
    }

    #[test]
    fn write_rebind_refuses_a_producer_changed_after_validation() {
        let temporary = tempfile::tempdir().unwrap();
        let db_path = temporary.path().join("artifact.sqlite");
        seed_artifact(&db_path);
        set_metadata(&db_path, "binary_version", "older-producer");
        let before = metadata_rows(&db_path);

        let result = write_rebind(&db_path, &validated_rebind());

        assert_eq!(
            result.unwrap_err().diagnostic.code,
            ReportCode::FingerprintMismatch
        );
        assert_eq!(metadata_rows(&db_path), before);
    }

    #[test]
    fn write_rebind_commits_when_the_recorded_identity_still_matches() {
        let temp = TempDir::new().unwrap();
        let db_path = temp.path().join("artifact.sqlite");
        seed_artifact(&db_path);

        assert!(write_rebind(&db_path, &validated_rebind()).is_ok());

        let rows = metadata_rows(&db_path);
        assert_eq!(rows["root_path"], NEW_ROOT);
        assert_eq!(rows["artifact_id"], NEW_ARTIFACT_ID);
        assert_eq!(rows["rebound_from_root"], VALIDATED_ROOT);
        assert_eq!(rows["rebound_from_artifact_id"], VALIDATED_ARTIFACT_ID);
    }

    #[test]
    fn write_rebind_refuses_an_artifact_id_that_changed_after_validation() {
        let temp = TempDir::new().unwrap();
        let db_path = temp.path().join("artifact.sqlite");
        seed_artifact(&db_path);
        set_metadata(
            &db_path,
            "artifact_id",
            "artifact-9999999999999999999999999999cccc",
        );
        let before = metadata_rows(&db_path);

        let Err(error) = write_rebind(&db_path, &validated_rebind()) else {
            panic!("the rebind write must refuse");
        };

        assert_eq!(error.exit_code, 1);
        assert_eq!(error.diagnostic.code, ReportCode::ArtifactChanged);
        assert!(error.diagnostic.recoverable);
        assert_eq!(
            error.diagnostic.details["expected_artifact_id"],
            json!(VALIDATED_ARTIFACT_ID)
        );
        assert_eq!(
            error.diagnostic.details["found_artifact_id"],
            json!("artifact-9999999999999999999999999999cccc")
        );
        assert_eq!(metadata_rows(&db_path), before);
    }

    #[test]
    fn write_rebind_refuses_a_root_path_that_changed_after_validation() {
        let temp = TempDir::new().unwrap();
        let db_path = temp.path().join("artifact.sqlite");
        seed_artifact(&db_path);
        set_metadata(&db_path, "root_path", "/staging/checkout-z");
        let before = metadata_rows(&db_path);

        let Err(error) = write_rebind(&db_path, &validated_rebind()) else {
            panic!("the rebind write must refuse");
        };

        assert_eq!(error.exit_code, 1);
        assert_eq!(error.diagnostic.code, ReportCode::ArtifactChanged);
        assert_eq!(
            error.diagnostic.details["expected_root_path"],
            json!(VALIDATED_ROOT)
        );
        assert_eq!(
            error.diagnostic.details["found_root_path"],
            json!("/staging/checkout-z")
        );
        assert_eq!(metadata_rows(&db_path), before);
    }

    #[test]
    fn write_rebind_does_not_create_an_artifact_that_vanished_after_validation() {
        let temp = TempDir::new().unwrap();
        let db_path = temp.path().join("artifact.sqlite");
        seed_artifact(&db_path);
        std::fs::remove_file(&db_path).unwrap();

        let Err(error) = write_rebind(&db_path, &validated_rebind()) else {
            panic!("the rebind write must refuse");
        };

        assert_eq!(error.exit_code, 1);
        assert_eq!(error.diagnostic.code, ReportCode::DbOpenFailed);
        assert!(
            !db_path.exists(),
            "the rebind write must never create the artifact it was asked to retarget"
        );
    }

    #[test]
    fn scan_file_row_attribution_executes_no_queries_when_not_json() {
        let _guard = SCAN_ATTRIBUTION_TEST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let temp = TempDir::new().unwrap();
        let db_path = temp.path().join("artifact.sqlite");
        seed_artifact(&db_path);
        let connection = Connection::open(&db_path).unwrap();

        ATTRIBUTION_GROUP_BY_QUERY_COUNT.store(0, std::sync::atomic::Ordering::SeqCst);
        ATTRIBUTION_CALL_COUNT.store(0, std::sync::atomic::Ordering::SeqCst);

        let attribution = scan_file_row_attribution(&connection, false);
        assert!(attribution.rows.is_empty());
        assert!(!attribution.truncated);

        assert_eq!(
            ATTRIBUTION_CALL_COUNT.load(std::sync::atomic::Ordering::SeqCst),
            0,
            "scan_file_row_attribution must not call file_row_attribution when json is false"
        );
        assert_eq!(
            ATTRIBUTION_GROUP_BY_QUERY_COUNT.load(std::sync::atomic::Ordering::SeqCst),
            0,
            "scan_file_row_attribution must execute 0 GROUP BY queries when json is false"
        );

        let _json_attribution = scan_file_row_attribution(&connection, true);
        assert_eq!(
            ATTRIBUTION_CALL_COUNT.load(std::sync::atomic::Ordering::SeqCst),
            1,
            "scan_file_row_attribution must call file_row_attribution when json is true"
        );
        assert_eq!(
            ATTRIBUTION_GROUP_BY_QUERY_COUNT.load(std::sync::atomic::Ordering::SeqCst),
            0,
            "v9 scan_file_row_attribution must read materialized file_row_counts with 0 GROUP BY queries"
        );

        // Dropping file_row_counts simulates reading an older v8 artifact and exercises the 14-query fallback.
        connection
            .execute_batch("DROP TABLE file_row_counts;")
            .unwrap();
        let _v8_attribution = scan_file_row_attribution(&connection, true);
        assert_eq!(
            ATTRIBUTION_GROUP_BY_QUERY_COUNT.load(std::sync::atomic::Ordering::SeqCst),
            14,
            "v8 fallback must execute all 14 GROUP BY queries when file_row_counts is absent"
        );
    }

    #[test]
    fn symbol_join_attribution_queries_drive_from_child_tables() {
        let temp = TempDir::new().unwrap();
        let db_path = temp.path().join("artifact.sqlite");
        seed_artifact(&db_path);
        let connection = Connection::open(&db_path).unwrap();

        for (label, sql, expected_outer) in [
            (
                "symbol_annotations",
                SYMBOL_ANNOTATIONS_ATTRIBUTION_SQL,
                "SCAN a ",
            ),
            ("type_facts", TYPE_FACTS_ATTRIBUTION_SQL, "SCAN t "),
        ] {
            let mut stmt = connection
                .prepare(&format!("EXPLAIN QUERY PLAN {sql}"))
                .unwrap();
            let details = stmt
                .query_map([], |row| row.get::<_, String>(3))
                .unwrap()
                .collect::<rusqlite::Result<Vec<_>>>()
                .unwrap();
            assert!(
                details
                    .first()
                    .is_some_and(|first| first.starts_with(expected_outer)),
                "{label} attribution must drive from the smaller child table instead of scanning symbols: {details:?}"
            );
        }
    }
}
