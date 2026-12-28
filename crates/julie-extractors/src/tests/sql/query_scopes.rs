//! The table behind each column, and the tables each query names.

use super::dialect_facts::{extract, facts, names, pending_targets, signature, type_usages};
use crate::ExtractionResults;
use crate::base::IdentifierKind;
use std::time::{Duration, Instant};

pub(super) fn columns(results: &ExtractionResults) -> Vec<(&str, Option<&str>)> {
    let mut identifiers: Vec<_> = results
        .identifiers
        .iter()
        .filter(|identifier| identifier.kind == IdentifierKind::MemberAccess)
        .collect();
    identifiers.sort_by_key(|identifier| identifier.start_byte);
    identifiers
        .iter()
        .map(|identifier| {
            (
                identifier.name.as_str(),
                identifier.receiver_type.as_deref(),
            )
        })
        .collect()
}

pub(super) fn variables(results: &ExtractionResults) -> Vec<&str> {
    results
        .identifiers
        .iter()
        .filter(|identifier| identifier.kind == IdentifierKind::VariableRef)
        .map(|identifier| identifier.name.as_str())
        .collect()
}

#[test]
fn an_output_target_is_a_table_with_its_own_columns() {
    let results = extract(
        "CREATE PROCEDURE dbo.p AS\nINSERT INTO dbo.A (x) OUTPUT inserted.Id, 'n' INTO dbo.Audit (Id, Act) VALUES (1)",
    );
    assert_eq!(type_usages(&results), ["A", "Audit"]);
    assert_eq!(pending_targets(&results), ["dbo.A", "dbo.Audit"]);
    assert_eq!(
        columns(&results),
        [
            ("x", Some("A")),
            ("Id", None),
            ("Id", Some("Audit")),
            ("Act", Some("Audit")),
        ]
    );

    let results = extract(
        "MERGE dbo.T AS t USING dbo.S AS s ON t.Id = s.Id WHEN MATCHED THEN DELETE OUTPUT deleted.Id INTO @Out (OId);",
    );
    assert_eq!(columns(&results).last(), Some(&("OId", None)));

    for source in [
        "CREATE PROCEDURE dbo.p AS UPDATE dbo.A SET x = 1 OUTPUT inserted.x INTO dbo.Audit",
        "CREATE PROCEDURE dbo.p AS DELETE FROM dbo.A OUTPUT deleted.x INTO dbo.Audit",
    ] {
        assert_eq!(pending_targets(&extract(source)), ["dbo.A", "dbo.Audit"]);
    }
}

#[test]
fn select_into_creates_a_table_unless_the_name_is_a_variable() {
    let results = extract(
        "CREATE PROCEDURE dbo.p AS\nBEGIN\n  SELECT * INTO #t FROM dbo.Customer\n  SELECT Id INTO dbo.Backup1 FROM dbo.Customer\nEND",
    );
    assert_eq!(
        type_usages(&results),
        ["#t", "Customer", "Backup1", "Customer"]
    );
    assert_eq!(
        pending_targets(&results),
        ["#t", "dbo.Customer", "dbo.Backup1", "dbo.Customer"]
    );
    assert_eq!(columns(&results), [("Id", Some("Customer"))]);

    let results = extract(
        "CREATE PROCEDURE p() BEGIN DECLARE total INT; SELECT COUNT(*) INTO total FROM orders; END;",
    );
    assert_eq!(variables(&results), ["total"]);
    assert_eq!(pending_targets(&results), ["COUNT", "orders"]);

    let results = extract(
        "CREATE FUNCTION f() RETURNS int LANGUAGE plpgsql AS $$ BEGIN SELECT id INTO found_id FROM orders; RETURN 1; END; $$;",
    );
    assert_eq!(pending_targets(&results), ["orders"]);
    assert_eq!(
        columns(&results),
        [("id", Some("orders")), ("found_id", None)]
    );
}

#[test]
fn a_merge_alias_can_follow_a_table_hint() {
    let results = extract(
        "MERGE dbo.T WITH (HOLDLOCK) AS tgt USING dbo.S AS src ON tgt.Id = src.Id WHEN MATCHED THEN UPDATE SET tgt.V = src.V WHEN NOT MATCHED THEN INSERT (V) VALUES (src.V);",
    );
    assert_eq!(
        columns(&results),
        [
            ("Id", Some("T")),
            ("Id", Some("S")),
            ("V", Some("T")),
            ("V", Some("S")),
            ("V", Some("T")),
            ("V", Some("S")),
        ]
    );
}

