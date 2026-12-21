# SQLite Schema v9 and Streaming Bulk-Load Performance

Date: 2026-12-20
Status: Accepted

## Context

Profiling a fresh `julie-extract scan --json` of this repository (3,633 files,
~5.5M rows, 2.5 GB SQLite DB) showed wall time of 43.49 s, dominated by:

1. Random hex-hash `TEXT PRIMARY KEY` B-tree (`sqlite_autoindex_*_1`) updates
   during bulk row insertion that cannot be dropped by `drop_secondary_indexes`.
2. Serial phase separation: parallel extraction wrote an on-disk postcard spool
   in 512-file barrier chunks while SQLite sat idle, then SQLite read the spool
   back three times while extraction cores sat idle.
3. Whole-database `PRAGMA foreign_key_check` (~12M random B-tree probes) on a
   fresh artifact whose parent-child invariants are already enforced by `rows.rs`.
4. Live `COUNT(*)` and 14 `GROUP BY file_id` scans over multi-million-row fact
   tables for `info --json`, `nochange scan --json`, and `update --json`.

## Decision

1. **Bump SQLite artifact schema to v9** (`SQLITE_SCHEMA_VERSION = 9`) while
   keeping every public table name, column name, column type, and deterministic
   `TEXT` row ID unchanged so downstream SQL queries work without edits:
   - Replace inline `TEXT PRIMARY KEY` on the 5 FK-parent bulk tables with
     deferred `CREATE UNIQUE INDEX idx_*_pk` built in parallel (`PRAGMA threads`)
     at the end of bulk load.
   - Switch the 9 pure leaf fact tables to implicit `rowid` primary keys
     (keeping their `*_id TEXT NOT NULL` columns).
   - Retire 4 redundant/unused indexes (`idx_files_path` and the 3
     `*_export_order` indexes).
   - **Retain every foreign-key child index** on mutable parent tables (verified
     by `mutable_foreign_keys_have_leading_indexes` in `schema_contract.rs`).
     An initial prototype that dropped 8 intra-file FK child indexes regressed
     single-file `update` from ~1 s to >3 minutes because SQLite probes child
     tables on every parent DELETE/INSERT when `foreign_keys = ON`.
   - Add `file_row_counts` (`ON DELETE CASCADE` on `files(file_id)`) maintained
     atomically inside every write transaction, serving `totals` and per-file
     attribution in milliseconds (with live-SQL fallback for reading v8/v7 DBs).
2. **Stream fresh bulk scans directly from extraction workers into SQLite**
   (`ArtifactWriter::write_scan_stream` + `run_streaming_fresh_bulk_scan`):
   - Largest-files-first (LPT) scheduling via a shared `AtomicUsize` cursor
     across `pool.broadcast`, streaming over a bounded `sync_channel(256)`.
   - Explicit `Completed` stream sentinel so any worker panic or `--parent-pid`
     watchdog abort rolls back the transaction instead of committing a partial
     artifact.
   - `page_size = 8192` on brand-new DBs (balancing sequential bulk-load
     throughput and index build speed against live-indexed `update` and
     `scan --force`, where 32 KiB pages regressed random B-tree updates),
     `PRAGMA threads = min(nproc, 8)`, `locking_mode = EXCLUSIVE` during bulk
     load, and targeted bulk-load FK checks on the 3 small tables not already
     enforced in-memory by `rows.rs`.

## Consequences

- Fresh full-repo `scan --json` improves ~3× while shrinking DB size and peak
  RSS; `info --json`, `nochange scan --json`, and `update --json` drop to
  ~10–70 ms; single-file changed `update` and `scan --force` remain fast and
  strictly indexed.
- Existing v8 artifacts remain readable unless `--strict-schema` is set; writes
  require rebuilding into a v9 artifact (`schema_migration_required`).
