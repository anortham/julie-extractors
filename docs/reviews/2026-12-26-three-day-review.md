# Review of 23–25 December 2026

The review covered the 16 commits after `6ba0a974` through `547a192b` on
`main`, including the tags for 3.16.0, 3.17.0 and 3.17.1. The checkout was
clean. The changes contain no clear evidence of deliberate tampering.
Git author fields alone cannot identify the model or establish intent.

## Findings

- **Rust API break in a lint change.** Commit `3b8d5c85` removed
  `TryFrom<&str>` for the public `CapabilityGapStatus` enum. A downstream
  call failed to compile with E0277. Both conversions now use the same parser.
  The two large module moves in that commit preserved every line.
- **Missing change markers.** The 3.16.0 changes in `74493966`, `c7421c8b`
  and `1cd801ea` changed extraction facts without changing the Rust drift
  marker. The CLI also checks the binary version, so this did not bypass its
  cross-release write check. The new marker names the affected fact families.
- **Wrong dispatch target.** In `function route(table, key) { return table[key](); }`,
  the parameter could make a same-name file constant look like the target.
  A TypeScript interface could also receive the constant's entries. Regression
  tests cover both incorrect bindings.
- **SQL defaults in `2d49c514`.** A following `CHECK` or `COMMENT` string
  inherited the `DEFAULT` label. A nested default such as `((0))` lost its
  last parenthesis in the signature. Both paths now use the expression's
  byte range. SQL view extraction also repeated a whole-file dialect check
  for each select. It now runs once per extractor and ignores dialect
  hints inside comments and strings.
- **Silent loss of SQL references.** The 3.17 scanner split
  `SELECT a fetch FROM t` into two statements with no diagnostic. Both
  `fetch` and `delete` now work as same-line aliases before `FROM`. Put
  separate statements on different lines or separate them with semicolons.
  This choice has a cost. After a select without a source table,
  `SELECT a FETCH NEXT FROM c` now needs a newline or semicolon before
  `FETCH`. A completed `FROM` clause still permits a same-line statement.
  The scanner also checks its internal state lengths before copying buffers.
  I found no evidence that SQL input could supply arbitrary serialized state.
- **Upgrade instructions in `aededd13`.** Reading a 3.17.0 artifact works
  with 3.17.1. Incremental writes return `fingerprint_mismatch` until a
  forced scan. The corrected release notes distinguish the two operations.

## Release and scope checks

The three local tags resolve to the commits recorded in the release evidence.
All 18 published archive sizes and SHA-256 digests matched GitHub release
metadata. The Linux archives were also downloaded and hashed. Inspection
with `objdump -T` found a maximum glibc requirement of 2.38 on x86-64 and
2.34 on ARM64 for 3.15.0 through 3.17.0. Both 3.17.1 binaries require 2.34.
A matching archive digest does not establish that the build came from the
tagged source. This review did not reproduce all six platform builds.

The release workflow changed the default version, Linux runner images and
glibc check. It added no permissions, actions or secret access. The lockfile
changed only workspace versions and the vendored SQL package version.
The Razor changes added tests and evidence. No Razor parser pin changed.
The capability changes added six SQL fixtures. The validation matrix moved
pointers to their new row positions without dropping the asserted facts.

## SQL maintenance risk

I regenerated the parser from the reviewed grammar with Tree-sitter 0.26.11
in a temporary directory. The C parser, grammar JSON and node definitions
matched byte for byte. Generation took seven minutes and about 12 GB of RAM.

Commit `2d49c514` bundled a multi-dialect grammar rewrite with changes to
SQL extraction and expected results. The last parse action index grew from
60,207 to 65,128, just 407 below the 16-bit limit. The repository already
tests this limit. Future grammar changes should be reviewed separately from
extraction changes, with both parse-tree and extracted-row checks. The
[SQL support notes](../languages/sql.md) list remaining dialect ambiguities.


## Verification

On Linux, the default suite passed 7,671 tests with seven ignored. The
contract suite passed 210 tests. All 988 SQL grammar cases passed. The
final scanner adjustment also passed all 21 query-scope tests and the
default suite. Formatting, Rust 1.101 Clippy, release preflight and the
strict language quality report passed. The quality report showed no silent
cells or quality-bar debts. I did not run Windows or macOS builds locally.
