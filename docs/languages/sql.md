# SQL support

`sql` handles `.sql` files with the `tree-sitter-sequel` grammar. One grammar
covers the PostgreSQL, T-SQL, MySQL, and SQLite dialects.

These statements parse cleanly but give no rows of their own. The object they
name is not recorded as a reference:

- `GRANT`, `DENY`, `REVOKE`, `SET` options, and `[NO]CHECK CONSTRAINT`.
- Administration statements such as `BACKUP`, `RESTORE`, `FLUSH`, `SHOW`,
  `CREATE CAST`, `CREATE EVENT TRIGGER`, `CREATE SECURITY POLICY`, `SEND` and
  `RECEIVE`. `CREATE AGGREGATE` is an exception: it gives a `function` symbol.

Lines for the client program are not SQL and give no rows: `DELIMITER` in MySQL,
`:setvar`, `:connect` and `:r` in sqlcmd, and `\connect` or `\set` in psql. After
a `DELIMITER //` line, `//` ends each statement until the next `DELIMITER` line.
A psql variable (`:name`, `:'name'`) and a sqlcmd variable (`$(name)`) can stand
for a value or a name.

The text in a MySQL version comment (`/*!50001 ... */`) is a comment. So is a
MySQL `# text` line. A `#` is not a comment in `#temp` or in `a # b`.

Statements do not need a `;` between them. A `GO` line ends a T-SQL batch.
Statements after the `END` of a T-SQL procedure belong to the procedure until
the next `GO` unless another module declaration starts first, such as
`CREATE PROCEDURE` or `ALTER VIEW`.

## Symbols

- A table is a `class` symbol, a view or CTE an `interface` symbol, a
  procedure or function a `function` symbol, and a trigger a `method` symbol.
- A MySQL event is a `method` symbol with `isEvent: true`. Its body is the
  statement after `DO`.
- A materialized view is a view with `isMaterialized: true` and the signature
  `CREATE MATERIALIZED VIEW name`.
- An index is a `property` symbol. Its signature comes from the grammar:
  `CREATE [UNIQUE] INDEX name ON schema.table [USING method] (columns)
  [INCLUDE (columns)] [WHERE predicate]`. The metadata keys are `isUnique`
  and `table`.
- A constraint symbol exists only for a named constraint
  (`CONSTRAINT fk_team FOREIGN KEY ...`). An unnamed constraint is a
  structural fact only.
- An index in a table definition is a constraint symbol with the signature
  `INDEX name`, also when it follows a column (`a INT INDEX ix_a`).
- A select alias (`sum(total) AS revenue`) is a `field` symbol only inside a
  view, a materialized view, or a CTE. The alias of a standalone query or a
  routine query is a result label, not a declaration, so it is not a symbol.
- A function has `isStoredProcedure: false`; a procedure has `true`. A
  function signature includes its `RETURNS` clause.
- Each PL/pgSQL `DECLARE` entry and each T-SQL or MySQL `DECLARE @x TYPE`
  entry is one local `variable` symbol with the signature `DECLARE name TYPE`.
- A SQLite virtual table is a `class` symbol with `isVirtual: true` and the
  `module` name. Each column argument is a `field`.
- The columns of `CREATE TYPE ... AS (...)` and `CREATE TYPE ... AS TABLE (...)`
  are `field` children of the type.
- A trigger signature gives its timing, events and table:
  `CREATE TRIGGER name AFTER INSERT, UPDATE ON dbo.t`.
- `ALTER PROCEDURE` and `ALTER FUNCTION` give the same `function` symbol as
  their `CREATE` form. The signature starts with `ALTER`.
- A schema-qualified declaration (`CREATE TABLE billing.accounts`) records the
  schema in the `schema` metadata key.
- A T-SQL procedure with parameters outside parentheses
  (`CREATE PROCEDURE dbo.p @Id INT, @Name NVARCHAR(50) AS ...`) keeps its real
  name and gets one parameter symbol for each `@` parameter.
- `ALTER TABLE ... ADD CONSTRAINT` gives an `interface` constraint symbol and
  `ALTER TABLE ... ADD [COLUMN]` a `field` symbol. Both are children of the
  table when the table is declared in the same file. Otherwise they carry the
  `table` (and `schema`) metadata keys.

## Doc comments

- A declaration takes the `--`, `#` or `/* */` comment block directly above it, or
  above the statement that holds it.
- A table or function comment never documents its columns or parameters.
- A comment after a column on the same line (`email TEXT, -- Login address.`)
  documents that column, not the next one.