#[test]
fn a_linked_server_stays_in_the_target_name() {
    let results = extract("CREATE PROCEDURE dbo.p AS\nEXEC Srv.Db.dbo.usp_X");
    assert_eq!(pending_targets(&results), ["Srv.Db.dbo.usp_X"]);
    assert_eq!(
        results.structured_pending_relationships[0]
            .target
            .namespace_path,
        ["Srv", "Db", "dbo"]
    );
}

#[test]
fn joins_in_parentheses_keep_their_tables() {
    let results = extract(
        "CREATE VIEW v AS SELECT c.id FROM (public.customers c LEFT JOIN public.orders o ON ((o.customer_id = c.id)));",
    );
    assert_eq!(
        columns(&results),
        [
            ("id", Some("customers")),
            ("customer_id", Some("orders")),
            ("id", Some("customers")),
        ]
    );
    assert_eq!(facts(&results, "sql.select_query.v1", "source_count"), [2]);
    assert_eq!(facts(&results, "sql.join.v1", "left_table"), ["customers"]);

    let results = extract(
        "SELECT 1 FROM (users u INNER JOIN orders o ON u.a = o.b) INNER JOIN items i ON i.c = o.c;",
    );
    assert_eq!(facts(&results, "sql.select_query.v1", "source_count"), [3]);
    assert_eq!(
        facts(&results, "sql.join.v1", "left_table"),
        ["users", "orders"]
    );
    assert_eq!(
        facts(&results, "sql.join.v1", "right_table"),
        ["orders", "items"]
    );

    let results = extract(
        "SELECT 1 FROM orders o LEFT JOIN (customers c INNER JOIN regions r ON r.id = c.region) ON o.cid = c.id;",
    );
    assert_eq!(facts(&results, "sql.select_query.v1", "source_count"), [3]);
    assert_eq!(
        facts(&results, "sql.join.v1", "left_table"),
        ["orders", "customers"]
    );
    assert_eq!(
        facts(&results, "sql.join.v1", "right_table"),
        ["customers", "regions"]
    );
}

#[test]
fn names_outside_a_query_have_no_table() {
    let results = extract(
        "CREATE FUNCTION f() RETURNS int LANGUAGE plpgsql AS $$\nDECLARE cur CURSOR FOR SELECT * FROM ledger;\nBEGIN\n  PERFORM 1 FROM orders WHERE total > 1;\n  IF NOT FOUND THEN RETURN 0; END IF;\n  RAISE NOTICE '%', SQLERRM;\n  INSERT INTO log (op) VALUES (TG_OP);\n  RETURN 1;\nEND;\n$$;",
    );
    assert_eq!(
        columns(&results),
        [
            ("total", Some("orders")),
            ("FOUND", None),
            ("SQLERRM", None),
            ("op", Some("log")),
            ("TG_OP", None),
        ]
    );
}

#[test]
fn each_returned_query_reads_its_own_table() {
    let results = extract(
        "CREATE FUNCTION f() RETURNS SETOF int LANGUAGE plpgsql AS $$\nBEGIN\n  RETURN QUERY SELECT id FROM orders WHERE total > 1;\n  RETURN QUERY SELECT cid FROM customers;\nEND;\n$$;",
    );
    assert_eq!(
        columns(&results),
        [
            ("id", Some("orders")),
            ("total", Some("orders")),
            ("cid", Some("customers")),
        ]
    );
    assert_eq!(
        facts(&results, "sql.select_query.v1", "source_count"),
        [1, 1]
    );
}

#[test]
fn each_side_of_a_union_reads_its_own_table() {
    let results = extract("SELECT a FROM x UNION SELECT b FROM y WHERE c = 1 ORDER BY a;");
    assert_eq!(
        columns(&results),
        [
            ("a", Some("x")),
            ("b", Some("y")),
            ("c", Some("y")),
            ("a", None),
        ]
    );
}

