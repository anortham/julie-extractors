use julie_extract_artifact::metadata::{ArtifactMetadata, RebindMetadata, apply_rebind};
use julie_extract_artifact::model::{
    ArtifactCapabilityFlags, ArtifactCapabilitySnapshot, ArtifactComplexityMetric, ArtifactFile,
    ArtifactIdentifier, ArtifactLanguageCapabilityFixtureRow, ArtifactLanguageCapabilityGapRow,
    ArtifactLanguageCapabilityRow, ArtifactLiteral, ArtifactParseDiagnostic,
    ArtifactParserInventoryRow, ArtifactPendingRelationship, ArtifactRelationship,
    ArtifactSourceRegion, ArtifactStructuralFact, ArtifactSymbol, ArtifactSymbolAnnotation,
    ArtifactTypeArgument, ArtifactTypeArgumentUsage, ArtifactTypeFact, CapabilityGapStatus,
    FileStatus, ReferenceSiteProvenance, RevisionInput, WriteMode, WriteOperation,
};
use julie_extract_artifact::writer::{ArtifactFileSpool, ArtifactWriteError, ArtifactWriter};
use rusqlite::{Connection, limits::Limit};
use serde_json::json;
use std::path::{Path, PathBuf};
use std::time::Duration;

#[test]
fn capability_gap_status_supports_both_string_conversions() {
    for status in [CapabilityGapStatus::Open, CapabilityGapStatus::Exception] {
        assert_eq!(CapabilityGapStatus::try_from(status.as_str()), Ok(status));
        assert_eq!(status.as_str().parse(), Ok(status));
    }
    assert_eq!(
        CapabilityGapStatus::try_from("closed").unwrap_err(),
        "unknown capability gap status `closed`"
    );
}

#[test]
fn writer_canonicalizes_shared_exact_reference_sites_across_evidence_rows() {
    let mut writer = open_writer();
    let mut file = file_with_symbols(
        "file-a",
        "src/a.rs",
        "blake3:a",
        ["caller", "target", "other"],
    );
    let reference_site_id = "site-file-a-10-16".to_string();

    file.identifiers.push(ArtifactIdentifier {
        identifier_id: "identifier-a".to_string(),
        reference_site_id: reference_site_id.clone(),
        name: "target".to_string(),
        kind: "call".to_string(),
        containing_symbol_id: Some("file-a-symbol-0".to_string()),
        start_line: 2,
        start_column: 4,
        end_line: 2,
        end_column: 10,
        start_byte: 10,
        end_byte: 16,
        site_is_exact: true,
        site_provenance: ReferenceSiteProvenance::TargetToken,
        ..ArtifactIdentifier::default()
    });
    file.relationships.push(ArtifactRelationship {
        relationship_id: "relationship-a".to_string(),
        reference_site_id: reference_site_id.clone(),
        from_symbol_id: "file-a-symbol-0".to_string(),
        to_symbol_id: "file-a-symbol-1".to_string(),
        kind: "calls".to_string(),
        start_line: Some(2),
        start_column: Some(4),
        end_line: Some(2),
        end_column: Some(10),
        start_byte: Some(10),
        end_byte: Some(16),
        site_is_exact: true,
        site_provenance: ReferenceSiteProvenance::TargetToken,
        ..ArtifactRelationship::default()
    });
    file.relationships.push(ArtifactRelationship {
        relationship_id: "relationship-b".to_string(),
        reference_site_id: reference_site_id.clone(),
        from_symbol_id: "file-a-symbol-0".to_string(),
        to_symbol_id: "file-a-symbol-2".to_string(),
        kind: "uses".to_string(),
        start_line: Some(2),
        start_column: Some(4),
        end_line: Some(2),
        end_column: Some(10),
        start_byte: Some(10),
        end_byte: Some(16),
        site_is_exact: true,
        site_provenance: ReferenceSiteProvenance::TargetToken,
        ..ArtifactRelationship::default()
    });
    file.pending_relationships
        .push(ArtifactPendingRelationship {
            pending_relationship_id: "pending-a".to_string(),
            reference_site_id: reference_site_id.clone(),
            from_symbol_id: "file-a-symbol-0".to_string(),
            caller_scope_symbol_id: Some("file-a-symbol-0".to_string()),
            kind: "calls".to_string(),
            target_display_name: "target".to_string(),
            target_terminal_name: "target".to_string(),
            start_line: 2,
            start_column: Some(4),
            end_line: Some(2),
            end_column: Some(10),
            start_byte: Some(10),
            end_byte: Some(16),
            site_is_exact: true,
            site_provenance: ReferenceSiteProvenance::TargetToken,
            ..ArtifactPendingRelationship::default()
        });

    let result = writer
        .write_scan(
            revision(WriteOperation::Scan, Some(WriteMode::Incremental)),
            &[file],
        )
        .unwrap();

    assert_eq!(result.rows_written.reference_sites, 1);
    assert_eq!(result.rows_written.relationships, 2);
    assert_eq!(
        writer
            .connection()
            .query_row(
                "SELECT COUNT(*) FROM reference_sites
                 WHERE reference_site_id = ?1
                   AND file_id = 'file-a'
                   AND start_byte = 10
                   AND end_byte = 16
                   AND is_exact = 1
                   AND provenance = 'target_token'",
                [&reference_site_id],
                |row| row.get::<_, i64>(0),
            )
            .unwrap(),
        1
    );
    for table in ["identifiers", "pending_relationships"] {
        let query = format!("SELECT reference_site_id FROM {table}");
        assert_eq!(
            writer
                .connection()
                .query_row(&query, [], |row| row.get::<_, String>(0))
                .unwrap(),
            reference_site_id
        );
    }
    assert_eq!(
        writer
            .connection()
            .query_row(
                "SELECT COUNT(*) FROM relationships WHERE reference_site_id = ?1",
                [&reference_site_id],
                |row| row.get::<_, i64>(0),
            )
            .unwrap(),
        2
    );
}

/// The identifier, relationship, and pending passes deliberately share one
/// reference site per token but derive its denormalized `containing_symbol_id`
/// through different code paths. A disagreement used to abort the single import
/// transaction and zero the whole scan; it now keeps the first row and reports
/// the divergence. Per-row attribution is untouched — `identifiers` and
/// `relationships` carry their own containing/from columns.
#[test]
fn writer_keeps_the_first_site_row_when_passes_disagree_about_scope() {
    let mut writer = open_writer();
    let mut file = file_with_symbols(
        "file-a",
        "src/a.rs",
        "blake3:a",
        ["identifier-owner", "relationship-owner", "target"],
    );
    let reference_site_id = "site-file-a-10-16".to_string();

    file.identifiers.push(ArtifactIdentifier {
        identifier_id: "identifier-a".to_string(),
        reference_site_id: reference_site_id.clone(),
        name: "target".to_string(),
        kind: "call".to_string(),
        containing_symbol_id: Some("file-a-symbol-0".to_string()),
        start_line: 2,
        start_column: 4,
        end_line: 2,
        end_column: 10,
        start_byte: 10,
        end_byte: 16,
        site_is_exact: true,
        site_provenance: ReferenceSiteProvenance::TargetToken,
        ..ArtifactIdentifier::default()
    });
    file.relationships.push(ArtifactRelationship {
        relationship_id: "relationship-a".to_string(),
        reference_site_id: reference_site_id.clone(),
        from_symbol_id: "file-a-symbol-1".to_string(),
        to_symbol_id: "file-a-symbol-2".to_string(),
        kind: "calls".to_string(),
        start_line: Some(2),
        start_column: Some(4),
        end_line: Some(2),
        end_column: Some(10),
        start_byte: Some(10),
        end_byte: Some(16),
        site_is_exact: true,
        site_provenance: ReferenceSiteProvenance::TargetToken,
        ..ArtifactRelationship::default()
    });

    let result = writer
        .write_scan(
            revision(WriteOperation::Scan, Some(WriteMode::Incremental)),
            &[file],
        )
        .unwrap();

    assert_eq!(count(writer.connection(), "reference_sites"), 1);
    assert_eq!(count(writer.connection(), "relationships"), 1);
    assert_eq!(result.rows_written.reference_sites, 1);
    assert_eq!(
        writer
            .connection()
            .query_row(
                "SELECT containing_symbol_id FROM reference_sites WHERE reference_site_id = ?1",
                [&reference_site_id],
                |row| row.get::<_, String>(0),
            )
            .unwrap(),
        "file-a-symbol-0",
        "the first inserted site row survives"
    );
    assert_eq!(
        writer
            .connection()
            .query_row(
                "SELECT from_symbol_id FROM relationships WHERE reference_site_id = ?1",
                [&reference_site_id],
                |row| row.get::<_, String>(0),
            )
            .unwrap(),
        "file-a-symbol-1",
        "per-row attribution is not lost"
    );

    let conflicts = &result.reference_site_conflicts;
    assert_eq!(conflicts.total, 1);
    assert_eq!(conflicts.files_affected, 1);
    assert_eq!(conflicts.files[0].path, "src/a.rs");
    assert_eq!(conflicts.files[0].conflicts, 1);
    assert_eq!(
        conflicts.files[0].sites[0].reference_site_id,
        "site-file-a-10-16"
    );
    assert_eq!(
        conflicts.files[0].sites[0].fields,
        vec!["containing_symbol_id"]
    );
}

#[test]
fn writer_keeps_the_first_site_row_when_physical_data_disagrees() {
    let mut writer = open_writer();
    let mut file = file_with_symbols("file-a", "src/a.rs", "blake3:a", ["caller", "target"]);

    for (identifier_id, start_byte, end_byte) in
        [("identifier-a", 10, 16), ("identifier-b", 20, 26)]
    {
        file.identifiers.push(ArtifactIdentifier {
            identifier_id: identifier_id.to_string(),
            reference_site_id: "site-conflict".to_string(),
            name: "target".to_string(),
            kind: "call".to_string(),
            containing_symbol_id: Some("file-a-symbol-0".to_string()),
            start_line: 2,
            start_column: start_byte,
            end_line: 2,
            end_column: end_byte,
            start_byte,
            end_byte,
            site_is_exact: true,
            site_provenance: ReferenceSiteProvenance::TargetToken,
            ..ArtifactIdentifier::default()
        });
    }

    let result = writer
        .write_scan(
            revision(WriteOperation::Scan, Some(WriteMode::Incremental)),
            &[file],
        )
        .unwrap();

    assert_eq!(count(writer.connection(), "reference_sites"), 1);
    assert_eq!(
        writer
            .connection()
            .query_row(
                "SELECT start_byte FROM reference_sites WHERE reference_site_id = 'site-conflict'",
                [],
                |row| row.get::<_, i64>(0),
            )
            .unwrap(),
        10
    );
    assert_eq!(result.reference_site_conflicts.total, 1);
    assert_eq!(
        result.reference_site_conflicts.files[0].sites[0].fields,
        vec!["start_column", "end_column", "start_byte", "end_byte"]
    );
}

#[test]
fn writer_module_does_not_own_capability_snapshot_sync_helpers() {
    let writer_source = include_str!("../src/writer.rs");
    for forbidden_definition in [
        "fn load_parser_inventory_keys(",
        "fn load_language_capability_keys(",
        "fn load_language_capability_fixture_keys(",
        "fn load_language_capability_gap_keys(",
        "fn sync_optional_capability_snapshot_in_tx(",
        "fn sync_capability_snapshot_in_tx(",
        "fn upsert_parser_inventory(",
        "fn upsert_language_capability(",
        "fn upsert_language_capability_fixture(",
        "fn upsert_language_capability_gap(",
        "fn bool_int(",
        "fn json_string(",
    ] {
        assert!(
            !writer_source.contains(forbidden_definition),
            "writer.rs still owns capability snapshot sync helper {forbidden_definition}"
        );
    }
}

#[test]
fn writer_module_does_not_own_row_inserter_helpers() {
    let writer_source = include_str!("../src/writer.rs");
    for forbidden_definition in [
        "struct FileRowInserters",
        "struct ChildRowInserters",
        "fn insert_file_row(",
        "fn insert_revision_file_change_row(",
        "fn insert_symbol_rows(",
        "fn update_symbol_parent_rows(",
        "fn insert_symbol_annotations(",
        "fn insert_identifiers(",
        "fn insert_relationships(",
        "fn insert_pending_relationships(",
        "fn insert_type_facts(",
        "fn insert_type_argument_usages(",
        "fn insert_type_arguments(",
        "fn insert_literals(",
        "fn insert_source_regions(",
        "fn insert_structural_facts(",
        "fn insert_complexity_metrics(",
        "fn insert_parse_diagnostics(",
        "fn insert_parse_diagnostics_rows(",
        "fn is_preserved_failure(",
        "fn is_preserved_failure_update(",
        "fn update_failed_preserved_file(",
        "fn replace_parse_diagnostics(",
        "struct SymbolLookup",
        "fn collect_requested_symbol_ids(",
        "fn valid_symbol_id(",
        "struct IdentifierLookup",
        "struct TypeArgumentUsageLookup",
    ] {
        assert!(
            !writer_source.contains(forbidden_definition),
            "writer.rs still owns row inserter helper {forbidden_definition}"
        );
    }
}

// --- fresh-artifact bulk load -------------------------------------------------

