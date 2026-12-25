use std::collections::BTreeSet;
use std::path::Path;

use crate::base::StructuralFact;
use crate::tests::helpers::{facts_with_pattern, metadata_str};

fn extract(source: &str) -> crate::ExtractionResults {
    crate::pipeline::extract_canonical("source.sql", source, Path::new("/repo"))
        .expect("canonical SQL extraction should succeed")
}

fn metadata_u64(fact: &StructuralFact, key: &str) -> Option<u64> {
    fact.metadata
        .as_ref()
        .and_then(|metadata| metadata.get(key))
        .and_then(|value| value.as_u64())
}

fn metadata_bool(fact: &StructuralFact, key: &str) -> Option<bool> {
    fact.metadata
        .as_ref()
        .and_then(|metadata| metadata.get(key))
        .and_then(|value| value.as_bool())
}

fn metadata_string_array(fact: &StructuralFact, key: &str) -> Option<Vec<String>> {
    fact.metadata.as_ref().and_then(|metadata| {
        metadata.get(key).and_then(|value| {
            value.as_array().map(|items| {
                items
                    .iter()
                    .filter_map(|item| item.as_str().map(str::to_string))
                    .collect()
            })
        })
    })
}

const FIXTURE_SOURCE: &str =
    include_str!("../../../../../fixtures/extraction/sql/basic/source.sql");

#[test]
fn sql_emits_expected_structural_fact_patterns() {
    let results = extract(FIXTURE_SOURCE);
    let pattern_ids = results
        .structural_facts
        .iter()
        .map(|fact| fact.pattern_id.as_str())
        .collect::<BTreeSet<_>>();

    for pattern_id in [
        "sql.table_definition.v1",
        "sql.column_definition.v1",
        "sql.constraint.v1",
        "sql.foreign_key.v1",
        "sql.view_definition.v1",
        "sql.trigger_definition.v1",
        "sql.index_definition.v1",
        "sql.select_query.v1",
        "sql.cte.v1",
        "sql.join.v1",
        "sql.transaction.v1",
        "sql.update_statement.v1",
    ] {
        assert!(
            pattern_ids.contains(pattern_id),
            "expected pattern `{pattern_id}` to be emitted"
        );
    }
}

#[test]
fn sql_table_column_and_foreign_key_metadata_are_correct() {
    let results = extract(FIXTURE_SOURCE);

    let workers = facts_with_pattern(&results, "sql.table_definition.v1")
        .into_iter()
        .find(|fact| metadata_str(fact, "table_name") == Some("workers"))
        .expect("expected workers table fact");
    assert_eq!(metadata_u64(workers, "column_count"), Some(2));
    assert_eq!(
        metadata_str(workers, "query_family"),
        Some("schema_structure")
    );
    assert!(workers.start_byte < workers.end_byte);

    let name_column = facts_with_pattern(&results, "sql.column_definition.v1")
        .into_iter()
        .find(|fact| {
            metadata_str(fact, "column_name") == Some("name")
                && metadata_str(fact, "table_name") == Some("workers")
        })
        .expect("expected workers.name column fact");
    assert_eq!(metadata_str(name_column, "type_name"), Some("TEXT"));
    assert_eq!(metadata_bool(name_column, "nullable"), Some(false));
    assert_eq!(metadata_bool(name_column, "has_default"), Some(true));

    let foreign_key = facts_with_pattern(&results, "sql.foreign_key.v1")
        .into_iter()
        .find(|fact| metadata_str(fact, "table_name") == Some("jobs"))
        .expect("expected jobs foreign key fact");
    assert_eq!(
        metadata_str(foreign_key, "referenced_table"),
        Some("workers")
    );
    assert_eq!(
        foreign_key
            .metadata
            .as_ref()
            .and_then(|metadata| metadata.get("column_names"))
            .and_then(|value| value.as_array())
            .map(|columns| columns.len()),
        Some(1)
    );

    let unnamed_foreign_constraint = facts_with_pattern(&results, "sql.constraint.v1")
        .into_iter()
        .find(|fact| {
            metadata_str(fact, "table_name") == Some("jobs")
                && metadata_str(fact, "constraint_type") == Some("foreign_key")
        })
        .expect("unnamed jobs foreign key constraint fact");
    assert_eq!(
        metadata_str(unnamed_foreign_constraint, "constraint_name"),
        None
    );

    let check_constraint = facts_with_pattern(&results, "sql.constraint.v1")
        .into_iter()
        .find(|fact| metadata_str(fact, "constraint_name") == Some("chk_worker_id_positive"))
        .expect("expected jobs check constraint fact");
    assert_eq!(
        metadata_str(check_constraint, "constraint_type"),
        Some("check")
    );
    assert_eq!(metadata_str(check_constraint, "table_name"), Some("jobs"));
}