#[test]
fn a_written_alias_is_not_a_second_table() {
    let results = extract("UPDATE o SET status = 'x' FROM dbo.orders o WHERE id = 1;");
    assert_eq!(
        columns(&results),
        [("status", Some("orders")), ("id", Some("orders"))]
    );
    assert_eq!(type_usages(&results), ["orders"]);

    let results =
        extract("UPDATE o SET status = c.name FROM dbo.orders o JOIN customers c ON c.id = o.cid;");
    assert_eq!(columns(&results)[0], ("status", Some("orders")));
    assert_eq!(columns(&results)[1], ("name", Some("customers")));

    let results = extract("DELETE dbo.orders WHERE id = 1;");
    assert_eq!(columns(&results), [("id", Some("orders"))]);
    assert_eq!(type_usages(&results), ["orders"]);
}

#[test]
fn index_columns_are_named_without_their_sort_order() {
    let results = extract(
        "CREATE TABLE dbo.t (a int, b int)\nGO\nCREATE INDEX ix ON dbo.t ([a] ASC, b DESC)",
    );
    assert_eq!(columns(&results), [("a", Some("t")), ("b", Some("t"))]);

    let results = extract("CREATE INDEX i ON t (lower(name), \"q\" DESC);");
    assert_eq!(columns(&results), [("name", Some("t")), ("q", Some("t"))]);
}

#[test]
fn an_assigned_alias_is_a_column_of_the_view() {
    let results = extract(
        "CREATE VIEW dbo.v AS SELECT Total = SUM(q), COUNT(*) cnt, a AS 'long name' FROM dbo.T WHERE iif(a = 1, 1, 0) = 1",
    );
    assert_eq!(names(&results), ["v", "Total", "cnt", "long name"]);
    assert_eq!(signature(&results, "Total"), "SUM() AS Total");
    assert_eq!(
        columns(&results),
        [("q", Some("T")), ("a", Some("T")), ("a", Some("T"))]
    );

    let results = extract("CREATE VIEW v AS SELECT a = b FROM t;");
    assert_eq!(names(&results), ["v"]);
    assert_eq!(columns(&results), [("a", Some("t")), ("b", Some("t"))]);
}

#[test]
fn view_sources_leave_out_query_names() {
    let sources = |source: &str| {
        facts(&extract(source), "sql.view_definition.v1", "source_tables")[0].clone()
    };
    assert_eq!(
        sources(
            "CREATE VIEW dbo.v AS WITH x AS (SELECT Id FROM dbo.A), y AS (SELECT Id FROM x JOIN dbo.B ON 1 = 1) SELECT Id FROM x JOIN y ON 1 = 1"
        ),
        serde_json::json!(["A", "B"])
    );
    assert_eq!(
        sources("CREATE VIEW v AS WITH orders AS (SELECT * FROM orders) SELECT * FROM orders;"),
        serde_json::json!(["orders"])
    );
    assert_eq!(
        sources(
            "CREATE VIEW v AS WITH RECURSIVE t AS (SELECT 1 FROM a UNION ALL SELECT 1 FROM t) SELECT * FROM t;"
        ),
        serde_json::json!(["a"])
    );
}

#[test]
fn a_cte_keeps_its_own_name_before_a_column_list() {
    let results = extract(
        "WITH RECURSIVE tree(id, depth) AS (SELECT id, 0 FROM folders UNION ALL SELECT f.id, depth + 1 FROM folders f JOIN tree ON f.parent = tree.id) SELECT * FROM tree;",
    );
    assert_eq!(facts(&results, "sql.cte.v1", "cte_name"), ["tree"]);
    assert_eq!(facts(&results, "sql.cte.v1", "recursive"), [true]);

    let results = extract("WITH a AS (SELECT 'RECURSIVE') SELECT * FROM a;");
    assert_eq!(facts(&results, "sql.cte.v1", "recursive"), [false]);
}

#[test]
fn triggers_declare_variables() {
    let results = extract(
        "CREATE TRIGGER a AFTER INSERT ON orders FOR EACH ROW\nBEGIN\n  DECLARE cnt INT DEFAULT 0;\n  SELECT COUNT(*) INTO cnt FROM orders;\n  IF cnt > 10 THEN SET cnt = 1; END IF;\nEND;",
    );
    assert_eq!(names(&results), ["a", "cnt"]);
    assert_eq!(signature(&results, "cnt"), "DECLARE cnt INT");
    assert_eq!(variables(&results), ["cnt", "cnt", "cnt"]);
}

