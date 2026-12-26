# Grammar Dependency Policy

## Decision

Julie Extractors uses exactly one Rust Tree-sitter runtime, declared and locked
at `0.26.11`. Parser dependencies resolve from crates.io, an approved exact
Git commit, or a licensed patch tracked under `vendor/`.

Tree-sitter CLI `0.26.11` is the required generator for future checked-in parser
artifacts until a reviewed policy change replaces it. Historical plans and
generation records keep the tool version that actually produced their files;
they are not rewritten to match the current requirement.

## Registry And Git Sources

Use a crates.io release when it provides the required parser behavior. A
registry dependency must use a reviewed version requirement and resolve through
the approved crates.io index in `Cargo.lock`.

Use Git only when the published crate does not contain required,
parser-evidenced behavior or when an approved parser has no suitable registry
release. Every Git parser dependency must:

- use `rev` with one lowercase 40-character commit ID;
- reference a commit already pushed to the declared remote;
- list that remote in `deny.toml`;
- resolve the same commit in `Cargo.lock`;
- avoid branches, tags, local paths, and unpushed commits.

Changes maintained through Git use an `anortham`-owned fork. An
unchanged external Git parser may remain on another approved remote when its
ownership, exact commit, and review rationale are recorded. Depending directly
on an unreleased upstream branch is not accepted.

### Current Owned Grammar Forks

