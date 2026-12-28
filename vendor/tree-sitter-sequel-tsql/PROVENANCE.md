# Vendored tree-sitter-sequel-tsql

This crate is based on `tree-sitter-sequel-tsql` 0.4.2 from
`anortham/tree-sitter-sql`, upstream commit
`63ea933e464813d01cab5d7febcb0f77409c247b` (MIT license). The local crate
version `0.4.2-julie.6` identifies the grammar corrections maintained here.

The Rust build script is formatted with the workspace's Rust toolchain; this
does not change the grammar, generated parser, or scanner.

The scanner uses `size_t` for the dollar-quote tag index, so the index and the
buffer size compare with the same signedness. This removes a C compiler
warning and does not change scanner behavior.

The corrections extend T-SQL routine declarations and inline table-valued
functions, system-time table syntax, sequence defaults, clustered primary keys,
transaction statements, and scalar/compound `SET` assignments. The additional
expression conflicts keep clause reductions available while T-SQL `CASE`,
`EXISTS`, and unparenthesized `RETURN SELECT` expressions continue through the
shared precedence grammar.

Version `0.4.2-julie.2` adds these forms:

- `SET IDENTITY_INSERT`, `SET` option lists such as `SET ANSI_NULLS,
  QUOTED_IDENTIFIER ON`, and `SET TRANSACTION ISOLATION LEVEL` without a
  `DEFERRABLE` clause
- `GRANT`, `DENY` and `REVOKE`
- any expression in `CHECK (...)`, and `CHECK` or `UNIQUE` in a named column
  constraint
- `ALTER TABLE ... WITH [NO]CHECK` and `[NO]CHECK CONSTRAINT`
- `COLLATE` and `AT TIME ZONE` expressions
- `IF` statements inside an open `BEGIN TRANSACTION`, and a `;` after the
  `END` of an `IF` block

Version `0.4.2-julie.3` adds these forms:

- scripts without semicolons, `GO` lines with a repeat count, labels and `GOTO`
- `IF ... ELSE`, `WHILE`, `BEGIN TRY ... BEGIN CATCH`, `THROW`, `RAISERROR`,
  `WAITFOR`, `PRINT`, cursors and procedures without `BEGIN`
- table hints, query options, `OUTPUT`, `CROSS APPLY`, `PIVOT`, `TOP`, table
  variables, temporary tables, `CREATE TRIGGER ... ON ... AFTER`
- PL/pgSQL blocks: `DECLARE`, `IF`, `CASE`, loops, `RAISE`, `PERFORM`,
  `EXECUTE ... INTO`, `GET DIAGNOSTICS` and `EXCEPTION` handlers
- `DO`, `CALL`, `LOCK TABLE`, `SELECT` without a `FROM` clause but with
  `ORDER BY` or `LIMIT`, and interval arithmetic in a `DEFAULT`
- SQLite `CREATE VIRTUAL TABLE`, `ATTACH`, `INSERT OR IGNORE`, `STRICT`,
  `WITHOUT ROWID`, and columns without a type
- queries: `LATERAL`, `NATURAL JOIN`, joins in parentheses, `QUALIFY`,
  `GROUPING SETS`, row locks, `FETCH FIRST`, `LIMIT a, b`, `WITH ORDINALITY`,
  typed column lists and `OPENJSON ... WITH`
- transactions: `SAVEPOINT`, `RELEASE`, `ROLLBACK TO`, `START TRANSACTION` and
  the SQLite `BEGIN` modes
- MySQL: compound statements in routine bodies, single-statement triggers,
  routine characteristics, partitions, `SET` types and `REGEXP`
- PostgreSQL: domains, `PARTITION OF`, `LIKE` tables, identity columns, foreign
  tables, default privileges and `COPY` options
- T-SQL administration: `DBCC`, `KILL`, `BULK INSERT`, `UPDATE STATISTICS`,
  synonyms, logins, columnstore and full-text indexes
- many more `ALTER TABLE`, `ALTER INDEX` and `ALTER ROUTINE` actions
- client lines: `DELIMITER`, sqlcmd commands and variables, psql commands and
  variables
- `VALUES` and `TABLE` queries, `FOR SYSTEM_TIME`, `TABLESAMPLE`,
  `IGNORE NULLS`, `MATCH ... AGAINST`, named arguments and compound assignments
- `CREATE EVENT`, inline indexes, `CREATE TABLE ... SELECT`, `#` comments,
  `INTO` at the end of a query, `INTO OUTFILE`, and methods of a value such as
  `CAST(a AS xml).value(...)`

Version `0.4.2-julie.4` adds these scanner corrections:

- `DELETE` and `FETCH` can be aliases before a clause on the same line. When
  either word starts a new line, it remains a statement boundary.
- Deserialized scanner state is reset when its lengths exceed the scanner's
  fixed buffers.

`UPDATE statistics s SET ...` updates a table with that name. The parser tries
both meanings and prefers the table when a `SET` clause follows.

`docs/languages/sql.md` in this repository lists the forms that do not parse.

## Statement ends

The external scanner finds the end of a statement. It emits a hidden token
with no width, `_statement_end`, when the next word starts a statement, and
before `;`, `)`, `GO`, the closing dollar tag and the end of the file. So each
statement has one following token in every context, and all contexts share the
parser states of a statement. An optional `;` in each context copied those
states, and the generator then needed more than 23 GB. See
`docs/decisions/2026-12-24-sql-statement-end-token.md` in this repository.

The scanner reads the `LANGUAGE` clause of a routine. A dollar-quoted body in a
language other than SQL or PL/pgSQL is one string. Without a clause, the first
word of the body decides. Block comments are external because they nest.

After a syntax error the scanner emits `_statement_end` before the next
statement, so the parser keeps the statement that it read before the error.

The corrections are maintained in `grammar.js` and `src/scanner.c`.
`src/grammar.json`, `src/node-types.json` and `src/parser.c` are generated.

Regenerate the parser with tree-sitter CLI 0.26.11 from this directory:

```sh
tree-sitter generate
```

Version `0.4.2-julie.5` factors parentheses, dots, type sizes and standalone
`ZEROFILL` into shared reductions. The source is the grammar at `d95d3120`
plus the edits in this revision. Generation with ABI 14 took 6 minutes 34
seconds and about 12 GiB. Run one generation at a time without other builds.

The generated grammar and parser changed. The scanner and node types are
byte-identical to the previous version. The last index in `ts_parse_actions`
fell from 65,128 to 51,331. The SQL parse quality test requires review for
any increase. See `docs/decisions/2026-12-26-sql-parse-action-budget.md`
for the tradeoffs and comparison results.

Version `0.4.2-julie.6` changes only the scanner. It avoids computing the
column for every occurrence of a client command on a long line and reuses
the word after `CREATE` or `ALTER` to recognize a new module immediately.
The generated files are unchanged.

The consumer build uses the checked-in C parser and scanner and does not require
the tree-sitter CLI. The upstream MIT license is preserved in `LICENSE`.
