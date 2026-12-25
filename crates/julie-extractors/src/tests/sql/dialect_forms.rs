//! Rows of the table, index, routine and event forms that one dialect has.

use super::dialect_facts::{
    extract, facts, names, pending_targets, signature, type_of, type_usages,
};
use super::query_scopes::{columns, variables};
use crate::ExtractionResults;
use crate::base::IdentifierKind;
use serde_json::json;

fn accesses(results: &ExtractionResults) -> Vec<(&str, &str)> {
    let mut identifiers: Vec<_> = results
        .identifiers
        .iter()
        .filter_map(|identifier| {
            let access = identifier.metadata.as_ref()?.get("access")?.as_str()?;
            Some((identifier.start_byte, identifier.name.as_str(), access))
        })
        .collect();
    identifiers.sort_unstable();
    identifiers
        .into_iter()
        .map(|(_, name, access)| (name, access))
        .collect()
}

fn calls(results: &ExtractionResults) -> Vec<&str> {
    results
        .identifiers
        .iter()
        .filter(|identifier| identifier.kind == IdentifierKind::Call)
        .map(|identifier| identifier.name.as_str())
        .collect()
}

fn lines(results: &ExtractionResults, name: &str) -> (u32, u32) {
    let symbol = results
        .symbols
        .iter()
        .find(|symbol| symbol.name == name)
        .unwrap_or_else(|| panic!("missing symbol {name}: {:?}", names(results)));
    (symbol.start_line, symbol.end_line)
}

#[test]
fn an_administration_statement_stops_at_the_next_statement() {
    let results = extract(
        "CREATE PROCEDURE dbo.P AS\nBEGIN\n  BACKUP DATABASE Db TO DISK = @f WITH INIT\n  UPDATE dbo.Nxt SET z = 1\n  EXEC dbo.LogErr\nEND\nGO\n",
    );
    assert_eq!(lines(&results, "P"), (1, 6));
    assert_eq!(pending_targets(&results), ["dbo.Nxt", "dbo.LogErr"]);
}

#[test]
fn an_administration_statement_in_a_mysql_routine_stops_at_its_semicolon() {
    let results = extract(
        "DELIMITER $$\nCREATE PROCEDURE p()\nBEGIN\n  PREPARE stmt FROM @s;\n  EXECUTE stmt;\n  DELETE FROM a;\nEND$$\nCREATE PROCEDURE q() BEGIN DELETE FROM b; END$$\nDELIMITER ;\n",
    );
    assert_eq!(names(&results), ["p", "q"]);
    assert_eq!(pending_targets(&results), ["stmt", "a", "b"]);
}

#[test]
fn a_mysql_event_holds_its_statements() {
    let results = extract(
        "DELIMITER $$\nCREATE DEFINER=`r`@`%` EVENT IF NOT EXISTS shop.purge ON SCHEDULE EVERY 1 DAY STARTS '2020-01-01' COMMENT 'do it' DO\nBEGIN\n  DECLARE n INT;\n  DELETE FROM carts;\n  CALL audit();\nEND$$\nDELIMITER ;\nCREATE EVENT tick ON SCHEDULE AT NOW() DO UPDATE clock SET n = 1;\n",
    );
    assert_eq!(names(&results), ["purge", "n", "tick"]);
    assert_eq!(signature(&results, "purge"), "CREATE EVENT purge");
    assert_eq!(pending_targets(&results), ["carts", "audit", "clock"]);
    let purge = &results.symbols[0];
    let body = purge.body_span.expect("an event has a body");
    assert_eq!((body.start_line, body.end_line), (3, 7));
}

#[test]
fn a_mysql_routine_body_can_be_one_control_statement() {
    let results = extract(
        "DELIMITER $$\nCREATE TRIGGER tr AFTER UPDATE ON t FOR EACH ROW\nIF NEW.a <> OLD.a THEN\n  INSERT INTO log1 (a) VALUES (NEW.a);\nEND IF$$\nCREATE PROCEDURE p(v INT)\nCASE v WHEN 1 THEN DELETE FROM u; ELSE DELETE FROM w; END CASE$$\nDELIMITER ;\n",
    );
    assert_eq!(names(&results), ["tr", "p", "v"]);
    assert_eq!(pending_targets(&results), ["t", "log1", "u", "w"]);
    assert_eq!(variables(&results), ["v"]);
}

