//! Symbols, types, references, and structural facts of dialect-specific SQL.

use crate::ExtractionResults;
use crate::base::IdentifierKind;
use serde_json::Value;
use std::path::Path;

pub(super) fn extract(source: &str) -> ExtractionResults {
    let results = crate::pipeline::extract_canonical("script.sql", source, Path::new("/repo"))
        .expect("canonical SQL extraction should succeed");
    assert!(
        results.parse_diagnostics.is_empty(),
        "{source}\n{:?}",
        results.parse_diagnostics
    );
    results
}

pub(super) fn signature<'a>(results: &'a ExtractionResults, name: &str) -> &'a str {
    results
        .symbols
        .iter()
        .find(|symbol| symbol.name == name)
        .unwrap_or_else(|| panic!("missing symbol {name}: {:?}", names(results)))
        .signature
        .as_deref()
        .unwrap_or_default()
}

pub(super) fn names(results: &ExtractionResults) -> Vec<&str> {
    results
        .symbols
        .iter()
        .map(|symbol| symbol.name.as_str())
        .collect()
}

/// The resolved type and the declared text of a symbol.
pub(super) fn type_of<'a>(results: &'a ExtractionResults, name: &str) -> (&'a str, &'a str) {
    let symbol = results
        .symbols
        .iter()
        .find(|symbol| symbol.name == name)
        .unwrap_or_else(|| panic!("missing symbol {name}: {:?}", names(results)));
    let info = results
        .types
        .get(&symbol.id)
        .unwrap_or_else(|| panic!("missing type of {name}"));
    let declared = info
        .metadata
        .as_ref()
        .and_then(|metadata| metadata.get("declared"))
        .and_then(Value::as_str)
        .unwrap_or(&info.resolved_type);
    (&info.resolved_type, declared)
}

pub(super) fn facts<'a>(
    results: &'a ExtractionResults,
    pattern: &str,
    key: &str,
) -> Vec<&'a Value> {
    results
        .structural_facts
        .iter()
        .filter(|fact| fact.pattern_id == pattern)
        .map(|fact| {
            fact.metadata
                .as_ref()
                .and_then(|metadata| metadata.get(key))
                .unwrap_or(&Value::Null)
        })
        .collect()
}

pub(super) fn type_usages(results: &ExtractionResults) -> Vec<&str> {
    results
        .identifiers
        .iter()
        .filter(|identifier| identifier.kind == IdentifierKind::TypeUsage)
        .map(|identifier| identifier.name.as_str())
        .collect()
}

pub(super) fn pending_targets(results: &ExtractionResults) -> Vec<&str> {
    results
        .structured_pending_relationships
        .iter()
        .map(|pending| pending.target.display_name.as_str())
        .collect()
}

#[test]
fn named_column_constraints_keep_their_meaning() {
    let results = extract(
        "CREATE TABLE a (b int CONSTRAINT nn NOT NULL, c int CONSTRAINT fk REFERENCES dbo.z (id) ON DELETE SET NULL ON UPDATE SET DEFAULT, d int CONSTRAINT df DEFAULT 5, e int DEFAULT /* five */ 5, f int CHECK (f IS NOT NULL));",
    );
    assert_eq!(signature(&results, "b"), "int NOT NULL");
    assert_eq!(signature(&results, "c"), "int");
    assert_eq!(signature(&results, "d"), "int DEFAULT 5");
    assert_eq!(signature(&results, "e"), "int DEFAULT 5");
    assert_eq!(
        facts(&results, "sql.column_definition.v1", "nullable"),
        [false, true, true, true, true]
    );
    assert_eq!(
        facts(&results, "sql.column_definition.v1", "has_default"),
        [false, false, true, true, false]
    );
    assert_eq!(
        facts(&results, "sql.foreign_key.v1", "referenced_table"),
        ["z"]
    );
    assert_eq!(
        facts(&results, "sql.foreign_key.v1", "referenced_columns"),
        [&serde_json::json!(["id"])]
    );
}

#[test]
fn a_custom_column_type_is_not_the_referenced_table() {
    let results = extract("CREATE TABLE a (b dbo.order_id REFERENCES dbo.orders (id));");
    assert_eq!(
        facts(&results, "sql.foreign_key.v1", "referenced_table"),
        ["orders"]
    );
}

