# julie-extractors

`julie-extractors` turns a source tree into a versioned extraction artifact:

```text
source tree -> versioned extraction artifact
```

The artifact is SQLite. The primary integration surface is the `julie-extract`
CLI, so tools
written in C#, Python, Go, JavaScript, Rust, or any other language can consume
extraction results by spawning a binary and reading a durable artifact.

The project site is https://anortham.github.io/julie-extractors/, including
[why extraction is hand-written code rather than tree-sitter query files](https://anortham.github.io/julie-extractors/extractors.html).

## Install

Download a binary archive for your platform from the
[latest release](https://github.com/anortham/julie-extractors/releases/latest),
extract it, and put `julie-extract` on your `PATH`. Asset checksums are on the
release page.

Or build from source:

```bash
cargo build --release -p julie-extract-cli --bin julie-extract
./target/release/julie-extract --version
```

## Quickstart

Create a SQLite artifact for this repo:

```bash
mkdir -p target/example
julie-extract scan --root . --db target/example/artifact.sqlite --json
```

Inspect the artifact:

```bash
julie-extract info --db target/example/artifact.sqlite --json
```

List language capability metadata:

```bash
julie-extract languages --json
```

Read the SQLite artifact from Python with only the standard library:

```bash
python3 examples/python/sqlite_consumer.py target/example/artifact.sqlite
```

Try two read-only queries on a full artifact with the SQLite CLI.

```bash
sqlite3 -readonly -header -column target/example/artifact.sqlite < examples/sql/duplicate-bodies.sql
sqlite3 -readonly -header -column target/example/artifact.sqlite < examples/sql/review-hotspots.sql
```

- [Duplicate bodies](examples/sql/duplicate-bodies.sql) groups matching normalized
  function and method bodies across files in the same language. The 15-line
  cutoff filters out small helpers. Compare the source before merging matches.
- [Review hotspots](examples/sql/review-hotspots.sql) ranks functions by how
  often the artifact recorded updates to their file, then by decision count.
  A fresh scan starts at zero updates. Each update counts for the whole file,
  even if the function itself stayed the same.

## CLI surface

| Command | Purpose | Key options |
| --- | --- | --- |
| `scan` | Create or refresh an artifact for a source root. | `--root`, `--db`, `--force`, `--level`, `--jobs`, repeated `--ignore-file`, `--spool-dir`, `--progress-file`, `--parent-pid`, `--strict-schema`, `--json` |
| `update` | Re-extract one file in an existing artifact. | `--root`, `--db`, `--file`, repeated `--ignore-file`, `--strict-schema`, `--json` |
| `delete` | Remove one file and its child rows from an artifact. | `--root`, `--db`, `--file`, `--strict-schema`, `--json` |
| `info` | Read artifact metadata and totals without mutating the database. | `--db`, `--strict-schema`, `--json` |
| `languages` | Emit parser inventory and capability snapshot metadata. | `--json` |
| `rebind` | Retarget an artifact at a new source root without re-extracting. | `--root`, `--db`, `--strict-schema`, `--json` |
| `check` | Parse source text from stdin and report syntax errors with positions. | `--path`, `--json` |

Every command accepts `--json` for a stable machine-readable report. Human
output is intentionally not part of the contract.

`scan` and `update` honor `.gitignore` files automatically, plus `.julieignore`
files for extraction-specific exclusions a repo owner wants to commit, plus
caller-supplied `--ignore-file` rules, which take precedence over the in-tree
ignore files. See [docs/contracts/cli.md](docs/contracts/cli.md) for the full
layering and precedence contract.

## Artifact contract

SQLite schema v9 is the source of truth for durable output. It stores artifact
metadata, parser inventory and capability snapshots, extraction revisions,
per-file change records, and the extracted data itself: symbols, annotations,
identifiers, relationships, type facts, literals, source regions, structural
facts, complexity metrics, and parse diagnostics. The full table and index
contract is in
[docs/contracts/sqlite-schema-v9.md](docs/contracts/sqlite-schema-v9.md).

Artifacts do not store complete source file contents. Consumers that need full
text should read the matching source tree directly.

## Reports and exit status

JSON reports use `report_schema_version: 3` and include command status, input
paths, artifact metadata, tool version, revision IDs, row counts, warnings, and
typed errors. Stable status values are `ok`, `no_change`, `unsupported`,
`not_found`, `partial`, and `failed`.

`partial` means the artifact is still consistent, but at least one supported
file failed extraction. Callers should treat it as an error status while
preserving usable rows from successful files.

## Supported languages

The current `languages --json` capability snapshot reports 42 languages:

```text
bash, c, cpp, csharp, css, dart, elixir, erlang, fsharp, gdscript, go,
gomod, gosum, html, java, javascript, json, jsx, kotlin, lua, markdown, php,
powershell, python, qml, qmldir, r, razor, regex, ruby, rust, scala, sql,
swift, toml, tsx, typescript, vbnet, vue, xml, yaml, zig
```

F# is extracted at the full capability tier and covers `.fs`, `.fsx`, and
`.fsi`; signature files use the tree-sitter-fsharp signature grammar and still
publish the `fsharp` artifact language. Erlang is extracted at the full
capability tier — symbols, relationships, pending relationships, identifiers,
and types. XML publishes symbols, identifiers, relationships, and pending
relationships, plus document, schema, build, and framework structural facts
(XSD, WSDL, MSBuild, Spring, MyBatis, Android, and more). Qt C++ headers are extracted as
`cpp`: `Q_PROPERTY` becomes a property row and structural fact, signals become
event rows, and slots, invokables, and `QML_*` macros publish metadata — see
[Qt C++ support](docs/languages/cpp-qt.md). QML publishes root, inline, and
nested object structure, binding facts, imports, and scoped relationships; QML
JavaScript `.pragma` and `.import` directives are extracted from `.js` files —
see [QML support](docs/languages/qml.md) and
[JavaScript directives](docs/languages/javascript.md). A `go.mod` file is
extracted as `gomod`: the module, requirements, and tools become symbols and
`Imports` edges, and every directive becomes a structural fact — see
[Go module manifest support](docs/languages/gomod.md). A `go.sum` file is
extracted as `gosum`: each checksum line becomes a structural fact — see
[Go checksum support](docs/languages/gosum.md).

Use `julie-extract languages --json` for the current parser and capability
snapshot instead of hard-coding this list in consumers.

Capability claims are backed by golden fixture evidence, per language and per
extraction domain. A positive claim means the extractor emits useful rows for
that domain, and missing extractor work is tracked as an explicit gap rather
than hidden behind `not_applicable`. The strict quality gate is
`node scripts/language-data-quality-report.mjs --strict`, which requires zero
silent capability cells and zero quality-bar debts.

The project maintains owned Tree-sitter grammar forks for C#, SQL, Razor, and
the Go module manifests (`go.mod` and `go.sum`).
The [grammar dependency policy](docs/architecture/grammar-dependency-policy.md)
records why each fork exists and how its exact remote commit is controlled.

## Intended users

- code-kb and other non-Rust code intelligence tools that want a stable CLI and
  SQLite artifact.
- Eros and Python tools that may choose CLI-first consumption.
- Rust callers that want the in-process extractor crate.
- Maintainers adding or improving extraction support across supported
  languages.

## Non-goals

This repo does not ship or own MCP server behavior, daemon or session
lifecycle, search ranking or embeddings, watcher services, dashboards, or
editing tools.

## Development

Fast branch gates:

```bash
cargo fmt --all -- --check
cargo xtask test default
cargo xtask test contract
```

Useful focused gates:

```bash
cargo test -p xtask
cargo test -p julie-extract-artifact --test schema_contract
cargo test -p julie-extract-cli --test cli_contract
cargo xtask dogfood repo --root . --out-dir target/dogfood/julie-extractors
cargo xtask release package-list
```

Slow gates such as parser certification and real-world release tests are kept
out of the default suite by design.

## Documentation

Product and architecture:

- [Product vision](docs/product/vision.md)
- [Product boundary](docs/architecture/product-boundary.md)
- [CLI architecture contract](docs/architecture/cli-contract.md)
- [Schema principles](docs/architecture/schema-principles.md)

Public contracts:

- [CLI contract](docs/contracts/cli.md)
- [Extracted data v4](docs/contracts/extracted-data-v4.md)
- [SQLite schema v9](docs/contracts/sqlite-schema-v9.md)
- [SQLite schema v8](docs/contracts/sqlite-schema-v8.md) (superseded)
- [SQLite schema v7](docs/contracts/sqlite-schema-v7.md) (superseded)
- [SQLite schema v6](docs/contracts/sqlite-schema-v6.md) (superseded)
- [SQLite schema v5](docs/contracts/sqlite-schema-v5.md) (superseded)
- [JSON reports](docs/contracts/reports.md)
- [Progress file v1](docs/contracts/progress-file-v1.md)

Language support:

- [New language checklist](docs/languages/new-language-checklist.md)

Release and testing:

- [Testing strategy](docs/testing-strategy.md)
- [Release and certification](docs/release.md)
- Release notes and evidence for every version live in
  [docs/release-notes/](docs/release-notes/) and
  [docs/release-evidence/](docs/release-evidence/).