#[test]
fn sql_view_trigger_query_and_transaction_metadata_are_correct() {
    let results = extract(FIXTURE_SOURCE);

    let view = facts_with_pattern(&results, "sql.view_definition.v1")
        .into_iter()
        .find(|fact| metadata_str(fact, "view_name") == Some("active_workers"))
        .expect("expected view fact");
    assert_eq!(metadata_u64(view, "source_table_count"), Some(1));
    assert_eq!(
        metadata_string_array(view, "source_tables"),
        Some(vec!["workers".to_string()])
    );

    let view_select = facts_with_pattern(&results, "sql.select_query.v1")
        .into_iter()
        .find(|fact| {
            fact.start_byte >= view.start_byte
                && fact.end_byte <= view.end_byte
                && metadata_u64(fact, "projection_count") == Some(2)
        })
        .expect("expected view body select fact");
    assert_eq!(metadata_u64(view_select, "projection_count"), Some(2));
    assert_eq!(metadata_u64(view_select, "source_count"), Some(1));
    assert_eq!(metadata_bool(view_select, "has_where"), Some(true));

    let trigger = facts_with_pattern(&results, "sql.trigger_definition.v1")
        .into_iter()
        .find(|fact| metadata_str(fact, "trigger_name") == Some("refresh_active_workers"))
        .expect("expected trigger fact");
    assert_eq!(metadata_str(trigger, "timing"), Some("after"));
    assert_eq!(metadata_str(trigger, "event"), Some("insert"));
    assert_eq!(metadata_str(trigger, "target_table"), Some("workers"));

    let cte = facts_with_pattern(&results, "sql.cte.v1")
        .into_iter()
        .find(|fact| metadata_str(fact, "cte_name") == Some("recent_workers"))
        .expect("expected cte fact");
    assert_eq!(metadata_bool(cte, "recursive"), Some(false));

    let join = facts_with_pattern(&results, "sql.join.v1")
        .into_iter()
        .next()
        .expect("expected join fact");
    assert_eq!(metadata_str(join, "right_table"), Some("workers"));
    assert!(join.start_byte < join.end_byte);

    let outer_select = facts_with_pattern(&results, "sql.select_query.v1")
        .into_iter()
        .find(|fact| metadata_u64(fact, "source_count") == Some(2))
        .expect("expected outer select with join sources");
    assert_eq!(metadata_u64(outer_select, "projection_count"), Some(2));
    assert_eq!(metadata_bool(outer_select, "has_where"), Some(false));

    let transaction = facts_with_pattern(&results, "sql.transaction.v1")
        .into_iter()
        .next()
        .expect("expected transaction fact");
    assert_eq!(metadata_str(transaction, "transaction_kind"), Some("begin"));

    assert!(
        results
            .structural_facts
            .iter()
            .all(|fact| fact.end_byte > fact.start_byte),
        "structural facts must have non-empty spans"
    );
}