#[test]
fn alter_table_adds_every_constraint_of_a_list() {
    let results = extract(
        "ALTER TABLE a ADD CONSTRAINT ck CHECK (b1 > 0), CONSTRAINT fk2 FOREIGN KEY (b1) REFERENCES dbo.c (x);",
    );
    assert_eq!(names(&results), ["ck", "fk2"]);
    assert_eq!(
        facts(&results, "sql.foreign_key.v1", "referenced_table"),
        ["c"]
    );
    assert_eq!(
        facts(&results, "sql.constraint.v1", "constraint_name"),
        ["ck", "fk2"]
    );
}

#[test]
fn writes_name_the_table_behind_an_alias() {
    let results = extract(
        "DELETE dbo.B FROM dbo.A JOIN dbo.B ON A.id = B.id WHERE A.x = 1;
DELETE B FROM dbo.A JOIN dbo.B ON A.id = B.id;
DELETE #t FROM b JOIN #t ON #t.id = b.id;
DELETE FROM a FROM t a INNER JOIN u ON u.x = a.x;
DELETE x FROM dbo.Accounts AS [x];
DELETE FROM orders WHERE id IN (SELECT id FROM old);",
    );
    assert_eq!(
        facts(&results, "sql.delete_statement.v1", "table_name"),
        ["B", "B", "#t", "t", "Accounts", "orders"]
    );
    assert_eq!(
        facts(&results, "sql.delete_statement.v1", "has_where"),
        [true, false, false, false, false, true]
    );

    let results = extract(
        "CREATE PROCEDURE p AS
UPDATE x SET a = 1 FROM dbo.Accounts AS x;
UPDATE t SET a = (SELECT 1 WHERE 1 = 1);",
    );
    assert_eq!(
        facts(&results, "sql.update_statement.v1", "table_name"),
        ["Accounts", "t"]
    );
    assert_eq!(
        facts(&results, "sql.update_statement.v1", "has_where"),
        [false, false]
    );
    assert_eq!(pending_targets(&results), ["dbo.Accounts", "t"]);
    assert_eq!(type_usages(&results), ["Accounts", "t"]);
}

#[test]
fn array_sizes_after_a_space_are_not_quoted_names() {
    let results = extract(
        "CREATE TABLE t (a int [3], b text []);
CREATE FUNCTION h() RETURNS int [2] LANGUAGE plpgsql AS $$ DECLARE v int [4]; BEGIN RETURN v; END $$;",
    );
    assert_eq!(type_of(&results, "a"), ("int", "int [3]"));
    assert_eq!(type_of(&results, "b"), ("text", "text []"));
    assert_eq!(type_of(&results, "h"), ("int", "int [2]"));
    assert_eq!(type_of(&results, "v"), ("int", "int [4]"));
}

#[test]
fn row_and_column_type_anchors_use_their_table() {
    let results = extract(
        "CREATE FUNCTION f(e accounts%ROWTYPE) RETURNS int LANGUAGE plpgsql AS $$ DECLARE r billing.invoices%ROWTYPE; c orders.total%TYPE; d c%TYPE; BEGIN RETURN 1; END $$;",
    );
    assert_eq!(type_usages(&results), ["accounts", "invoices", "orders"]);
}

#[test]
fn virtual_table_columns_keep_types_and_facts() {
    let results = extract(
        "CREATE VIRTUAL TABLE docs USING vec0(id INTEGER PRIMARY KEY, embedding float[768] distance_metric=cosine, label VARCHAR(20) NOT NULL);
CREATE VIRTUAL TABLE pages USING fts5(title, body UNINDEXED, tokenize = 'porter');
CREATE VIRTUAL TABLE empty USING m();",
    );
    assert_eq!(
        names(&results),
        [
            "docs",
            "id",
            "embedding",
            "label",
            "pages",
            "title",
            "body",
            "empty"
        ]
    );
    assert_eq!(type_of(&results, "id"), ("INTEGER", "INTEGER"));
    assert_eq!(type_of(&results, "embedding"), ("float", "float[768]"));
    assert_eq!(type_of(&results, "label"), ("VARCHAR", "VARCHAR(20)"));
    assert_eq!(signature(&results, "label"), "label VARCHAR(20) NOT NULL");
    let body = results.symbols.iter().find(|s| s.name == "body").unwrap();
    assert!(!results.types.contains_key(&body.id));
    assert_eq!(
        facts(&results, "sql.table_definition.v1", "column_count"),
        [3, 2, 0]
    );
    assert_eq!(
        facts(&results, "sql.column_definition.v1", "type_name"),
        [
            &Value::from("INTEGER"),
            &Value::from("float[768]"),
            &Value::from("VARCHAR(20)"),
            &Value::Null,
            &Value::Null
        ]
    );
    assert_eq!(
        facts(&results, "sql.column_definition.v1", "nullable"),
        [false, true, false, true, true]
    );
}

