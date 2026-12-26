//! Columns, constraints, and indexes of tables, and other schema objects.

use super::dialect_facts::{extract, facts, names, pending_targets, signature, type_of};
use serde_json::json;

#[test]
fn double_quoted_columns_are_fields_with_types() {
    let results = extract(
        "CREATE TABLE \"User\" (\"id\" SERIAL NOT NULL, \"My Col\" TIMESTAMP(3) NOT NULL, \"team\" int REFERENCES \"Team\"(\"key\"), CONSTRAINT \"User_pkey\" PRIMARY KEY (\"id\"));",
    );
    assert_eq!(
        names(&results),
        ["User", "id", "My Col", "team", "User_pkey"]
    );
    assert_eq!(type_of(&results, "My Col").1, "TIMESTAMP(3)");
    assert_eq!(
        facts(&results, "sql.constraint.v1", "column_names"),
        [&json!(["id"])]
    );

    let results = extract("ALTER TABLE dbo.T ADD \"b\" int NULL");
    assert_eq!(names(&results), ["b"]);
}

#[test]
fn a_named_column_foreign_key_is_an_edge() {
    let results =
        extract("CREATE TABLE dbo.t (a int NOT NULL CONSTRAINT FK_a REFERENCES dbo.u (id))");
    assert_eq!(pending_targets(&results), ["dbo.u"]);
}

#[test]
fn added_constraints_without_a_name_are_facts_only() {
    for (source, kind, columns) in [
        (
            "ALTER TABLE dbo.T ADD UNIQUE NONCLUSTERED ([a] ASC)",
            "unique",
            json!(["a"]),
        ),
        ("ALTER TABLE T ADD UNIQUE (a)", "unique", json!(["a"])),
        ("ALTER TABLE T ADD CHECK (a > 1)", "check", json!(null)),
        (
            "ALTER TABLE T ADD PRIMARY KEY CLUSTERED (a)",
            "primary_key",
            json!(["a"]),
        ),
        (
            "ALTER TABLE T ADD FOREIGN KEY (a) REFERENCES dbo.U (a)",
            "foreign_key",
            json!(["a"]),
        ),
    ] {
        let results = extract(source);
        assert!(names(&results).is_empty(), "{source}");
        assert_eq!(
            facts(&results, "sql.constraint.v1", "constraint_type"),
            [kind],
            "{source}"
        );
        assert_eq!(
            facts(&results, "sql.constraint.v1", "column_names"),
            [&columns],
            "{source}"
        );
        assert_eq!(
            facts(&results, "sql.constraint.v1", "table_name"),
            ["T"],
            "{source}"
        );
        assert!(
            facts(&results, "sql.column_definition.v1", "column_name").is_empty(),
            "{source}"
        );
    }
}

#[test]
fn added_indexes_keep_their_name() {
    for (source, name, kind, expected) in [
        (
            "ALTER TABLE orders ADD INDEX idx_note (note);",
            "idx_note",
            "index",
            "ALTER TABLE orders ADD INDEX idx_note (note)",
        ),
        (
            "ALTER TABLE orders ADD KEY k (note);",
            "k",
            "index",
            "ALTER TABLE orders ADD KEY k (note)",
        ),
        (
            "ALTER TABLE orders ADD UNIQUE INDEX uq (note);",
            "uq",
            "unique",
            "ALTER TABLE orders ADD UNIQUE INDEX uq (note)",
        ),
    ] {
        let results = extract(source);
        assert_eq!(names(&results), [name]);
        assert_eq!(signature(&results, name), expected);
        assert_eq!(
            facts(&results, "sql.constraint.v1", "constraint_type"),
            [kind]
        );
        assert_eq!(
            facts(&results, "sql.constraint.v1", "constraint_name"),
            [name]
        );
    }
}

#[test]
fn an_added_default_is_a_constraint_of_its_column() {
    let results = extract(
        "CREATE TABLE dbo.t (a int)\nGO\nALTER TABLE dbo.t ADD CONSTRAINT DF_a DEFAULT ((0)) FOR [a]",
    );
    assert_eq!(names(&results), ["t", "a", "DF_a"]);
    assert_eq!(
        signature(&results, "DF_a"),
        "ALTER TABLE dbo.t ADD CONSTRAINT DF_a DEFAULT ((0)) FOR [a]"
    );
    assert_eq!(
        facts(&results, "sql.constraint.v1", "constraint_type"),
        ["default"]
    );
    assert_eq!(
        facts(&results, "sql.constraint.v1", "column_names"),
        [&json!(["a"])]
    );
}

#[test]
fn a_mysql_key_is_an_index() {
    let results = extract(
        "CREATE TABLE a (id int NOT NULL, b text, PRIMARY KEY (id), KEY k1 (id), FULLTEXT KEY ft (b), UNIQUE KEY uq (id));",
    );
    assert_eq!(names(&results), ["a", "id", "b", "k1", "ft", "uq"]);
    assert_eq!(signature(&results, "k1"), "INDEX k1");
    assert_eq!(
        facts(&results, "sql.constraint.v1", "constraint_type"),
        ["primary_key", "index", "index", "unique"]
    );
}