#[test]
fn sql_local_counts_are_direct_not_recursive() {
    let source = r#"
CREATE TABLE outer_table (
    id INTEGER PRIMARY KEY,
    nested INTEGER
);

WITH inner_cte AS (
    SELECT id FROM outer_table
)
SELECT id FROM inner_cte;
"#;

    let results = extract(source);
    let table = facts_with_pattern(&results, "sql.table_definition.v1")
        .into_iter()
        .find(|fact| metadata_str(fact, "table_name") == Some("outer_table"))
        .expect("expected outer_table fact");
    assert_eq!(metadata_u64(table, "column_count"), Some(2));

    let cte = facts_with_pattern(&results, "sql.cte.v1")
        .into_iter()
        .next()
        .expect("expected cte fact");
    let inner_select = facts_with_pattern(&results, "sql.select_query.v1")
        .into_iter()
        .find(|fact| fact.start_byte >= cte.start_byte && fact.end_byte <= cte.end_byte)
        .expect("expected inner cte select");
    assert_eq!(metadata_u64(inner_select, "source_count"), Some(1));
    assert_eq!(metadata_u64(inner_select, "projection_count"), Some(1));
}

#[test]
fn sql_integer_primary_key_columns_are_not_nullable() {
    let source = r#"
CREATE TABLE users (
    id INTEGER PRIMARY KEY,
    email TEXT
);
"#;
    let results = extract(source);
    let id = facts_with_pattern(&results, "sql.column_definition.v1")
        .into_iter()
        .find(|fact| metadata_str(fact, "column_name") == Some("id"))
        .expect("id column");
    assert_eq!(metadata_str(id, "type_name"), Some("INTEGER"));
    assert_eq!(metadata_bool(id, "nullable"), Some(false));
}

#[test]
fn sql_subquery_select_counts_are_local_to_the_subquery() {
    let source = r#"
SELECT *
FROM (
    SELECT id
    FROM users
    WHERE active = 1
) active_users
JOIN profiles ON profiles.user_id = active_users.id
ORDER BY profiles.created_at;
"#;
    let results = extract(source);
    let selects = facts_with_pattern(&results, "sql.select_query.v1");
    let subquery = selects
        .iter()
        .copied()
        .find(|fact| {
            metadata_bool(fact, "has_where") == Some(true)
                && metadata_bool(fact, "has_order_by") == Some(false)
        })
        .expect("inner subquery select");
    assert_eq!(metadata_u64(subquery, "source_count"), Some(1));
    assert_eq!(metadata_bool(subquery, "has_where"), Some(true));
    assert_eq!(metadata_bool(subquery, "has_order_by"), Some(false));

    let outer = selects
        .iter()
        .copied()
        .find(|fact| metadata_bool(fact, "has_order_by") == Some(true))
        .expect("outer select");
    assert_eq!(metadata_u64(outer, "source_count"), Some(2));
    assert_eq!(metadata_bool(outer, "has_where"), Some(false));
}

#[test]
fn sql_chained_joins_record_adjacent_left_and_right_tables() {
    let source = r#"
SELECT *
FROM users
JOIN profiles ON profiles.user_id = users.id
JOIN teams ON teams.id = profiles.team_id;
"#;
    let results = extract(source);
    let joins = facts_with_pattern(&results, "sql.join.v1");
    assert_eq!(joins.len(), 2, "{joins:#?}");
    let endpoints = joins
        .iter()
        .map(|fact| {
            (
                metadata_str(fact, "left_table"),
                metadata_str(fact, "right_table"),
            )
        })
        .collect::<Vec<_>>();
    assert_eq!(
        endpoints,
        vec![
            (Some("users"), Some("profiles")),
            (Some("profiles"), Some("teams")),
        ]
    );
}

#[test]
fn sql_with_recursive_detection_is_case_insensitive() {
    let source = r#"
with recursive nums(n) as (
    select 1
)
select n from nums;
"#;
    let results = extract(source);
    let cte = facts_with_pattern(&results, "sql.cte.v1")
        .into_iter()
        .next()
        .expect("cte fact");
    assert_eq!(metadata_bool(cte, "recursive"), Some(true));
}