#[test]
fn function_options_do_not_hide_the_return_type() {
    let results = extract(
        "CREATE FUNCTION a2(@x int) RETURNS int WITH SCHEMABINDING, RETURNS NULL ON NULL INPUT AS BEGIN RETURN 1 END
GO
CREATE FUNCTION a3(@x int) RETURNS int WITH RETURNS NULL ON NULL INPUT AS BEGIN RETURN 1 END
GO
CREATE FUNCTION a4(@a int) RETURNS @r TABLE (x int) AS BEGIN RETURN END;",
    );
    assert_eq!(type_of(&results, "a2"), ("int", "int"));
    assert_eq!(type_of(&results, "a3"), ("int", "int"));
    assert_eq!(type_of(&results, "a4"), ("TABLE", "@r TABLE (x int)"));
    assert!(signature(&results, "a2").starts_with("CREATE FUNCTION a2(@x int) RETURNS int"));
}

#[test]
fn column_types_keep_fields_and_sizes_in_every_row() {
    let results = extract(
        "CREATE TABLE [dbo].[s] (g interval day to second(3), v varchar(max) NOT NULL, [code] [varchar](32), p geometry(Point,4326), tags text[] DEFAULT '{}'::text[]);",
    );
    assert_eq!(
        type_of(&results, "g"),
        ("interval", "interval day to second(3)")
    );
    assert_eq!(type_of(&results, "v"), ("varchar", "varchar(max)"));
    assert_eq!(signature(&results, "v"), "varchar(max) NOT NULL");
    assert_eq!(
        facts(&results, "sql.column_definition.v1", "type_name"),
        [
            "interval day to second(3)",
            "varchar(max)",
            "[varchar](32)",
            "geometry(Point,4326)",
            "text[]"
        ]
    );
}

#[test]
fn routine_declarations_name_real_variables() {
    let results = extract(
        "CREATE FUNCTION f(int) RETURNS int LANGUAGE plpgsql AS $$ DECLARE z CONSTANT int := 1; y ALIAS FOR $1; k CURSOR FOR SELECT 1; BEGIN RETURN z; END $$;",
    );
    assert_eq!(signature(&results, "z"), "DECLARE z CONSTANT int");
    assert_eq!(type_of(&results, "z"), ("int", "int"));
    assert_eq!(signature(&results, "y"), "DECLARE y ALIAS FOR $1");
    assert_eq!(signature(&results, "k"), "DECLARE k CURSOR");

    let results = extract(
        "CREATE PROCEDURE p AS
BEGIN
DECLARE c CURSOR FOR SELECT id FROM t;
DECLARE @d CURSOR;
OPEN c;
FETCH NEXT FROM c;
END",
    );
    assert_eq!(names(&results), ["p", "c", "@d"]);
    assert_eq!(signature(&results, "c"), "DECLARE c CURSOR");
    assert_eq!(type_of(&results, "@d"), ("CURSOR", "CURSOR"));

    let results = extract(
        "CREATE PROCEDURE p()
BEGIN
  DECLARE done INT DEFAULT FALSE;
  DECLARE CONTINUE HANDLER FOR NOT FOUND SET done = TRUE;
  SELECT 1;
END;",
    );
    assert_eq!(names(&results), ["p", "done"]);
}

#[test]
fn execute_as_is_not_a_call() {
    let results =
        extract("CREATE PROCEDURE a3 AS BEGIN EXECUTE AS USER = 'x'; EXECUTE dbo.q; REVERT; END");
    assert_eq!(pending_targets(&results), ["dbo.q"]);
}

#[test]
fn alter_view_is_a_view() {
    let results = extract("ALTER VIEW dbo.v AS SELECT b + 1 AS c FROM t WHERE x = 1;");
    assert_eq!(signature(&results, "v"), "ALTER VIEW v");
    assert_eq!(names(&results), ["v", "c"]);
    assert_eq!(
        facts(&results, "sql.view_definition.v1", "view_name"),
        ["v"]
    );
    assert_eq!(pending_targets(&results), ["t"]);
}