#[test]
fn fresh_path_scan_inserts_without_secondary_indexes_and_restores_them() {
    let temp_dir = unique_temp_dir("bulk-load-defers-indexes");
    std::fs::create_dir_all(&temp_dir).unwrap();
    let db_path = temp_dir.join("artifact.sqlite");

    let mut writer = ArtifactWriter::open_path(&db_path, artifact_metadata()).unwrap();
    assert!(writer.bulk_load_eligible());
    let expected_indexes = secondary_index_names(writer.connection());
    assert!(
        expected_indexes.len() > 40,
        "the schema should carry the full secondary-index catalog: {expected_indexes:?}"
    );

    writer
        .write_scan(
            revision(WriteOperation::Scan, Some(WriteMode::Incremental)),
            &[file_with_all_rows("file-a", "src/a.rs", "hash-a")],
        )
        .unwrap();

    assert_eq!(secondary_index_names(writer.connection()), expected_indexes);
    let trigger_exists: bool = writer
        .connection()
        .query_row(
            "SELECT EXISTS (SELECT 1 FROM sqlite_master WHERE type = 'trigger' AND name = 'reference_sites_identity_guard')",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert!(
        trigger_exists,
        "bulk load must restore reference_sites_identity_guard before commit"
    );
    assert_eq!(
        pragma_i64(writer.connection(), "threads"),
        0,
        "bulk load must restore PRAGMA threads to 0 after commit"
    );
    assert_eq!(
        pragma_text(writer.connection(), "locking_mode").to_lowercase(),
        "normal",
        "bulk load must restore locking_mode to NORMAL after commit"
    );
    let fk_violations: usize = writer
        .connection()
        .prepare("PRAGMA foreign_key_check")
        .unwrap()
        .query_map([], |_| Ok(()))
        .unwrap()
        .count();
    assert_eq!(
        fk_violations, 0,
        "bulk load must commit zero foreign-key violations"
    );
    assert_eq!(
        pragma_text(writer.connection(), "journal_mode").to_lowercase(),
        "wal"
    );
    assert_eq!(pragma_i64(writer.connection(), "synchronous"), 1);
    assert!(
        !writer.bulk_load_eligible(),
        "eligibility must be consumed by the write that used it"
    );

    drop(writer);
    std::fs::remove_dir_all(temp_dir).unwrap();
}

#[test]
fn dropping_indexes_with_deferred_foreign_keys_on_requires_disabling_foreign_keys() {
    // In Schema v9, dropping secondary indexes also drops the deferred UNIQUE
    // parent-key indexes (`idx_symbols_pk`, etc.), so SQLite rejects any symbol
    // insert while `foreign_keys = ON`. This proves why `begin_bulk_load` must
    // disable `foreign_keys` until `create_secondary_indexes` restores them.
    let connection = Connection::open_in_memory().unwrap();
    julie_extract_artifact::schema::create_schema(&connection).unwrap();
    julie_extract_artifact::schema::drop_secondary_indexes(&connection).unwrap();
    connection
        .pragma_update(None, "foreign_keys", "ON")
        .unwrap();
    connection.execute_batch("BEGIN").unwrap();
    connection
        .pragma_update(None, "defer_foreign_keys", "ON")
        .unwrap();

    let err = connection
        .prepare(
            "EXPLAIN QUERY PLAN INSERT INTO symbols \
             (symbol_id, file_id, path, language, name, kind, start_line, start_column, \
              end_line, end_column, start_byte, end_byte) \
             VALUES ('s', 'f', 'a.rs', 'rust', 'n', 'function', 1, 0, 1, 1, 0, 1)",
        )
        .unwrap_err();
    assert!(
        err.to_string().contains("foreign key mismatch"),
        "expected foreign key mismatch with deferred PK index dropped, got: {err}"
    );
}

#[test]
fn bulk_load_symbol_insert_never_plans_a_table_scan() {
    let connection = Connection::open_in_memory().unwrap();
    julie_extract_artifact::schema::create_schema(&connection).unwrap();
    julie_extract_artifact::schema::drop_secondary_indexes(&connection).unwrap();
    connection
        .pragma_update(None, "foreign_keys", "OFF")
        .unwrap();
    connection.execute_batch("BEGIN").unwrap();
    connection
        .pragma_update(None, "defer_foreign_keys", "ON")
        .unwrap();

    assert_eq!(
        symbol_insert_scan_count(&connection),
        0,
        "a bulk-load symbol insert must not open a full table scan"
    );
}

#[test]
fn bulk_load_never_activates_on_update_delete_or_populated_scan() {
    let temp_dir = unique_temp_dir("bulk-load-gate");
    std::fs::create_dir_all(&temp_dir).unwrap();
    let db_path = temp_dir.join("artifact.sqlite");

    let mut writer = ArtifactWriter::open_path(&db_path, artifact_metadata()).unwrap();
    let expected_indexes = secondary_index_names(writer.connection());
    writer
        .write_scan(
            revision(WriteOperation::Scan, Some(WriteMode::Incremental)),
            &[
                file_with_all_rows("file-a", "src/a.rs", "hash-a"),
                file_with_all_rows("file-b", "src/b.rs", "hash-b"),
            ],
        )
        .unwrap();
    drop(writer);

    for probe in [
        WriteProbe::Update,
        WriteProbe::Delete,
        WriteProbe::Scan,
        WriteProbe::ForcedScan,
    ] {
        let mut writer = ArtifactWriter::open_path(&db_path, artifact_metadata()).unwrap();
        assert!(
            !writer.bulk_load_eligible(),
            "{probe:?} opened a populated artifact and must not be bulk-load eligible"
        );

        let result = match probe {
            WriteProbe::Update => writer
                .write_update(
                    revision(WriteOperation::Update, Some(WriteMode::SingleFile)),
                    &file_with_all_rows("file-a", "src/a.rs", "hash-a2"),
                )
                .unwrap(),
            WriteProbe::Delete => writer
                .delete_file(
                    revision(WriteOperation::Delete, Some(WriteMode::SingleFile)),
                    "src/b.rs",
                )
                .unwrap(),
            WriteProbe::Scan | WriteProbe::ForcedScan => {
                let mode = if matches!(probe, WriteProbe::ForcedScan) {
                    WriteMode::Force
                } else {
                    WriteMode::Incremental
                };
                writer
                    .write_scan(
                        revision(WriteOperation::Scan, Some(mode)),
                        &[
                            file_with_all_rows("file-a", "src/a.rs", "hash-a3"),
                            file_with_all_rows("file-b", "src/b.rs", "hash-b3"),
                        ],
                    )
                    .unwrap()
            }
        };

        assert_eq!(
            secondary_index_names(writer.connection()),
            expected_indexes,
            "{probe:?} must keep every secondary index"
        );
        assert_eq!(
            pragma_text(writer.connection(), "journal_mode").to_lowercase(),
            "wal",
            "{probe:?} must stay on the durable journal"
        );
        assert!(
            result.phases.foreign_key_check.is_zero(),
            "{probe:?} keeps per-row enforcement, so it must not run the whole-database \
             foreign_key_check: {:?}",
            result.phases.foreign_key_check
        );
    }

    std::fs::remove_dir_all(temp_dir).unwrap();
}

#[test]
fn a_single_file_write_spends_bulk_load_eligibility() {
    let temp_dir = unique_temp_dir("bulk-load-eligibility-spent");
    std::fs::create_dir_all(&temp_dir).unwrap();
    let db_path = temp_dir.join("artifact.sqlite");

    let mut writer = ArtifactWriter::open_path(&db_path, artifact_metadata()).unwrap();
    assert!(writer.bulk_load_eligible());
    writer
        .write_update(
            revision(WriteOperation::Update, Some(WriteMode::SingleFile)),
            &file_with_all_rows("file-a", "src/a.rs", "hash-a"),
        )
        .unwrap();
    assert!(
        !writer.bulk_load_eligible(),
        "the update left rows behind, so a later scan must not bulk-load"
    );

    writer
        .write_scan(
            revision(WriteOperation::Scan, Some(WriteMode::Force)),
            &[file_with_all_rows("file-a", "src/a.rs", "hash-a2")],
        )
        .unwrap();
    assert!(
        !secondary_index_names(writer.connection()).is_empty(),
        "a scan following a write must keep its secondary indexes"
    );

    drop(writer);
    std::fs::remove_dir_all(temp_dir).unwrap();
}

#[test]
fn scan_journals_an_unsupported_file_only_when_its_content_changes() {
    let mut writer = open_writer();
    let unsupported = unsupported_file("file-npmrc", ".npmrc", "hash-npmrc-1");
    let changed = ArtifactFile {
        content_hash: "hash-npmrc-2".to_string(),
        ..unsupported.clone()
    };

    for files in [&unsupported, &unsupported, &changed] {
        writer
            .write_scan(
                revision(WriteOperation::Scan, Some(WriteMode::Incremental)),
                std::slice::from_ref(files),
            )
            .unwrap();
    }

    assert_eq!(
        change_kinds_for(writer.connection(), ".npmrc"),
        vec!["unsupported".to_string(), "unsupported".to_string()]
    );
    assert_eq!(
        file_status(writer.connection(), ".npmrc").as_deref(),
        Some("unsupported")
    );
    assert_eq!(symbol_count(writer.connection(), ".npmrc"), 0);
}

#[test]
fn scan_journals_an_unsupported_file_that_disappears_as_deleted() {
    let mut writer = open_writer();
    writer
        .write_scan(
            revision(WriteOperation::Scan, Some(WriteMode::Incremental)),
            &[unsupported_file("file-npmrc", ".npmrc", "hash-npmrc-1")],
        )
        .unwrap();
    writer
        .write_scan(
            revision(WriteOperation::Scan, Some(WriteMode::Incremental)),
            &[file_with_symbols("file-a", "src/a.rs", "hash-a", ["alpha"])],
        )
        .unwrap();

    assert_eq!(
        change_kinds_for(writer.connection(), ".npmrc"),
        vec!["unsupported".to_string(), "deleted".to_string()]
    );
    assert_eq!(file_status(writer.connection(), ".npmrc"), None);
}

#[test]
fn bulk_load_and_indexed_path_write_identical_artifacts() {
    let temp_dir = unique_temp_dir("bulk-load-equivalence");
    std::fs::create_dir_all(&temp_dir).unwrap();
    let db_path = temp_dir.join("artifact.sqlite");
    let files = [
        file_with_all_rows("file-a", "src/a.rs", "hash-a"),
        file_with_all_rows("file-b", "src/b.rs", "hash-b"),
    ];

    let mut bulk = ArtifactWriter::open_path(&db_path, artifact_metadata()).unwrap();
    assert!(bulk.bulk_load_eligible());
    let bulk_result = bulk
        .write_scan(
            revision(WriteOperation::Scan, Some(WriteMode::Incremental)),
            &files,
        )
        .unwrap();

    let mut indexed = ArtifactWriter::open_in_memory(artifact_metadata()).unwrap();
    assert!(!indexed.bulk_load_eligible());
    let indexed_result = indexed
        .write_scan(
            revision(WriteOperation::Scan, Some(WriteMode::Incremental)),
            &files,
        )
        .unwrap();

    assert_eq!(bulk_result.rows_written, indexed_result.rows_written);
    assert!(bulk_result.phases.index_build > Duration::ZERO);
    assert_eq!(indexed_result.phases.index_build, Duration::ZERO);

    for table in ARTIFACT_ROW_TABLES {
        assert_eq!(
            table_rows(bulk.connection(), table),
            table_rows(indexed.connection(), table),
            "table {table} must be identical whichever path wrote it"
        );
    }
    assert_eq!(
        schema_object_catalog(bulk.connection()),
        schema_object_catalog(indexed.connection()),
        "a bulk-loaded artifact must carry the same schema objects"
    );

    drop(bulk);
    std::fs::remove_dir_all(temp_dir).unwrap();
}

#[test]
fn failed_bulk_load_leaves_an_empty_artifact_a_fresh_rerun_replaces() {
    let temp_dir = unique_temp_dir("bulk-load-failed");
    std::fs::create_dir_all(&temp_dir).unwrap();
    let db_path = temp_dir.join("artifact.sqlite");

    let mut writer = ArtifactWriter::open_path(&db_path, artifact_metadata()).unwrap();
    assert!(writer.bulk_load_eligible());
    let mut spool = ArtifactFileSpool::create(temp_dir.join("scan.spool")).unwrap();
    spool
        .push(&file_with_all_rows("file-a", "src/a.rs", "hash-a"))
        .unwrap();

    // A spooled path missing from the snapshot set aborts the write from inside
    // the transaction, after the bulk load has dropped the indexes and swapped
    // the journal — the same window a killed process would die in.
    let failed = writer.write_scan_spooled(
        revision(WriteOperation::Scan, Some(WriteMode::Incremental)),
        &[],
        &mut spool,
    );
    assert!(matches!(
        failed,
        Err(ArtifactWriteError::SnapshotMissingSpooledPath { .. })
    ));
    assert_eq!(
        pragma_text(writer.connection(), "journal_mode").to_lowercase(),
        "wal",
        "a failed bulk load must leave the connection durable again"
    );
    drop(writer);

    let mut rerun = ArtifactWriter::open_path(&db_path, artifact_metadata()).unwrap();
    assert!(
        rerun.bulk_load_eligible(),
        "the rolled-back artifact is still empty, so the rerun bulk-loads too"
    );
    let result = rerun
        .write_scan(
            revision(WriteOperation::Scan, Some(WriteMode::Incremental)),
            &[file_with_all_rows("file-a", "src/a.rs", "hash-a")],
        )
        .unwrap();

    assert_eq!(result.rows_written.files, 1);
    assert_eq!(count(rerun.connection(), "files"), 1);
    assert!(
        !secondary_index_names(rerun.connection()).is_empty(),
        "the replacement artifact must carry its secondary indexes"
    );
    let integrity: String = rerun
        .connection()
        .query_row("PRAGMA integrity_check", [], |row| row.get(0))
        .unwrap();
    assert_eq!(integrity, "ok");

    drop(rerun);
    std::fs::remove_dir_all(temp_dir).unwrap();
}

#[test]
fn failed_bulk_load_restore_failure_surfaces_and_poisons_the_writer() {
    let temp_dir = unique_temp_dir("bulk-load-restore-failed");
    std::fs::create_dir_all(&temp_dir).unwrap();
    let db_path = temp_dir.join("artifact.sqlite");

    let mut writer = ArtifactWriter::open_path(&db_path, artifact_metadata()).unwrap();
    assert!(writer.bulk_load_eligible());
    writer.inject_journal_restore_failure("injected restore failure");
    let mut spool = ArtifactFileSpool::create(temp_dir.join("scan.spool")).unwrap();
    spool
        .push(&file_with_all_rows("file-a", "src/a.rs", "hash-a"))
        .unwrap();

    let error = writer
        .write_scan_spooled(
            revision(WriteOperation::Scan, Some(WriteMode::Incremental)),
            &[],
            &mut spool,
        )
        .expect_err("a pre-commit bulk-load failure plus restore failure must fail the write");

    let ArtifactWriteError::BulkLoadRestoreFailed {
        write_error,
        restore_error,
    } = &error
    else {
        panic!("expected BulkLoadRestoreFailed, got {error:?}");
    };
    assert!(
        matches!(
            **write_error,
            ArtifactWriteError::SnapshotMissingSpooledPath { .. }
        ),
        "the original write failure must survive inside the restore failure: {write_error:?}"
    );
    assert!(
        restore_error
            .to_string()
            .contains("injected restore failure"),
        "the restore failure must be surfaced: {restore_error}"
    );
    assert!(!error.committed());

    let refused = writer
        .write_scan(
            revision(WriteOperation::Scan, Some(WriteMode::Incremental)),
            &[file_with_all_rows("file-a", "src/a.rs", "hash-a")],
        )
        .expect_err("a writer left without durability or enforcement must refuse writes");
    assert!(
        matches!(refused, ArtifactWriteError::WriterPoisoned { .. }),
        "expected WriterPoisoned, got {refused:?}"
    );

    drop(writer);
    std::fs::remove_dir_all(temp_dir).unwrap();
}

#[test]
fn journal_restore_failure_after_commit_reports_a_committed_revision() {
    let temp_dir = unique_temp_dir("journal-restore-after-commit");
    std::fs::create_dir_all(&temp_dir).unwrap();
    let db_path = temp_dir.join("artifact.sqlite");

    let mut writer = ArtifactWriter::open_path(&db_path, artifact_metadata()).unwrap();
    assert!(writer.bulk_load_eligible());
    writer.inject_journal_restore_failure("injected restore failure");

    let error = writer
        .write_scan(
            revision(WriteOperation::Scan, Some(WriteMode::Incremental)),
            &[file_with_all_rows("file-a", "src/a.rs", "hash-a")],
        )
        .expect_err("the failed journal restore must surface");

    assert!(
        matches!(
            error,
            ArtifactWriteError::JournalRestoreFailedAfterCommit { .. }
        ),
        "expected JournalRestoreFailedAfterCommit, got {error:?}"
    );
    assert!(
        error.committed(),
        "the caller must see the revision as durably committed"
    );
    let refused = writer
        .write_scan(
            revision(WriteOperation::Scan, Some(WriteMode::Incremental)),
            &[file_with_all_rows("file-b", "src/b.rs", "hash-b")],
        )
        .expect_err("bulk pragmas were never restored, so the writer must refuse writes");
    assert!(matches!(refused, ArtifactWriteError::WriterPoisoned { .. }));
    drop(writer);

    let reopened = ArtifactWriter::open_path(&db_path, artifact_metadata()).unwrap();
    assert!(
        !reopened.bulk_load_eligible(),
        "the committed revision is real history"
    );
    assert_eq!(count(reopened.connection(), "files"), 1);
    assert_eq!(count(reopened.connection(), "extraction_revisions"), 1);
    assert_eq!(
        symbols_for_path(reopened.connection(), "src/a.rs"),
        vec!["alpha", "beta"]
    );

    drop(reopened);
    std::fs::remove_dir_all(temp_dir).unwrap();
}

#[test]
fn checkpoint_failure_after_commit_on_a_live_artifact_does_not_poison_the_writer() {
    let temp_dir = unique_temp_dir("checkpoint-failure-after-commit");
    std::fs::create_dir_all(&temp_dir).unwrap();
    let db_path = temp_dir.join("artifact.sqlite");

    let mut writer = ArtifactWriter::open_path(&db_path, artifact_metadata()).unwrap();
    writer
        .write_scan(
            revision(WriteOperation::Scan, Some(WriteMode::Incremental)),
            &[file_with_all_rows("file-a", "src/a.rs", "hash-a")],
        )
        .unwrap();
    writer.inject_journal_restore_failure("injected checkpoint failure");

    let error = writer
        .write_scan(
            revision(WriteOperation::Scan, Some(WriteMode::Incremental)),
            &[file_with_all_rows("file-a", "src/a.rs", "hash-a2")],
        )
        .expect_err("the failed checkpoint must surface");
    assert!(matches!(
        error,
        ArtifactWriteError::JournalRestoreFailedAfterCommit { .. }
    ));
    assert!(error.committed());
    assert_eq!(
        file_hash(writer.connection(), "src/a.rs"),
        Some("hash-a2".to_string()),
        "the revision committed before the checkpoint failed"
    );

    writer
        .write_scan(
            revision(WriteOperation::Scan, Some(WriteMode::Incremental)),
            &[file_with_all_rows("file-a", "src/a.rs", "hash-a3")],
        )
        .expect("a WAL connection is still durable after a failed checkpoint");

    drop(writer);
    std::fs::remove_dir_all(temp_dir).unwrap();
}

#[test]
fn bulk_load_never_reengages_after_a_scan_empties_the_artifact() {
    let temp_dir = unique_temp_dir("bulk-load-emptied-artifact");
    std::fs::create_dir_all(&temp_dir).unwrap();
    let db_path = temp_dir.join("artifact.sqlite");

    let mut writer = ArtifactWriter::open_path(&db_path, artifact_metadata()).unwrap();
    writer
        .write_scan(
            revision(WriteOperation::Scan, Some(WriteMode::Incremental)),
            &[file_with_all_rows("file-a", "src/a.rs", "hash-a")],
        )
        .unwrap();
    writer
        .write_scan(
            revision(WriteOperation::Scan, Some(WriteMode::Incremental)),
            &[],
        )
        .unwrap();
    assert_eq!(count(writer.connection(), "files"), 0);
    drop(writer);

    let mut reopened = ArtifactWriter::open_path(&db_path, artifact_metadata()).unwrap();
    assert!(
        !reopened.bulk_load_eligible(),
        "an artifact emptied by a prior scan still carries extraction history and \
         must not re-qualify for the non-durable bulk load"
    );

    reopened
        .write_scan(
            revision(WriteOperation::Scan, Some(WriteMode::Incremental)),
            &[file_with_all_rows("file-b", "src/b.rs", "hash-b")],
        )
        .unwrap();
    assert_eq!(
        pragma_text(reopened.connection(), "journal_mode").to_lowercase(),
        "wal",
        "a live artifact must keep the durable journal"
    );

    drop(reopened);
    std::fs::remove_dir_all(temp_dir).unwrap();
}

#[derive(Debug, Clone, Copy)]
enum WriteProbe {
    Update,
    Delete,
    Scan,
    ForcedScan,
}

const ARTIFACT_ROW_TABLES: [&str; 14] = [
    "files",
    "symbols",
    "symbol_annotations",
    "reference_sites",
    "identifiers",
    "relationships",
    "pending_relationships",
    "type_facts",
    "type_argument_usages",
    "type_arguments",
    "literals",
    "source_regions",
    "structural_facts",
    "complexity_metrics",
];

fn symbol_insert_scan_count(conn: &Connection) -> usize {
    let mut statement = conn
        .prepare(
            "EXPLAIN INSERT INTO symbols (symbol_id, file_id, path, language, name, kind)
             VALUES (NULL, NULL, NULL, NULL, NULL, NULL)",
        )
        .unwrap();
    let rows = statement
        .query_map([], |row| row.get::<_, String>(1))
        .unwrap();
    rows.collect::<rusqlite::Result<Vec<_>>>()
        .unwrap()
        .iter()
        .filter(|opcode| matches!(opcode.as_str(), "Rewind" | "Last"))
        .count()
}

fn secondary_index_names(conn: &Connection) -> Vec<String> {
    let mut statement = conn
        .prepare(
            "SELECT name FROM sqlite_master
             WHERE type = 'index' AND sql IS NOT NULL
             ORDER BY name",
        )
        .unwrap();
    let rows = statement
        .query_map([], |row| row.get::<_, String>(0))
        .unwrap();
    rows.collect::<rusqlite::Result<Vec<_>>>().unwrap()
}

fn schema_object_catalog(conn: &Connection) -> Vec<(String, String, Option<String>)> {
    let mut statement = conn
        .prepare("SELECT type, name, sql FROM sqlite_master ORDER BY type, name")
        .unwrap();
    let rows = statement
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))
        .unwrap();
    rows.collect::<rusqlite::Result<Vec<_>>>().unwrap()
}

/// Every row of `table` rendered value-by-value and sorted, so two artifacts can
/// be compared column-for-column without naming a single column.
fn table_rows(conn: &Connection, table: &str) -> Vec<Vec<String>> {
    let mut statement = conn
        .prepare(&format!("SELECT * FROM {table}"))
        .unwrap_or_else(|error| panic!("{table} must be selectable: {error}"));
    let column_count = statement.column_count();
    let rows = statement
        .query_map([], |row| {
            (0..column_count)
                .map(|index| {
                    row.get::<_, rusqlite::types::Value>(index)
                        .map(|value| format!("{value:?}"))
                })
                .collect::<rusqlite::Result<Vec<_>>>()
        })
        .unwrap();
    let mut rows = rows.collect::<rusqlite::Result<Vec<_>>>().unwrap();
    rows.sort();
    rows
}