#[test]
fn a_hash_starts_a_mysql_comment() {
    let results = extract(
        "# it's a note\nCREATE TABLE t (\n  a INT, # the user's id\n  b INT\n);\n#next\nDELIMITER $$\nCREATE PROCEDURE p()\nBEGIN\n  #Routine body goes here...\n  SELECT a FROM t;\nEND$$\nDELIMITER ;\n",
    );
    assert_eq!(names(&results), ["t", "a", "b", "p"]);
    assert_eq!(
        results.symbols[0].doc_comment.as_deref(),
        Some("# it's a note")
    );
}

#[test]
fn a_hash_keeps_its_other_meanings() {
    let results = extract("SELECT 17 # b FROM t; SELECT c FROM #tmp;");
    assert_eq!(type_usages(&results), ["t", "#tmp"]);
    assert_eq!(columns(&results), [("b", Some("t")), ("c", Some("#tmp"))]);
}

#[test]
fn escaped_quotes_stay_in_a_double_quoted_string() {
    let results = extract(
        "SELECT \"a\\\"b; c\" FROM t;\nINSERT INTO u (a) VALUES (\"say \\\"hi\\\" it's\");\nSELECT b FROM \"C:\\dir\\\";\n",
    );
    assert_eq!(type_usages(&results), ["t", "u", "C:\\dir\\"]);
}

#[test]
fn table_options_are_not_columns() {
    for source in [
        "ALTER TABLE t CONVERT TO CHARACTER SET utf8mb4 COLLATE utf8mb4_unicode_ci;",
        "ALTER TABLE t ALGORITHM=INPLACE, LOCK=NONE;",
        "ALTER TABLE t DEFAULT CHARACTER SET utf8mb4;",
        "ALTER TABLE t DISCARD TABLESPACE;",
        "ALTER TABLE t ORDER BY a;",
        "ALTER TABLE t ADD PERIOD FOR SYSTEM_TIME (a, b);",
        "ALTER TABLE t DROP PERIOD FOR SYSTEM_TIME;",
        "ALTER TABLE t RENAME CONSTRAINT a TO b;",
        "ALTER TABLE t RENAME INDEX a TO b;",
        "ALTER TABLE t NOT OF;",
        "ALTER TABLE t REBUILD PARTITION = ALL WITH (DATA_COMPRESSION = PAGE);",
    ] {
        let results = extract(source);
        assert!(names(&results).is_empty(), "{source}");
        assert!(results.structural_facts.is_empty(), "{source}");
        assert!(type_usages(&results).is_empty(), "{source}");
    }
}

#[test]
fn an_altered_table_names_the_other_table() {
    for source in [
        "ALTER TABLE t INHERIT p;",
        "ALTER TABLE t NO INHERIT p;",
        "ALTER TABLE t ATTACH PARTITION p FOR VALUES IN (1);",
        "ALTER TABLE t DETACH PARTITION p;",
        "ALTER TABLE t SWITCH TO p;",
    ] {
        assert_eq!(type_usages(&extract(source)), ["p"], "{source}");
    }
}

#[test]
fn a_column_can_have_the_name_of_an_option() {
    let results = extract(
        "ALTER TABLE t ADD a INT NULL, Enable BIT NULL, Engine VARCHAR(10); CREATE TABLE u (Exclude BIT NOT NULL, KEY date (date), date DATE); ALTER TABLE t DROP COLUMN a, Period;",
    );
    assert_eq!(
        names(&results),
        ["a", "Enable", "Engine", "u", "Exclude", "date", "date"]
    );
}

#[test]
fn several_columns_can_share_one_add() {
    let results = extract("ALTER TABLE t ADD (a INT NOT NULL, b INT);");
    assert_eq!(names(&results), ["a", "b"]);
    assert_eq!(signature(&results, "a"), "INT NOT NULL");
}