#[test]
fn sql_tsql_ddl_facts_normalize_names_and_select_trigger_target_after_on() {
    let source = r#"
CREATE TABLE [edr].[Items] (
    [Id] INT,
    CONSTRAINT [PK_Items] PRIMARY KEY ([Id])
);

CREATE TRIGGER [edr].[TR_Items]
    AFTER INSERT ON [edr].[Items]
    FOR EACH ROW
    EXECUTE FUNCTION [edr].[log_item]();
"#;
    let results = extract(source);

    let table = facts_with_pattern(&results, "sql.table_definition.v1")
        .into_iter()
        .next()
        .expect("normalized table fact");
    assert_eq!(metadata_str(table, "schema_name"), Some("edr"));
    assert_eq!(metadata_str(table, "table_name"), Some("Items"));

    let column = facts_with_pattern(&results, "sql.column_definition.v1")
        .into_iter()
        .next()
        .expect("normalized column fact");
    assert_eq!(metadata_str(column, "table_name"), Some("Items"));
    assert_eq!(metadata_str(column, "column_name"), Some("Id"));

    let constraint = facts_with_pattern(&results, "sql.constraint.v1")
        .into_iter()
        .next()
        .expect("normalized constraint fact");
    assert_eq!(
        metadata_str(constraint, "constraint_name"),
        Some("PK_Items")
    );
    assert_eq!(
        metadata_string_array(constraint, "column_names"),
        Some(vec!["Id".to_string()])
    );

    let trigger = facts_with_pattern(&results, "sql.trigger_definition.v1")
        .into_iter()
        .next()
        .expect("normalized trigger fact");
    assert_eq!(metadata_str(trigger, "schema_name"), Some("edr"));
    assert_eq!(metadata_str(trigger, "trigger_name"), Some("TR_Items"));
    assert_eq!(metadata_str(trigger, "target_table"), Some("Items"));
}

#[test]
fn sql_tsql_table_facts_count_wrapped_table_constraints() {
    let results = extract(
        r#"
CREATE TABLE [app].[Items] (
    [Id] INT NOT NULL,
    CONSTRAINT [PK_Items] PRIMARY KEY ([Id])
);

CREATE TABLE [dbo].[Links] (
    [ParentId] INT NOT NULL,
    [ChildId] INT NOT NULL,
    CONSTRAINT [PK_Links] PRIMARY KEY ([ParentId], [ChildId]),
    CONSTRAINT [FK_Links_Parent] FOREIGN KEY ([ParentId]) REFERENCES [app].[Items] ([Id])
);
"#,
    );

    let tables = facts_with_pattern(&results, "sql.table_definition.v1");
    let items = tables
        .iter()
        .copied()
        .find(|fact| metadata_str(fact, "table_name") == Some("Items"))
        .expect("Items table fact");
    let links = tables
        .iter()
        .copied()
        .find(|fact| metadata_str(fact, "table_name") == Some("Links"))
        .expect("Links table fact");

    assert_eq!(metadata_u64(items, "constraint_count"), Some(1));
    assert_eq!(metadata_u64(links, "constraint_count"), Some(2));
}

#[test]
fn sql_tsql_merge_emits_registered_values_source_fact() {
    let results = extract(
        r#"MERGE [dbo].[Seed] AS t
USING (VALUES (N'alpha', N'Reader')) AS s (Area, Role)
ON t.Area = s.Area AND t.Role = s.Role
WHEN NOT MATCHED THEN INSERT (Area, Role) VALUES (s.Area, s.Role);"#,
    );
    let merge = facts_with_pattern(&results, "sql.merge_statement.v1")
        .into_iter()
        .next()
        .expect("T-SQL MERGE fact");

    assert_eq!(merge.capture_name, "merge");
    assert_eq!(merge.node_kind, "merge_statement");
    assert_eq!(
        metadata_str(merge, "query_family"),
        Some("mutation_structure")
    );
    assert_eq!(metadata_str(merge, "target_table"), Some("Seed"));
    assert_eq!(metadata_str(merge, "source_kind"), Some("values"));
    assert_eq!(metadata_bool(merge, "has_when_matched"), Some(false));
    assert_eq!(metadata_bool(merge, "has_when_not_matched"), Some(true));
    assert!(
        merge
            .metadata
            .as_ref()
            .and_then(|metadata| metadata.get("source_table"))
            .is_none()
    );
}