| Dependency | Owned remote | Project-maintained behavior |
| --- | --- | --- |
| `tree-sitter-razor` | [`anortham/tree-sitter-razor`](https://github.com/anortham/tree-sitter-razor) | Parser fixes required by the certified Razor and Blazor fixtures. |
| `tree-sitter-gomod` | [`anortham/tree-sitter-go-mod`](https://github.com/anortham/tree-sitter-go-mod) | Fork of `camdencheek/tree-sitter-go-mod` (MIT). Adds the `godebug` directive, accepts absolute and one-character file paths, and accepts a last line with no final newline. The crates.io release (1.0.1) depends on tree-sitter 0.20 and cannot link with runtime 0.26.11. |
| `tree-sitter-gosum` | [`anortham/tree-sitter-go-sum`](https://github.com/anortham/tree-sitter-go-sum) | Fork of `amaanq/tree-sitter-go-sum` (MIT). Accepts an empty `go.sum` file and any semver pre-release identifier, such as `v0.1.1-deprecated`. |

`tree-sitter-c-sharp` returned to published upstream crates.io (`0.25.0`), which
incorporates C# 14 file-based application directives (`#:`) and the interpolated
verbatim string fixes previously maintained on `anortham/tree-sitter-c-sharp`.
`tree-sitter-qmljs` also returned to published upstream crates.io (`0.3.1`).

### Current Approved External Grammars

External grammars may remain on their upstream repository when the repository,
exact commit, license, lockfile source, and extraction evidence are recorded.

| Dependency | Approved remote | Pinned commit | License | Rationale |
| --- | --- | --- | --- | --- |
| `tree-sitter-qmldir` | [`tree-sitter-grammars/tree-sitter-qmldir`](https://github.com/tree-sitter-grammars/tree-sitter-qmldir) | `c57e00865a1a6f1cca83340d6dad91f13df55479` | MIT | No suitable registry release; provides the qmldir module-manifest grammar used by the first-class QML extractor. |

`crates/julie-extractors/Cargo.toml` and `Cargo.lock` are authoritative for the
current full commit IDs. Update this inventory when ownership changes or an
owned fork returns to a suitable published upstream release.

### Vendored grammars

A small parser correction may live under `vendor/` when a published grammar
lacks required syntax. Track the upstream commit, license, grammar source,
generation command and generated build inputs. Give the package a distinct
version and use `vendored` in its capability dependency status. Consumer builds
must not require a parser generator.

`vendor/tree-sitter-regex` is based on upstream 0.25.0 and adds conditional
and atomic groups as `0.25.0-julie.1`. Its provenance and extraction fixtures record
the correction. Reassess the patch when upstream supplies equivalent syntax.

The language-coverage corrections also use these licensed local packages:

| Package | Local version | Base and correction |
| --- | --- | --- |
| `tree-sitter-powershell` | `0.26.6-julie.1` | Published 0.26.6, plus argument-mode paths with adjacent variable segments. |
| `tree-sitter-erlang` | `0.21.0-julie.1` | Published 0.21.0, plus opaque macro catch heads with source-local bodies. |
| `tree-sitter-vb-dotnet` | `0.1.0-julie.1` | Previously pinned LuisCarreras fork, plus repeated parameter attribute blocks. |
| `tree-sitter-sequel-tsql` | `0.4.2-julie.4` | Previously pinned anortham fork, plus the T-SQL routine, temporal table and statement forms exercised by the coverage fixtures, and the session, permission, constraint and time zone forms in the `tsql_administration` fixture, scripts without semicolons, the PL/pgSQL and SQLite forms in the `tsql_scripts`, `pg_routines` and `sqlite_schema` fixtures, the MySQL and query forms in the `mysql_scripts` and `dialect_queries` fixtures, and statement boundaries around aliases, and the dialect forms in the `dialects.txt`, `dialect_forms.txt` and `dialect_scripts.txt` corpus files. |

Each package retains its upstream license and records its source and generation
provenance beside the grammar. Erlang's actual upstream license is Apache-2.0;
the vendored manifest corrects the published crate's conflicting MIT metadata.
The other three packages retain MIT licensing. Consumer builds compile the
checked-in parser inputs without invoking Tree-sitter CLI.

## Generation Records

New generated parser changes record the grammar source commit, the exact
generation command, Tree-sitter CLI `0.26.11`, and the reviewed generated-file
diff. These records live in the grammar repository for Git dependencies and
alongside the grammar for vendored dependencies.

## Semantic Evidence

A newer crate version or Git commit proves dependency freshness, not language
support. A parser change may update extraction or capability claims only after
golden fixtures demonstrate useful emitted rows, valid fixtures have no
`error` or `missing` diagnostics, malformed controls remain diagnostic, and the
strict language data-quality report has no silent cells or quality-bar debt.

Runtime changes are cross-language changes. They require the full
language/default/contract verification selected by the implementation plan,
even when focused dependency-policy checks pass.

## Audit Cadence

Audit parser sources before each release, before every runtime or grammar
change, and at least monthly during active development. Compare registry
versions and Git default heads with `Cargo.toml` and `Cargo.lock`, review every
reported drift row, and record why a dependency is updated or retained. Run:

```bash
node scripts/grammar-freshness-report.mjs
node scripts/grammar-freshness-report.mjs --format json
```

The command reads the extractor manifest and workspace lockfile, queries
crates.io for the latest non-yanked stable registry releases, and queries each
GitHub repository for its current default-branch head. Each request has a
10-second timeout and identifies its source on failure. Set `GITHUB_TOKEN` or
`GH_TOKEN` when an authenticated GitHub API allowance is needed.

JSON output uses `schema_version: 1`. `audit` records `generated_at`,
`manifest_path`, and `lock_path`. `runtime` records the dependency name, Cargo
package name, declared requirement, locked version, latest stable version, and
status. `registry_grammars` uses the same row fields. `git_grammars` records the
dependency and package names, declared remote and normalized GitHub repository,
pinned and locked commits, remote default branch and head, and status. Rows are
ordered by Cargo dependency name. `current` means the lock matches the latest
stable registry version or remote default head; `drift` means it does not.

`vendored_grammars` records dependency name, package, manifest-relative path,
locked version and `vendored` status. These rows make no upstream-freshness
claim and do not query crates.io for a project-specific package version.

The report command is a networked maintenance check. Its network-free contract
tests run with:

```bash
node --test scripts/grammar-freshness-report.test.mjs
```

Do not add the live report to the default, changed, contract, or certification
test tiers. Those tiers must remain deterministic and must not depend on a
registry, forge, credentials, rate limits, or network availability.

The freshness report detects version and commit drift only. It does not change
dependencies, validate parser semantics, or establish a support claim. Support
changes remain gated by parser diagnostics, canonical extraction fixtures,
capability evidence, and the applicable language certification tier.