#[test]
fn an_index_in_a_table_definition_is_a_constraint() {
    let results = extract(
        "CREATE TABLE t (a int NOT NULL INDEX ix_a NONCLUSTERED, b int, INDEX cci CLUSTERED COLUMNSTORE, INDEX ix_b (b) COMMENT 'x');",
    );
    assert_eq!(
        facts(&results, "sql.constraint.v1", "constraint_name"),
        [&json!("ix_a"), &json!("cci"), &json!("ix_b")]
    );
    assert_eq!(
        facts(&results, "sql.constraint.v1", "column_names"),
        [&json!(["a"]), &json!(null), &json!(["b"])]
    );
    assert_eq!(signature(&results, "ix_a"), "INDEX ix_a");
    assert_eq!(
        facts(&results, "sql.table_definition.v1", "column_count"),
        [&json!(2)]
    );
}

#[test]
fn a_table_can_start_with_a_constraint() {
    let results = extract(
        "CREATE TABLE a (CONSTRAINT x PRIMARY KEY (id), id int); CREATE TABLE b PARTITION OF p (UNIQUE (id)) FOR VALUES IN (1); CREATE TABLE c OF row_type (name WITH OPTIONS DEFAULT 1);",
    );
    assert_eq!(names(&results), ["a", "id", "x", "b", "c", "name"]);
    assert_eq!(
        facts(&results, "sql.constraint.v1", "constraint_type"),
        [&json!("primary_key"), &json!("unique")]
    );
    assert_eq!(signature(&results, "name"), "DEFAULT 1");
}

#[test]
fn a_table_can_copy_a_query_without_as() {
    for source in [
        "CREATE TABLE a SELECT id FROM b;",
        "CREATE OR REPLACE TABLE a AS SELECT id FROM b;",
        "CREATE TEMPORARY TABLE a ENGINE=MEMORY SELECT id FROM b UNION SELECT 1;",
    ] {
        let results = extract(source);
        assert_eq!(names(&results), ["a"], "{source}");
        assert_eq!(pending_targets(&results), ["b"], "{source}");
    }
}

#[test]
fn column_types_keep_their_arguments() {
    let results = extract(
        "CREATE TABLE t (a DATETIME(6) DEFAULT CURRENT_TIMESTAMP(6) ON UPDATE CURRENT_TIMESTAMP(6), b xml(CONTENT dbo.XC), c timestamp DEFAULT current_timestamp(), d varchar(9) COLLATE pg_catalog.\"default\" NOT NULL);",
    );
    assert_eq!(type_of(&results, "a"), ("DATETIME", "DATETIME(6)"));
    assert_eq!(type_of(&results, "b"), ("xml", "xml(CONTENT dbo.XC)"));
    assert_eq!(type_of(&results, "c"), ("timestamp", "timestamp"));
    assert_eq!(
        signature(&results, "a"),
        "DATETIME(6) DEFAULT CURRENT_TIMESTAMP(6)"
    );
    assert_eq!(
        signature(&results, "c"),
        "timestamp DEFAULT current_timestamp()"
    );
    assert_eq!(signature(&results, "d"), "varchar(9) NOT NULL");
    assert!(type_usages(&results).is_empty());
}

#[test]
fn a_parameter_can_have_the_name_of_a_type() {
    let results = extract(
        "CREATE FUNCTION f(name text, date date) RETURNS int LANGUAGE plpgsql AS $$ BEGIN RETURN length(name); END; $$; CREATE FUNCTION g(text) RETURNS int AS 'lib', 'g_impl' LANGUAGE C;",
    );
    assert_eq!(names(&results), ["f", "name", "date", "g"]);
    assert_eq!(variables(&results), ["name"]);
}

#[test]
fn a_write_can_have_modifiers() {
    let results = extract(
        "UPDATE IGNORE a SET x = 1; UPDATE LOW_PRIORITY IGNORE b SET x = 1; DELETE LOW_PRIORITY QUICK IGNORE FROM c WHERE x = 1;",
    );
    assert_eq!(type_usages(&results), ["a", "b", "c"]);
    assert_eq!(
        facts(&results, "sql.update_statement.v1", "table_name"),
        ["a", "b"]
    );
    assert_eq!(
        facts(&results, "sql.delete_statement.v1", "table_name"),
        ["c"]
    );
}