#[test]
fn sql_tsql_control_flow_emits_no_structural_facts() {
    let results = extract(include_str!(
        "../../../../../fixtures/extraction/sql/tsql_batch_control/source.sql"
    ));

    assert!(results.parse_diagnostics.is_empty());
    assert!(results.structural_facts.iter().all(|fact| {
        !matches!(
            fact.node_kind.as_str(),
            "go_statement"
                | "set_statement"
                | "if_statement"
                | "begin_end_block"
                | "declare_statement"
                | "throw_statement"
        )
    }));
}

#[test]
fn sql_emits_insert_delete_procedure_function_and_window_facts() {
    let source = r#"
INSERT INTO workers (id, name) VALUES (1, 'a');
DELETE FROM workers WHERE id = 1;
CREATE FUNCTION add_one(x INT) RETURNS INT LANGUAGE sql AS $$ SELECT x + 1 $$;
CREATE PROCEDURE do_work() BEGIN SELECT 1; END;
SELECT id, ROW_NUMBER() OVER (PARTITION BY name ORDER BY id) AS rn FROM workers;
SELECT id FROM workers WINDOW w AS (PARTITION BY name ORDER BY id);
"#;
    let results = extract(source);

    let insert = facts_with_pattern(&results, "sql.insert_statement.v1")
        .into_iter()
        .next()
        .expect("expected insert fact");
    assert_eq!(metadata_str(insert, "table_name"), Some("workers"));
    assert_eq!(
        metadata_str(insert, "query_family"),
        Some("mutation_structure")
    );

    let delete = facts_with_pattern(&results, "sql.delete_statement.v1")
        .into_iter()
        .next()
        .expect("expected delete fact");
    assert_eq!(metadata_str(delete, "table_name"), Some("workers"));
    assert_eq!(metadata_bool(delete, "has_where"), Some(true));
    assert_eq!(
        metadata_str(delete, "query_family"),
        Some("mutation_structure")
    );

    let function = facts_with_pattern(&results, "sql.function_definition.v1")
        .into_iter()
        .find(|fact| metadata_str(fact, "routine_name") == Some("add_one"))
        .expect("expected function fact");
    assert_eq!(
        metadata_str(function, "query_family"),
        Some("schema_structure")
    );

    let procedure = facts_with_pattern(&results, "sql.procedure_definition.v1")
        .into_iter()
        .find(|fact| metadata_str(fact, "routine_name") == Some("do_work"))
        .expect("expected procedure fact");
    assert_eq!(
        metadata_str(procedure, "query_family"),
        Some("schema_structure")
    );

    let windows = facts_with_pattern(&results, "sql.window_definition.v1");
    assert!(
        windows
            .iter()
            .any(|fact| metadata_str(fact, "window_kind") == Some("window_function")),
        "expected OVER window_function fact: {windows:#?}"
    );
    assert!(
        windows.iter().any(|fact| {
            metadata_str(fact, "window_kind") == Some("window_clause")
                && metadata_str(fact, "window_name") == Some("w")
        }),
        "expected named WINDOW clause fact: {windows:#?}"
    );
}