#[test]
fn path_writer_uses_bulk_sqlite_pragmas() {
    let temp_dir = unique_temp_dir("path-writer-pragmas");
    std::fs::create_dir_all(&temp_dir).unwrap();
    let db_path = temp_dir.join("artifact.sqlite");

    let writer = ArtifactWriter::open_path(&db_path, artifact_metadata()).unwrap();

    assert_eq!(
        pragma_text(writer.connection(), "journal_mode").to_lowercase(),
        "wal"
    );
    assert_eq!(pragma_i64(writer.connection(), "synchronous"), 1);
    assert_eq!(pragma_i64(writer.connection(), "temp_store"), 2);
    // Memory-aware cache: an eighth of physical memory clamped to [512 MiB, 8 GiB],
    // expressed in negative KiB. The exact value is machine-dependent; the policy
    // bounds are the contract.
    let cache_kib = pragma_i64(writer.connection(), "cache_size");
    assert!(
        (-8 * 1024 * 1024..=-512 * 1024).contains(&cache_kib),
        "cache_size must land within the sizing policy bounds, got {cache_kib}"
    );

    drop(writer);
    std::fs::remove_dir_all(temp_dir).unwrap();
}

#[test]
fn path_writer_truncates_wal_after_successful_write() {
    let temp_dir = unique_temp_dir("path-writer-wal-checkpoint");
    std::fs::create_dir_all(&temp_dir).unwrap();
    let db_path = temp_dir.join("artifact.sqlite");
    let wal_path = wal_path(&db_path);

    let mut writer = ArtifactWriter::open_path(&db_path, artifact_metadata()).unwrap();
    writer
        .write_scan(
            revision(WriteOperation::Scan, Some(WriteMode::Incremental)),
            &[file_with_all_rows("file-a", "src/a.rs", "hash-a")],
        )
        .unwrap();

    let wal_bytes = std::fs::metadata(&wal_path)
        .map(|metadata| metadata.len())
        .unwrap_or(0);
    assert_eq!(
        wal_bytes, 0,
        "successful writes must checkpoint and truncate the WAL sidecar"
    );
    assert_eq!(count(writer.connection(), "files"), 1);

    drop(writer);
    std::fs::remove_dir_all(temp_dir).unwrap();
}

#[test]
fn single_file_updates_defer_checkpoint_until_writer_close() {
    let temp_dir = unique_temp_dir("single-file-updates-checkpoint-policy");
    std::fs::create_dir_all(&temp_dir).unwrap();
    let db_path = temp_dir.join("artifact.sqlite");
    let wal_path = wal_path(&db_path);

    let mut writer = ArtifactWriter::open_path(&db_path, artifact_metadata()).unwrap();
    writer
        .write_scan(
            revision(WriteOperation::Scan, Some(WriteMode::Incremental)),
            &[file_with_symbols(
                "file-0",
                "src/file0.rs",
                "hash-0",
                ["init"],
            )],
        )
        .unwrap();

    let wal_bytes_after_scan = std::fs::metadata(&wal_path).map(|m| m.len()).unwrap_or(0);
    assert_eq!(
        wal_bytes_after_scan, 0,
        "scan completion must truncate the WAL sidecar"
    );

    // 10 single-file updates do not checkpoint per update
    for i in 1..=10 {
        let path = format!("src/file{i}.rs");
        let file_id = format!("file-{i}");
        let hash = format!("hash-{i}");
        let sym = format!("sym_{i}");
        writer
            .write_update(
                revision(WriteOperation::Update, Some(WriteMode::Incremental)),
                &file_with_symbols(&file_id, &path, &hash, [&sym]),
            )
            .unwrap();

        let wal_bytes = std::fs::metadata(&wal_path).map(|m| m.len()).unwrap_or(0);
        assert!(
            wal_bytes > 0,
            "update {i} must leave uncheckpointed WAL frames instead of forcing TRUNCATE"
        );
    }

    // Reader contract: reader safely reads uncheckpointed WAL frames while writer is open
    {
        let reader = Connection::open(&db_path).unwrap();
        assert_eq!(
            count(&reader, "files"),
            11,
            "readers must safely read uncheckpointed WAL frames across all 11 files"
        );
    }

    // Explicit close runs a single TRUNCATE checkpoint and folds the WAL
    writer.close().unwrap();

    let wal_bytes_after_close = std::fs::metadata(&wal_path).map(|m| m.len()).unwrap_or(0);
    assert_eq!(
        wal_bytes_after_close, 0,
        "writer close must fold the WAL sidecar with a TRUNCATE checkpoint"
    );

    {
        let reader = Connection::open(&db_path).unwrap();
        assert_eq!(count(&reader, "files"), 11);
    }

    std::fs::remove_dir_all(temp_dir).unwrap();
}

#[test]
fn single_file_updates_and_deletes_defer_checkpoint_until_writer_drop() {
    let temp_dir = unique_temp_dir("single-file-deletes-checkpoint-drop");
    std::fs::create_dir_all(&temp_dir).unwrap();
    let db_path = temp_dir.join("artifact.sqlite");
    let wal_path = wal_path(&db_path);

    let mut writer = ArtifactWriter::open_path(&db_path, artifact_metadata()).unwrap();
    writer
        .write_scan(
            revision(WriteOperation::Scan, Some(WriteMode::Incremental)),
            &[
                file_with_symbols("file-a", "src/a.rs", "hash-a", ["sym_a"]),
                file_with_symbols("file-b", "src/b.rs", "hash-b", ["sym_b"]),
            ],
        )
        .unwrap();

    assert_eq!(
        std::fs::metadata(&wal_path).map(|m| m.len()).unwrap_or(0),
        0,
        "scan end truncates WAL"
    );

    // delete_file does not force checkpoint
    writer
        .delete_file(revision(WriteOperation::Delete, None), "src/a.rs")
        .unwrap();

    let wal_bytes = std::fs::metadata(&wal_path).map(|m| m.len()).unwrap_or(0);
    assert!(
        wal_bytes > 0,
        "delete_file must not force a TRUNCATE checkpoint"
    );

    // Reader safely reads deletion through WAL
    {
        let reader = Connection::open(&db_path).unwrap();
        assert_eq!(
            count(&reader, "files"),
            1,
            "reader sees deletion through WAL before checkpoint"
        );
    }

    // Writer drop executes TRUNCATE checkpoint
    drop(writer);

    let wal_bytes_after_drop = std::fs::metadata(&wal_path).map(|m| m.len()).unwrap_or(0);
    assert_eq!(
        wal_bytes_after_drop, 0,
        "writer drop must fold the WAL sidecar with a TRUNCATE checkpoint"
    );

    let reader = Connection::open(&db_path).unwrap();
    assert_eq!(count(&reader, "files"), 1);
    drop(reader);

    std::fs::remove_dir_all(temp_dir).unwrap();
}

#[test]
fn scan_batch_writes_multiple_files_in_one_transaction() {
    let mut writer = open_writer();

    let result = writer
        .write_scan(
            revision(WriteOperation::Scan, Some(WriteMode::Incremental)),
            &[
                file_with_symbols("file-a", "src/a.rs", "hash-a", ["alpha", "helper"]),
                file_with_symbols("file-b", "src/b.rs", "hash-b", ["beta"]),
            ],
        )
        .unwrap();

    assert_eq!(result.transactions_committed, 1);
    assert_eq!(result.files_changed, 2);
    assert_eq!(result.files_skipped, 0);
    assert_eq!(result.rows_written.files, 2);
    assert_eq!(result.rows_written.symbols, 3);
    assert_eq!(count(writer.connection(), "extraction_revisions"), 1);
    assert_eq!(count(writer.connection(), "files"), 2);
    assert_eq!(count(writer.connection(), "symbols"), 3);
    assert!(index_exists(writer.connection(), "idx_symbols_name_kind"));
    assert_eq!(
        revision_changes(writer.connection()),
        vec![
            ("src/a.rs".to_string(), "inserted".to_string()),
            ("src/b.rs".to_string(), "inserted".to_string())
        ]
    );
}

#[test]
fn scan_deletes_files_missing_from_the_current_source_snapshot() {
    let mut writer = open_writer();
    writer
        .write_scan(
            revision(WriteOperation::Scan, Some(WriteMode::Incremental)),
            &[
                file_with_symbols("file-a", "src/a.rs", "hash-a", ["alpha"]),
                file_with_symbols("file-b", "src/b.rs", "hash-b", ["beta"]),
            ],
        )
        .unwrap();

    let result = writer
        .write_scan(
            revision(WriteOperation::Scan, Some(WriteMode::Incremental)),
            &[file_with_symbols("file-b", "src/b.rs", "hash-b", ["wrong"])],
        )
        .unwrap();

    assert_eq!(result.transactions_committed, 1);
    assert_eq!(result.files_changed, 1);
    assert_eq!(result.files_deleted, 1);
    assert_eq!(result.files_skipped, 1);
    assert_eq!(result.rows_written.files, 0);
    assert_eq!(result.rows_written.revision_file_changes, 1);
    assert_eq!(
        symbols_for_path(writer.connection(), "src/a.rs"),
        Vec::<String>::new()
    );
    assert_eq!(
        symbols_for_path(writer.connection(), "src/b.rs"),
        vec!["beta"]
    );
    assert_eq!(
        latest_change(writer.connection(), "src/a.rs"),
        Some("deleted".to_string())
    );
}

#[test]
fn scan_persists_every_normalized_row_family_with_counts() {
    let mut writer = open_writer();

    let result = writer
        .write_scan(
            revision(WriteOperation::Scan, Some(WriteMode::Incremental)),
            &[file_with_all_rows("file-a", "src/a.rs", "hash-a")],
        )
        .unwrap();

    assert_eq!(result.rows_written.files, 1);
    assert_eq!(result.rows_written.symbols, 2);
    assert_eq!(result.rows_written.symbol_annotations, 1);
    assert_eq!(result.rows_written.identifiers, 1);
    assert_eq!(result.rows_written.relationships, 1);
    assert_eq!(result.rows_written.pending_relationships, 1);
    assert_eq!(result.rows_written.type_facts, 1);
    assert_eq!(result.rows_written.type_argument_usages, 1);
    assert_eq!(result.rows_written.type_arguments, 1);
    assert_eq!(result.rows_written.literals, 1);
    assert_eq!(result.rows_written.source_regions, 1);
    assert_eq!(result.rows_written.structural_facts, 1);
    assert_eq!(result.rows_written.complexity_metrics, 1);
    assert_eq!(result.rows_written.parse_diagnostics, 1);
    assert_eq!(count(writer.connection(), "symbol_annotations"), 1);
    assert_eq!(count(writer.connection(), "identifiers"), 1);
    assert_eq!(count(writer.connection(), "relationships"), 1);
    assert_eq!(count(writer.connection(), "pending_relationships"), 1);
    assert_eq!(count(writer.connection(), "type_facts"), 1);
    assert_eq!(count(writer.connection(), "type_argument_usages"), 1);
    assert_eq!(count(writer.connection(), "type_arguments"), 1);
    assert_eq!(count(writer.connection(), "literals"), 1);
    assert_eq!(count(writer.connection(), "source_regions"), 1);
    assert_eq!(count(writer.connection(), "structural_facts"), 1);
    assert_eq!(count(writer.connection(), "complexity_metrics"), 1);
    assert_eq!(count(writer.connection(), "parse_diagnostics"), 1);
}

