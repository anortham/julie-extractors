# Share SQL parse actions for punctuation and type modifiers

Date: 2026-12-26
Status: Accepted

## Decision

Tree-sitter uses 16-bit action indices. The last index reached 65,128 of
65,535. The generated parser can compile even when an index overflows.

Use hidden rules for parentheses, dots and numeric type arguments. The
parser can then share the action that consumes a token across many contexts.
An alias to the same spelling keeps Tree-sitter 0.26.11 from eliminating
the shared rule. Standalone `ZEROFILL` uses the same technique. Keep the
literal tokens in `identity_clause`, `_collation` and `UNSIGNED ZEROFILL`.
If every use is aliased, the generator can promote the alias to a default
and undo the savings.

Keep commas local. Sharing them broke bracketed identifiers in argument
lists and projections. A scanner token after `::type` also misread aliases.

## Cost and verification

The last action index fell to 51,331, leaving 14,204 available. The SQL test
checks both the 16-bit limit and this reviewed maximum. Before raising the
maximum, compare trees and extracted rows and record the cost here.
State IDs also use 16 bits. The same test checks the reviewed state count
of 47,536 and the 15,058 large states. Each large state adds a dense row of
1,421 two-byte entries. On Linux, the compiled parser object grew from
42.68 MB to 46.40 MB. Measure memory and parse time on large scripts before
sharing more punctuation rules.

The generated C file grew from 75,831,164 to 81,946,606 bytes because the
parser now uses more states. The scanner, runtime and node schema are unchanged.

Compared with `d95d3120`, all 988 grammar cases and 395 local SQL files had
identical trees, including fields, anonymous tokens and byte ranges.
The CLI produced identical rows across 19 compared tables for those files,
excluding timestamps and revision IDs. The comparison excluded artifact
metadata, parser inventory and revision tracking.

Across 10,436 additional generated inputs, every error-free tree matched
and every malformed input that had a parse error still had one. Recovery
trees changed on 141 inputs with errors. Diagnostic spans can move.
