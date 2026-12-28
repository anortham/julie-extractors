# JSON Reports

## Scope

JSON reports are the stable machine-readable result for `julie-extract`
commands. They summarize command status, artifact versions, counts, and typed
errors.

Reports do not include complete source file contents. They may report file paths,
metadata, counts, warnings, and typed errors.

Every command accepts `--json`. Without `--json`, output is human-facing and not
part of this contract.

## Report Shape

```json
{
  "report_schema_version": 3,
  "status": "ok",
  "operation": "scan",
  "mode": "incremental",
  "input": {
    "db_path": "/tmp/code.sqlite",
    "root_path": "/repo",
    "file_path": null,
    "root_relative_path": null
  },
  "artifact": {
    "db_path": "/tmp/code.sqlite",
    "root_path": "/repo",
    "artifact_id": "artifact-0123456789abcdef0123456789abcdef",
    "schema_version": 9,
    "extract_contract_version": 4,
    "sqlite_schema_version": 9,
    "hash_algorithm": "blake3",
    "parser_inventory_fingerprint": "sha256:...",
    "capability_snapshot_fingerprint": "sha256:...",
    "index_level": "full"
  },
  "tool": {
    "binary_name": "julie-extract",
    "binary_version": "3.17.0"
  },
  "revision": {
    "latest_revision_id": 7,
    "created_revision_id": 7
  },
  "counts": {
    "files_scanned": 10,
    "files_changed": 2,
    "files_unchanged": 8,
    "files_unsupported": 0,
    "files_deleted": 0,
    "files_failed": 0,
    "rows_written": {
      "artifact_metadata": 10,
      "parser_inventory": 36,
      "language_capabilities": 36,
      "language_capability_fixtures": 72,
      "language_capability_gaps": 0,
      "extraction_revisions": 1,
      "revision_file_changes": 2,
      "files": 2,
      "symbols": 12,
      "symbol_annotations": 0,
      "reference_sites": 0,
      "identifiers": 30,
      "relationships": 4,
      "pending_relationships": 2,
      "type_facts": 3,
      "type_argument_usages": 0,
      "type_arguments": 0,
      "literals": 1,
      "source_regions": 4,
      "structural_facts": 1,
      "complexity_metrics": 2,
      "parse_diagnostics": 0
    },
    "totals": {
      "artifact_metadata": 10,
      "parser_inventory": 36,
      "language_capabilities": 36,
      "language_capability_fixtures": 72,
      "language_capability_gaps": 0,
      "extraction_revisions": 7,
      "revision_file_changes": 24,
      "files": 100,
      "symbols": 2400,
      "symbol_annotations": 120,
      "reference_sites": 0,
      "identifiers": 12000,
      "relationships": 900,
      "pending_relationships": 80,
      "type_facts": 14,
      "type_argument_usages": 5,
      "type_arguments": 8,
      "literals": 6,
      "source_regions": 300,
      "structural_facts": 12,
      "complexity_metrics": 200,
      "parse_diagnostics": 0
    },
    "file_rows_truncated": false,
    "file_rows": [
      {
        "path": "src/main.rs",
        "language": "rust",
        "status": "indexed",
        "total_rows": 61,
        "rows": {
          "artifact_metadata": 0,
          "parser_inventory": 0,
          "language_capabilities": 0,
          "language_capability_fixtures": 0,
          "language_capability_gaps": 0,
          "extraction_revisions": 0,
          "revision_file_changes": 0,
          "files": 1,
          "symbols": 12,
          "symbol_annotations": 0,
          "reference_sites": 0,
          "identifiers": 30,
          "relationships": 4,
          "pending_relationships": 2,
          "type_facts": 3,
          "type_argument_usages": 0,
          "type_arguments": 0,
          "literals": 1,
          "source_regions": 4,
          "structural_facts": 1,
          "complexity_metrics": 2,
          "parse_diagnostics": 1
        }
      }
    ]
  },
  "profile": {
    "total_duration_ms": 1234,
    "phases": {
      "existing_artifact": 4,
      "discovery": 18,
      "extraction_spool": 621,
      "writer_open": 2,
      "artifact_write": 581,
      "artifact_write_plan": 42,
      "artifact_write_file_symbol_insert": 96,
      "artifact_write_child_rows": 312,
      "artifact_write_foreign_key_check": 88,
      "artifact_write_index_build": 0,
      "artifact_write_commit": 31,
      "artifact_write_wal_checkpoint": 12,
      "report_queries": 8
    },
    "languages": {
      "rust": {
        "files": 10,
        "changed_files": 2,
        "unchanged_files": 8,
        "failed_files": 0,
        "bytes": 42122,
        "read_duration_ms": 5,
        "extract_duration_ms": 509,
        "spool_write_duration_ms": 7
      }
    }
  },
  "errors": [],
  "warnings": []
}
```