#[test]
fn scan_dedupes_duplicate_structural_fact_ids_before_insert() {
    let mut writer = open_writer();
    let mut file = file_with_symbols("file-a", "src/a.rs", "hash-a", ["alpha"]);
    let mut fact = ArtifactStructuralFact {
        structural_fact_id: "duplicate-structural-fact".to_string(),
        pattern_id: "rust.unsafe_block.v1".to_string(),
        capture_name: "first".to_string(),
        node_kind: "unsafe_block".to_string(),
        containing_symbol_id: Some("file-a-symbol-0".to_string()),
        start_line: 2,
        start_column: 4,
        end_line: 4,
        end_column: 5,
        start_byte: 32,
        end_byte: 80,
        confidence: 1.0,
        metadata_json: Some(r#"{"first":true}"#.to_string()),
    };
    file.structural_facts.push(fact.clone());
    fact.capture_name = "second".to_string();
    fact.metadata_json = Some(r#"{"second":true}"#.to_string());
    file.structural_facts.push(fact);

    let result = writer
        .write_scan(
            revision(WriteOperation::Scan, Some(WriteMode::Incremental)),
            &[file],
        )
        .unwrap();

    assert_eq!(result.rows_written.structural_facts, 1);
    assert_eq!(count(writer.connection(), "structural_facts"), 1);
    assert_eq!(
        structural_fact_captures(writer.connection()),
        vec!["first".to_string()],
        "writer-level dedupe should keep the first deterministic fact for an id"
    );
}

#[test]
fn failed_mid_batch_rolls_back_prior_file_writes() {
    let mut writer = open_writer();
    let mut broken = file_with_symbols("file-bad", "src/bad.rs", "hash-bad", ["bad"]);
    broken.symbols[0].symbol_id = "file-a-symbol-0".to_string();

    let error = writer
        .write_scan(
            revision(WriteOperation::Scan, Some(WriteMode::Incremental)),
            &[
                file_with_symbols("file-a", "src/a.rs", "hash-a", ["alpha"]),
                broken,
            ],
        )
        .unwrap_err();

    assert!(matches!(error, ArtifactWriteError::Sqlite(_)));
    assert_eq!(count(writer.connection(), "extraction_revisions"), 0);
    assert_eq!(count(writer.connection(), "files"), 0);
    assert_eq!(count(writer.connection(), "symbols"), 0);
    assert_eq!(count(writer.connection(), "relationships"), 0);
}

#[test]
fn scan_skips_child_rows_with_missing_required_references() {
    let mut writer = open_writer();
    let mut file = file_with_symbols("file-a", "src/a.rs", "hash-a", ["alpha"]);
    file.symbol_annotations.push(ArtifactSymbolAnnotation {
        annotation_id: "missing-annotation-symbol".to_string(),
        symbol_id: "missing-symbol".to_string(),
        annotation: "Missing".to_string(),
        annotation_key: "missing".to_string(),
        raw_text: None,
        carrier: None,
        metadata_json: None,
    });
    file.relationships.push(ArtifactRelationship {
        relationship_id: "missing-from-symbol".to_string(),
        reference_site_id: "site-missing-from-symbol".to_string(),
        from_symbol_id: "missing-symbol".to_string(),
        to_symbol_id: "file-a-symbol-0".to_string(),
        kind: "calls".to_string(),
        confidence: 1.0,
        ..ArtifactRelationship::default()
    });
    file.pending_relationships
        .push(ArtifactPendingRelationship {
            pending_relationship_id: "missing-pending-from-symbol".to_string(),
            reference_site_id: "site-missing-pending-from-symbol".to_string(),
            from_symbol_id: "missing-symbol".to_string(),
            target_display_name: "Missing".to_string(),
            target_terminal_name: "Missing".to_string(),
            ..ArtifactPendingRelationship::default()
        });
    file.type_facts.push(ArtifactTypeFact {
        type_fact_id: "missing-type-symbol".to_string(),
        symbol_id: "missing-symbol".to_string(),
        resolved_type: "Missing".to_string(),
        generic_params_json: None,
        constraints_json: None,
        is_inferred: true,
        metadata_json: None,
    });
    file.type_argument_usages.push(ArtifactTypeArgumentUsage {
        usage_id: "missing-identifier-usage".to_string(),
        identifier_id: "missing-identifier".to_string(),
        metadata_json: None,
    });
    file.type_arguments.push(ArtifactTypeArgument {
        type_argument_id: "missing-identifier-argument".to_string(),
        usage_id: "missing-identifier-usage".to_string(),
        parent_type_argument_id: None,
        ordinal: 0,
        type_name: "Missing".to_string(),
    });

    let result = writer
        .write_scan(
            revision(WriteOperation::Scan, Some(WriteMode::Incremental)),
            &[file],
        )
        .unwrap();

    assert_eq!(result.rows_written.files, 1);
    assert_eq!(result.rows_written.symbols, 1);
    assert_eq!(result.rows_written.reference_sites, 0);
    assert_eq!(result.rows_written.symbol_annotations, 0);
    assert_eq!(result.rows_written.relationships, 0);
    assert_eq!(result.rows_written.pending_relationships, 0);
    assert_eq!(result.rows_written.type_facts, 0);
    assert_eq!(result.rows_written.type_argument_usages, 0);
    assert_eq!(result.rows_written.type_arguments, 0);
    assert_eq!(count(writer.connection(), "symbol_annotations"), 0);
    assert_eq!(count(writer.connection(), "reference_sites"), 0);
    assert_eq!(count(writer.connection(), "relationships"), 0);
    assert_eq!(count(writer.connection(), "pending_relationships"), 0);
    assert_eq!(count(writer.connection(), "type_facts"), 0);
    assert_eq!(count(writer.connection(), "type_argument_usages"), 0);
    assert_eq!(count(writer.connection(), "type_arguments"), 0);
}

#[test]
fn update_resolves_only_symbol_ids_the_written_file_owns() {
    let mut writer = open_writer();
    writer
        .write_scan(
            revision(WriteOperation::Scan, Some(WriteMode::Incremental)),
            &[file_with_symbols("file-b", "src/b.rs", "hash-b", ["beta"])],
        )
        .unwrap();

    let mut file_a = file_with_symbols("file-a", "src/a.rs", "hash-a", ["alpha", "nested"]);
    file_a.symbols[1].parent_symbol_id = Some("file-a-symbol-0".to_string());
    file_a.identifiers.push(ArtifactIdentifier {
        identifier_id: "id-into-another-file".to_string(),
        reference_site_id: "site-id-into-another-file".to_string(),
        name: "beta".to_string(),
        kind: "call".to_string(),
        containing_symbol_id: Some("file-a-symbol-0".to_string()),
        ..ArtifactIdentifier::default()
    });
    file_a.relationships.push(ArtifactRelationship {
        relationship_id: "relationship-into-another-file".to_string(),
        reference_site_id: "site-relationship-into-another-file".to_string(),
        from_symbol_id: "file-a-symbol-0".to_string(),
        to_symbol_id: "file-b-symbol-0".to_string(),
        kind: "calls".to_string(),
        start_line: Some(1),
        confidence: 1.0,
        ..ArtifactRelationship::default()
    });

    let result = writer
        .write_update(
            revision(WriteOperation::Update, Some(WriteMode::Incremental)),
            &file_a,
        )
        .unwrap();

    assert_eq!(
        identifier_containing(writer.connection(), "id-into-another-file"),
        Some("file-a-symbol-0".to_string()),
        "a containing symbol the written file owns must still bind"
    );
    assert_eq!(
        identifier_resolution_target(writer.connection(), "id-into-another-file"),
        None,
        "the update pass must write no resolution for a symbol another file owns"
    );
    assert_eq!(
        symbol_parent(writer.connection(), "file-a-symbol-1"),
        Some("file-a-symbol-0".to_string()),
        "a parent the same file owns must still resolve"
    );
    assert_eq!(
        result.rows_written.relationships, 0,
        "a relationship into another file's symbol must not be written by the extraction pass"
    );
    assert_eq!(foreign_key_violation_count(writer.connection()), 0);
}

#[test]
fn scan_batch_writes_relationships_only_within_the_owning_file() {
    let mut writer = open_writer();
    let mut file_a = file_with_symbols("file-a", "src/a.rs", "hash-a", ["alpha", "helper"]);
    file_a.relationships.push(same_file_relationship());
    file_a.relationships.push(cross_file_relationship());
    let file_b = file_with_symbols("file-b", "src/b.rs", "hash-b", ["beta"]);

    let result = writer
        .write_scan(
            revision(WriteOperation::Scan, Some(WriteMode::Incremental)),
            &[file_a, file_b],
        )
        .unwrap();

    assert_eq!(result.rows_written.relationships, 1);
    assert_eq!(
        relationship_ids(writer.connection()),
        vec!["same-file-relationship".to_string()],
        "a relationship into another file's symbol is the resolution store's to make, not the \
         extraction pass's"
    );
}

#[test]
fn spooled_scan_writes_relationships_only_within_the_owning_file() {
    let mut writer = open_writer();
    let mut file_a = file_with_symbols("file-a", "src/a.rs", "hash-a", ["alpha", "helper"]);
    file_a.relationships.push(same_file_relationship());
    file_a.relationships.push(cross_file_relationship());
    let file_b = file_with_symbols("file-b", "src/b.rs", "hash-b", ["beta"]);
    let snapshot_paths = vec![file_a.path.clone(), file_b.path.clone()];
    let temp_dir = unique_temp_dir("spooled-cross-file");
    std::fs::create_dir_all(&temp_dir).unwrap();
    let mut spool = ArtifactFileSpool::create(temp_dir.join("files.jsonl")).unwrap();
    spool.push(&file_a).unwrap();
    spool.push(&file_b).unwrap();

    let result = writer
        .write_scan_spooled(
            revision(WriteOperation::Scan, Some(WriteMode::Incremental)),
            &snapshot_paths,
            &mut spool,
        )
        .unwrap();

    assert_eq!(result.transactions_committed, 1);
    assert_eq!(result.files_changed, 2);
    assert_eq!(result.rows_written.relationships, 1);
    assert_eq!(
        relationship_ids(writer.connection()),
        vec!["same-file-relationship".to_string()],
        "the spooled path scopes relationship targets to the owning file too"
    );
    std::fs::remove_dir_all(temp_dir).unwrap();
}

#[test]
fn scan_resolves_identifier_containing_symbol_ids_and_writes_no_resolution() {
    let mut writer = open_writer();
    let mut file_a = file_with_symbols("file-a", "src/a.rs", "hash-a", ["alpha"]);
    file_a.identifiers.push(ArtifactIdentifier {
        identifier_id: "id-resolved".to_string(),
        reference_site_id: "site-id-resolved".to_string(),
        name: "beta".to_string(),
        kind: "call".to_string(),
        containing_symbol_id: Some("file-a-symbol-0".to_string()),
        ..ArtifactIdentifier::default()
    });
    file_a.identifiers.push(ArtifactIdentifier {
        identifier_id: "id-dangling".to_string(),
        reference_site_id: "site-id-dangling".to_string(),
        name: "ghost".to_string(),
        kind: "call".to_string(),
        containing_symbol_id: Some("does-not-exist".to_string()),
        ..ArtifactIdentifier::default()
    });
    let file_b = file_with_symbols("file-b", "src/b.rs", "hash-b", ["beta"]);

    let result = writer
        .write_scan(
            revision(WriteOperation::Scan, Some(WriteMode::Incremental)),
            &[file_a, file_b],
        )
        .unwrap();

    assert_eq!(result.rows_written.identifiers, 2);
    assert_eq!(
        identifier_containing(writer.connection(), "id-resolved"),
        Some("file-a-symbol-0".to_string()),
        "a containing symbol the file owns must bind"
    );
    assert_eq!(
        identifier_containing(writer.connection(), "id-dangling"),
        None,
        "references to nonexistent symbols must persist as NULL, never a dangling id"
    );
    assert_eq!(
        identifier_resolution_target(writer.connection(), "id-resolved"),
        None,
        "the writer must record no resolution outcome; the overlay is the only source"
    );
}

#[test]
fn spooled_scan_resolves_identifier_containing_symbol_ids_and_writes_no_resolution() {
    let mut writer = open_writer();
    let mut file_a = file_with_symbols("file-a", "src/a.rs", "hash-a", ["alpha"]);
    file_a.identifiers.push(ArtifactIdentifier {
        identifier_id: "id-resolved".to_string(),
        reference_site_id: "site-id-resolved".to_string(),
        name: "beta".to_string(),
        kind: "call".to_string(),
        containing_symbol_id: Some("file-a-symbol-0".to_string()),
        ..ArtifactIdentifier::default()
    });
    file_a.identifiers.push(ArtifactIdentifier {
        identifier_id: "id-dangling".to_string(),
        reference_site_id: "site-id-dangling".to_string(),
        name: "ghost".to_string(),
        kind: "call".to_string(),
        containing_symbol_id: Some("does-not-exist".to_string()),
        ..ArtifactIdentifier::default()
    });
    let file_b = file_with_symbols("file-b", "src/b.rs", "hash-b", ["beta"]);
    let snapshot_paths = vec![file_a.path.clone(), file_b.path.clone()];
    let temp_dir = unique_temp_dir("spooled-identifier-refs");
    std::fs::create_dir_all(&temp_dir).unwrap();
    let mut spool = ArtifactFileSpool::create(temp_dir.join("files.jsonl")).unwrap();
    spool.push(&file_a).unwrap();
    spool.push(&file_b).unwrap();

    let result = writer
        .write_scan_spooled(
            revision(WriteOperation::Scan, Some(WriteMode::Incremental)),
            &snapshot_paths,
            &mut spool,
        )
        .unwrap();

    assert_eq!(result.rows_written.identifiers, 2);
    assert_eq!(
        identifier_containing(writer.connection(), "id-resolved"),
        Some("file-a-symbol-0".to_string()),
        "the spooled path binds the owning file's containing symbol"
    );
    assert_eq!(
        identifier_containing(writer.connection(), "id-dangling"),
        None,
        "spooled path must null references to nonexistent symbols"
    );
    assert_eq!(
        identifier_resolution_target(writer.connection(), "id-resolved"),
        None,
        "the spooled writer must record no resolution outcome either"
    );
    std::fs::remove_dir_all(temp_dir).unwrap();
}

#[test]
fn spooled_scan_resolves_symbol_parent_ids() {
    // Guards parent_symbol_id resolution: a nested symbol whose parent exists must persist that
    // parent, a symbol whose parent is present in no file must persist NULL, and a top-level
    // symbol stays NULL. Pins the resolved values that the row-count tests never read back.
    let mut writer = open_writer();
    let mut file = file_with_symbols(
        "file-a",
        "src/a.rs",
        "hash-a",
        ["parent", "child", "orphan"],
    );
    file.symbols[1].parent_symbol_id = Some("file-a-symbol-0".to_string());
    file.symbols[2].parent_symbol_id = Some("does-not-exist".to_string());
    let snapshot_paths = vec![file.path.clone()];
    let temp_dir = unique_temp_dir("spooled-symbol-parent");
    std::fs::create_dir_all(&temp_dir).unwrap();
    let mut spool = ArtifactFileSpool::create(temp_dir.join("files.jsonl")).unwrap();
    spool.push(&file).unwrap();

    let result = writer
        .write_scan_spooled(
            revision(WriteOperation::Scan, Some(WriteMode::Incremental)),
            &snapshot_paths,
            &mut spool,
        )
        .unwrap();

    assert_eq!(result.rows_written.symbols, 3);
    assert_eq!(
        symbol_parent(writer.connection(), "file-a-symbol-1"),
        Some("file-a-symbol-0".to_string()),
        "a nested symbol must resolve its parent"
    );
    assert_eq!(
        symbol_parent(writer.connection(), "file-a-symbol-2"),
        None,
        "a parent present in no file must persist as NULL"
    );
    assert_eq!(
        symbol_parent(writer.connection(), "file-a-symbol-0"),
        None,
        "a top-level symbol has no parent"
    );
    std::fs::remove_dir_all(temp_dir).unwrap();
}

#[test]
fn spooled_scan_allows_child_symbols_before_parent_symbols() {
    let mut writer = open_writer();
    let mut file = file_with_symbols("file-a", "src/a.rs", "hash-a", ["child", "parent"]);
    file.symbols[0].parent_symbol_id = Some("file-a-symbol-1".to_string());

    let snapshot_paths = vec![file.path.clone()];
    let temp_dir = unique_temp_dir("spooled-child-before-parent");
    std::fs::create_dir_all(&temp_dir).unwrap();
    let mut spool = ArtifactFileSpool::create(temp_dir.join("files.jsonl")).unwrap();
    spool.push(&file).unwrap();

    writer
        .write_scan_spooled(
            revision(WriteOperation::Scan, Some(WriteMode::Incremental)),
            &snapshot_paths,
            &mut spool,
        )
        .unwrap();

    assert_eq!(
        symbol_parent(writer.connection(), "file-a-symbol-0").as_deref(),
        Some("file-a-symbol-1")
    );
    assert_eq!(foreign_key_violation_count(writer.connection()), 0);
    std::fs::remove_dir_all(temp_dir).unwrap();
}

#[test]
fn spooled_scan_restores_foreign_keys_enforcement_on_success() {
    // The spooled path may defer FK checks inside the transaction, but the connection-level FK
    // enforcement setting must stay ON for the durable artifact and subsequent writes.
    let mut writer = open_writer();
    assert_eq!(pragma_i64(writer.connection(), "foreign_keys"), 1);

    let file = file_with_all_rows("file-a", "src/a.rs", "hash-a");
    let snapshot_paths = vec![file.path.clone()];
    let temp_dir = unique_temp_dir("spooled-fk-success");
    std::fs::create_dir_all(&temp_dir).unwrap();
    let mut spool = ArtifactFileSpool::create(temp_dir.join("files.jsonl")).unwrap();
    spool.push(&file).unwrap();

    writer
        .write_scan_spooled(
            revision(WriteOperation::Scan, Some(WriteMode::Incremental)),
            &snapshot_paths,
            &mut spool,
        )
        .unwrap();

    assert_eq!(
        pragma_i64(writer.connection(), "foreign_keys"),
        1,
        "foreign-key enforcement must be restored after a successful spooled write"
    );
    std::fs::remove_dir_all(temp_dir).unwrap();
}

#[test]
fn spooled_scan_restores_foreign_keys_enforcement_on_error() {
    // Early-return error paths must not leave the connection-level FK setting changed.
    let mut writer = open_writer();
    assert_eq!(pragma_i64(writer.connection(), "foreign_keys"), 1);

    let file = file_with_symbols("file-a", "src/a.rs", "hash-a", ["alpha"]);
    let temp_dir = unique_temp_dir("spooled-fk-error");
    std::fs::create_dir_all(&temp_dir).unwrap();
    let mut spool = ArtifactFileSpool::create(temp_dir.join("files.jsonl")).unwrap();
    spool.push(&file).unwrap();

    let error = writer
        .write_scan_spooled(
            revision(WriteOperation::Scan, Some(WriteMode::Incremental)),
            &[],
            &mut spool,
        )
        .unwrap_err();
    assert!(matches!(
        error,
        ArtifactWriteError::SnapshotMissingSpooledPath { .. }
    ));
    assert_eq!(
        pragma_i64(writer.connection(), "foreign_keys"),
        1,
        "foreign-key enforcement must be restored even when the write returns an error"
    );
    std::fs::remove_dir_all(temp_dir).unwrap();
}

#[test]
fn spooled_scan_deletes_files_missing_from_snapshot_paths() {
    let mut writer = open_writer();
    writer
        .write_scan(
            revision(WriteOperation::Scan, Some(WriteMode::Incremental)),
            &[
                file_with_symbols("file-a", "src/a.rs", "hash-a", ["alpha"]),
                file_with_symbols("file-b", "src/b.rs", "hash-b", ["beta"]),
            ],
        )
        .unwrap();

    let file_b = file_with_symbols("file-b", "src/b.rs", "hash-b", ["wrong"]);
    let snapshot_paths = vec![file_b.path.clone()];
    let temp_dir = unique_temp_dir("spooled-deleted");
    std::fs::create_dir_all(&temp_dir).unwrap();
    let mut spool = ArtifactFileSpool::create(temp_dir.join("files.jsonl")).unwrap();
    spool.push(&file_b).unwrap();

    let result = writer
        .write_scan_spooled(
            revision(WriteOperation::Scan, Some(WriteMode::Incremental)),
            &snapshot_paths,
            &mut spool,
        )
        .unwrap();

    assert_eq!(result.transactions_committed, 1);
    assert_eq!(result.files_changed, 1);
    assert_eq!(result.files_deleted, 1);
    assert_eq!(result.files_skipped, 1);
    assert_eq!(result.rows_written.files, 0);
    assert_eq!(result.rows_written.revision_file_changes, 1);
    assert_eq!(
        symbols_for_path(writer.connection(), "src/a.rs"),
        Vec::<String>::new()
    );
    assert_eq!(
        symbols_for_path(writer.connection(), "src/b.rs"),
        vec!["beta"]
    );
    assert_eq!(
        latest_change(writer.connection(), "src/a.rs"),
        Some("deleted".to_string())
    );
    std::fs::remove_dir_all(temp_dir).unwrap();
}

#[test]
fn spooled_scan_deleting_cross_file_symbol_keeps_references_valid() {
    let mut writer = open_writer();
    let mut file_a = file_with_symbols("file-a", "src/a.rs", "hash-a", ["alpha"]);
    let file_b = file_with_symbols("file-b", "src/b.rs", "hash-b", ["beta"]);
    file_a.identifiers.push(ArtifactIdentifier {
        identifier_id: "file-a-identifier-to-b".to_string(),
        reference_site_id: "site-file-a-identifier-to-b".to_string(),
        name: "beta".to_string(),
        kind: "call".to_string(),
        ..ArtifactIdentifier::default()
    });
    file_a.relationships.push(ArtifactRelationship {
        relationship_id: "file-a-relationship-to-b".to_string(),
        reference_site_id: "site-file-a-relationship-to-b".to_string(),
        from_symbol_id: "file-a-symbol-0".to_string(),
        to_symbol_id: "file-b-symbol-0".to_string(),
        kind: "calls".to_string(),
        confidence: 1.0,
        ..ArtifactRelationship::default()
    });
    writer
        .write_scan(
            revision(WriteOperation::Scan, Some(WriteMode::Incremental)),
            &[file_a.clone(), file_b],
        )
        .unwrap();

    let snapshot_paths = vec![file_a.path.clone()];
    let temp_dir = unique_temp_dir("spooled-cross-file-delete");
    std::fs::create_dir_all(&temp_dir).unwrap();
    let mut spool = ArtifactFileSpool::create(temp_dir.join("files.jsonl")).unwrap();
    spool.push(&file_a).unwrap();

    writer
        .write_scan_spooled(
            revision(WriteOperation::Scan, Some(WriteMode::Incremental)),
            &snapshot_paths,
            &mut spool,
        )
        .unwrap();

    assert_eq!(foreign_key_violation_count(writer.connection()), 0);
    assert_eq!(
        identifier_containing(writer.connection(), "file-a-identifier-to-b"),
        None,
        "a surviving identifier must keep no reference to a deleted symbol"
    );
    assert_eq!(
        count(writer.connection(), "relationships"),
        0,
        "relationships to deleted symbols must cascade away"
    );
    std::fs::remove_dir_all(temp_dir).unwrap();
}

#[test]
fn spooled_scan_rejects_spooled_files_missing_from_snapshot_paths() {
    let mut writer = open_writer();
    writer
        .write_scan(
            revision(WriteOperation::Scan, Some(WriteMode::Incremental)),
            &[file_with_symbols("file-a", "src/a.rs", "hash-a", ["alpha"])],
        )
        .unwrap();

    let file_a = file_with_symbols("file-a", "src/a.rs", "hash-a2", ["alpha_v2"]);
    let temp_dir = unique_temp_dir("spooled-missing-snapshot-path");
    std::fs::create_dir_all(&temp_dir).unwrap();
    let mut spool = ArtifactFileSpool::create(temp_dir.join("files.jsonl")).unwrap();
    spool.push(&file_a).unwrap();

    let error = writer
        .write_scan_spooled(
            revision(WriteOperation::Scan, Some(WriteMode::Incremental)),
            &[],
            &mut spool,
        )
        .unwrap_err();

    assert!(matches!(
        error,
        ArtifactWriteError::SnapshotMissingSpooledPath { ref path } if path == "src/a.rs"
    ));
    assert_eq!(
        symbols_for_path(writer.connection(), "src/a.rs"),
        vec!["alpha"]
    );
    assert_eq!(count(writer.connection(), "extraction_revisions"), 1);
    std::fs::remove_dir_all(temp_dir).unwrap();
}

#[test]
fn spooled_scan_rejects_a_truncated_spool_missing_snapshot_paths() {
    let mut writer = open_writer();
    let file_a = file_with_symbols("file-a", "src/a.rs", "hash-a", ["alpha"]);
    let snapshot_paths = vec![file_a.path.clone(), "src/b.rs".to_string()];
    let temp_dir = unique_temp_dir("spooled-truncated");
    std::fs::create_dir_all(&temp_dir).unwrap();
    let mut spool = ArtifactFileSpool::create(temp_dir.join("files.jsonl")).unwrap();
    spool.push(&file_a).unwrap();

    let error = writer
        .write_scan_spooled(
            revision(WriteOperation::Scan, Some(WriteMode::Incremental)),
            &snapshot_paths,
            &mut spool,
        )
        .expect_err("a snapshot path the spool never carried must fail the write");

    assert!(matches!(
        error,
        ArtifactWriteError::SpoolMissingSnapshotPaths {
            spooled_paths: 1,
            snapshot_paths: 2,
        }
    ));
    assert_eq!(count(writer.connection(), "files"), 0);
    assert_eq!(count(writer.connection(), "extraction_revisions"), 0);
    std::fs::remove_dir_all(temp_dir).unwrap();
}

#[test]
fn scan_writes_a_wide_file_under_a_low_sqlite_variable_limit() {
    let mut writer = open_writer();
    writer
        .connection()
        .set_limit(Limit::SQLITE_LIMIT_VARIABLE_NUMBER, 64)
        .unwrap();
    let mut file = file_with_many_symbols("wide", "src/wide.rs", "hash-wide", 65);
    file.relationships = (1..65)
        .map(|index| ArtifactRelationship {
            relationship_id: format!("wide-relationship-{index}"),
            reference_site_id: format!("site-wide-relationship-{index}"),
            from_symbol_id: "wide-symbol-0".to_string(),
            to_symbol_id: format!("wide-symbol-{index}"),
            kind: "calls".to_string(),
            start_line: Some(index as i64),
            confidence: 1.0,
            ..ArtifactRelationship::default()
        })
        .collect();

    let result = writer
        .write_scan(
            revision(WriteOperation::Scan, Some(WriteMode::Incremental)),
            &[file],
        )
        .unwrap();

    assert_eq!(result.rows_written.symbols, 65);
    assert_eq!(result.rows_written.relationships, 64);
    assert_eq!(count(writer.connection(), "relationships"), 64);
}

#[test]
fn update_replaces_exactly_one_files_rows() {
    let mut writer = open_writer();
    writer
        .write_scan(
            revision(WriteOperation::Scan, Some(WriteMode::Incremental)),
            &[
                file_with_symbols("file-a", "src/a.rs", "hash-a", ["alpha", "helper"]),
                file_with_symbols("file-b", "src/b.rs", "hash-b", ["beta"]),
            ],
        )
        .unwrap();

    let result = writer
        .write_update(
            revision(WriteOperation::Update, Some(WriteMode::SingleFile)),
            &file_with_symbols("file-a", "src/a.rs", "hash-a2", ["alpha_v2"]),
        )
        .unwrap();

    assert_eq!(result.transactions_committed, 1);
    assert_eq!(result.files_changed, 1);
    assert_eq!(result.files_skipped, 0);
    assert_eq!(result.rows_written.files, 1);
    assert_eq!(result.rows_written.symbols, 1);
    assert_eq!(
        symbols_for_path(writer.connection(), "src/a.rs"),
        vec!["alpha_v2"]
    );
    assert_eq!(
        symbols_for_path(writer.connection(), "src/b.rs"),
        vec!["beta"]
    );
    assert_eq!(count(writer.connection(), "files"), 2);
}

#[test]
fn update_cleans_old_child_rows_for_replaced_file() {
    let mut writer = open_writer();
    writer
        .write_scan(
            revision(WriteOperation::Scan, Some(WriteMode::Incremental)),
            &[
                file_with_all_rows("file-a", "src/a.rs", "hash-a"),
                file_with_symbols("file-b", "src/b.rs", "hash-b", ["beta"]),
            ],
        )
        .unwrap();

    writer
        .write_update(
            revision(WriteOperation::Update, Some(WriteMode::SingleFile)),
            &file_with_symbols("file-a", "src/a.rs", "hash-a2", ["alpha_v2"]),
        )
        .unwrap();

    assert_eq!(
        symbols_for_path(writer.connection(), "src/a.rs"),
        vec!["alpha_v2"]
    );
    assert_eq!(
        symbols_for_path(writer.connection(), "src/b.rs"),
        vec!["beta"]
    );
    assert_child_tables_empty(writer.connection());
}

#[test]
fn delete_removes_exactly_one_files_rows() {
    let mut writer = open_writer();
    writer
        .write_scan(
            revision(WriteOperation::Scan, Some(WriteMode::Incremental)),
            &[
                file_with_symbols("file-a", "src/a.rs", "hash-a", ["alpha", "helper"]),
                file_with_symbols("file-b", "src/b.rs", "hash-b", ["beta"]),
            ],
        )
        .unwrap();

    let result = writer
        .delete_file(
            revision(WriteOperation::Delete, Some(WriteMode::SingleFile)),
            "src/a.rs",
        )
        .unwrap();

    assert_eq!(result.transactions_committed, 1);
    assert_eq!(result.files_changed, 1);
    assert_eq!(result.rows_written.revision_file_changes, 1);
    assert_eq!(
        symbols_for_path(writer.connection(), "src/a.rs"),
        Vec::<String>::new()
    );
    assert_eq!(
        symbols_for_path(writer.connection(), "src/b.rs"),
        vec!["beta"]
    );
    assert_eq!(count(writer.connection(), "files"), 1);
    assert_eq!(
        latest_change(writer.connection(), "src/a.rs"),
        Some("deleted".to_string())
    );
}

#[test]
fn delete_cleans_child_rows_for_one_file_only() {
    let mut writer = open_writer();
    writer
        .write_scan(
            revision(WriteOperation::Scan, Some(WriteMode::Incremental)),
            &[
                file_with_all_rows("file-a", "src/a.rs", "hash-a"),
                file_with_symbols("file-b", "src/b.rs", "hash-b", ["beta"]),
            ],
        )
        .unwrap();

    writer
        .delete_file(
            revision(WriteOperation::Delete, Some(WriteMode::SingleFile)),
            "src/a.rs",
        )
        .unwrap();

    assert_eq!(
        symbols_for_path(writer.connection(), "src/a.rs"),
        Vec::<String>::new()
    );
    assert_eq!(
        symbols_for_path(writer.connection(), "src/b.rs"),
        vec!["beta"]
    );
    assert_child_tables_empty(writer.connection());
}

#[test]
fn unchanged_file_hash_skips_row_churn_before_replacement() {
    let mut writer = open_writer();
    writer
        .write_scan(
            revision(WriteOperation::Scan, Some(WriteMode::Incremental)),
            &[file_with_symbols("file-a", "src/a.rs", "hash-a", ["alpha"])],
        )
        .unwrap();

    let result = writer
        .write_update(
            revision(WriteOperation::Update, Some(WriteMode::SingleFile)),
            &file_with_symbols("file-a", "src/a.rs", "hash-a", ["would_be_wrong"]),
        )
        .unwrap();

    assert_eq!(result.transactions_committed, 1);
    assert_eq!(result.files_changed, 0);
    assert_eq!(result.files_skipped, 1);
    assert_eq!(result.rows_written.files, 0);
    assert_eq!(
        symbols_for_path(writer.connection(), "src/a.rs"),
        vec!["alpha"]
    );
    assert_eq!(count(writer.connection(), "extraction_revisions"), 1);
}

#[test]
fn force_scan_rewrites_unchanged_hash_rows() {
    let mut writer = open_writer();
    writer
        .write_scan(
            revision(WriteOperation::Scan, Some(WriteMode::Incremental)),
            &[file_with_symbols("file-a", "src/a.rs", "hash-a", ["alpha"])],
        )
        .unwrap();

    let result = writer
        .write_scan(
            revision(WriteOperation::Scan, Some(WriteMode::Force)),
            &[file_with_symbols(
                "file-a",
                "src/a.rs",
                "hash-a",
                ["alpha_v2"],
            )],
        )
        .unwrap();

    assert_eq!(result.transactions_committed, 1);
    assert_eq!(result.files_changed, 1);
    assert_eq!(result.files_skipped, 0);
    assert_eq!(
        symbols_for_path(writer.connection(), "src/a.rs"),
        vec!["alpha_v2"]
    );
    assert_eq!(count(writer.connection(), "extraction_revisions"), 2);
    assert_eq!(
        latest_change(writer.connection(), "src/a.rs"),
        Some("updated".to_string())
    );
}

#[test]
fn writer_refuses_a_producer_generation_changed_after_open() {
    let mut writer = open_writer();
    writer
        .write_scan(
            revision(WriteOperation::Scan, Some(WriteMode::Incremental)),
            &[file_with_symbols("file-a", "src/a.rs", "hash-a", ["alpha"])],
        )
        .unwrap();
    writer
        .connection()
        .execute(
            "UPDATE artifact_metadata SET value = 'sha256:changed' WHERE key = 'capability_snapshot_fingerprint'",
            [],
        )
        .unwrap();

    let result = writer.write_scan(
        revision(WriteOperation::Scan, Some(WriteMode::Incremental)),
        &[file_with_symbols(
            "file-a",
            "src/a.rs",
            "hash-a2",
            ["alpha_v2"],
        )],
    );

    assert!(result.is_err());
    assert_eq!(
        symbols_for_path(writer.connection(), "src/a.rs"),
        vec!["alpha"]
    );
    assert_eq!(
        file_hash(writer.connection(), "src/a.rs"),
        Some("hash-a".to_string())
    );
    assert_eq!(count(writer.connection(), "extraction_revisions"), 1);
}

#[test]
fn writer_refuses_every_mutation_after_artifact_rebind() {
    let temp_dir = unique_temp_dir("writer-rebind-after-open");
    std::fs::create_dir_all(&temp_dir).unwrap();
    let db_path = temp_dir.join("artifact.sqlite");
    let metadata = artifact_metadata();
    let mut writer = ArtifactWriter::open_path(&db_path, metadata.clone()).unwrap();
    let original = file_with_symbols("file-a", "src/a.rs", "hash-a", ["alpha"]);
    writer
        .write_scan(
            revision(WriteOperation::Scan, Some(WriteMode::Incremental)),
            std::slice::from_ref(&original),
        )
        .unwrap();

    apply_test_rebind(&db_path, &metadata);

    let changed = file_with_symbols("file-a", "src/a.rs", "hash-a2", ["alpha_v2"]);
    let update = writer.write_update(revision(WriteOperation::Update, None), &changed);
    assert_artifact_identity_changed(update);
    assert_artifact_identity_changed(
        writer.delete_file(revision(WriteOperation::Delete, None), "src/a.rs"),
    );
    assert_artifact_identity_changed(writer.write_scan(
        revision(WriteOperation::Scan, Some(WriteMode::Force)),
        std::slice::from_ref(&changed),
    ));

    let spooled = file_with_symbols("file-b", "src/b.rs", "hash-b", ["beta"]);
    let snapshot_paths = vec![spooled.path.clone()];
    let spool_dir = unique_temp_dir("writer-rebind-spool");
    std::fs::create_dir_all(&spool_dir).unwrap();
    let mut spool = ArtifactFileSpool::create(spool_dir.join("files.spool")).unwrap();
    spool.push(&spooled).unwrap();
    assert_artifact_identity_changed(writer.write_scan_spooled(
        revision(WriteOperation::Scan, Some(WriteMode::Incremental)),
        &snapshot_paths,
        &mut spool,
    ));
    assert_artifact_identity_changed(
        writer.sync_capability_snapshot(&one_language_capability_snapshot()),
    );

    assert_rebound_metadata(writer.connection());
    assert_eq!(
        symbols_for_path(writer.connection(), "src/a.rs"),
        vec!["alpha"]
    );
    assert_eq!(
        file_hash(writer.connection(), "src/a.rs"),
        Some("hash-a".to_string())
    );
    assert_eq!(file_hash(writer.connection(), "src/b.rs"), None);
    assert_eq!(count(writer.connection(), "files"), 1);
    assert_eq!(count(writer.connection(), "extraction_revisions"), 1);
    assert_eq!(count(writer.connection(), "parser_inventory"), 0);

    drop(writer);
    drop(spool);
    std::fs::remove_dir_all(spool_dir).unwrap();
    std::fs::remove_dir_all(temp_dir).unwrap();
}

#[test]
fn writer_refuses_stale_metadata_passed_to_open_after_rebind() {
    let temp_dir = unique_temp_dir("writer-rebind-before-open");
    std::fs::create_dir_all(&temp_dir).unwrap();
    let db_path = temp_dir.join("artifact.sqlite");
    let metadata = artifact_metadata();
    let mut initial_writer = ArtifactWriter::open_path(&db_path, metadata.clone()).unwrap();
    initial_writer
        .write_scan(
            revision(WriteOperation::Scan, Some(WriteMode::Incremental)),
            &[file_with_symbols("file-a", "src/a.rs", "hash-a", ["alpha"])],
        )
        .unwrap();
    initial_writer.close().unwrap();

    apply_test_rebind(&db_path, &metadata);

    let mut writer = ArtifactWriter::open_path(&db_path, metadata).unwrap();
    let result = writer.write_update(
        revision(WriteOperation::Update, None),
        &file_with_symbols("file-a", "src/a.rs", "hash-a2", ["alpha_v2"]),
    );
    assert_artifact_identity_changed(result);
    assert_rebound_metadata(writer.connection());
    assert_eq!(
        symbols_for_path(writer.connection(), "src/a.rs"),
        vec!["alpha"]
    );
    assert_eq!(
        file_hash(writer.connection(), "src/a.rs"),
        Some("hash-a".to_string())
    );
    assert_eq!(count(writer.connection(), "extraction_revisions"), 1);

    drop(writer);
    std::fs::remove_dir_all(temp_dir).unwrap();
}

#[test]
fn staged_full_rebuild_rejects_non_force_mutations() {
    let temp_dir = unique_temp_dir("staged-full-rebuild-guards");
    std::fs::create_dir_all(&temp_dir).unwrap();
    let db_path = temp_dir.join("artifact.sqlite");
    let old_metadata = artifact_metadata();
    let mut initial_writer = ArtifactWriter::open_path(&db_path, old_metadata.clone()).unwrap();
    initial_writer
        .write_scan(
            revision(WriteOperation::Scan, Some(WriteMode::Incremental)),
            &[file_with_symbols("file-a", "src/a.rs", "hash-a", ["alpha"])],
        )
        .unwrap();
    initial_writer.close().unwrap();

    let mut target_metadata = old_metadata.clone();
    target_metadata.artifact_id = "artifact-new-root".to_string();
    target_metadata.root_path = "/new-root".to_string();
    let mut writer = ArtifactWriter::open_path(&db_path, target_metadata).unwrap();
    writer.stage_full_rebuild(&old_metadata);

    let changed = file_with_symbols("file-a", "src/a.rs", "hash-a2", ["alpha_v2"]);
    assert!(matches!(
        writer.write_update(revision(WriteOperation::Update, None), &changed),
        Err(ArtifactWriteError::FullRebuildRequiresForce)
    ));
    assert!(matches!(
        writer.delete_file(revision(WriteOperation::Delete, None), "src/a.rs"),
        Err(ArtifactWriteError::FullRebuildRequiresForce)
    ));
    assert!(matches!(
        writer.sync_capability_snapshot(&one_language_capability_snapshot()),
        Err(ArtifactWriteError::FullRebuildRequiresForce)
    ));
    assert!(matches!(
        writer.write_scan(
            revision(WriteOperation::Scan, Some(WriteMode::Incremental)),
            std::slice::from_ref(&changed),
        ),
        Err(ArtifactWriteError::FullRebuildRequiresForce)
    ));
    assert_eq!(
        symbols_for_path(writer.connection(), "src/a.rs"),
        vec!["alpha"]
    );
    assert_eq!(count(writer.connection(), "extraction_revisions"), 1);

    drop(writer);
    std::fs::remove_dir_all(temp_dir).unwrap();
}

#[test]
fn staged_force_rebuild_resets_atomically_and_accepts_writer_reuse() {
    let temp_dir = unique_temp_dir("staged-full-rebuild");
    std::fs::create_dir_all(&temp_dir).unwrap();
    let db_path = temp_dir.join("artifact.sqlite");
    let old_metadata = artifact_metadata();
    let mut initial_writer = ArtifactWriter::open_path(&db_path, old_metadata.clone()).unwrap();
    initial_writer
        .sync_capability_snapshot(&old_language_capability_snapshot())
        .unwrap();
    initial_writer.stage_index_level("full");
    initial_writer
        .write_scan(
            revision(WriteOperation::Scan, Some(WriteMode::Incremental)),
            &[file_with_symbols(
                "old-file",
                "src/old.rs",
                "old-hash",
                ["old_symbol"],
            )],
        )
        .unwrap();
    initial_writer
        .connection()
        .execute(
            "INSERT INTO artifact_metadata (key, value) VALUES ('rebound_from_root', '/before')",
            [],
        )
        .unwrap();
    initial_writer
        .connection()
        .execute(
            "CREATE TRIGGER fail_target_root_update BEFORE INSERT ON artifact_metadata \
             WHEN NEW.key = 'root_path' AND NEW.value = '/new-root' \
             BEGIN SELECT RAISE(ABORT, 'target metadata rejected'); END",
            [],
        )
        .unwrap();
    initial_writer.close().unwrap();

    let mut target_metadata = old_metadata.clone();
    target_metadata.artifact_id = "artifact-new-root".to_string();
    target_metadata.root_path = "/new-root".to_string();
    target_metadata.binary_version = "julie-extract 0.2.0".to_string();
    target_metadata.parser_inventory_fingerprint = "sha256:new-parser".to_string();
    target_metadata.capability_snapshot_fingerprint = "sha256:new-capability".to_string();
    target_metadata.updated_at = "2026-06-02T00:00:00Z".to_string();
    let mut writer = ArtifactWriter::open_path(&db_path, target_metadata.clone()).unwrap();
    writer.expect_producer_generation(&old_metadata);
    writer.stage_full_rebuild(&old_metadata);
    writer.stage_capability_snapshot(one_language_capability_snapshot());
    writer.stage_index_level("symbols");
    let fresh_file = file_with_symbols("new-file", "src/new.rs", "new-hash", ["new_symbol"]);
    let snapshot_paths = vec![fresh_file.path.clone()];
    let spool_dir = unique_temp_dir("staged-full-rebuild-spool");
    std::fs::create_dir_all(&spool_dir).unwrap();
    let mut spool = ArtifactFileSpool::create(spool_dir.join("files.spool")).unwrap();
    spool.push(&fresh_file).unwrap();

    let failed = writer.write_scan_spooled_preserving_missing_paths(
        revision(WriteOperation::Scan, Some(WriteMode::Force)),
        &snapshot_paths,
        &[],
        &mut spool,
    );
    assert!(matches!(failed, Err(ArtifactWriteError::Sqlite(_))));
    assert_eq!(
        writer
            .connection()
            .query_row(
                "SELECT value FROM artifact_metadata WHERE key = 'artifact_id'",
                [],
                |row| row.get::<_, String>(0),
            )
            .unwrap(),
        old_metadata.artifact_id
    );
    assert_eq!(
        file_hash(writer.connection(), "src/old.rs"),
        Some("old-hash".to_string())
    );
    assert_eq!(file_hash(writer.connection(), "src/new.rs"), None);
    assert_eq!(count(writer.connection(), "extraction_revisions"), 1);
    assert_eq!(count(writer.connection(), "language_capabilities"), 1);
    assert_eq!(
        writer
            .connection()
            .query_row(
                "SELECT value FROM artifact_metadata WHERE key = 'index_level'",
                [],
                |row| row.get::<_, String>(0),
            )
            .unwrap(),
        "full"
    );
    assert_eq!(
        writer
            .connection()
            .query_row(
                "SELECT value FROM artifact_metadata WHERE key = 'rebound_from_root'",
                [],
                |row| row.get::<_, String>(0),
            )
            .unwrap(),
        "/before"
    );

    writer
        .connection()
        .execute("DROP TRIGGER fail_target_root_update", [])
        .unwrap();
    writer.stage_capability_snapshot(one_language_capability_snapshot());
    writer
        .write_scan_spooled_preserving_missing_paths(
            revision(WriteOperation::Scan, Some(WriteMode::Force)),
            &snapshot_paths,
            &[],
            &mut spool,
        )
        .unwrap();

    assert_eq!(
        writer
            .connection()
            .query_row(
                "SELECT value FROM artifact_metadata WHERE key = 'artifact_id'",
                [],
                |row| row.get::<_, String>(0),
            )
            .unwrap(),
        target_metadata.artifact_id
    );
    assert_eq!(
        writer
            .connection()
            .query_row(
                "SELECT value FROM artifact_metadata WHERE key = 'root_path'",
                [],
                |row| row.get::<_, String>(0),
            )
            .unwrap(),
        "/new-root"
    );
    assert_eq!(count(writer.connection(), "extraction_revisions"), 1);
    assert_eq!(count(writer.connection(), "revision_file_changes"), 1);
    assert_eq!(count(writer.connection(), "files"), 1);
    assert_eq!(file_hash(writer.connection(), "src/old.rs"), None);
    assert_eq!(
        file_hash(writer.connection(), "src/new.rs"),
        Some("new-hash".to_string())
    );
    assert_eq!(count(writer.connection(), "language_capabilities"), 1);
    assert_eq!(
        writer
            .connection()
            .query_row("SELECT language FROM language_capabilities", [], |row| {
                row.get::<_, String>(0)
            },)
            .unwrap(),
        "rust"
    );
    assert_eq!(
        writer
            .connection()
            .query_row(
                "SELECT value FROM artifact_metadata WHERE key = 'index_level'",
                [],
                |row| row.get::<_, String>(0),
            )
            .unwrap(),
        "symbols"
    );
    for key in [
        "rebound_from_root",
        "rebound_from_artifact_id",
        "rebound_at",
    ] {
        assert_eq!(
            writer
                .connection()
                .query_row(
                    "SELECT COUNT(*) FROM artifact_metadata WHERE key = ?1",
                    [key],
                    |row| row.get::<_, i64>(0),
                )
                .unwrap(),
            0
        );
    }

    writer
        .write_update(
            revision(WriteOperation::Update, None),
            &file_with_symbols("new-file", "src/new.rs", "new-hash-2", ["new_symbol_v2"]),
        )
        .unwrap();
    assert_eq!(count(writer.connection(), "extraction_revisions"), 2);
    assert_eq!(
        symbols_for_path(writer.connection(), "src/new.rs"),
        vec!["new_symbol_v2"]
    );

    drop(writer);
    drop(spool);
    std::fs::remove_dir_all(spool_dir).unwrap();
    std::fs::remove_dir_all(temp_dir).unwrap();
}

#[test]
fn staged_force_rebuild_refuses_stale_original_identity() {
    let temp_dir = unique_temp_dir("staged-full-rebuild-stale-id");
    std::fs::create_dir_all(&temp_dir).unwrap();
    let db_path = temp_dir.join("artifact.sqlite");
    let old_metadata = artifact_metadata();
    let mut original = ArtifactWriter::open_path(&db_path, old_metadata.clone()).unwrap();
    original
        .write_scan(
            revision(WriteOperation::Scan, Some(WriteMode::Incremental)),
            &[file_with_symbols("file-a", "src/a.rs", "hash-a", ["alpha"])],
        )
        .unwrap();
    original.close().unwrap();

    let mut target_metadata = old_metadata.clone();
    target_metadata.artifact_id = "artifact-target".to_string();
    target_metadata.root_path = "/target".to_string();
    let mut writer = ArtifactWriter::open_path(&db_path, target_metadata).unwrap();
    writer.stage_full_rebuild(&old_metadata);
    apply_test_rebind(&db_path, &old_metadata);
    let empty_dir = unique_temp_dir("staged-full-rebuild-empty-spool");
    std::fs::create_dir_all(&empty_dir).unwrap();
    let mut spool = ArtifactFileSpool::create(empty_dir.join("files.spool")).unwrap();

    let result = writer.write_scan_spooled_preserving_missing_paths(
        revision(WriteOperation::Scan, Some(WriteMode::Force)),
        &[],
        &[],
        &mut spool,
    );

    assert_artifact_identity_changed(result);
    assert_rebound_metadata(writer.connection());
    assert_eq!(
        file_hash(writer.connection(), "src/a.rs"),
        Some("hash-a".to_string())
    );
    assert_eq!(count(writer.connection(), "extraction_revisions"), 1);

    drop(writer);
    drop(spool);
    std::fs::remove_dir_all(empty_dir).unwrap();
    std::fs::remove_dir_all(temp_dir).unwrap();
}

#[test]
fn staged_force_rebuild_of_empty_snapshot_commits_new_revision() {
    let temp_dir = unique_temp_dir("staged-full-rebuild-empty");
    std::fs::create_dir_all(&temp_dir).unwrap();
    let db_path = temp_dir.join("artifact.sqlite");
    let old_metadata = artifact_metadata();
    let mut original = ArtifactWriter::open_path(&db_path, old_metadata.clone()).unwrap();
    original
        .write_scan(
            revision(WriteOperation::Scan, Some(WriteMode::Incremental)),
            &[file_with_symbols(
                "old-file",
                "src/old.rs",
                "old-hash",
                ["old_symbol"],
            )],
        )
        .unwrap();
    original.close().unwrap();

    let mut target_metadata = old_metadata.clone();
    target_metadata.artifact_id = "artifact-empty-target".to_string();
    target_metadata.root_path = "/empty-target".to_string();
    let mut writer = ArtifactWriter::open_path(&db_path, target_metadata.clone()).unwrap();
    writer.stage_full_rebuild(&old_metadata);
    let spool_dir = unique_temp_dir("staged-full-rebuild-empty-snapshot");
    std::fs::create_dir_all(&spool_dir).unwrap();
    let mut spool = ArtifactFileSpool::create(spool_dir.join("files.spool")).unwrap();

    let result = writer
        .write_scan_spooled_preserving_missing_paths(
            revision(WriteOperation::Scan, Some(WriteMode::Force)),
            &[],
            &[],
            &mut spool,
        )
        .unwrap();

    assert!(result.revision_id.is_some());
    assert_eq!(count(writer.connection(), "files"), 0);
    assert_eq!(count(writer.connection(), "extraction_revisions"), 1);
    assert_eq!(count(writer.connection(), "language_capabilities"), 0);
    assert_eq!(
        writer
            .connection()
            .query_row(
                "SELECT value FROM artifact_metadata WHERE key = 'artifact_id'",
                [],
                |row| row.get::<_, String>(0),
            )
            .unwrap(),
        target_metadata.artifact_id
    );

    drop(writer);
    drop(spool);
    std::fs::remove_dir_all(spool_dir).unwrap();
    std::fs::remove_dir_all(temp_dir).unwrap();
}

#[test]
fn force_scan_rejects_new_failed_preserved_files_during_generation_change() {
    let old_metadata = artifact_metadata();
    let mut target_metadata = old_metadata.clone();
    target_metadata.capability_snapshot_fingerprint = "sha256:new-capability".to_string();
    let mut writer = ArtifactWriter::open_in_memory(target_metadata).unwrap();
    writer
        .write_scan(
            revision(WriteOperation::Scan, Some(WriteMode::Incremental)),
            &[file_with_symbols("file-a", "src/a.rs", "hash-a", ["alpha"])],
        )
        .unwrap();
    writer
        .connection()
        .execute(
            "UPDATE artifact_metadata SET value = ?1 WHERE key = 'capability_snapshot_fingerprint'",
            [&old_metadata.capability_snapshot_fingerprint],
        )
        .unwrap();
    writer.expect_producer_generation(&old_metadata);
    let mut failed = file_with_symbols("file-b", "src/b.rs", "hash-b", []);
    failed.status = FileStatus::FailedPreserved;

    let error = writer
        .write_scan(
            revision(WriteOperation::Scan, Some(WriteMode::Force)),
            &[
                file_with_symbols("file-a", "src/a.rs", "hash-a", ["alpha_v2"]),
                failed,
            ],
        )
        .unwrap_err();

    assert!(matches!(
        error,
        ArtifactWriteError::IncompleteProducerRefresh { ref path } if path == "src/b.rs"
    ));
    assert_eq!(
        writer
            .connection()
            .query_row(
                "SELECT value FROM artifact_metadata WHERE key = 'capability_snapshot_fingerprint'",
                [],
                |row| row.get::<_, String>(0),
            )
            .unwrap(),
        old_metadata.capability_snapshot_fingerprint
    );
    assert_eq!(
        symbols_for_path(writer.connection(), "src/a.rs"),
        vec!["alpha"]
    );
    assert_eq!(
        symbols_for_path(writer.connection(), "src/b.rs"),
        Vec::<String>::new()
    );
    assert_eq!(count(writer.connection(), "extraction_revisions"), 1);
}

#[test]
fn writer_accepts_same_generation_write_after_force_refresh() {
    let temp_dir = unique_temp_dir("producer-generation-refresh");
    std::fs::create_dir_all(&temp_dir).unwrap();
    let db_path = temp_dir.join("artifact.sqlite");
    let old_metadata = artifact_metadata();
    let mut current_metadata = old_metadata.clone();
    current_metadata.capability_snapshot_fingerprint = "sha256:new-capability".to_string();

    let mut original = ArtifactWriter::open_path(&db_path, old_metadata.clone()).unwrap();
    original
        .write_scan(
            revision(WriteOperation::Scan, Some(WriteMode::Incremental)),
            &[file_with_symbols("file-a", "src/a.rs", "hash-a", ["alpha"])],
        )
        .unwrap();
    drop(original);

    let mut writer = ArtifactWriter::open_path(&db_path, current_metadata).unwrap();
    writer.expect_producer_generation(&old_metadata);
    writer
        .write_scan(
            revision(WriteOperation::Scan, Some(WriteMode::Force)),
            &[file_with_symbols(
                "file-a",
                "src/a.rs",
                "hash-a",
                ["alpha_v2"],
            )],
        )
        .unwrap();
    let result = writer.write_scan(
        revision(WriteOperation::Scan, Some(WriteMode::Incremental)),
        &[file_with_symbols(
            "file-a",
            "src/a.rs",
            "hash-a2",
            ["alpha_v3"],
        )],
    );

    assert!(result.is_ok());
    assert_eq!(
        symbols_for_path(writer.connection(), "src/a.rs"),
        vec!["alpha_v3"]
    );
    assert_eq!(
        writer
            .connection()
            .query_row(
                "SELECT value FROM artifact_metadata WHERE key = 'capability_snapshot_fingerprint'",
                [],
                |row| row.get::<_, String>(0),
            )
            .unwrap(),
        "sha256:new-capability"
    );
    drop(writer);
    std::fs::remove_dir_all(temp_dir).unwrap();
}

#[test]
fn staged_old_generation_rejects_every_non_force_mutation() {
    let old_metadata = artifact_metadata();
    let mut target_metadata = old_metadata.clone();
    target_metadata.capability_snapshot_fingerprint = "sha256:new-capability".to_string();
    let mut writer = ArtifactWriter::open_in_memory(target_metadata).unwrap();
    writer
        .write_scan(
            revision(WriteOperation::Scan, Some(WriteMode::Incremental)),
            &[file_with_symbols("file-a", "src/a.rs", "hash-a", ["alpha"])],
        )
        .unwrap();
    writer
        .connection()
        .execute(
            "UPDATE artifact_metadata SET value = ?1 WHERE key = 'capability_snapshot_fingerprint'",
            [&old_metadata.capability_snapshot_fingerprint],
        )
        .unwrap();
    writer.expect_producer_generation(&old_metadata);

    let scan_error = writer
        .write_scan(
            revision(WriteOperation::Scan, Some(WriteMode::Incremental)),
            &[file_with_symbols(
                "file-a",
                "src/a.rs",
                "hash-a2",
                ["alpha_v2"],
            )],
        )
        .unwrap_err();
    let update_error = writer
        .write_update(
            revision(WriteOperation::Update, Some(WriteMode::SingleFile)),
            &file_with_symbols("file-a", "src/a.rs", "hash-a2", ["alpha_v2"]),
        )
        .unwrap_err();
    let delete_error = writer
        .delete_file(
            revision(WriteOperation::Delete, Some(WriteMode::SingleFile)),
            "src/a.rs",
        )
        .unwrap_err();
    let capability_error = writer
        .sync_capability_snapshot(&ArtifactCapabilitySnapshot::default())
        .unwrap_err();

    assert!(matches!(
        scan_error,
        ArtifactWriteError::ProducerGenerationChanged
    ));
    assert!(matches!(
        update_error,
        ArtifactWriteError::ProducerGenerationChanged
    ));
    assert!(matches!(
        delete_error,
        ArtifactWriteError::ProducerGenerationChanged
    ));
    assert!(matches!(
        capability_error,
        ArtifactWriteError::ProducerGenerationChanged
    ));
    assert_eq!(
        symbols_for_path(writer.connection(), "src/a.rs"),
        vec!["alpha"]
    );
    assert_eq!(count(writer.connection(), "extraction_revisions"), 1);
}

#[test]
fn data_loss_guard_preserves_known_good_rows_on_parser_failure_evidence() {
    let mut writer = open_writer();
    writer
        .write_scan(
            revision(WriteOperation::Scan, Some(WriteMode::Incremental)),
            &[file_with_symbols("file-a", "src/a.rs", "hash-a", ["alpha"])],
        )
        .unwrap();

    let failed = ArtifactFile {
        status: FileStatus::FailedPreserved,
        content_hash: "hash-a2".to_string(),
        symbols: Vec::new(),
        ..file_with_symbols("file-a", "src/a.rs", "hash-a2", [])
    };
    let error = writer
        .write_update(
            revision(WriteOperation::Update, Some(WriteMode::SingleFile)),
            &failed,
        )
        .unwrap_err();

    assert!(matches!(
        error,
        ArtifactWriteError::DataLossGuard { ref path, .. } if path == "src/a.rs"
    ));
    assert_eq!(
        symbols_for_path(writer.connection(), "src/a.rs"),
        vec!["alpha"]
    );
    assert_eq!(
        file_hash(writer.connection(), "src/a.rs"),
        Some("hash-a".to_string())
    );
    assert_eq!(count(writer.connection(), "extraction_revisions"), 1);
}

#[test]
fn capability_snapshot_sync_writes_static_rows_once() {
    let mut writer = open_writer();
    let snapshot = one_language_capability_snapshot();

    let first = writer.sync_capability_snapshot(&snapshot).unwrap();

    assert_eq!(first.parser_inventory, 1);
    assert_eq!(first.language_capabilities, 1);
    assert_eq!(first.language_capability_fixtures, 1);
    assert_eq!(first.language_capability_gaps, 1);
    assert_eq!(count(writer.connection(), "parser_inventory"), 1);
    assert_eq!(count(writer.connection(), "language_capabilities"), 1);
    assert_eq!(
        count(writer.connection(), "language_capability_fixtures"),
        1
    );
    assert_eq!(count(writer.connection(), "language_capability_gaps"), 1);
    assert_eq!(count(writer.connection(), "extraction_revisions"), 0);
    let stored_kind_coverage: String = writer
        .connection()
        .query_row(
            "SELECT kind_coverage_json FROM language_capabilities WHERE language = 'rust'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    let stored_kind_coverage: serde_json::Value =
        serde_json::from_str(&stored_kind_coverage).unwrap();
    assert_eq!(
        stored_kind_coverage, snapshot.languages[0].kind_coverage,
        "SQLite kind_coverage_json must preserve the exact kind_coverage object"
    );

    let second = writer.sync_capability_snapshot(&snapshot).unwrap();

    assert!(!second.has_rows());
    assert_eq!(count(writer.connection(), "parser_inventory"), 1);
    assert_eq!(count(writer.connection(), "language_capabilities"), 1);
    assert_eq!(
        count(writer.connection(), "language_capability_fixtures"),
        1
    );
    assert_eq!(count(writer.connection(), "language_capability_gaps"), 1);
    assert_eq!(count(writer.connection(), "extraction_revisions"), 0);
}

#[test]
fn write_scan_stamps_the_staged_index_level_once_and_refuses_a_different_one() {
    let mut writer = open_writer();
    writer.stage_index_level("full");
    writer
        .write_scan(
            revision(WriteOperation::Scan, Some(WriteMode::Incremental)),
            &[file_with_symbols(
                "file-a",
                "src/a.rs",
                "blake3:a",
                ["alpha"],
            )],
        )
        .unwrap();
    let recorded: String = writer
        .connection()
        .query_row(
            "SELECT value FROM artifact_metadata WHERE key = 'index_level'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(recorded, "full");

    // The concurrent-first-scan shape: this scan chose its level before another scan committed a
    // different one. The write must abort instead of restamping the artifact around foreign rows.
    writer.stage_index_level("symbols");
    let error = writer
        .write_scan(
            revision(WriteOperation::Scan, Some(WriteMode::Incremental)),
            &[
                file_with_symbols("file-a", "src/a.rs", "blake3:a", ["alpha"]),
                file_with_symbols("file-b", "src/b.rs", "blake3:b", ["beta"]),
            ],
        )
        .unwrap_err();
    assert!(matches!(
        error,
        ArtifactWriteError::IndexLevelConflict { ref recorded, ref staged }
            if recorded == "full" && staged == "symbols"
    ));
    let file_b_rows: i64 = writer
        .connection()
        .query_row(
            "SELECT COUNT(*) FROM files WHERE file_id = 'file-b'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(
        file_b_rows, 0,
        "the aborted write must leave no rows behind"
    );

    // Re-staging the recorded level is not a conflict: the delta proceeds.
    writer.stage_index_level("full");
    writer
        .write_scan(
            revision(WriteOperation::Scan, Some(WriteMode::Incremental)),
            &[
                file_with_symbols("file-a", "src/a.rs", "blake3:a", ["alpha"]),
                file_with_symbols("file-b", "src/b.rs", "blake3:b", ["beta"]),
            ],
        )
        .unwrap();
}

fn open_writer() -> ArtifactWriter {
    ArtifactWriter::open_in_memory(artifact_metadata()).unwrap()
}

fn artifact_metadata() -> ArtifactMetadata {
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

fn apply_test_rebind(db_path: &Path, metadata: &ArtifactMetadata) {
    let mut connection = Connection::open(db_path).unwrap();
    let transaction = connection.transaction().unwrap();
    apply_rebind(
        &transaction,
        &RebindMetadata {
            previous_root: &metadata.root_path,
            previous_artifact_id: &metadata.artifact_id,
            new_root: "/rebound",
            new_artifact_id: "artifact-after-rebind",
            rebound_at: "2026-06-01T00:00:00Z",
        },
    )
    .unwrap();
    transaction.commit().unwrap();
}

fn assert_rebound_metadata(connection: &Connection) {
    for (key, expected) in [
        ("artifact_id", "artifact-after-rebind"),
        ("root_path", "/rebound"),
        ("updated_at", "2026-06-01T00:00:00Z"),
    ] {
        let actual: String = connection
            .query_row(
                "SELECT value FROM artifact_metadata WHERE key = ?1",
                [key],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(actual, expected);
    }
}

fn assert_artifact_identity_changed<T>(result: Result<T, ArtifactWriteError>) {
    match result {
        Err(ArtifactWriteError::ArtifactIdentityChanged { expected, found }) => {
            assert_eq!(expected, "artifact-writer-test");
            assert_eq!(found.as_deref(), Some("artifact-after-rebind"));
        }
        Err(error) => panic!("unexpected writer error: {error}"),
        Ok(_) => panic!("write succeeded after artifact identity changed"),
    }
}

fn unique_temp_dir(name: &str) -> PathBuf {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    std::env::temp_dir().join(format!("{name}-{}-{nanos}", std::process::id()))
}

fn wal_path(db_path: &std::path::Path) -> PathBuf {
    let mut path = db_path.as_os_str().to_os_string();
    path.push("-wal");
    PathBuf::from(path)
}

fn pragma_i64(connection: &Connection, name: &str) -> i64 {
    connection
        .query_row(&format!("PRAGMA {name}"), [], |row| row.get(0))
        .unwrap()
}

fn pragma_text(connection: &Connection, name: &str) -> String {
    connection
        .query_row(&format!("PRAGMA {name}"), [], |row| row.get(0))
        .unwrap()
}

fn one_language_capability_snapshot() -> ArtifactCapabilitySnapshot {
    ArtifactCapabilitySnapshot {
        parser_inventory: vec![ArtifactParserInventoryRow {
            language: "rust".to_string(),
            parser_package: "tree-sitter-rust".to_string(),
            parser_version: Some("0.24.2".to_string()),
            grammar_version: None,
            source: Some("capability_snapshot".to_string()),
            metadata: Some(json!({"dependency_status": "current"})),
        }],
        languages: vec![ArtifactLanguageCapabilityRow {
            language: "rust".to_string(),
            parser_package: "tree-sitter-rust".to_string(),
            extensions: vec!["rs".to_string()],
            dependency_status: "current".to_string(),
            target_capabilities: ArtifactCapabilityFlags {
                symbols: true,
                relationships: true,
                pending_relationships: true,
                identifiers: true,
                types: true,
            },
            actual_capabilities: ArtifactCapabilityFlags {
                symbols: true,
                relationships: true,
                pending_relationships: true,
                identifiers: true,
                types: true,
            },
            kind_coverage: json!({
                "symbols": {"supported": ["function"], "not_applicable": [], "open_gaps": []},
                "relationships": {"supported": ["calls"], "not_applicable": [], "open_gaps": []},
                "identifiers": {"supported": ["call"], "not_applicable": [], "open_gaps": []},
                "body_spans": {"supported": ["function"], "not_applicable": [], "open_gaps": []},
                "test_detection": {
                    "supported": [],
                    "not_applicable": [],
                    "open_gaps": [
                        {
                            "kind": "test_case",
                            "reason": "No registered rust golden expected artifact currently emits is_test=true.",
                            "required_closure": "determine language-native applicability for test_case, then either record source-backed not_applicable or register a golden fixture that emits is_test=true",
                            "planned_closure_task": "docs/plans/2026-07-09-test-detection-golden-closure-implementation-plan.md"
                        },
                        {
                            "kind": "test_container",
                            "reason": "No registered rust golden expected artifact currently emits test_container=true.",
                            "required_closure": "determine language-native applicability for test_container, then either record source-backed not_applicable or register a golden fixture that emits test_container=true",
                            "planned_closure_task": "docs/plans/2026-07-09-test-detection-golden-closure-implementation-plan.md"
                        },
                        {
                            "kind": "test_lifecycle",
                            "reason": "No registered rust golden expected artifact currently emits test_lifecycle=true.",
                            "required_closure": "determine language-native applicability for test_lifecycle, then either record source-backed not_applicable or register a golden fixture that emits test_lifecycle=true",
                            "planned_closure_task": "docs/plans/2026-07-09-test-detection-golden-closure-implementation-plan.md"
                        }
                    ]
                }
            }),
            fixtures: vec![ArtifactLanguageCapabilityFixtureRow {
                fixture_name: "basic".to_string(),
                source_path: "fixtures/extraction/rust/basic/source.rs".to_string(),
                expected_path: "fixtures/extraction/rust/basic/expected.json".to_string(),
            }],
            gaps: vec![ArtifactLanguageCapabilityGapRow {
                gap_id: "rust:types".to_string(),
                capability: "types".to_string(),
                status: CapabilityGapStatus::Open,
                reason: "test gap".to_string(),
                required_closure: "add fixture evidence".to_string(),
                evidence: json!({"fixture": "basic"}),
            }],
        }],
    }
}

fn old_language_capability_snapshot() -> ArtifactCapabilitySnapshot {
    let mut snapshot = one_language_capability_snapshot();
    snapshot.parser_inventory[0].language = "old-language".to_string();
    snapshot.languages[0].language = "old-language".to_string();
    snapshot
}

fn revision(operation: WriteOperation, mode: Option<WriteMode>) -> RevisionInput {
    RevisionInput {
        operation,
        mode,
        started_at: "2026-05-31T19:20:00Z".to_string(),
        completed_at: "2026-05-31T19:20:01Z".to_string(),
        binary_version: "julie-extract 0.1.0".to_string(),
        input_root: Some("/repo".to_string()),
    }
}

fn file_with_symbols<const N: usize>(
    file_id: &str,
    path: &str,
    hash: &str,
    names: [&str; N],
) -> ArtifactFile {
    ArtifactFile {
        file_id: file_id.to_string(),
        path: path.to_string(),
        language: "rust".to_string(),
        content_hash: hash.to_string(),
        content_bytes: 32,
        line_count: Some(3),
        indexed_at: "2026-05-31T19:20:00Z".to_string(),
        status: FileStatus::Indexed,
        metadata_json: None,
        symbols: names
            .into_iter()
            .enumerate()
            .map(|(index, name)| ArtifactSymbol {
                symbol_id: format!("{file_id}-symbol-{index}"),
                name: name.to_string(),
                kind: "function".to_string(),
                signature: Some(format!("fn {name}()")),
                start_line: (index + 1) as i64,
                end_line: (index + 1) as i64,
                start_byte: (index * 10) as i64,
                end_byte: (index * 10 + 5) as i64,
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

fn file_with_many_symbols(
    file_id: &str,
    path: &str,
    hash: &str,
    symbol_count: usize,
) -> ArtifactFile {
    ArtifactFile {
        file_id: file_id.to_string(),
        path: path.to_string(),
        language: "rust".to_string(),
        content_hash: hash.to_string(),
        content_bytes: 32,
        line_count: Some(symbol_count as i64),
        indexed_at: "2026-05-31T19:20:00Z".to_string(),
        status: FileStatus::Indexed,
        metadata_json: None,
        symbols: (0..symbol_count)
            .map(|index| ArtifactSymbol {
                symbol_id: format!("{file_id}-symbol-{index}"),
                name: format!("symbol_{index}"),
                kind: "function".to_string(),
                signature: Some(format!("fn symbol_{index}()")),
                start_line: (index + 1) as i64,
                end_line: (index + 1) as i64,
                start_byte: (index * 10) as i64,
                end_byte: (index * 10 + 5) as i64,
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

fn file_with_all_rows(file_id: &str, path: &str, hash: &str) -> ArtifactFile {
    let mut file = file_with_symbols(file_id, path, hash, ["alpha", "beta"]);
    file.symbol_annotations.push(ArtifactSymbolAnnotation {
        annotation_id: format!("{file_id}-annotation-1"),
        symbol_id: format!("{file_id}-symbol-0"),
        annotation: "route".to_string(),
        annotation_key: "route".to_string(),
        raw_text: Some("#[route]".to_string()),
        carrier: Some("attribute".to_string()),
        metadata_json: None,
    });
    file.identifiers.push(ArtifactIdentifier {
        identifier_id: format!("{file_id}-identifier-1"),
        reference_site_id: format!("{file_id}-identifier-site-1"),
        name: "beta".to_string(),
        kind: "call".to_string(),
        containing_symbol_id: Some(format!("{file_id}-symbol-0")),
        ..ArtifactIdentifier::default()
    });
    file.relationships.push(ArtifactRelationship {
        relationship_id: format!("{file_id}-relationship-1"),
        reference_site_id: format!("{file_id}-relationship-site-1"),
        from_symbol_id: format!("{file_id}-symbol-0"),
        to_symbol_id: format!("{file_id}-symbol-1"),
        kind: "calls".to_string(),
        start_line: Some(2),
        confidence: 1.0,
        metadata_json: None,
        ..ArtifactRelationship::default()
    });
    file.pending_relationships
        .push(ArtifactPendingRelationship {
            pending_relationship_id: format!("{file_id}-pending-1"),
            reference_site_id: format!("{file_id}-pending-site-1"),
            from_symbol_id: format!("{file_id}-symbol-0"),
            kind: "uses".to_string(),
            target_display_name: "External".to_string(),
            target_terminal_name: "External".to_string(),
            target_namespace_json: r#"["crate"]"#.to_string(),
            start_line: 2,
            ..ArtifactPendingRelationship::default()
        });
    file.type_facts.push(ArtifactTypeFact {
        type_fact_id: format!("{file_id}-type-fact-1"),
        symbol_id: format!("{file_id}-symbol-0"),
        resolved_type: "Result<()>".to_string(),
        generic_params_json: Some(r#"["T"]"#.to_string()),
        constraints_json: None,
        is_inferred: true,
        metadata_json: None,
    });
    file.type_argument_usages.push(ArtifactTypeArgumentUsage {
        usage_id: format!("{file_id}-usage-1"),
        identifier_id: format!("{file_id}-identifier-1"),
        metadata_json: None,
    });
    file.type_arguments.push(ArtifactTypeArgument {
        type_argument_id: format!("{file_id}-type-arg-1"),
        usage_id: format!("{file_id}-usage-1"),
        parent_type_argument_id: None,
        ordinal: 0,
        type_name: "String".to_string(),
    });
    file.literals.push(ArtifactLiteral {
        literal_id: format!("{file_id}-literal-1"),
        literal_text: "/api/users".to_string(),
        kind: "route".to_string(),
        carrier: Some("route".to_string()),
        containing_symbol_id: Some(format!("{file_id}-symbol-0")),
        ..ArtifactLiteral::default()
    });
    file.source_regions.push(ArtifactSourceRegion {
        source_region_id: format!("{file_id}-region-1"),
        kind: "comment".to_string(),
        containing_symbol_id: Some(format!("{file_id}-symbol-0")),
        start_line: 1,
        start_column: 0,
        end_line: 1,
        end_column: 12,
        start_byte: 0,
        end_byte: 12,
        metadata_json: Some(r#"{"source_region":true}"#.to_string()),
    });
    file.structural_facts.push(ArtifactStructuralFact {
        structural_fact_id: format!("{file_id}-structural-fact-1"),
        pattern_id: "rust.unsafe_block.v1".to_string(),
        capture_name: "unsafe_block".to_string(),
        node_kind: "unsafe_block".to_string(),
        containing_symbol_id: Some(format!("{file_id}-symbol-0")),
        start_line: 2,
        start_column: 4,
        end_line: 4,
        end_column: 5,
        start_byte: 32,
        end_byte: 80,
        confidence: 1.0,
        metadata_json: Some(r#"{"pattern_version":1,"query_family":"safety"}"#.to_string()),
    });
    file.complexity_metrics.push(ArtifactComplexityMetric {
        complexity_metric_id: format!("{file_id}-complexity-symbol-1"),
        scope: "symbol".to_string(),
        symbol_id: Some(format!("{file_id}-symbol-0")),
        algorithm_id: "julie-ast-complexity-v1".to_string(),
        covered_lines: 3,
        covered_bytes: 48,
        decision_count: 1,
        loop_count: 1,
        max_nesting_depth: 2,
        parameter_count: Some(2),
        start_line: 1,
        start_column: 0,
        end_line: 3,
        end_column: 1,
        start_byte: 0,
        end_byte: 48,
        metadata_json: Some(r#"{"metric_version":1}"#.to_string()),
    });
    file.parse_diagnostics.push(ArtifactParseDiagnostic {
        diagnostic_id: format!("{file_id}-diagnostic-1"),
        kind: "error".to_string(),
        message: Some("recoverable".to_string()),
        start_line: 1,
        start_column: 0,
        end_line: 1,
        end_column: 1,
        start_byte: 0,
        end_byte: 1,
        metadata_json: None,
    });
    file
}

fn assert_child_tables_empty(conn: &Connection) {
    for table in [
        "symbol_annotations",
        "identifiers",
        "relationships",
        "pending_relationships",
        "type_facts",
        "type_argument_usages",
        "type_arguments",
        "literals",
        "source_regions",
        "structural_facts",
        "complexity_metrics",
        "parse_diagnostics",
    ] {
        assert_eq!(count(conn, table), 0, "{table} should be empty");
    }
}

fn count(conn: &Connection, table: &str) -> i64 {
    conn.query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |row| {
        row.get(0)
    })
    .unwrap()
}

fn foreign_key_violation_count(conn: &Connection) -> usize {
    conn.prepare("PRAGMA foreign_key_check")
        .unwrap()
        .query_map([], |_| Ok(()))
        .unwrap()
        .count()
}

fn same_file_relationship() -> ArtifactRelationship {
    ArtifactRelationship {
        relationship_id: "same-file-relationship".to_string(),
        reference_site_id: "site-same-file-relationship".to_string(),
        from_symbol_id: "file-a-symbol-0".to_string(),
        to_symbol_id: "file-a-symbol-1".to_string(),
        kind: "calls".to_string(),
        start_line: Some(1),
        confidence: 1.0,
        ..ArtifactRelationship::default()
    }
}

fn cross_file_relationship() -> ArtifactRelationship {
    ArtifactRelationship {
        relationship_id: "cross-file-relationship".to_string(),
        reference_site_id: "site-cross-file-relationship".to_string(),
        from_symbol_id: "file-a-symbol-0".to_string(),
        to_symbol_id: "file-b-symbol-0".to_string(),
        kind: "calls".to_string(),
        start_line: Some(2),
        confidence: 1.0,
        ..ArtifactRelationship::default()
    }
}

fn relationship_ids(conn: &Connection) -> Vec<String> {
    let mut stmt = conn
        .prepare("SELECT relationship_id FROM relationships ORDER BY relationship_id")
        .unwrap();
    stmt.query_map([], |row| row.get(0))
        .unwrap()
        .collect::<Result<Vec<_>, _>>()
        .unwrap()
}

fn structural_fact_captures(conn: &Connection) -> Vec<String> {
    let mut stmt = conn
        .prepare("SELECT capture_name FROM structural_facts ORDER BY structural_fact_id")
        .unwrap();
    stmt.query_map([], |row| row.get(0))
        .unwrap()
        .collect::<Result<Vec<_>, _>>()
        .unwrap()
}

fn symbol_parent(conn: &Connection, symbol_id: &str) -> Option<String> {
    conn.query_row(
        "SELECT parent_symbol_id FROM symbols WHERE symbol_id = ?1",
        [symbol_id],
        |row| row.get(0),
    )
    .unwrap()
}

fn identifier_containing(conn: &Connection, identifier_id: &str) -> Option<String> {
    conn.query_row(
        "SELECT containing_symbol_id FROM identifiers WHERE identifier_id = ?1",
        [identifier_id],
        |row| row.get(0),
    )
    .unwrap()
}

fn identifier_resolution_target(_conn: &Connection, _identifier_id: &str) -> Option<String> {
    None
}

fn symbols_for_path(conn: &Connection, path: &str) -> Vec<String> {
    let mut stmt = conn
        .prepare("SELECT name FROM symbols WHERE path = ?1 ORDER BY name")
        .unwrap();
    stmt.query_map([path], |row| row.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap()
}

fn file_hash(conn: &Connection, path: &str) -> Option<String> {
    conn.query_row(
        "SELECT content_hash FROM files WHERE path = ?1",
        [path],
        |row| row.get(0),
    )
    .ok()
}

fn revision_changes(conn: &Connection) -> Vec<(String, String)> {
    let mut stmt = conn
        .prepare("SELECT path, change_kind FROM revision_file_changes ORDER BY path")
        .unwrap();
    stmt.query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap()
}

fn latest_change(conn: &Connection, path: &str) -> Option<String> {
    conn.query_row(
        "SELECT change_kind FROM revision_file_changes \
         WHERE path = ?1 ORDER BY revision_id DESC LIMIT 1",
        [path],
        |row| row.get(0),
    )
    .ok()
}

fn unsupported_file(file_id: &str, path: &str, hash: &str) -> ArtifactFile {
    ArtifactFile {
        language: "unsupported".to_string(),
        line_count: None,
        status: FileStatus::Unsupported,
        symbols: Vec::new(),
        ..file_with_symbols(file_id, path, hash, [])
    }
}

fn file_status(conn: &Connection, path: &str) -> Option<String> {
    conn.query_row("SELECT status FROM files WHERE path = ?1", [path], |row| {
        row.get(0)
    })
    .ok()
}

fn symbol_count(conn: &Connection, path: &str) -> i64 {
    conn.query_row(
        "SELECT COUNT(*) FROM symbols WHERE path = ?1",
        [path],
        |row| row.get(0),
    )
    .unwrap()
}

fn change_kinds_for(conn: &Connection, path: &str) -> Vec<String> {
    let mut stmt = conn
        .prepare(
            "SELECT change_kind FROM revision_file_changes \
             WHERE path = ?1 ORDER BY revision_id",
        )
        .unwrap();
    stmt.query_map([path], |row| row.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap()
}

fn index_exists(conn: &Connection, name: &str) -> bool {
    conn.query_row(
        "SELECT 1 FROM sqlite_master WHERE type = 'index' AND name = ?1",
        [name],
        |_| Ok(()),
    )
    .is_ok()
}

#[test]
fn aborted_streaming_bulk_load_rolls_back_without_committing_partial_rows() {
    let temp_dir = unique_temp_dir("streaming-abort-rollback");
    std::fs::create_dir_all(&temp_dir).unwrap();
    let db_path = temp_dir.join("artifact.sqlite");

    let mut writer = ArtifactWriter::open_path(&db_path, artifact_metadata()).unwrap();
    assert!(writer.bulk_load_eligible());

    let stream = vec![
        Ok(file_with_all_rows("file-a", "src/a.rs", "hash-a")),
        Err("simulated worker panic".to_string()),
    ];
    let err = writer
        .write_scan_stream(
            revision(WriteOperation::Scan, Some(WriteMode::Incremental)),
            stream,
            || panic!("on_stream_drained must not run when stream aborts"),
        )
        .unwrap_err();
    assert!(
        matches!(err, ArtifactWriteError::StreamAborted { .. }),
        "expected StreamAborted, got: {err}"
    );
    let file_count: i64 = writer
        .connection()
        .query_row("SELECT COUNT(*) FROM files", [], |row| row.get(0))
        .unwrap();
    let rev_count: i64 = writer
        .connection()
        .query_row("SELECT COUNT(*) FROM extraction_revisions", [], |row| {
            row.get(0)
        })
        .unwrap();
    assert_eq!(file_count, 0, "aborted stream must commit zero files");
    assert_eq!(rev_count, 0, "aborted stream must commit zero revisions");
    assert_eq!(
        pragma_text(writer.connection(), "journal_mode").to_lowercase(),
        "wal"
    );
    assert_eq!(
        pragma_text(writer.connection(), "locking_mode").to_lowercase(),
        "normal"
    );
    assert_eq!(pragma_i64(writer.connection(), "foreign_keys"), 1);

    drop(writer);
    std::fs::remove_dir_all(temp_dir).unwrap();
}

#[test]
fn large_spooled_force_scan_uses_durable_bulk_rewrite_and_preserves_wal_and_indexes() {
    let temp_dir = unique_temp_dir("large-force-bulk-rewrite");
    std::fs::create_dir_all(&temp_dir).unwrap();
    let db_path = temp_dir.join("artifact.sqlite");

    // Seed an initial artifact with 70 files (above FORCE_BULK_REWRITE_THRESHOLD = 64),
    // including one file that will be removed in the force scan.
    let initial_files: Vec<ArtifactFile> = (0..70)
        .map(|i| {
            file_with_all_rows(
                &format!("file-{i:03}"),
                &format!("src/f{i:03}.rs"),
                &format!("hash-v1-{i:03}"),
            )
        })
        .collect();
    let mut writer = ArtifactWriter::open_path(&db_path, artifact_metadata()).unwrap();
    writer
        .write_scan(
            revision(WriteOperation::Scan, Some(WriteMode::Incremental)),
            &initial_files,
        )
        .unwrap();
    assert!(!writer.bulk_load_eligible());

    // Now run a spooled Force scan with 69 files (f069 deleted, f000..f068 rewritten with new hashes).
    let mut spool = ArtifactFileSpool::create(temp_dir.join("force.spool")).unwrap();
    let mut snapshot_paths = Vec::with_capacity(69);
    for i in 0..69 {
        let file = file_with_all_rows(
            &format!("file-{i:03}"),
            &format!("src/f{i:03}.rs"),
            &format!("hash-v2-{i:03}"),
        );
        snapshot_paths.push(file.path.clone());
        spool.push(&file).unwrap();
    }

    let result = writer
        .write_scan_spooled(
            revision(WriteOperation::Scan, Some(WriteMode::Force)),
            &snapshot_paths,
            &mut spool,
        )
        .unwrap();

    assert_eq!(result.files_changed, 70);
    assert_eq!(result.files_deleted, 1);
    assert_eq!(
        pragma_text(writer.connection(), "journal_mode").to_lowercase(),
        "wal"
    );
    assert_eq!(pragma_i64(writer.connection(), "foreign_keys"), 1);
    assert_eq!(pragma_i64(writer.connection(), "temp_store"), 2);
    assert!(
        index_exists(writer.connection(), "idx_symbols_path"),
        "secondary indexes must be restored after force bulk rewrite"
    );
    let file_count: i64 = writer
        .connection()
        .query_row("SELECT COUNT(*) FROM files", [], |row| row.get(0))
        .unwrap();
    assert_eq!(file_count, 69);
    let rev_count: i64 = writer
        .connection()
        .query_row("SELECT COUNT(*) FROM extraction_revisions", [], |row| {
            row.get(0)
        })
        .unwrap();
    assert_eq!(rev_count, 2, "prior revision history must be preserved");
    let fk_violations: i64 = writer
        .connection()
        .prepare("PRAGMA foreign_key_check")
        .unwrap()
        .query_map([], |_| Ok(1i64))
        .unwrap()
        .count() as i64;
    assert_eq!(fk_violations, 0);

    drop(writer);
    std::fs::remove_dir_all(temp_dir).unwrap();
}

#[test]
fn large_spooled_force_scan_rolls_back_cleanly_on_error_and_restores_pragmas() {
    let temp_dir = unique_temp_dir("large-force-bulk-rollback");
    std::fs::create_dir_all(&temp_dir).unwrap();
    let db_path = temp_dir.join("artifact.sqlite");

    let initial_files: Vec<ArtifactFile> = (0..70)
        .map(|i| {
            let sym = format!("sym_{i:03}");
            file_with_symbols(
                &format!("file-{i:03}"),
                &format!("src/f{i:03}.rs"),
                &format!("hash-v1-{i:03}"),
                [sym.as_str()],
            )
        })
        .collect();
    let mut writer = ArtifactWriter::open_path(&db_path, artifact_metadata()).unwrap();
    writer
        .write_scan(
            revision(WriteOperation::Scan, Some(WriteMode::Incremental)),
            &initial_files,
        )
        .unwrap();

    // Introduce a duplicate symbol_id in file 69 to force a UNIQUE constraint
    // failure mid-transaction during the durable force bulk rewrite.
    let mut spool = ArtifactFileSpool::create(temp_dir.join("force-fail.spool")).unwrap();
    let mut snapshot_paths = Vec::with_capacity(70);
    for i in 0..70 {
        let sym = format!("sym_v2_{i:03}");
        let mut file = file_with_symbols(
            &format!("file-{i:03}"),
            &format!("src/f{i:03}.rs"),
            &format!("hash-v2-{i:03}"),
            [sym.as_str()],
        );
        if i == 69 {
            let dup = file.symbols[0].clone();
            file.symbols.push(dup);
        }
        snapshot_paths.push(file.path.clone());
        spool.push(&file).unwrap();
    }

    let err = writer
        .write_scan_spooled(
            revision(WriteOperation::Scan, Some(WriteMode::Force)),
            &snapshot_paths,
            &mut spool,
        )
        .unwrap_err();
    assert!(matches!(err, ArtifactWriteError::Sqlite(_)));

    // Prior committed state and all pragmas/indexes must be completely intact.
    assert_eq!(count(writer.connection(), "files"), 70);
    assert_eq!(count(writer.connection(), "extraction_revisions"), 1);
    let sample_hash: String = writer
        .connection()
        .query_row(
            "SELECT content_hash FROM files WHERE path = 'src/f000.rs'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(sample_hash, "hash-v1-000");
    assert_eq!(pragma_i64(writer.connection(), "foreign_keys"), 1);
    assert_eq!(pragma_i64(writer.connection(), "temp_store"), 2);
    assert_eq!(
        pragma_text(writer.connection(), "journal_mode").to_lowercase(),
        "wal"
    );
    assert!(index_exists(writer.connection(), "idx_symbols_path"));

    drop(writer);
    std::fs::remove_dir_all(temp_dir).unwrap();
}

#[test]
fn large_spooled_force_scan_staged_full_rebuild_clears_capability_children() {
    let temp_dir = unique_temp_dir("large-force-staged-rebuild");
    std::fs::create_dir_all(&temp_dir).unwrap();
    let db_path = temp_dir.join("artifact.sqlite");

    let old_metadata = artifact_metadata();
    let initial_files: Vec<ArtifactFile> = (0..70)
        .map(|i| {
            let sym = format!("sym_{i:03}");
            file_with_symbols(
                &format!("file-{i:03}"),
                &format!("src/f{i:03}.rs"),
                &format!("hash-v1-{i:03}"),
                [sym.as_str()],
            )
        })
        .collect();
    let mut writer = ArtifactWriter::open_path(&db_path, old_metadata.clone()).unwrap();
    writer.stage_capability_snapshot(one_language_capability_snapshot());
    writer
        .write_scan(
            revision(WriteOperation::Scan, Some(WriteMode::Incremental)),
            &initial_files,
        )
        .unwrap();
    assert!(count(writer.connection(), "language_capability_fixtures") > 0);
    assert!(count(writer.connection(), "language_capability_gaps") > 0);
    drop(writer);

    // 1. Staged full rebuild WITHOUT a staged capability snapshot: must delete
    // capability child tables explicitly even while foreign_keys = OFF.
    let mut new_meta = artifact_metadata();
    new_meta.artifact_id = "rebuilt-artifact-1".to_string();
    let mut writer = ArtifactWriter::open_path(&db_path, new_meta.clone()).unwrap();
    writer.stage_full_rebuild(&old_metadata);
    let mut spool = ArtifactFileSpool::create(temp_dir.join("rebuild1.spool")).unwrap();
    let mut snapshot_paths = Vec::with_capacity(70);
    for i in 0..70 {
        let sym = format!("sym_v2_{i:03}");
        let file = file_with_symbols(
            &format!("file-{i:03}"),
            &format!("src/f{i:03}.rs"),
            &format!("hash-v2-{i:03}"),
            [sym.as_str()],
        );
        snapshot_paths.push(file.path.clone());
        spool.push(&file).unwrap();
    }
    writer
        .write_scan_spooled(
            revision(WriteOperation::Scan, Some(WriteMode::Force)),
            &snapshot_paths,
            &mut spool,
        )
        .unwrap();
    assert_eq!(count(writer.connection(), "language_capabilities"), 0);
    assert_eq!(
        count(writer.connection(), "language_capability_fixtures"),
        0
    );
    assert_eq!(count(writer.connection(), "language_capability_gaps"), 0);
    assert_eq!(count(writer.connection(), "extraction_revisions"), 1);

    // 2. Staged full rebuild WITH a staged capability snapshot: child rows are
    // rewritten cleanly and reported in the revision's capability counts.
    let prev_meta = new_meta.clone();
    new_meta.artifact_id = "rebuilt-artifact-2".to_string();
    drop(writer);
    let mut writer = ArtifactWriter::open_path(&db_path, new_meta).unwrap();
    writer.stage_full_rebuild(&prev_meta);
    writer.stage_capability_snapshot(one_language_capability_snapshot());
    let mut spool2 = ArtifactFileSpool::create(temp_dir.join("rebuild2.spool")).unwrap();
    for i in 0..70 {
        let sym = format!("sym_v3_{i:03}");
        let file = file_with_symbols(
            &format!("file-{i:03}"),
            &format!("src/f{i:03}.rs"),
            &format!("hash-v3-{i:03}"),
            [sym.as_str()],
        );
        spool2.push(&file).unwrap();
    }
    writer
        .write_scan_spooled(
            revision(WriteOperation::Scan, Some(WriteMode::Force)),
            &snapshot_paths,
            &mut spool2,
        )
        .unwrap();
    assert!(count(writer.connection(), "language_capability_fixtures") > 0);
    assert!(count(writer.connection(), "language_capability_gaps") > 0);

    drop(writer);
    std::fs::remove_dir_all(temp_dir).unwrap();
}

#[test]
fn large_spooled_force_scan_handles_unsupported_files_and_failed_preserved_fallback() {
    let temp_dir = unique_temp_dir("large-force-unsupported-and-failed");
    std::fs::create_dir_all(&temp_dir).unwrap();
    let db_path = temp_dir.join("artifact.sqlite");

    let initial_files: Vec<ArtifactFile> = (0..70)
        .map(|i| {
            let sym = format!("sym_{i:03}");
            file_with_symbols(
                &format!("file-{i:03}"),
                &format!("src/f{i:03}.rs"),
                &format!("hash-v1-{i:03}"),
                [sym.as_str()],
            )
        })
        .collect();
    let mut writer = ArtifactWriter::open_path(&db_path, artifact_metadata()).unwrap();
    writer
        .write_scan(
            revision(WriteOperation::Scan, Some(WriteMode::Incremental)),
            &initial_files,
        )
        .unwrap();

    // 65 indexed + 5 unsupported files through force bulk rewrite: all 70 get
    // `file_row_counts` entries.
    let mut spool = ArtifactFileSpool::create(temp_dir.join("force-unsup.spool")).unwrap();
    let mut snapshot_paths = Vec::with_capacity(70);
    for i in 0..70 {
        let file = if i < 65 {
            let sym = format!("sym_v2_{i:03}");
            file_with_symbols(
                &format!("file-{i:03}"),
                &format!("src/f{i:03}.rs"),
                &format!("hash-v2-{i:03}"),
                [sym.as_str()],
            )
        } else {
            unsupported_file(
                &format!("unsup-{i:03}"),
                &format!("assets/u{i:03}.bin"),
                &format!("hash-u-{i:03}"),
            )
        };
        snapshot_paths.push(file.path.clone());
        spool.push(&file).unwrap();
    }
    writer
        .write_scan_spooled(
            revision(WriteOperation::Scan, Some(WriteMode::Force)),
            &snapshot_paths,
            &mut spool,
        )
        .unwrap();
    assert_eq!(count(writer.connection(), "files"), 70);
    assert_eq!(count(writer.connection(), "file_row_counts"), 70);

    // 70 files with one FailedPreserved must fall back to the indexed path and
    // preserve the existing known-good symbol rows for that file.
    let mut spool_fail = ArtifactFileSpool::create(temp_dir.join("force-fp.spool")).unwrap();
    let mut fp_paths = Vec::with_capacity(70);
    for i in 0..70 {
        let file = if i == 0 {
            ArtifactFile {
                status: FileStatus::FailedPreserved,
                symbols: Vec::new(),
                ..file_with_symbols("file-000", "src/f000.rs", "hash-bad-000", [])
            }
        } else {
            let sym = format!("sym_v3_{i:03}");
            file_with_symbols(
                &format!("file-{i:03}"),
                &format!("src/f{i:03}.rs"),
                &format!("hash-v3-{i:03}"),
                [sym.as_str()],
            )
        };
        fp_paths.push(file.path.clone());
        spool_fail.push(&file).unwrap();
    }
    writer
        .write_scan_spooled(
            revision(WriteOperation::Scan, Some(WriteMode::Force)),
            &fp_paths,
            &mut spool_fail,
        )
        .unwrap();
    assert_eq!(
        symbol_count(writer.connection(), "src/f000.rs"),
        1,
        "FailedPreserved fallback must keep known-good symbols for src/f000.rs"
    );

    drop(writer);
    std::fs::remove_dir_all(temp_dir).unwrap();
}

#[test]
fn capability_snapshot_matches_detects_matching_altered_missing_and_extra_rows() {
    let mut writer = open_writer();
    let snapshot = one_language_capability_snapshot();
    writer.sync_capability_snapshot(&snapshot).unwrap();

    assert!(
        julie_extract_artifact::writer::capability_snapshot_matches(writer.connection(), &snapshot)
            .unwrap()
    );

    // Altered row
    writer
        .connection()
        .execute(
            "UPDATE parser_inventory SET parser_version = 'tampered' WHERE language = 'rust'",
            [],
        )
        .unwrap();
    assert!(
        !julie_extract_artifact::writer::capability_snapshot_matches(
            writer.connection(),
            &snapshot
        )
        .unwrap()
    );

    // Restore, then delete a fixture row (missing row)
    writer.sync_capability_snapshot(&snapshot).unwrap();
    assert!(
        julie_extract_artifact::writer::capability_snapshot_matches(writer.connection(), &snapshot)
            .unwrap()
    );
    writer
        .connection()
        .execute("DELETE FROM language_capability_fixtures", [])
        .unwrap();
    assert!(
        !julie_extract_artifact::writer::capability_snapshot_matches(
            writer.connection(),
            &snapshot
        )
        .unwrap()
    );

    // Restore, then insert an extra row
    writer.sync_capability_snapshot(&snapshot).unwrap();
    writer
        .connection()
        .execute(
            "INSERT INTO parser_inventory (language, parser_package, parser_version, grammar_version, source, metadata_json) \
             VALUES ('extra', 'tree-sitter-extra', '0.1.0', NULL, 'crates.io', NULL)",
            [],
        )
        .unwrap();
    assert!(
        !julie_extract_artifact::writer::capability_snapshot_matches(
            writer.connection(),
            &snapshot
        )
        .unwrap()
    );
}