#[test]
fn a_column_can_follow_a_constraint() {
    let results =
        extract("CREATE TABLE a (id int, CONSTRAINT pk PRIMARY KEY (id), late varchar(10) NULL);");
    assert_eq!(names(&results), ["a", "id", "late", "pk"]);
    assert_eq!(
        facts(&results, "sql.table_definition.v1", "column_count"),
        [2]
    );
    assert_eq!(
        facts(&results, "sql.column_definition.v1", "table_name"),
        ["a", "a"]
    );
}

#[test]
fn an_identity_by_default_is_not_a_default_value() {
    let results =
        extract("CREATE TABLE t (id int GENERATED BY DEFAULT AS IDENTITY PRIMARY KEY, name text);");
    assert_eq!(signature(&results, "id"), "int PRIMARY KEY");
}

#[test]
fn nested_default_parentheses_are_preserved() {
    let results = extract("CREATE TABLE t (a int DEFAULT ((0)));");
    assert_eq!(signature(&results, "a"), "int DEFAULT ((0))");
}

#[test]
fn braces_in_a_default_do_not_change_the_table_body() {
    let source = "CREATE TABLE c (\n    id bigint,\n    tags text[] DEFAULT '{}',\n    s jsonb DEFAULT '{}'\n);";
    let results = extract(source);
    let body = results.symbols[0].body_span.expect("table body");
    assert_eq!(
        &source[body.start_byte as usize..body.end_byte as usize],
        &source["CREATE TABLE c ".len()..source.len() - 1]
    );
}

#[test]
fn renamed_and_owned_views_are_not_new_views() {
    let results = extract(
        "CREATE VIEW public.co AS SELECT 1 AS a FROM t;\nALTER VIEW public.co OWNER TO app;\nALTER VIEW public.co RENAME TO cp;\nALTER MATERIALIZED VIEW mv OWNER TO app;",
    );
    assert_eq!(names(&results), ["co", "a"]);
    assert_eq!(
        facts(&results, "sql.view_definition.v1", "view_name"),
        ["co"]
    );
}

#[test]
fn schemas_use_their_written_name() {
    for (source, name) in [
        ("CREATE SCHEMA IF NOT EXISTS billing;", "billing"),
        ("create schema \"Sales Data\";", "Sales Data"),
        ("CREATE SCHEMA AUTHORIZATION app;", "app"),
        ("CREATE SCHEMA [hr] AUTHORIZATION dbo;", "hr"),
    ] {
        assert_eq!(names(&extract(source)), [name]);
    }
}

#[test]
fn a_shared_declaration_types_every_variable() {
    let results = extract("CREATE PROCEDURE p() BEGIN DECLARE v_id, v_n INT; SET v_id = 1; END;");
    assert_eq!(names(&results), ["p", "v_id", "v_n"]);
    assert_eq!(signature(&results, "v_id"), "DECLARE v_id INT");
    assert_eq!(type_of(&results, "v_id").0, "INT");
    assert_eq!(type_of(&results, "v_n").0, "INT");
}

#[test]
fn a_database_trigger_has_no_table() {
    let results = extract(
        "CREATE TRIGGER guard ON DATABASE FOR DROP_TABLE, ALTER_TABLE AS BEGIN EXEC dbo.log_change END",
    );
    assert_eq!(
        signature(&results, "guard"),
        "CREATE TRIGGER guard AFTER DROP_TABLE, ALTER_TABLE ON DATABASE"
    );
    assert_eq!(
        facts(&results, "sql.trigger_definition.v1", "target_table"),
        [&json!(null)]
    );
    assert_eq!(
        facts(&results, "sql.trigger_definition.v1", "events"),
        [&json!(["drop_table", "alter_table"])]
    );
}

#[test]
fn an_aggregate_is_a_function() {
    let results = extract(
        "CREATE AGGREGATE public.first(anyelement) (\n    SFUNC = public.first_agg,\n    STYPE = anyelement\n);",
    );
    assert_eq!(names(&results), ["first"]);
    assert_eq!(
        signature(&results, "first"),
        "CREATE AGGREGATE first(anyelement)"
    );
}

#[test]
fn an_exclusion_constraint_names_its_columns() {
    let results = extract(
        "ALTER TABLE ONLY public.t ADD CONSTRAINT x EXCLUDE USING gist (room WITH =, during WITH &&);",
    );
    assert_eq!(names(&results), ["x"]);
    assert_eq!(
        facts(&results, "sql.constraint.v1", "constraint_type"),
        ["exclusion"]
    );
    assert_eq!(
        facts(&results, "sql.constraint.v1", "column_names"),
        [&json!(["room", "during"])]
    );
}