#[test]
fn sql_tsql_temporal_and_bracketed_table_facts_count_source_declarations() {
    let source =
        include_str!("../../../../../fixtures/extraction/sql/tsql_coverage_regressions/source.sql");
    let results = extract(source);
    let tables = facts_with_pattern(&results, "sql.table_definition.v1");
    let temporal = tables
        .iter()
        .copied()
        .find(|fact| metadata_str(fact, "table_name") == Some("T"))
        .expect("temporal T table fact");
    let cities = tables
        .iter()
        .copied()
        .find(|fact| metadata_str(fact, "table_name") == Some("Cities"))
        .expect("Cities table fact");

    assert_eq!(metadata_str(temporal, "schema_name"), Some("dbo"));
    assert_eq!(metadata_u64(temporal, "column_count"), Some(3));
    assert_eq!(metadata_u64(temporal, "constraint_count"), Some(0));

    let temporal_symbol = results
        .symbols
        .iter()
        .find(|symbol| symbol.name == "T" && symbol.kind == crate::base::SymbolKind::Class)
        .expect("temporal T table symbol");
    let mut temporal_field_symbols = results
        .symbols
        .iter()
        .filter(|symbol| {
            symbol.parent_id.as_deref() == Some(temporal_symbol.id.as_str())
                && symbol.kind == crate::base::SymbolKind::Field
        })
        .collect::<Vec<_>>();
    temporal_field_symbols.sort_by_key(|symbol| symbol.start_byte);
    assert_eq!(
        temporal_field_symbols
            .iter()
            .map(|symbol| (symbol.name.as_str(), symbol.signature.as_deref()))
            .collect::<Vec<_>>(),
        [
            ("Id", Some("int NOT NULL")),
            ("ValidFrom", Some("datetime2 NOT NULL")),
            ("ValidTo", Some("datetime2 NOT NULL")),
        ]
    );
    let mut temporal_columns = facts_with_pattern(&results, "sql.column_definition.v1")
        .into_iter()
        .filter(|fact| metadata_str(fact, "table_name") == Some("T"))
        .collect::<Vec<_>>();
    temporal_columns.sort_by_key(|fact| fact.start_byte);
    assert_eq!(
        temporal_columns
            .iter()
            .map(|fact| {
                (
                    metadata_str(fact, "column_name"),
                    metadata_str(fact, "type_name"),
                )
            })
            .collect::<Vec<_>>(),
        [
            (Some("Id"), Some("int")),
            (Some("ValidFrom"), Some("datetime2")),
            (Some("ValidTo"), Some("datetime2")),
        ]
    );
    for fact in &temporal_columns {
        let name = metadata_str(fact, "column_name").expect("temporal column name");
        let column_symbol = results
            .symbols
            .iter()
            .find(|symbol| symbol.name == name && symbol.kind == crate::base::SymbolKind::Field)
            .expect("temporal column symbol");
        assert_eq!(
            column_symbol.parent_id.as_deref(),
            Some(temporal_symbol.id.as_str())
        );
        assert_eq!(
            fact.containing_symbol_id.as_deref(),
            Some(column_symbol.id.as_str())
        );
        assert_eq!(fact.start_byte, column_symbol.start_byte);
        assert_eq!(fact.end_byte, column_symbol.end_byte);
        assert!(source[fact.start_byte as usize..fact.end_byte as usize].contains(name));
    }

    assert_eq!(metadata_str(cities, "schema_name"), Some("Application"));
    assert_eq!(metadata_u64(cities, "column_count"), Some(2));
    assert_eq!(metadata_u64(cities, "constraint_count"), Some(2));
}

