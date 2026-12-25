# The SQL scanner finds the end of a statement

Date: 2026-12-24
Status: Accepted

## Context

Most T-SQL scripts have no semicolons. The vendored SQL grammar needed a `;`
between statements, so these scripts gave parse errors and lost rows.

The first solution made the `;` optional in each place that holds statements:
a file, a block, a routine body, an `IF` branch and a `TRY` block. In each
place a different set of tokens can follow a statement. The parser generator
then copied all statement states for each place. It used more than 23 GB of
memory and did not finish.

## Decision

The external scanner emits a hidden token with no width, `_statement_end`. It
emits the token in these cases:

- The next word starts a statement, such as `SELECT` or `EXEC`.
- The next character is `;` or `)`.
- The next token is a `GO` line, the closing dollar tag, or the end of the
  file.

Each statement now has the same following token in all places, so all places
share the statement states.

Words such as `open`, `close` and `print` are also common names. The scanner
reads the next character or word before it accepts them as a statement start.
It does the same for a reserved word such as `execute`: before `FROM`, `WHERE` or
`JOIN` the word is an alias.

### The parse table has a hard limit

Tree-sitter stores the index of a parse action in 16 bits. A table with more
than 65,535 action entries does not work. The last index in the grammar is
65,128, so only about 400 are free. A test in `tests/sql/parse_quality.rs` checks
the limit. Before you add a form, look for a solution in the
scanner or in the Rust extractor.

The word `INTO` shows how one form can use the whole budget. PostgreSQL permits
`SELECT ... FROM t INTO x`. A grammar rule for `INTO` at the end of a query gave
75,642 entries, because the generator could not merge the states of the last
expression. Now the scanner ends the statement before that `INTO`, and a hidden
rule, `_trailing_into`, reads `INTO x` as the next statement.

### Marker tokens give the scanner its context

Some external tokens are in the grammar but the scanner never emits them:

- `_into_clause`: an `INTO` can stand here.
- `_item_start`: a statement can start here, so `#` starts a MySQL comment.
- `_hash_operator`: a `#` is an operator here.

Tree-sitter tells the scanner which external tokens are valid. So a marker
token gives the scanner the parser context, and adds no parser states.

### Decisions that use distant text

The scanner makes more decisions that depend on text far from the current
token:

- **Recovery.** After a syntax error, the scanner emits `_statement_end` before
  the next statement. The parser then keeps what it read before the error. The
  scanner stores a mark for that position, so it does not emit the token twice
  in one place.
- **Body language.** The `LANGUAGE` clause can stand before or after a
  dollar-quoted body. The scanner reads it, and gives a body that is not SQL or
  PL/pgSQL as one string. Without a clause, the first word of the body decides.
- **Procedure length.** In T-SQL, statements after the `END` of a procedure
  belong to the procedure until the next `GO`. A module declaration such as
  `CREATE VIEW` before that `GO` ends the procedure at its `END`.
- **Client lines.** The scanner skips the lines for `mysql`, `sqlcmd` and
  `psql`. After a `DELIMITER //` line, `//` ends a statement. The scanner keeps
  the delimiter in its state.

## Rejected options

- **An optional `;` in each place.** The generator does not finish.
- **A grammar rule for `INTO` at the end of a query.** The parse table is too
  large.
- **A separate T-SQL grammar.** A `.sql` file does not name its dialect, and two
  grammars double the maintenance work.
- **A text pass that adds semicolons before the parse.** Byte offsets must match
  the source file.

## Results

- Generation takes about 6 minutes and 12.3 GB.
- `parser.c` is 75 MB with 43,825 states. The previous version was 61 MB.
- A local set of 381 SQL files has 0 parse diagnostics. It had 1,137 with release
  3.16.0, and 673 with grammar `0.4.2-julie.2`.

## Consequences

- A new statement needs its first word in `starts_statement` in `scanner.c`, or
  it needs a `;` before it.
- An alias with the name `fetch`, `set` or `use` needs quotes or `AS`, unless a
  `,`, `)` or `;` follows directly.
- A generated table with more than 65,535 entries can still compile. Read the
  action count after each generation.
- A file with thousands of unclosed block comments takes about one second. The
  previous version needed 0.04 seconds.
- Tree-sitter can insert the hidden token during error recovery. No visible node
  shows it, so the SQL extractor reports it as a parse diagnostic.
