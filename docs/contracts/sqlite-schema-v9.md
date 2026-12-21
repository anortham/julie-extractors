# SQLite Schema v9

Schema version 9 is the current SQLite artifact contract. Extraction contract 4
is its matching producer contract.

The complete catalog authority is the normalized `sqlite_master` SHA-256 in
[`sqlite-schema-v9.catalog.sha256`](sqlite-schema-v9.catalog.sha256). The
conformance test creates the schema, orders catalog rows by `(type, name)`,
compacts SQL whitespace, hashes the complete catalog, and requires an exact
match.

v9 is a performance-focused delta over [v8](sqlite-schema-v8.md). Every public
fact table retains the exact same table name, column names, column types, and
deterministic `TEXT` row identifiers, so downstream `SELECT` and `JOIN` queries
remain compatible without SQL changes. See
[2026-12-20-sqlite-schema-v9-performance.md](../decisions/2026-12-20-sqlite-schema-v9-performance.md).

## Deferred `UNIQUE` primary-key indexes on high-volume FK-parent tables

The five high-volume tables referenced by foreign keys (`symbols`,
`reference_sites`, `identifiers`, `type_argument_usages`, and `type_arguments`)
replace their inline `TEXT PRIMARY KEY` declarations with `TEXT NOT NULL` plus
explicit `UNIQUE` indexes created as part of the secondary-index catalog:

- `idx_symbols_pk` on `symbols(symbol_id)`
- `idx_reference_sites_pk` on `reference_sites(reference_site_id)`
- `idx_identifiers_pk` on `identifiers(identifier_id)`
- `idx_type_argument_usages_pk` on `type_argument_usages(usage_id)`
- `idx_type_arguments_pk` on `type_arguments(type_argument_id)`

This allows fresh bulk loads to append rows sequentially without random
`sqlite_autoindex_*_1` B-tree updates and then build the unique indexes in
parallel with `PRAGMA threads`. On a fresh bulk load, duplicate `reference_site_id`
values within one file are deduplicated before insertion, while a duplicate
`reference_site_id` across two distinct files is rejected when
`idx_reference_sites_pk` is created (CLI-generated site IDs include `file_id`,
so distinct files never share a site ID).

## Implicit `rowid` primary keys on pure leaf fact tables

The nine leaf fact tables that no foreign key references (`symbol_annotations`,
`relationships`, `pending_relationships`, `type_facts`, `literals`,
`source_regions`, `structural_facts`, `complexity_metrics`, and
`parse_diagnostics`) retain their deterministic `*_id TEXT NOT NULL` columns
using SQLite's implicit `rowid` primary key without inline `TEXT PRIMARY KEY`
autoindexes. The CLI extraction pipeline deduplicates row IDs per file before
writing; direct Rust `ArtifactWriter` callers are responsible for supplying
distinct leaf IDs.

## Retired redundant and unused secondary indexes

Four indexes are removed from the v9 catalog:

- `idx_files_path` (duplicated the implicit unique index of `files(path TEXT NOT NULL UNIQUE)`)
- `idx_source_regions_export_order`, `idx_structural_facts_export_order`, and
  `idx_complexity_metrics_export_order` (unused multi-column export indexes)

Every downstream lookup index and every foreign-key child index on mutable
parent tables is retained so single-file `update`, `delete`, and incremental
`scan` remain strictly indexed without full table scans.

## Materialized `file_row_counts` summary table

v9 adds `file_row_counts (file_id TEXT PRIMARY KEY, ...)` with
`FOREIGN KEY (file_id) REFERENCES files(file_id) ON DELETE CASCADE`, storing the
14 per-file fact domain row counts atomically alongside each file write.
`info`, `scan`, `update`, and `delete` read totals and per-file attribution
directly from `file_row_counts` instead of scanning multi-million-row fact
tables. `file_row_counts` is an internal materialized summary table and is
intentionally excluded from `counts.totals` (which remains exhaustive over the
22 public fact domains). Reading older v8/v7 artifacts without `file_row_counts`
falls back to live aggregate queries.

## Compatibility

A v8 artifact opens for read unless `--strict-schema` is set. Write access and
`--strict-schema` refuse it with `schema_migration_required`, including
`scan --force`. Re-extract into a new database path with
`julie-extract scan --root <project> --db <new-v9.db>`. Close readers before
replacing the old artifact with the completed v9 artifact.