- `COMMENT ON TABLE | VIEW | FUNCTION | COLUMN ... IS '...'` and the MySQL
  `COMMENT '...'` column attribute and `COMMENT='...'` table option set the
  doc comment of the named object. This catalog text replaces a source
  comment.

## Types

- A column, parameter, or local variable records its declared type from the
  grammar's type node. The resolved type is the base name (`NVARCHAR`,
  `NUMERIC`, `TEXT`). The full text (`NVARCHAR(50)`, `NUMERIC(10,2)`,
  `TEXT[]`) goes in the `declared` metadata key when it differs. A name in
  brackets or quotes resolves without them: `[varchar](32)` to `varchar`.
- `accounts%ROWTYPE` and `accounts.id%TYPE` resolve to the name before the `%`.
- A function records its `RETURNS` type: `SETOF orders` resolves to `orders`,
  and `TABLE(id INT)` resolves to `TABLE`.
- A table records `TABLE`, a view `VIEW`, and a procedure `PROCEDURE`.

## Body spans

- A procedure or function body is its `function_body` node: `AS BEGIN ... END`
  in T-SQL, `AS $$ ... $$` in PostgreSQL. A T-SQL routine without `BEGIN` has a
  body up to the end of its batch. When the grammar splits a body, the
  body comes from the statement text and the metadata key `bodySpanSource`
  says `statement_text`.
- Columns, select aliases, parameters, and local variables have no body.

## References and calls

Each table or view name inside a routine, view, trigger, or `CREATE TABLE AS`
is a reference from that object:

- `FROM`, `JOIN`, `UPDATE`, `DELETE FROM`, `INSERT INTO`, `MERGE`, and
  `TRUNCATE` targets, and a trigger's `ON` target.
- The table of a `LOAD DATA`, the template of a `CREATE TABLE t LIKE u`, and the
  table of a PostgreSQL `TABLE t` query.
- The other table of an `ALTER TABLE` with `INHERIT`, `ATTACH PARTITION`,
  `DETACH PARTITION` or `SWITCH TO`.
- The name is a `type_usage` identifier.
- An index's `ON` table is also a reference from the index.
- The edge is a `references` relationship when the table or view is declared
  in the same file. Its `relationshipType` metadata is `view_source`,
  `trigger_target`, `index_table`, or `table_reference`.
- Otherwise the edge is a structured pending `references` relationship. The
  schema goes in `namespace_path`.

Each function invocation, `EXEC`/`EXECUTE` target, and trigger
`EXECUTE FUNCTION` target is a `calls` edge with the same rules. The `EXEC`
target is a `call` identifier. A method of a value, such as
`CAST(a AS xml).value(...)`, is a `call` identifier without an edge.

A name matches a same-file declaration only when the schemas agree. An
unqualified name on either side matches any schema, and a name with two
matches stays pending. So `REFERENCES identity.Users` never binds to a local
`dbo.Users`.

A CTE name in the same object, and the T-SQL `inserted` and `deleted` rows
inside a trigger, are not table references.

A trigger that does not parse is recovered from its text. The recovery names
the trigger, links it to its table with a `trigger_target` edge, and fills the
trigger fact.

## Identifiers

- A T-SQL `@variable` or `@parameter` use is a `variable_ref` identifier. The
  argument name in `EXEC proc @Name = value` belongs to the callee, so it is
  not an identifier.
- An unqualified name inside a routine that matches one of the routine's
  parameters or `DECLARE` variables is a `variable_ref` identifier.
- A column reference is a `member_access` identifier. Its `receiver_type` is
  the table the column reads: the table behind the alias (`o.total` with
  `FROM orders o`), the named table (`orders.total`), or the only table of the
  query when the column has no qualifier. A query that reads more than one
  table, a derived table, or a table variable leaves `receiver_type` empty.
- In PL/pgSQL, `RETURN max(price) FROM items` and `n := count(*) FROM items` are
  queries, so their columns have a `receiver_type` too.
- The target column list of `INSERT INTO t (a, b)` and of a `MERGE ... INSERT
  (a, b)` gives `member_access` identifiers with the target table as
  `receiver_type`.

## Literals

- Every quoted string is a literal, including `N'...'` and `E'...'` strings.
  Doubled quotes decode to one quote.
- The string in `EXEC(N'...')` has the carrier `EXEC`, and a string argument
  of `EXEC sp_executesql` has the carrier `sp_executesql`. `languages/sql.toml`
  classifies both as `sql` literals. Other literals stay `other`.

## Test roles