#[test]
fn a_trigger_switch_names_its_table() {
    let results = extract(
        "CREATE PROCEDURE dbo.p AS\nBEGIN\n  DISABLE TRIGGER tr ON dbo.Orders;\n  ENABLE TRIGGER tr ON dbo.Orders;\nEND",
    );
    assert_eq!(pending_targets(&results), ["dbo.Orders", "dbo.Orders"]);
}

#[test]
fn set_operations_and_catch_blocks_are_decisions() {
    let decisions = |source: &str, name: &str| {
        let results = extract(source);
        let symbol = results
            .symbols
            .iter()
            .find(|symbol| symbol.name == name)
            .expect("symbol");
        results
            .complexity_metrics
            .iter()
            .find(|metric| metric.symbol_id.as_ref() == Some(&symbol.id))
            .expect("metric")
            .decision_count
    };
    assert_eq!(
        decisions(
            "CREATE VIEW dbo.v AS SELECT a FROM dbo.A UNION ALL SELECT a FROM dbo.B",
            "v"
        ),
        1
    );
    assert_eq!(
        decisions(
            "CREATE PROCEDURE dbo.p AS SELECT 1 UNION SELECT 2 EXCEPT SELECT 3",
            "p"
        ),
        2
    );
    assert_eq!(
        decisions(
            "CREATE PROCEDURE dbo.p AS BEGIN BEGIN TRY SELECT 1 END TRY BEGIN CATCH THROW; END CATCH END",
            "p"
        ),
        1
    );
}

#[test]
fn long_scripts_extract_in_linear_time() {
    let repeat = |count: usize, part: &dyn Fn(usize) -> String| -> String {
        (0..count).map(part).collect::<String>()
    };
    let scripts = [
        format!(
            "SELECT id FROM t WHERE id = 0{};",
            repeat(400, &|n| format!(" OR id = {n}"))
        ),
        format!(
            "SET @sql = N'x'{}",
            repeat(400, &|n| format!("\n + N'x{n}' + @v"))
        ),
        format!("SELECT id{} FROM t;", repeat(3000, &|n| format!(", c{n}"))),
        format!(
            "CREATE FUNCTION f() RETURNS trigger LANGUAGE plpgsql AS $$\nBEGIN\n{}RETURN NEW;\nEND;\n$$;",
            repeat(1000, &|n| format!(
                "IF NEW.c > {n} THEN NEW.d := {n}; END IF;\n"
            ))
        ),
        format!(
            "COPY public.t (id, name) FROM stdin;\n{}\\.\nCREATE TABLE after1 (id int);",
            repeat(2000, &|n| format!("{n}\tlet us know if it works\n"))
        ),
    ];
    let started = Instant::now();
    std::thread::Builder::new()
        .stack_size(64 * 1024 * 1024)
        .spawn(move || {
            for script in &scripts {
                extract(script);
            }
        })
        .expect("test thread should start")
        .join()
        .expect("extraction should finish");
    assert!(
        started.elapsed() < Duration::from_secs(10),
        "{:?}",
        started.elapsed()
    );
}

#[test]
fn same_line_statement_word_aliases_keep_the_source_table() {
    for alias in ["fetch", "delete"] {
        let results = extract(&format!("SELECT a {alias} FROM t;"));
        assert_eq!(type_usages(&results), ["t"], "{alias}");
        assert_eq!(columns(&results), [("a", Some("t"))], "{alias}");
    }
}

#[test]
fn a_delete_after_a_from_clause_still_starts_a_statement() {
    let results = extract("SELECT a FROM t DELETE FROM u;");
    assert_eq!(columns(&results), [("a", Some("t"))]);
    assert_eq!(
        facts(&results, "sql.delete_statement.v1", "table_name"),
        ["u"]
    );
}

#[test]
fn a_delete_on_the_next_line_still_starts_a_statement() {
    let results = extract("SELECT a\nDELETE FROM t;");
    assert_eq!(columns(&results), [("a", None)]);
    assert_eq!(
        facts(&results, "sql.delete_statement.v1", "table_name"),
        ["t"]
    );
}

#[test]
fn comments_and_strings_do_not_turn_comparisons_into_assigned_aliases() {
    let results = extract(
        "-- dbo.legacy\n/* NVARCHAR */ CREATE VIEW v AS SELECT a = b FROM t WHERE label = 'dbo.item';",
    );
    assert_eq!(names(&results), ["v"]);
    assert_eq!(
        columns(&results),
        [("a", Some("t")), ("b", Some("t")), ("label", Some("t"))]
    );
}