#[test]
fn sql_tsql_bracketed_composite_constraints_emit_named_facts() {
    let source =
        include_str!("../../../../../fixtures/extraction/sql/tsql_coverage_regressions/source.sql");
    let results = extract(source);
    let constraints = facts_with_pattern(&results, "sql.constraint.v1")
        .into_iter()
        .filter(|fact| metadata_str(fact, "table_name") == Some("Cities"))
        .collect::<Vec<_>>();
    assert_eq!(constraints.len(), 2);

    let primary_key = constraints
        .iter()
        .copied()
        .find(|fact| metadata_str(fact, "constraint_type") == Some("primary_key"))
        .expect("Cities primary key fact");
    assert_eq!(
        metadata_str(primary_key, "constraint_name"),
        Some("PK_Cities")
    );
    assert_eq!(
        metadata_string_array(primary_key, "column_names"),
        Some(vec!["CityID".to_string(), "StateProvinceID".to_string()])
    );
    assert!(
        source[primary_key.start_byte as usize..primary_key.end_byte as usize]
            .contains("[PK_Cities]")
    );

    let foreign_key_constraint = constraints
        .iter()
        .copied()
        .find(|fact| metadata_str(fact, "constraint_type") == Some("foreign_key"))
        .expect("Cities foreign key constraint fact");
    assert_eq!(
        metadata_str(foreign_key_constraint, "constraint_name"),
        Some("FK_Cities_StateProvince")
    );
    assert_eq!(
        metadata_string_array(foreign_key_constraint, "column_names"),
        Some(vec!["StateProvinceID".to_string()])
    );

    let foreign_keys = facts_with_pattern(&results, "sql.foreign_key.v1");
    assert_eq!(foreign_keys.len(), 1);
    let foreign_key = foreign_keys[0];
    assert_eq!(
        metadata_string_array(foreign_key, "column_names"),
        Some(vec!["StateProvinceID".to_string()])
    );

    assert_eq!(metadata_str(foreign_key, "table_name"), Some("Cities"));
    assert_eq!(
        metadata_str(foreign_key, "referenced_schema"),
        Some("Dimension")
    );
    assert_eq!(metadata_str(foreign_key, "referenced_table"), Some("City"));

    let constraint_symbols = results
        .symbols
        .iter()
        .filter(|symbol| {
            matches!(
                symbol.name.as_str(),
                "PK_Cities" | "FK_Cities_StateProvince"
            )
        })
        .collect::<Vec<_>>();
    assert_eq!(constraint_symbols.len(), 2);
    assert!(constraint_symbols.iter().all(|symbol| {
        symbol.kind == crate::base::SymbolKind::Interface
            && symbol.parent_id.is_some()
            && symbol
                .signature
                .as_deref()
                .is_some_and(|signature| signature.starts_with("CONSTRAINT "))
    }));
}

#[test]
fn sql_alter_foreign_key_constraint_fact_keeps_its_declared_name() {
    let source = "CREATE TABLE dbo.Parent (Id int); CREATE TABLE dbo.Child (ParentId int); ALTER TABLE dbo.Child ADD CONSTRAINT FK_Child_Parent FOREIGN KEY (ParentId) REFERENCES dbo.Parent (Id);";
    let results = extract(source);
    let constraint = facts_with_pattern(&results, "sql.constraint.v1")
        .into_iter()
        .find(|fact| metadata_str(fact, "constraint_type") == Some("foreign_key"))
        .expect("ALTER foreign key constraint fact");

    assert_eq!(
        metadata_str(constraint, "constraint_name"),
        Some("FK_Child_Parent")
    );
    assert_eq!(metadata_str(constraint, "table_name"), Some("Child"));
    assert!(
        source[constraint.start_byte as usize..constraint.end_byte as usize]
            .contains("FK_Child_Parent")
    );
}

#[test]
fn sql_tsql_procedure_and_inline_tvfs_emit_definition_and_body_facts() {
    let source =
        include_str!("../../../../../fixtures/extraction/sql/tsql_coverage_regressions/source.sql");
    let results = extract(source);

    let procedure = facts_with_pattern(&results, "sql.procedure_definition.v1")
        .into_iter()
        .find(|fact| metadata_str(fact, "routine_name") == Some("p"))
        .expect("procedure p fact");
    assert_eq!(metadata_u64(procedure, "parameter_count"), Some(1));
    assert_eq!(procedure.node_kind, "create_procedure");
    assert!(
        source[procedure.start_byte as usize..procedure.end_byte as usize]
            .contains("WITH EXECUTE AS OWNER")
    );

    let functions = facts_with_pattern(&results, "sql.function_definition.v1");
    for name in [
        "GenerateDateDimensionColumns",
        "DetermineCustomerAccess",
        "GetAreaCode",
    ] {
        let function = functions
            .iter()
            .copied()
            .find(|fact| metadata_str(fact, "routine_name") == Some(name))
            .unwrap_or_else(|| panic!("{name} function fact"));
        assert_eq!(metadata_u64(function, "parameter_count"), Some(1));
        assert_eq!(function.node_kind, "create_function");
    }

    let selects = facts_with_pattern(&results, "sql.select_query.v1");
    assert!(
        selects.iter().any(|fact| {
            source[fact.start_byte as usize..fact.end_byte as usize].contains("CASE")
        })
    );
    assert!(selects.iter().any(|fact| {
        source[fact.start_byte as usize..fact.end_byte as usize].contains("AccessResult")
    }));
}