- pgTAP: `runtests(...)` or `do_tap(...)` marks functions that return
  `SETOF TEXT` as tests and fixtures, and marks the named schema as a test
  container. The documented `runtests('tests'::name)` form also works.
- tSQLt: `EXEC tSQLt.NewTestClass 'OrderTests'` makes `OrderTests` a test
  class. Its procedures whose names start with `test` are test cases, and its
  `SetUp` procedure is fixture setup. A declared schema of that name is a test
  container.

## Structural facts

- `sql.view_definition.v1` covers views and materialized views. The
  `materialized` key tells them apart. `source_tables` holds only the tables
  the query reads, never aliases, function names, or cast types.
- `sql.trigger_definition.v1` has `timing` (`before`, `after`, or
  `instead_of`), the first `event`, every event in `events`, and the executed
  `function_name`.
- `sql.function_definition.v1` and `sql.procedure_definition.v1` count the
  declared parameters in `parameter_count`.
- `sql.merge_statement.v1` covers a `MERGE` with a `VALUES`, table, or query
  source (`source_kind` `values`, `table`, or `query`).
- `sql.policy_definition.v1`, `sql.extension.v1`,
  `sql.sequence_definition.v1`, `sql.type_definition.v1`, and
  `sql.role_definition.v1` record PostgreSQL DDL objects.
- `sql.join.v1` has a `join_type`. `CROSS APPLY` gives `cross_apply` and
  `OUTER APPLY` gives `outer_apply`.
- `sql.transaction.v1` has a `transaction_kind`: `begin`, `commit`, `rollback`,
  `savepoint` or `release_savepoint`.
- A fact names the real table when a statement uses an alias: `DELETE a FROM t a`
  has the `table_name` `t`.

## Parse diagnostics

Tree-sitter can add a missing token that has no node in the syntax tree. For SQL
the `parse_diagnostics` rows include these tokens.

These forms do not parse. Each one gives a diagnostic, and the statements
around it keep their rows:

- PostgreSQL: `SEARCH` and `CYCLE` on a CTE, `ROWS FROM (...)`, a field after an
  array index (`t.a[1].b`), and a field of a subquery (`(SELECT r).c`).
- T-SQL: `END CONVERSATION`, and a procedure with a number, such as
  `CREATE PROCEDURE p;1`. Also a method on the result of a static method, such as
  `geography::Point(1, 2, 4326).STAsText()`.
- SQLite: `a NOT NULL` as an expression (`a NOTNULL` and `a IS NOT NULL` parse),
  and `END` in place of `COMMIT`. Also a `$name` parameter.
- Oracle: `CONNECT BY` and the `(+)` join operator.
- The words `set` and `use` as an alias without quotes or `AS`, unless a `,`,
  `)` or `;` follows directly. `delete` and `fetch` can be aliases before a
  clause in a same-line select list. When a query has no `FROM`, put a
  semicolon or newline before a separate `DELETE` or `FETCH` statement.
  For example, write `SELECT a; FETCH NEXT FROM c`.
- A table with the name `current` as a qualifier (`current.a`), and
  `UPDATE` or `DELETE` of a table with the name `ignore`, `quick` or
  `low_priority` when no `FROM` stands before it. MySQL uses these words as
  options.
- `WITH` at the start of a statement when the statement before it has no `;`.
  T-SQL also refuses this.

In `CREATE TABLE t (a INT) SELECT a FROM u`, the `SELECT` is a statement of its
own. MySQL reads it as part of the table, and T-SQL as the next statement.

## Complexity

- Decisions: each `WHEN` of a `CASE`, each `AND`, `OR` and `XOR`, `IF`, `ELSIF`, each
  exception handler, `WHERE`, `HAVING`, each kind of join, a set operation, and
  each `MERGE` `WHEN` clause.
- Loops: `WHILE`, `LOOP` and `FOR`.
- Views get a symbol metric. A routine metric has `parameter_count`.

## Variable access facts

Emitted SQL variable references carry `metadata_json.access` when the syntax identifies their access. Assignment targets of `SET`, `UPDATE`, `:=` and T-SQL `SELECT @x = a` are writes; other emitted variable references default to reads.
The variable after the `INTO` of a `SELECT`, `FETCH`, `EXECUTE` or `RETURNING`, the status variable of `EXEC @x = p`, and the variable of a `FOR` loop are writes too. A compound assignment such as `SET a += 1` is a `read_write`.
The column list of `INSERT INTO t (a, b)`, of a `MERGE ... INSERT (a, b)` and of `OUTPUT ... INTO t (a, b)` is a list of writes.