Fields:

- `report_schema_version`: report shape version, always `3` for this contract.
- `status`: one of the CLI status values.
- `operation`: command name.
- `mode`: operation-specific mode such as `incremental`, `force`, `single_file`,
  `read_only`, `capability_snapshot`, `metadata`, or `syntax`. `metadata` is a
  write that touches artifact metadata only and never extracted rows; `rebind`
  is the one command that uses it. `syntax` is a parse of stdin text with no
  artifact and no file access; `check` is the one command that uses it.
- `input`: normalized command inputs. Paths are absolute except
  `root_relative_path`.
- `artifact`: artifact path and version metadata when a database is involved.
- `tool`: binary identity.
- `revision`: latest and created revision IDs when known.
- `counts`: command-local counts and artifact totals.
- `profile`: optional command timing data. `scan` emits it once extraction
  profiling is available.
- `errors`: typed errors.
- `warnings`: typed warnings that did not change the exit code.
- `rebind`: additive top-level object published only by the `rebind` report
  (omitted from every other command's report, so their shapes are
  byte-unchanged). It names what the artifact recorded before the retarget,
  what it records now, and whether anything was written. This is additive:
  `report_schema_version` stays `3`. See [Rebind Section](#rebind-section).
- `structural_fact_patterns`: additive top-level array published only by the
  `languages` report (omitted from every other command's report). It is the
  structural-fact pattern registry, produced by the same serializer as the
  checked-in `docs/contracts/structural-fact-patterns.json` contract, so
  consumers can validate structural-fact metadata payloads at runtime without
  vendoring the repo file. See that file and
  `crates/julie-extractors/src/base/structural_fact_registry/` for the object
  shape and key catalog (source of truth). This is additive:
  `report_schema_version` stays `3`.

Commands that do not use an artifact, such as `languages`, set `artifact` and
`revision` to `null`.

## Retired reference-resolution report section

> **Retired 2026-08-18.** Mutating commands no longer emit
> `languages.reference_resolution`. code-kb computes resolution at query time.
> See [2026-08-18-resolution-write-path-retirement.md](../decisions/2026-08-18-resolution-write-path-retirement.md).
> The historical shape below is not a live report field.

Schema v4 artifacts ran a workspace reference-resolution pass inside the writer
transaction of every mutating command (see `sqlite-schema-v4.md` § Reference
Resolution). Those commands reported it under the top-level `languages` key:

```json
"languages": {
  "reference_resolution": {
    "status": "complete",
    "version": 2,
    "last_full_revision": 7,
    "counts": {
      "pending_resolutions": 4618,
      "identifier_resolutions": 62189
    },
    "gated_languages": ["python", "rust"],
    "failed": null,
    "totals": {
      "total": 9000,
      "attempted": 7220,
      "resolved": 6000,
      "ambiguous": 20,
      "missing": 700,
      "no_context": 280,
      "unresolved_pending": 500,
      "unattempted": 1500,
      "span_present": 8500,
      "span_missing": 500
    },
    "origin_totals": {
      "identifier": {
        "total": 7000,
        "attempted": 5220,
        "resolved": 4500,
        "ambiguous": 20,
        "missing": 700,
        "no_context": 280,
        "unresolved_pending": 0,
        "unattempted": 1500,
        "span_present": 6600,
        "span_missing": 400
      },
      "pending_relationship": {
        "total": 1000,
        "attempted": 1000,
        "resolved": 500,
        "ambiguous": 0,
        "missing": 0,
        "no_context": 0,
        "unresolved_pending": 500,
        "unattempted": 0,
        "span_present": 900,
        "span_missing": 100
      },
      "relationship": {
        "total": 1000,
        "attempted": 1000,
        "resolved": 1000,
        "ambiguous": 0,
        "missing": 0,
        "no_context": 0,
        "unresolved_pending": 0,
        "unattempted": 0,
        "span_present": 1000,
        "span_missing": 0
      }
    },
    "by_language": [
      {
        "language": "rust",
        "origin": "identifier",
        "raw_kind": "call",
        "canonical_kind": "calls",
        "tier": 1,
        "method": "tier1_local",
        "outcome": "resolved",
        "span_present": true,
        "count": 8479
      }
    ]
  }
}
```

- `status`: durable resolution status (`complete`, `partial`, or `failed`) —
  the same value written to the `reference_resolution_status` metadata key.
- `version`: resolution contract version; `0` when the pass failed before
  producing a report.
- `last_full_revision`: revision of the last Full pass; `0` when unknown.
- `counts`: overlay rows written by this pass (`pending_resolutions`,
  `identifier_resolutions`).
- `gated_languages`: languages in this pass gated out of tier-2 import
  resolution (sorted).
- `failed`: `null` on success, or the non-fatal resolver error message. A
  failure also emits a `resolution_failed` warning and durable status `failed`;
  the scan itself still commits.
- `totals`: whole-artifact evidence-row totals for total/attempted/resolved/
  ambiguous/missing/`no_context`/unresolved-pending/unattempted rows and span
  presence. They are not unique source-reference counts: one source occurrence
  can produce both an identifier row and a pending-relationship row.
- `origin_totals`: the same totals split by `identifier`, `relationship`, and
  `pending_relationship`, so consumers can select one evidence domain without
  double-counting a source occurrence.
- `attempted`: excludes identifier rows with no resolution attempt and pending
  `imports`/`references` rows, whose canonical evidence is reported but whose
  symbol tier chain is intentionally not run.
- `by_language`: whole-artifact cells grouped by language, evidence origin, raw
  kind, canonical kind, outcome, tier, method, and span presence. Origins are
  `identifier`, `relationship`, and `pending_relationship`. Unresolved pending
  rows and never-attempted identifiers are included in the denominator.

`totals`, `origin_totals`, and `by_language` are recomputed only by passes that
re-derive the whole workspace (a full scan, a v3 backfill, or a delta promoted
past the scope crossover). A scoped delta — including every single-file
`update` — emits `null` for all three: the aggregation is an O(workspace)
query, and recomputing it inside every incremental write transaction is what
regressed single-file updates (see
`docs/findings/2026-08-05-single-file-delta-172ms-attribution.md`). `null`
means "not recomputed by this pass", never "zero rows"; consumers needing
fresh aggregates after deltas should read the artifact or run a full scan.
`status`, `version`, `last_full_revision`, `counts`, `gated_languages`, and
`failed` are pass-derived and always present.

`counts.rows_written` and `counts.totals` are exhaustive for the 22 public
SQLite schema v9 fact and metadata domains (the internal materialized
`file_row_counts` summary table is intentionally excluded). Commands must emit
every key with `0` when that row kind is not written or not present.

## Rebind Section

`rebind` retargets an artifact at a new source root by rewriting root and
identity metadata only (see [cli.md](cli.md) § `rebind`). Its report carries the
retarget under the top-level `rebind` key:

```json
"rebind": {
  "previous_root": "/repo/checkout-a",
  "new_root": "/repo/checkout-b",
  "previous_artifact_id": "artifact-1712...",
  "new_artifact_id": "artifact-3f9c2ad1b0e64758ac1d9f20b7e35d84",
  "changed": true
}
```

- `previous_root`: the root the artifact recorded before the command ran.
- `new_root`: the canonicalized `--root` the artifact records now.
- `previous_artifact_id`: the identity the artifact carried before.
- `new_artifact_id`: the identity it carries now, minted as
  `artifact-<32 lowercase hex>`. Equal to `previous_artifact_id` when nothing
  changed.
- `changed`: `false` when the requested root already matched the recorded one
  as exact canonical text, which succeeds without mutating a single metadata
  row; `true` when the
  retarget was written.

The section is present on both completing statuses and absent from a `failed`
rebind report, which carries the refusal in `errors` instead. A successful
retarget also writes the optional `rebound_from_root`,
`rebound_from_artifact_id`, and `rebound_at` artifact-metadata keys; they are
absent on a never-rebound artifact, like `index_level`.

## Discovery Limits Section

`languages` publishes the mechanical file-eligibility limits that `scan` and
`update` apply before any ignore file is consulted. Consumers read them from the
pinned binary instead of mirroring the values, so a limit change cannot drift out
of sync. The section sits under the `languages` key:

```json
"languages": {
  "total": 38,
  "languages": [],
  "discovery_limits": {
    "max_source_file_bytes": 1048576,
    "hard_exclude_directories": [".git", "node_modules", "target"],
    "hard_exclude_suffixes": [".min.js", ".generated.d.ts"]
  }
}
```

- `max_source_file_bytes`: the largest source file discovery parses. A larger
  file is skipped with a `slow_file_skipped` warning.
- `hard_exclude_directories`: directory names refused at any depth of the
  root-relative path. An ignore file cannot whitelist one back.
- `hard_exclude_suffixes`: file suffixes refused when the root-relative path ends
  with one. A suffix may span more than one extension, such as `.generated.d.ts`.

Both sets are exact, case-sensitive string comparisons. They list only the
mechanical exclusions: the artifact path, its SQLite sidecars, a
`--progress-file` target, and a `--spool-dir` are excluded per run and are not
part of this section.
The section is unique to the `languages` report and is additive, so
`report_schema_version` remains `3`.

## Per-File Row Attribution

`counts.file_rows` attributes durable extraction rows to source files. Entries
are sorted by descending `total_rows`, then ascending root-relative `path`.

Fields:

- `path`: root-relative source path using `/` separators.
- `language`: canonical language name from the `files` row.
- `status`: file status from SQLite, such as `indexed`, `unsupported`, or
  `failed_preserved`.
- `total_rows`: sum of file-attributed row domains for that file.
- `rows`: exhaustive row-domain counts for the file. Artifact-level and
  revision-level domains are present with `0` because they are not owned by a
  single source file.
- `counts.file_rows_truncated`: `true` when the report includes only the largest
  files. Use `info --json` for the full persisted breakdown.

File-attributed domains are `files`, `symbols`, `symbol_annotations`,
`reference_sites`, `identifiers`, `relationships`, `pending_relationships`,
`type_facts`, `type_argument_usages`, `type_arguments`, `literals`,
`source_regions`, `structural_facts`, `complexity_metrics`, and
`parse_diagnostics`.

## Profile Shape

`profile` is diagnostic data for performance investigation, not a pass/fail
threshold.

Fields:

- `total_duration_ms`: wall-clock time in milliseconds for the profiled command
  span.
- `phases`: command-specific phase timings in milliseconds. `scan` phase keys
  include `existing_artifact`, `discovery`, `extraction_spool`, `writer_open`,
  and `artifact_write` when those phases run.
- `report_queries` measures the post-write reads for metadata, revision, totals,
  and per-file counts. This time is included in `total_duration_ms`. JSON
  serialization and output are excluded.
- `artifact_write_*`: the sub-phase split of `artifact_write`. The segments are
  disjoint and cover the whole write, so they sum to `artifact_write` up to
  per-key millisecond truncation. Keys:
  - `artifact_write_plan`: spool flush, existing-row lookups, change decisions,
    the revision row, and the cross-file symbol lookup — everything before the
    first row insert.
  - `artifact_write_file_symbol_insert`: `files`, `symbols`, and
    `revision_file_changes` inserts plus the deletes of rows being replaced.
  - `artifact_write_child_rows`: every other row domain — reference sites,
    identifiers, relationships, pending relationships, literals, source regions,
    structural facts, complexity metrics, parse diagnostics.
  - `artifact_write_foreign_key_check`: validation of foreign keys before commit.
  - `artifact_write_index_build`: secondary-index creation. Non-zero only on the
    fresh-artifact bulk-load path, which defers index building to the end of the
    write; `0` on every incremental write, where the indexes already exist.
  - `artifact_write_commit`: the transaction commit.
  - `artifact_write_wal_checkpoint`: WAL checkpoint plus, on the bulk-load path,
    the restore of the durable journal mode.

  These keys are diagnostic. Consumers must tolerate new phase keys appearing.
- `languages`: per-language scan timing and volume data keyed by canonical
  language name.
- `languages.*.files`: supported files considered for that language.
- `languages.*.changed_files`: files extracted and spooled as changed.
- `languages.*.unchanged_files`: files spooled from the incremental unchanged
  path without parser work.
- `languages.*.failed_files`: files represented by failure rows.
- `languages.*.bytes`: source bytes read for the language.
- `languages.*.read_duration_ms`: source read, hash, and UTF-8 decode time.
- `languages.*.extract_duration_ms`: parser and extraction time.
- `languages.*.spool_write_duration_ms`: JSONL spool write time.

## Status Values

- `ok`
- `no_change`
- `unsupported`
- `not_found`
- `partial`
- `failed`

`partial` is an error status for exit-code purposes. It exists so callers can
distinguish a consistent artifact with per-file extraction failures from a
command that failed before producing useful rows.

## Error Shape

```json
{
  "code": "root_mismatch",
  "message": "database root does not match requested root",
  "path": null,
  "root_relative_path": null,
  "recoverable": false,
  "details": {
    "expected_root": "/old",
    "requested_root": "/new"
  }
}
```

Fields:

- `code`: stable machine-readable code.
- `message`: human-readable explanation.
- `path`: original path when a path caused the error.
- `root_relative_path`: normalized relative path when known.
- `recoverable`: whether retrying after caller action can succeed.
- `details`: structured JSON object with code-specific fields.

## Error Codes

Stable report codes:

- `usage_error`: invalid CLI arguments.
- `invalid_path`: path cannot be normalized.
- `file_outside_root`: accepted file path is outside the requested root.
- `file_not_found`: `update` target does not exist.
- `root_mismatch`: artifact is bound to a different root. `rebind` is the one
  command that does not run the root gate and therefore never emits this code.
- `schema_migration_required`: artifact schema is older than this binary.
  Commands that write the artifact (`scan`, `update`, `delete`, and `rebind`)
  always emit it; `info` emits it only under `--strict-schema`. The diagnostic is recoverable and its `details` carry
  `required_sqlite_schema_version`, `artifact_sqlite_schema_version`, and
  `artifact_schema_version`.
- `schema_incompatible`: artifact is newer or otherwise incompatible.
- `contract_incompatible`: extraction contract version is incompatible.
- `db_open_failed`: SQLite artifact could not be opened.
- `db_write_failed`: SQLite transaction failed. Concurrent-writer contention
  surfaces here rather than as a distinct lock-timeout code.
- `unsupported_file`: file is ignored or unsupported.
- `read_failed`: source file could not be read.
- `parse_failed`: parser failed for a supported file.
- `data_loss_guard`: preserving known-good rows blocked replacement.
- `internal_error`: unexpected implementation failure.
- `parent_exited`: `scan --parent-pid` observed that the named process is no
  longer this process's parent, so the scan aborted. The abort point sits before
  the artifact is opened for writing, so the artifact is untouched on every
  path that reports this code. The extraction spool was removed. `details` carries
  `expected_parent_pid` and `observed_parent_pid`. Exit code `1`.
- `fingerprint_mismatch`: the artifact's recorded
  `binary_version`, `parser_inventory_fingerprint`, or
  `capability_snapshot_fingerprint` does not match the running binary's. Fatal
  for `rebind`: the artifact was built by a
  different extractor, so retargeting it would serve rows this binary would not
  produce. The diagnostic is not recoverable by retrying, and its `details`
  carry `artifact_parser_inventory_fingerprint`,
  `expected_parser_inventory_fingerprint`,
  `artifact_capability_snapshot_fingerprint`,
  `expected_capability_snapshot_fingerprint`, `artifact_binary_version`,
  `expected_binary_version`, and `action` (`julie-extract scan --force`).
  Exit code `3`.
- `no_committed_revision`: the artifact carries no committed extraction
  revision, so it is a metadata-only shell rather than an index. Fatal for
  `rebind`: there is nothing to retarget. The diagnostic is recoverable and its
  `details.action` is `julie-extract scan`. Exit code `3`.
- `artifact_changed`: a write transaction found that the artifact identity
  changed after the command prepared its write. For `rebind`, the transaction
  checks both `root_path` and `artifact_id`; its `details` carry
  `expected_root_path`, `found_root_path`, `expected_artifact_id`, and
  `found_artifact_id`. For `scan`, `update`, and `delete`, the transaction checks
  `artifact_id`; its `details` carry `expected_artifact_id` and
  `found_artifact_id`. Found values are `null` when the key is absent. Nothing
  is written: the transaction rolls back, preserving the concurrent change.
  The diagnostic is recoverable. Retry the command against the artifact's
  current root. Exit code `1`.

Warnings use the same shape and may use warning-only codes such as
`metadata_missing`, `capability_gap`, `slow_file_skipped`,
`spool_dir_excluded`, or `spool_lock_unavailable`.
`spool_dir_excluded` is emitted by `scan` when `--spool-dir` resolves to a
directory inside `--root` that holds anything other than spool files and their
sentinels. That directory and everything under it is excluded from the walk —
correct, because a surviving spool is valid `.jsonl` and would otherwise be
extracted as source — but the exclusion is invisible in the counts, so a
`--spool-dir` pointed at a source directory would otherwise produce a clean `ok`
report and an artifact silently missing that subtree. A dedicated scratch
directory such as `$ROOT/.spool` excludes no content and is not warned about.
`spool_lock_unavailable` is emitted by `scan` when its spool directory (`--spool-dir`,
or the system temporary directory) could not carry
an ownership lock. The scan is unaffected and falls back to a spool name no
later scan will ever remove, so leak protection is inert for this scan.
Both spool warnings describe how the scan was configured rather than what it
found, so once determined they appear on every report the scan emits — `ok`,
`partial`, `failed`, and the `parent_exited` abort alike. A scan that fails
before the relevant state exists carries neither: argument resolution decides
`spool_dir_excluded`, and spool creation decides `spool_lock_unavailable`, so a
failure earlier than that has nothing to report.
`slow_file_skipped` is emitted by `scan` and `update` for otherwise-supported
source files that exceed the extractor's oversized-file limit and are excluded
from extraction. Both paths remove any artifact rows previously stored for the
path, so a file that grows past the limit stops serving stale rows.
`reference_site_payload_conflict` is emitted once per file whose extraction
passes disagreed about the payload of a reference site they share for one source
token. The import keeps the FIRST site row and still commits, so this is always
recoverable; `details` carries `language`, `conflict_count`, and a bounded
`sites` sample naming the diverging columns. Per-row attribution is unaffected —
`identifiers` and `pending_relationships` carry their own containing/caller
columns — but the site's denormalized `containing_symbol_id` reflects one pass's
opinion. When more files conflicted than the report samples, a trailing
path-less warning of the same code carries `files_affected`, `files_reported`,
and the total `conflict_count`.

## Command Report Requirements

### `scan`

- `operation`: `scan`
- `mode`: `incremental` or `force`
- Must include file counts, row counts, totals, latest revision, and created
  revision when a mutation happened.
- Must include `profile` on successful reports. Write failures after extraction
  should include the partial scan profile available at the failure point.
- Successful reports include a top-N `counts.file_rows` offender summary for
  the persisted artifact.
- Mutating reports do not include a `languages.reference_resolution` section;
  that pass was retired 2026-08-18 (see
  [Retired reference-resolution report section](#retired-reference-resolution-report-section)).

### `update`

- `operation`: `update`
- `mode`: `single_file`
- Must include requested paths in `input.file_path` and
  `input.root_relative_path` when path normalization succeeds.
- Unsupported or ignored files return `status: unsupported` and exit `0` after
  stale rows for the path are removed. An oversized file takes the same path and
  reports the `slow_file_skipped` warning instead of `unsupported_file`.

### `delete`

- `operation`: `delete`
- `mode`: `single_file`
- Must include requested paths in `input.file_path` and
  `input.root_relative_path` when path normalization succeeds.
- Missing rows return `status: not_found` and exit `0`.

### `info`

- `operation`: `info`
- `mode`: `read_only`
- Must not mutate the artifact.
- Must include metadata, totals, and missing metadata warnings.
- Must include a full `counts.file_rows` breakdown for every persisted file.

### `languages`

- `operation`: `languages`
- `mode`: `capability_snapshot`
- `artifact`: `null`
- The report includes capability counts and may include the full snapshot under
  a `languages` field.
- Includes the additive `languages.discovery_limits` object (see
  [Discovery Limits Section](#discovery-limits-section)); `report_schema_version`
  remains `3`.
- Includes the additive top-level `structural_fact_patterns` array (the
  structural-fact pattern registry). It is content-equivalent to
  `docs/contracts/structural-fact-patterns.json` and produced by the same
  registry serializer. This section is unique to the `languages` report;
  `report_schema_version` remains `3`.

### `rebind`

- `operation`: `rebind`
- `mode`: `metadata`
- Must include the requested root in `input.root_path` and the artifact in
  `input.db_path`.
- Completes with `status: ok` and `rebind.changed` of `true` for a real
  retarget, or `status: no_change` and `rebind.changed` of `false` when the
  requested root already matched the recorded one. Both exit `0`.
- Completing reports include `artifact` and `revision`. On `ok`,
  `artifact.root_path` and `artifact.artifact_id` are the post-retarget values.
  `revision.latest_revision_id` is the artifact's existing revision and
  `revision.created_revision_id` is `null`: a rebind commits no revision.
- `counts` is the zeroed shape with an empty `file_rows`: a rebind extracts
  nothing, so it reports neither rows written nor recomputed artifact totals.
  Read totals with `info --json`.
- Includes the additive top-level `rebind` section on both completing statuses
  (see [Rebind Section](#rebind-section)); `report_schema_version` remains `3`.
- A refused rebind returns `status: failed` with the refusal in `errors` and no
  `rebind` section.

### `check`

- `operation`: `check`
- `mode`: `syntax`
- `artifact`: `null`, `revision`: `null`, `counts`: the zeroed shape.
- `input.file_path` is the requested path; the other input fields are `null`.
- `status: ok` with no errors when the text parsed cleanly; `status: failed`
  with one `parse_failed` error per recovery diagnostic, each carrying `kind`,
  `start_line`, `start_column`, `end_line`, and `end_column` in `details`;
  `status: unsupported` with one `unsupported_file` warning when no grammar is
  registered for the path.
- Includes `languages.language`, the grammar used, on `ok` and `failed`.

## stdout And stderr

- Successful `--json` reports are written to stdout.
- Failed `--json` reports are written to stdout when no other machine stream is
  using stdout.
- Human diagnostics may be written to stderr, but machine consumers should rely
  on JSON reports and exit codes.

## Tradeoffs

- **Broad statuses, precise codes:** status remains easy to branch on, while
  error codes carry detail.
- **No Julie analysis fields:** report totals cover artifact rows only. Search,
  embeddings, reference scores, and test quality are downstream concerns.
- **Artifact metadata nested under `artifact`:** avoids old Julie field names
  such as `julie_version` and `workspace_id`.
- **Open decision before implementation:** whether every usage error can return
  JSON when `--json` appears after the invalid token. The target behavior is
  JSON for recognized `--json`; argument-parser failures before that point may
  be text plus exit code `2`.
