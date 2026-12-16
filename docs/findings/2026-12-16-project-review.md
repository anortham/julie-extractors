# Project review, 16 December 2026

The strongest near-term tool is a pull request report that flags a change to
one copy of a repeated function. The strongest performance lead is the cost of
producing the JSON scan summary when the source tree has barely changed.

## Evidence and scope

The review started at `0ed7da05`. It covered the CLI, SQLite reports, selected
extractor code, and published coverage evidence. A full-level scan of `crates/`
with eight workers produced 1,479 files, 112,803 symbols, and no parse
diagnostics before edits. SQLite quick and foreign-key checks passed after
incremental updates. This sample consists mostly of Rust code.

The strict quality and applicability checks passed for 42 languages. All 630
coverage matrix cells validated. Of the 11 open structural-fact gaps, four
need a consumer to join routes to their mounts and seven need project context.
The [capability ledger](../../fixtures/extraction/capabilities.json) describes
each case. These checks do not independently certify every grammar.

## Fixes and measurements

- A second SQLite connection could commit between the metadata and count
  reads of one `info` call. The reader now holds a single snapshot. A
  regression test commits through another connection between reads.
- A missing `parse_diagnostics` table used to yield success, one reported
  file and an empty file breakdown. Current-schema read errors now return
  `schema_incompatible`. Older schemas retain best-effort reads.
- Text commands skip unused table counts. Plain `info` checks that its
  queries prepare and skips the 14 per-file groupings. A JSON scan selects
  its largest 20 files before sorting them. Tests compare the result with
  the full ordered list, including ties.
- Scan timings now include the per-file queries. A scan that found no changes
  spent a median 654 ms on report queries out of 762 ms total over four runs.
  The next performance experiment should measure each grouping in a release
  build, especially the joins through symbols. Preserve exact counts and
  ordering. The [earlier count study](2026-09-27-incremental-reporting-cost.md)
  measured whole-table counts separately.

On Linux, with debug builds reading the same 892 MiB artifact, plain `info`
fell from 546 ms to 4 ms. `info --json` stayed at 559 ms and the reports were
byte-identical. These are elapsed medians of seven measured runs per binary
and format, alternating order after one warmup each. They describe this
workload only.

## Tools worth building outside the extractor

1. **Review related changes.** The [duplicate-body query](../../examples/sql/duplicate-bodies.sql)
   found 35 groups spanning 83 functions and methods. For example, the
   JavaScript and TypeScript extractors share matching bodies for
   `build_unresolved_target`, `resolve_receiver_import_context`, and
   `ensure_import_binding_cache`. Group the base artifact first, then check
   whether only some copies changed in the proposed revision. Show the
   untouched locations to reviewers. Treat matches as leads because the
   same body can call different language-specific helpers.
2. **Prioritize maintenance.** The [hotspot query](../../examples/sql/review-hotspots.sql)
   found 130 decisions across 413 lines in `enrich_metadata`. Much of it
   dispatches on pattern names. Combine the ranking with Git change frequency
   to distinguish active maintenance costs from stable dispatch tables. The
   example uses the artifact's own file updates, which start at zero on a
   fresh scan.
3. **Map HTTP routes.** Join mount facts to route declarations in a separate
   reader. Start with one router mounted under two prefixes and require both
   paths in the output. Preserve unresolved targets so a missing project-level
   binding never looks like a confirmed endpoint removal.

The default test tier passed in 133 seconds. After batching SQLite fixture
setup into one transaction, all 162 CLI unit tests passed again. Formatting,
CLI Clippy, 81 script tests, and both SQL examples passed locally. Verification
was on Linux. The full parser certification and release gates were outside
this review.
