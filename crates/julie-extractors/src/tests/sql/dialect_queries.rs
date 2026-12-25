//! Rows of the query, script, and assignment forms that one dialect has.

use super::dialect_facts::{extract, facts, names, pending_targets, type_usages};
use super::query_scopes::{columns, variables};
use crate::ExtractionResults;
use serde_json::json;

fn accesses(results: &ExtractionResults) -> Vec<(&str, &str)> {
    let mut identifiers: Vec<_> = results
        .identifiers
        .iter()
        .filter(|identifier| identifier.name.starts_with('@'))
        .collect();
    identifiers.sort_by_key(|identifier| identifier.start_byte);
    identifiers
        .iter()
        .map(|identifier| {
            let access = identifier
                .metadata
                .as_ref()
                .and_then(|metadata| metadata.get("access"))
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default();
            (identifier.name.as_str(), access)
        })
        .collect()
}

#[test]
fn a_delimiter_line_separates_mysql_routines() {
    let results = extract(
        "DELIMITER //\nCREATE PROCEDURE p()\nBEGIN\n  SELECT a FROM t;\nEND//\nCREATE PROCEDURE q() SELECT b FROM u//\nDELIMITER ;\nSELECT c FROM w;\n",
    );
    assert_eq!(names(&results), ["p", "q"]);
    assert_eq!(
        columns(&results),
        [("a", Some("t")), ("b", Some("u")), ("c", Some("w"))]
    );
}

#[test]
fn client_commands_give_no_rows() {
    for source in [
        ":setvar db main\n:r .\\setup.sql\nSELECT a FROM t\nGO\n",
        "\\connect main\n\\set ON_ERROR_STOP on\nSELECT a FROM t;\n",
    ] {
        let results = extract(source);
        assert_eq!(type_usages(&results), ["t"], "{source}");
        assert_eq!(columns(&results), [("a", Some("t"))], "{source}");
    }
}

#[test]
fn a_table_copy_references_its_template() {
    for source in ["CREATE TABLE b LIKE a;", "CREATE TABLE b (LIKE a);"] {
        let results = extract(source);
        assert_eq!(names(&results), ["b"], "{source}");
        assert_eq!(pending_targets(&results), ["a"], "{source}");
    }
}

#[test]
fn a_whole_table_query_reads_its_table() {
    let results = extract("CREATE VIEW v AS TABLE accounts;");
    assert_eq!(pending_targets(&results), ["accounts"]);
    assert_eq!(
        facts(&results, "sql.view_definition.v1", "source_tables"),
        [&json!(["accounts"])]
    );
}

#[test]
fn values_can_start_a_query() {
    let results = extract(
        "WITH RECURSIVE t(n) AS (VALUES (1) UNION ALL SELECT n + 1 FROM t WHERE n < 9) SELECT sum(n) FROM t;",
    );
    assert_eq!(names(&results), ["t"]);
    extract("CREATE VIEW v AS SELECT a FROM t WHERE a IN (VALUES (1), (2));");
    extract("VALUES (1, 'a'), (2, 'b') ORDER BY 1;");
}

#[test]
fn a_loaded_file_names_the_target_table() {
    let results = extract("LOAD DATA INFILE 'x' INTO TABLE orders (a, @b) SET c = @b;");
    assert_eq!(type_usages(&results), ["orders"]);
}

#[test]
fn a_plpgsql_expression_reads_its_own_table() {
    let results = extract(
        "CREATE FUNCTION f() RETURNS int LANGUAGE plpgsql AS $$\nDECLARE n int;\nBEGIN\n  n := count(*) FROM orders o WHERE o.total > 1;\n  RETURN max(price) FROM items WHERE qty > n;\nEND; $$;",
    );
    assert_eq!(
        columns(&results),
        [
            ("total", Some("orders")),
            ("price", Some("items")),
            ("qty", Some("items")),
        ]
    );
    assert_eq!(variables(&results), ["n", "n"]);
}

#[test]
fn history_and_sample_clauses_keep_the_alias() {
    let results = extract(
        "SELECT o.a FROM dbo.Orders FOR SYSTEM_TIME AS OF '2020-01-01' AS o JOIN dbo.Items AS i TABLESAMPLE (5 PERCENT) ON i.b = o.b;",
    );
    assert_eq!(type_usages(&results), ["Orders", "Items"]);
    assert_eq!(
        columns(&results),
        [
            ("a", Some("Orders")),
            ("b", Some("Items")),
            ("b", Some("Orders")),
        ]
    );
}

#[test]
fn a_window_function_can_skip_nulls() {
    let results =
        extract("SELECT LAST_VALUE(q.a) IGNORE NULLS OVER (ORDER BY q.b) FROM dbo.Readings q;");
    assert_eq!(
        columns(&results),
        [("a", Some("Readings")), ("b", Some("Readings"))]
    );
    assert_eq!(
        facts(&results, "sql.window_definition.v1", "function_name"),
        [&json!("LAST_VALUE")]
    );
}

#[test]
fn a_with_clause_after_group_by_can_belong_to_the_view() {
    for source in [
        "CREATE MATERIALIZED VIEW v AS SELECT a FROM t GROUP BY a WITH DATA;",
        "CREATE VIEW v AS SELECT a FROM t GROUP BY a WITH CHECK OPTION;",
        "CREATE VIEW v AS SELECT a FROM t GROUP BY a WITH ROLLUP;",
        "CREATE MATERIALIZED VIEW v AS SELECT a FROM t(1) WITH DATA;",
    ] {
        assert_eq!(names(&extract(source)), ["v"], "{source}");
    }
}

#[test]
fn roles_and_accounts_use_their_written_name() {
    let results = extract("CREATE USER 'app'@'localhost' IDENTIFIED BY 'x'; CREATE ROLE \"ops\";");
    assert_eq!(
        facts(&results, "sql.role_definition.v1", "role_name"),
        [&json!("app"), &json!("ops")]
    );
}

#[test]
fn permission_columns_are_not_query_columns() {
    let results =
        extract("GRANT SELECT (a, b) ON t TO r; GRANT SELECT ON dbo.t (a) TO r; SELECT c FROM u;");
    assert_eq!(columns(&results), [("c", Some("u"))]);
}

#[test]
fn each_assignment_form_writes_its_variable() {
    let results = extract(
        "SET @a := 1; SET @b += 1; SET @c = 1; SELECT @d := @d + 1, @e = f.x, @g += 1 FROM f WHERE @h = 1;",
    );
    assert_eq!(
        accesses(&results),
        [
            ("@a", "write"),
            ("@b", "read_write"),
            ("@c", "write"),
            ("@d", "write"),
            ("@d", "read"),
            ("@e", "write"),
            ("@g", "read_write"),
            ("@h", "read"),
        ]
    );
}

#[test]
fn target_columns_are_writes() {
    for source in [
        "INSERT INTO t (a) SELECT b FROM u;",
        "MERGE INTO t USING u ON 1 = 1 WHEN NOT MATCHED THEN INSERT (a) VALUES (u.b);",
        "DELETE FROM u OUTPUT deleted.b INTO t (a);",
    ] {
        let results = extract(source);
        let access = |name: &str| {
            results
                .identifiers
                .iter()
                .find(|identifier| identifier.name == name)
                .and_then(|identifier| identifier.metadata.as_ref()?.get("access"))
        };
        assert_eq!(access("a"), Some(&json!("write")), "{source}");
        assert_eq!(access("b"), Some(&json!("read")), "{source}");
    }
}