#[test]
fn sql_tsql_transaction_facts_cover_begin_commit_and_rollback_without_blocks() {
    let source =
        include_str!("../../../../../fixtures/extraction/sql/tsql_coverage_regressions/source.sql");
    let results = extract(source);
    let mut transactions = facts_with_pattern(&results, "sql.transaction.v1");
    transactions.sort_by_key(|fact| fact.start_byte);

    assert_eq!(
        transactions
            .iter()
            .map(|fact| metadata_str(fact, "transaction_kind"))
            .collect::<Vec<_>>(),
        [
            Some("begin"),
            Some("commit"),
            Some("begin"),
            Some("rollback")
        ]
    );
    assert!(
        transactions
            .iter()
            .all(|fact| fact.end_byte > fact.start_byte)
    );

    let ordinary_block = extract("CREATE PROCEDURE dbo.p AS BEGIN SELECT 1; END;");
    assert!(facts_with_pattern(&ordinary_block, "sql.transaction.v1").is_empty());
}

#[test]
fn sql_tsql_try_catch_procedure_counts_bare_parameters_and_transaction_actions() {
    let source = r#"CREATE PROCEDURE dbo.p
@Input int
WITH EXECUTE AS OWNER
AS
BEGIN
    DECLARE @Rows AS TABLE (Id int PRIMARY KEY);
    BEGIN TRY
        BEGIN TRAN;
        SELECT @Input;
        COMMIT;
    END TRY
    BEGIN CATCH
        IF XACT_STATE() <> 0 ROLLBACK;
        PRINT N'failed';
        THROW;
        RETURN -1;
    END CATCH;
END;"#;
    let results = extract(source);
    let procedure = facts_with_pattern(&results, "sql.procedure_definition.v1")
        .into_iter()
        .find(|fact| metadata_str(fact, "routine_name") == Some("p"))
        .expect("procedure definition fact");
    assert_eq!(metadata_u64(procedure, "parameter_count"), Some(1));

    let mut transactions = facts_with_pattern(&results, "sql.transaction.v1");
    transactions.sort_by_key(|fact| fact.start_byte);
    assert_eq!(
        transactions
            .iter()
            .map(|fact| metadata_str(fact, "transaction_kind"))
            .collect::<Vec<_>>(),
        [Some("begin"), Some("commit"), Some("rollback")]
    );
}

#[test]
fn sql_select_clause_flags_stop_at_the_end_of_the_statement() {
    let results = extract(
        "SELECT a FROM t\nSELECT b FROM u WHERE b = 1 GROUP BY b ORDER BY b\nSELECT 1 ORDER BY 1\nSELECT c FROM (SELECT d FROM v WHERE d = 1) w\n",
    );
    let flags: Vec<_> = facts_with_pattern(&results, "sql.select_query.v1")
        .iter()
        .map(|fact| {
            ["has_where", "has_group_by", "has_order_by"]
                .map(|key| metadata_bool(fact, key).unwrap_or(false))
        })
        .collect();
    assert_eq!(
        flags,
        [
            [false, false, false],
            [true, true, true],
            [false, false, true],
            [false, false, false],
            [true, false, false],
        ]
    );
}

#[test]
fn sql_schema_qualified_index_fact_keeps_the_index_name() {
    let results = extract("CREATE INDEX main.idx_a ON t (a);");
    let facts = facts_with_pattern(&results, "sql.index_definition.v1");
    assert_eq!(metadata_str(facts[0], "index_name"), Some("idx_a"));
}