#[test]
fn an_assignment_can_change_a_value_or_a_part_of_it() {
    let results = extract(
        "UPDATE t SET a += 1, b[1] = 2, c = 3; SELECT CASE WHEN d THEN @r := @r + 1 END, (@s := e) FROM u; INSERT INTO v (f[1], g.city) VALUES (1, 2);",
    );
    assert_eq!(
        accesses(&results),
        [
            ("a", "read_write"),
            ("b", "write"),
            ("c", "write"),
            ("d", "read"),
            ("@r", "write"),
            ("@r", "read"),
            ("@s", "write"),
            ("e", "read"),
            ("f", "write"),
            ("g", "write"),
        ]
    );
}

#[test]
fn an_into_clause_writes_its_variables() {
    for statement in [
        "SELECT a INTO x FROM t;",
        "SELECT a FROM t INTO x;",
        "SELECT a FROM t ORDER BY a LIMIT 1 INTO STRICT x;",
        "SELECT INTO x a FROM t;",
        "INSERT INTO t VALUES (1) RETURNING a INTO x;",
        "FETCH c INTO x;",
        "EXECUTE 'q' INTO x;",
        "EXECUTE 'q' USING 1 INTO x;",
        "GET DIAGNOSTICS x = ROW_COUNT;",
        "FOR x IN SELECT a FROM t LOOP NULL; END LOOP;",
    ] {
        let results = extract(&format!(
            "CREATE FUNCTION f() RETURNS int LANGUAGE plpgsql AS $$ DECLARE x int; BEGIN {statement} END; $$;"
        ));
        assert_eq!(variables(&results), ["x"], "{statement}");
        assert!(accesses(&results).contains(&("x", "write")), "{statement}");
    }
}

#[test]
fn a_mysql_query_can_end_with_its_target() {
    let results = extract(
        "CREATE PROCEDURE p() BEGIN DECLARE n INT; SELECT a FROM t WHERE b = 1 INTO n; SELECT c FROM u INTO @m; END; SELECT d FROM w INTO OUTFILE '/x' FIELDS TERMINATED BY ',';",
    );
    assert_eq!(type_usages(&results), ["t", "u", "w"]);
    assert_eq!(variables(&results), ["n", "@m"]);
}

#[test]
fn a_query_can_create_a_kind_of_table() {
    for kind in ["TEMP", "TEMPORARY", "UNLOGGED", "TABLE", "TEMP TABLE"] {
        let results = extract(&format!("SELECT a INTO {kind} copy FROM t;"));
        assert_eq!(type_usages(&results), ["copy", "t"], "{kind}");
        assert_eq!(columns(&results), [("a", Some("t"))], "{kind}");
    }
}

#[test]
fn a_set_operation_can_have_any_kind_of_operand() {
    let results = extract(
        "(SELECT a FROM t) UNION (SELECT b FROM u) ORDER BY a; CREATE VIEW v AS SELECT * FROM c UNION TABLE d; INSERT INTO t (a) (VALUES (1));",
    );
    assert_eq!(type_usages(&results), ["t", "u", "c", "d", "t"]);
    assert_eq!(
        columns(&results),
        [
            ("a", Some("t")),
            ("b", Some("u")),
            ("a", None),
            ("a", Some("t")),
        ]
    );
    assert_eq!(
        facts(&results, "sql.view_definition.v1", "source_tables"),
        [&json!(["c", "d"])]
    );
}

#[test]
fn plpgsql_can_return_the_rows_of_a_write() {
    let results = extract(
        "CREATE FUNCTION f() RETURNS SETOF int LANGUAGE plpgsql AS $$ DECLARE r record; BEGIN RETURN QUERY INSERT INTO a VALUES (1) RETURNING id; FOR r IN DELETE FROM b RETURNING id LOOP NULL; END LOOP; RETURN QUERY VALUES (1); RETURN QUERY TABLE c; END; $$;",
    );
    assert_eq!(pending_targets(&results), ["a", "b", "c"]);
    assert_eq!(
        facts(&results, "sql.delete_statement.v1", "table_name"),
        ["b"]
    );
}

