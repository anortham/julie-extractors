# SQL extraction performance

Compared the Linux release binary at `aa585e52` with the same build after
indexing SQL declarations, owners, parameters and catalog comments, sharing
query scopes, seeking to metric spans, and updating the scanner. The generated
parser and its node types stayed unchanged.

## Measurements

Medians in milliseconds from three alternating runs per binary on one CPU,
using a fresh database with `julie-extract scan -j 1 --level full --json`.
Extraction time comes from `profile.languages.sql.extract_duration_ms`.
Elapsed time includes process startup, database creation and writes.
Other builds and tests were running on the machine.

| Input | Extraction before | Extraction after | Elapsed before | Elapsed after |
| --- | ---: | ---: | ---: | ---: |
| 375 procedures | 526 | 273 | 853 | 582 |
| 750 procedures | 1,213 | 557 | 1,692 | 1,027 |
| 1,500 procedures | 3,471 | 980 | 4,000 | 1,449 |
| 400 tables and 4,000 column comments | 369 | 326 | 677 | 702 |
| 800 procedures on one line | 180 | 55 | 533 | 509 |
| 2,500 columns named `delimiter` | 182 | 39 | 455 | 379 |
| 988 corpus inputs and 18 fixtures | 64 | 64 | 603 | 598 |
| 4,000 unclosed block comments | 204 | 192 | 454 | 447 |
| 800 distinct unclosed dollar tags | 241 | 240 | 501 | 501 |

For the first three rows, repeat this block in one file with consecutive
procedure names starting at `proc0`. The largest file was 354,390 bytes.

```sql
CREATE PROCEDURE dbo.proc0 @a int, @b int AS
BEGIN
  SELECT a.x, b.y FROM dbo.orders a JOIN dbo.customers b ON a.id=b.id WHERE a.x=@a;
  UPDATE dbo.orders SET y=@b WHERE id=@a;
  INSERT INTO dbo.history (x,y) VALUES (@a, @b);
END;
GO
```

## Correctness and limits

All 203,194 compared rows across nine databases matched, including diagnostic
spans. The comparison omitted timestamps, revision IDs, revision tracking,
artifact metadata and parser inventory. The SQL scanner version changed from
`0.4.2-julie.5` to `0.4.2-julie.6`.

A separate comparison of 368 boundary cases found 136 changed trees. All
were adjacent module declarations followed by a batch terminator. The earlier
procedure now ends before the next module. None gained or lost a parse error.

Repeated unmatched comment openers and dollar tags can still cause repeated
scans to EOF. A fixed search limit could truncate valid long comments or
bodies. A failed external scan cannot safely establish a file-wide absence
of terminators because Tree-sitter can backtrack and retry earlier positions.