#[test]
fn every_join_form_counts_as_a_source() {
    let results = extract(
        "SELECT 1 FROM a CROSS APPLY f(a.x) c;
SELECT 1 FROM a CROSS JOIN b;
SELECT 1 FROM a LEFT JOIN LATERAL (SELECT 1 FROM z LEFT JOIN y ON true) l ON true;
SELECT 1 FROM a JOIN (SELECT 1 FROM q RIGHT JOIN r ON true) s ON true, d;",
    );
    assert_eq!(
        facts(&results, "sql.select_query.v1", "source_count"),
        [2, 2, 2, 2, 3, 2]
    );
    assert_eq!(
        facts(&results, "sql.join.v1", "join_type"),
        ["cross_apply", "cross", "left", "left", "inner", "right"]
    );
}

#[test]
fn procedure_signatures_show_options_in_any_order() {
    let results = extract(
        "CREATE PROCEDURE f @a int WITH RECOMPILE, EXECUTE AS OWNER AS SELECT 1
GO
CREATE PROCEDURE g @a int WITH EXECUTE AS OWNER, RECOMPILE AS SELECT 1",
    );
    assert_eq!(
        signature(&results, "f"),
        "CREATE PROCEDURE f(@a int) WITH RECOMPILE, EXECUTE AS OWNER"
    );
    assert_eq!(
        signature(&results, "g"),
        "CREATE PROCEDURE g(@a int) WITH EXECUTE AS OWNER, RECOMPILE"
    );
}

#[test]
fn long_else_if_chains_extract_quickly() {
    let mut source = String::from("CREATE PROCEDURE p @a int AS BEGIN\nIF @a = 0 SELECT 0\n");
    for branch in 1..300 {
        source.push_str(&format!("ELSE IF @a = {branch} SELECT {branch}\n"));
    }
    source.push_str("END");
    let started = std::time::Instant::now();
    let selects = std::thread::Builder::new()
        .stack_size(64 * 1024 * 1024)
        .spawn(move || facts(&extract(&source), "sql.select_query.v1", "source_count").len())
        .expect("test thread should start")
        .join()
        .expect("extraction should finish");
    assert_eq!(selects, 300);
    assert!(started.elapsed().as_secs() < 10, "{:?}", started.elapsed());
}

#[test]
fn savepoints_have_their_own_transaction_kind() {
    let results = extract(
        "START TRANSACTION; SAVEPOINT s; ROLLBACK TO s; RELEASE s; COMMIT; SAVE TRAN t; BEGIN IMMEDIATE;",
    );
    assert_eq!(
        facts(&results, "sql.transaction.v1", "transaction_kind"),
        [
            "begin",
            "savepoint",
            "rollback",
            "release_savepoint",
            "commit",
            "savepoint",
            "begin"
        ]
    );
}

#[test]
fn merge_with_a_cte_references_both_tables() {
    let results = extract(
        "CREATE PROCEDURE p AS
WITH c AS (SELECT id FROM src) MERGE dbo.t USING c ON t.id = c.id WHEN MATCHED THEN DELETE;",
    );
    assert_eq!(pending_targets(&results), ["src", "dbo.t"]);
    assert_eq!(
        facts(&results, "sql.merge_statement.v1", "target_table"),
        ["t"]
    );
}

#[test]
fn a_partition_references_its_parent_table() {
    let results = extract(
        "CREATE TABLE app.events_2026 PARTITION OF app.events FOR VALUES FROM (1) TO (2);
CREATE TABLE copy (LIKE app.events INCLUDING ALL);",
    );
    assert_eq!(names(&results), ["events_2026", "copy"]);
    assert_eq!(pending_targets(&results), ["app.events", "app.events"]);
}

#[test]
fn a_domain_keeps_its_declared_type() {
    let results = extract("CREATE DOMAIN app.price AS numeric(9, 2) NOT NULL CHECK (VALUE > 0);");
    assert_eq!(
        signature(&results, "price"),
        "CREATE DOMAIN price AS numeric(9, 2) CHECK (VALUE > 0)"
    );
    assert_eq!(type_of(&results, "price"), ("numeric", "numeric(9, 2)"));
}