#[test]
fn a_method_can_follow_any_value() {
    let results = extract(
        "CREATE PROCEDURE p AS SELECT CAST(a AS xml).value('.', 'int'), (SELECT b FROM u FOR XML PATH(''), TYPE).value('.', 'int'), dbo.f(a).ToString() FROM t",
    );
    assert_eq!(calls(&results), ["value", "value", "ToString", "f"]);
    assert_eq!(pending_targets(&results), ["u", "dbo.f", "t"]);
}

#[test]
fn an_array_index_and_the_first_words_of_a_function_are_columns() {
    let results = extract(
        "SELECT a[b], c[f(d)], substring(e FROM 1 FOR 2), substring(t.g FROM 1), EXTRACT(year FROM h), ISNULL(leading, 0) FROM t;",
    );
    let found: Vec<_> = columns(&results)
        .into_iter()
        .map(|(name, table)| (name, table == Some("t")))
        .collect();
    assert_eq!(
        found,
        ["a", "b", "c", "d", "e", "g", "h", "leading"].map(|name| (name, true))
    );
}

#[test]
fn a_join_can_have_no_condition_or_a_list_of_tables() {
    let results = extract(
        "SELECT * FROM a JOIN b WHERE a.x = b.x; SELECT * FROM a LEFT JOIN (b, c) ON a.x = b.x; SELECT * FROM a JOIN LATERAL g(a.x) AS h(y int, z text) ON true;",
    );
    assert_eq!(type_usages(&results), ["a", "b", "a", "b", "c", "a"]);
    assert_eq!(
        facts(&results, "sql.select_query.v1", "source_count"),
        [&json!(2), &json!(3), &json!(2)]
    );
}

#[test]
fn a_clause_word_can_be_an_alias() {
    let results = extract(
        "SELECT d.a FROM docs d LEFT JOIN hits indexed ON indexed.b = d.b; SELECT sum(a) against, c xor, e FROM m; SELECT a use, b FROM m;",
    );
    assert_eq!(type_usages(&results), ["docs", "hits", "m", "m"]);
    assert_eq!(
        facts(&results, "sql.select_query.v1", "projection_count"),
        [&json!(1), &json!(3), &json!(2)]
    );
}

#[test]
fn a_client_variable_can_be_a_part_of_a_name() {
    let results = extract(
        "CREATE TABLE dbo.Orders_$(Env) (a int)\nGO\nSELECT a FROM $(Db)_x.dbo.T1\nGO\nSELECT b FROM :schema.users;\n",
    );
    assert_eq!(names(&results), ["Orders_$(Env)", "a"]);
    assert_eq!(type_usages(&results), ["T1", "users"]);
}

#[test]
fn an_index_on_a_document_keeps_its_table() {
    let results = extract(
        "CREATE SELECTIVE XML INDEX sx ON dbo.d (doc) WITH XMLNAMESPACES ('http://x' AS n) FOR (p1 = '/r/a')\nGO\nCREATE SPATIAL INDEX sp ON dbo.d (geo) USING GEOMETRY_GRID WITH (BOUNDING_BOX = (0, 0, 9, 9))\nGO\nCREATE FULLTEXT INDEX ON dbo.d (doc LANGUAGE 1033) KEY INDEX pk ON ft\nGO\n",
    );
    assert_eq!(names(&results), ["sx", "sp"]);
    assert_eq!(type_usages(&results), ["d", "d", "d"]);
}

#[test]
fn a_statement_word_before_a_clause_is_an_alias() {
    for word in [
        "execute", "exec", "update", "insert", "merge", "grant", "revoke", "deny", "truncate",
        "drop", "alter", "commit", "rollback", "declare", "while", "if",
    ] {
        for query in [
            format!("SELECT amount {word} FROM orders"),
            format!("SELECT 1 FROM orders {word} WHERE amount > 1"),
            format!("SELECT 1 FROM orders {word} JOIN orders b ON b.amount = 1"),
        ] {
            let results = extract(&format!("CREATE VIEW report AS {query};"));
            assert!(results.parse_diagnostics.is_empty(), "{query}");
            assert!(
                pending_targets(&results)
                    .iter()
                    .all(|name| *name == "orders"),
                "{query}"
            );
            assert!(!pending_targets(&results).is_empty(), "{query}");
        }
    }
}
