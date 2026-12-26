use std::collections::HashMap;

use regex::Regex;
use serde_json::{Number, Value};
use tree_sitter::{Node, Tree};

use super::attach_containing_symbols;
use super::structural_fact_builders::{
    base_metadata, fact_for_node as shared_fact_for_node, insert_string,
};
use super::structural_facts::sort_structural_facts;
use super::types::{StructuralFact, Symbol};
use crate::sql::helpers::normalize_sql_identifier;
use crate::tree_traversal::{child_tree_depth, should_visit_tree_depth};

const TABLE_DEFINITION_PATTERN_ID: &str = "sql.table_definition.v1";
const VIEW_DEFINITION_PATTERN_ID: &str = "sql.view_definition.v1";
const TRIGGER_DEFINITION_PATTERN_ID: &str = "sql.trigger_definition.v1";
const COLUMN_DEFINITION_PATTERN_ID: &str = "sql.column_definition.v1";
const CONSTRAINT_PATTERN_ID: &str = "sql.constraint.v1";
const FOREIGN_KEY_PATTERN_ID: &str = "sql.foreign_key.v1";
const SELECT_QUERY_PATTERN_ID: &str = "sql.select_query.v1";
const CTE_PATTERN_ID: &str = "sql.cte.v1";
const JOIN_PATTERN_ID: &str = "sql.join.v1";
const TRANSACTION_PATTERN_ID: &str = "sql.transaction.v1";
const INDEX_DEFINITION_PATTERN_ID: &str = "sql.index_definition.v1";
const UPDATE_STATEMENT_PATTERN_ID: &str = "sql.update_statement.v1";
const MERGE_STATEMENT_PATTERN_ID: &str = "sql.merge_statement.v1";
const INSERT_STATEMENT_PATTERN_ID: &str = "sql.insert_statement.v1";
const DELETE_STATEMENT_PATTERN_ID: &str = "sql.delete_statement.v1";
const PROCEDURE_DEFINITION_PATTERN_ID: &str = "sql.procedure_definition.v1";
const FUNCTION_DEFINITION_PATTERN_ID: &str = "sql.function_definition.v1";
const WINDOW_DEFINITION_PATTERN_ID: &str = "sql.window_definition.v1";
const POLICY_DEFINITION_PATTERN_ID: &str = "sql.policy_definition.v1";
const EXTENSION_PATTERN_ID: &str = "sql.extension.v1";
const SEQUENCE_DEFINITION_PATTERN_ID: &str = "sql.sequence_definition.v1";
const TYPE_DEFINITION_PATTERN_ID: &str = "sql.type_definition.v1";
const ROLE_DEFINITION_PATTERN_ID: &str = "sql.role_definition.v1";

#[cfg(all(test, feature = "test-capability-matrix"))]
const SQL_STRUCTURAL_PATTERN_IDS: &[&str] = &[
    COLUMN_DEFINITION_PATTERN_ID,
    CONSTRAINT_PATTERN_ID,
    CTE_PATTERN_ID,
    DELETE_STATEMENT_PATTERN_ID,
    EXTENSION_PATTERN_ID,
    FOREIGN_KEY_PATTERN_ID,
    FUNCTION_DEFINITION_PATTERN_ID,
    INDEX_DEFINITION_PATTERN_ID,
    INSERT_STATEMENT_PATTERN_ID,
    JOIN_PATTERN_ID,
    MERGE_STATEMENT_PATTERN_ID,
    POLICY_DEFINITION_PATTERN_ID,
    PROCEDURE_DEFINITION_PATTERN_ID,
    ROLE_DEFINITION_PATTERN_ID,
    SELECT_QUERY_PATTERN_ID,
    SEQUENCE_DEFINITION_PATTERN_ID,
    TABLE_DEFINITION_PATTERN_ID,
    TRANSACTION_PATTERN_ID,
    TRIGGER_DEFINITION_PATTERN_ID,
    TYPE_DEFINITION_PATTERN_ID,
    UPDATE_STATEMENT_PATTERN_ID,
    VIEW_DEFINITION_PATTERN_ID,
    WINDOW_DEFINITION_PATTERN_ID,
];

static ERROR_TRIGGER_RE: std::sync::LazyLock<Regex> = std::sync::LazyLock::new(|| {
    Regex::new(r#"(?i)CREATE\s+(?:OR\s+ALTER\s+)?TRIGGER\s+(?:[\[\]"\w]+\.)?[\["]?(\w+)[\]"]?"#)
        .unwrap()
});
static ERROR_TRIGGER_DETAILS_RE: std::sync::LazyLock<Regex> = std::sync::LazyLock::new(|| {
    Regex::new(
        r"(?i)CREATE\s+TRIGGER\s+[a-zA-Z_][a-zA-Z0-9_]*\s+(BEFORE|AFTER)\s+(INSERT|UPDATE|DELETE)\s+ON\s+([a-zA-Z_][a-zA-Z0-9_]*)",
    )
    .unwrap()
});

/// T-SQL names the table before the timing: `CREATE TRIGGER dbo.t ON
/// dbo.Orders AFTER INSERT, UPDATE AS`.
static ERROR_TSQL_TRIGGER_DETAILS_RE: std::sync::LazyLock<Regex> = std::sync::LazyLock::new(|| {
    Regex::new(
        r#"(?i)\bTRIGGER\s+\S+\s+ON\s+(?:[\[\]"\w]+\.)?[\["]?(\w+)[\]"]?\s+(AFTER|FOR|INSTEAD\s+OF)\s+((?:INSERT|UPDATE|DELETE)(?:\s*,\s*(?:INSERT|UPDATE|DELETE))*)"#,
    )
    .unwrap()
});

pub fn collect_sql_structural_facts(
    language: &str,
    tree: &Tree,
    file_path: &str,
    content: &str,
    symbols: &[Symbol],
) -> Vec<StructuralFact> {
    if language != "sql" {
        return Vec::new();
    }

    let mut facts = Vec::new();
    collect_sql_node(
        tree.root_node(),
        &mut Vec::new(),
        0..0,
        file_path,
        content,
        &mut facts,
        0,
    );
    attach_containing_symbols(&mut facts, symbols);
    sort_structural_facts(&mut facts);
    facts
}

#[cfg(all(test, feature = "test-capability-matrix"))]
pub(crate) fn sql_structural_fact_pattern_ids_for_language(
    language: &str,
) -> &'static [&'static str] {
    match language {
        "sql" => SQL_STRUCTURAL_PATTERN_IDS,
        _ => &[],
    }
}

fn collect_sql_node<'tree>(
    node: Node<'tree>,
    siblings: &mut Vec<Node<'tree>>,
    earlier: std::ops::Range<usize>,
    file_path: &str,
    content: &str,
    facts: &mut Vec<StructuralFact>,
    depth: u32,
) {
    if !should_visit_tree_depth(depth) {
        return;
    }

    match node.kind() {
        "create_table" => {
            if let Some(fact) = table_definition_fact(file_path, content, node) {
                facts.push(fact);
            }
        }
        "create_virtual_table" => {
            facts.extend(virtual_table_facts(file_path, content, node));
        }
        "create_view" | "create_materialized_view" | "alter_view"
            if find_child(node, "create_query").is_some() =>
        {
            if let Some(fact) = view_definition_fact(file_path, content, node) {
                facts.push(fact);
            }
        }
        "create_policy" | "create_extension" | "create_sequence" | "create_type"
        | "create_role" => {
            if let Some(fact) = ddl_object_fact(file_path, content, node) {
                facts.push(fact);
            }
        }
        "statement" if find_child(node, "keyword_merge").is_some() => {
            if let Some(fact) = inline_merge_statement_fact(file_path, content, node) {
                facts.push(fact);
            }
        }
        "create_trigger" | "alter_trigger" => {
            if let Some(fact) = trigger_definition_fact(file_path, content, node) {
                facts.push(fact);
            }
        }
        "create_index" => {
            if let Some(fact) = index_definition_fact(file_path, content, node) {
                facts.push(fact);
            }
        }
        "column_definition" => {
            if let Some(fact) = column_definition_fact(file_path, content, node) {
                facts.push(fact);
            }
            if reference_clause(node).is_some()
                && let Some(fact) = foreign_key_fact(file_path, content, node)
            {
                facts.push(fact);
            }
        }
        "constraint" => {
            if has_child_kind(node, "keyword_foreign")
                && let Some(fact) = foreign_key_fact(file_path, content, node)
            {
                facts.push(fact);
            }
            if node
                .parent()
                .is_none_or(|parent| parent.kind() != "add_constraint")
                && let Some(fact) = constraint_fact(file_path, content, node)
            {
                facts.push(fact);
            }
        }
        "add_constraint" | "column_index" => {
            if let Some(fact) = constraint_fact(file_path, content, node) {
                facts.push(fact);
            }
        }
        "cte" => {
            if let Some(fact) = cte_fact(file_path, content, node, &siblings[earlier]) {
                facts.push(fact);
            }
        }
        "join" | "cross_join" | "apply_join" | "lateral_join" | "lateral_cross_join" => {
            facts.push(join_fact(file_path, content, node, &siblings[earlier]));
        }
        "transaction" | "tsql_transaction_action" => {
            if let Some(fact) = transaction_fact(file_path, content, node) {
                facts.push(fact);
            }
        }
        "update" => {
            if let Some(fact) = update_statement_fact(file_path, content, node) {
                facts.push(fact);
            }
        }
        "insert" => {
            if let Some(fact) = insert_statement_fact(file_path, content, node) {
                facts.push(fact);
            }
        }
        "delete" => {
            if let Some(fact) = delete_statement_fact(file_path, content, node) {
                facts.push(fact);
            }
        }
        "create_procedure" | "alter_procedure" => {
            if let Some(fact) = procedure_definition_fact(file_path, content, node) {
                facts.push(fact);
            }
        }
        "create_function" | "create_function_statement" | "alter_function" => {
            if let Some(fact) = function_definition_fact(file_path, content, node) {
                facts.push(fact);
            }
        }
        "window_clause" | "window_function" => {
            if let Some(fact) = window_definition_fact(file_path, content, node) {
                facts.push(fact);
            }
        }
        "merge_statement" => {
            if let Some(fact) = merge_statement_fact(file_path, content, node) {
                facts.push(fact);
            }
        }
        "ERROR" => {
            if let Some(fact) = trigger_definition_from_error_fact(file_path, content, node) {
                facts.push(fact);
            }
        }
        _ => {}
    }

    let Some(child_depth) = child_tree_depth(depth) else {
        return;
    };
    if node.child_count() == 0 {
        return;
    }
    let start = siblings.len();
    siblings.extend(node.children(&mut node.walk()));
    let end = siblings.len();
    for index in start..end {
        let child = siblings[index];
        if child.kind() == "select" {
            facts.push(select_query_fact(
                file_path,
                child,
                &siblings[index + 1..end],
            ));
        }
        collect_sql_node(
            child,
            siblings,
            start..index,
            file_path,
            content,
            facts,
            child_depth,
        );
    }
    siblings.truncate(start);
}

/// The members of a table's column list. A column that follows a constraint is
/// inside the `constraints` node.
fn count_table_members(node: Node<'_>, kind: &str) -> usize {
    let Some(definitions) = find_child(node, "column_definitions") else {
        return 0;
    };
    let in_constraints = find_child(definitions, "constraints")
        .map_or(0, |constraints| count_direct_children(constraints, kind));
    count_direct_children(definitions, kind) + in_constraints
}

fn table_definition_fact(file_path: &str, content: &str, node: Node<'_>) -> Option<StructuralFact> {
    let (schema_name, table_name) = object_reference_parts(content, find_object_reference(node)?)?;
    let mut metadata = base_metadata("schema_structure");
    insert_string(&mut metadata, "table_name", &table_name);
    if let Some(schema) = schema_name {
        insert_string(&mut metadata, "schema_name", &schema);
    }
    metadata.insert(
        "column_count".to_string(),
        Value::Number(Number::from(count_table_members(node, "column_definition"))),
    );
    metadata.insert(
        "constraint_count".to_string(),
        Value::Number(Number::from(count_table_members(node, "constraint"))),
    );
    Some(fact_for_node(
        file_path,
        TABLE_DEFINITION_PATTERN_ID,
        "create_table",
        node,
        metadata,
    ))
}

/// A virtual table and its columns. SQLite has no constraints for them.
fn virtual_table_facts(file_path: &str, content: &str, node: Node<'_>) -> Vec<StructuralFact> {
    let Some((schema_name, table_name)) =
        find_object_reference(node).and_then(|name| object_reference_parts(content, name))
    else {
        return Vec::new();
    };
    let columns = crate::sql::virtual_tables::virtual_columns(content, node);
    let mut metadata = base_metadata("schema_structure");
    insert_string(&mut metadata, "table_name", &table_name);
    if let Some(schema) = schema_name {
        insert_string(&mut metadata, "schema_name", &schema);
    }
    metadata.insert(
        "column_count".to_string(),
        Value::Number(Number::from(columns.len())),
    );
    metadata.insert(
        "constraint_count".to_string(),
        Value::Number(Number::from(0)),
    );
    let mut facts = vec![fact_for_node(
        file_path,
        TABLE_DEFINITION_PATTERN_ID,
        "create_virtual_table",
        node,
        metadata,
    )];
    for column in columns {
        let Some(column_name) = node_text(content, column.name).map(normalize_sql_identifier)
        else {
            continue;
        };
        let words = node_text(content, column.argument)
            .unwrap_or_default()
            .to_ascii_uppercase()
            .split_whitespace()
            .map(str::to_string)
            .collect::<Vec<_>>();
        let not_null = words.windows(2).any(|pair| {
            matches!(
                [pair[0].as_str(), pair[1].as_str()],
                ["NOT", "NULL"] | ["PRIMARY", "KEY"]
            )
        });
        let mut metadata = base_metadata("schema_structure");
        insert_string(&mut metadata, "column_name", &column_name);
        if let Some(type_name) = &column.type_text {
            insert_string(&mut metadata, "type_name", type_name);
        }
        insert_string(&mut metadata, "table_name", &table_name);
        metadata.insert("nullable".to_string(), Value::Bool(!not_null));
        metadata.insert(
            "has_default".to_string(),
            Value::Bool(words.iter().any(|word| word == "DEFAULT")),
        );
        facts.push(fact_for_node(
            file_path,
            COLUMN_DEFINITION_PATTERN_ID,
            "column_definition",
            column.argument,
            metadata,
        ));
    }
    facts
}

fn view_definition_fact(file_path: &str, content: &str, node: Node<'_>) -> Option<StructuralFact> {
    let (schema_name, view_name) = object_reference_parts(content, find_object_reference(node)?)?;
    let source_tables = find_child(node, "create_query")
        .map(|query| collect_source_tables_in_node(query, content))
        .unwrap_or_default();
    let mut metadata = base_metadata("schema_structure");
    insert_string(&mut metadata, "view_name", &view_name);
    metadata.insert(
        "materialized".to_string(),
        Value::Bool(node.kind() == "create_materialized_view"),
    );
    if let Some(schema) = schema_name {
        insert_string(&mut metadata, "schema_name", &schema);
    }
    metadata.insert(
        "source_table_count".to_string(),
        Value::Number(Number::from(source_tables.len())),
    );
    metadata.insert(
        "source_tables".to_string(),
        Value::Array(
            source_tables
                .into_iter()
                .map(Value::String)
                .collect::<Vec<_>>(),
        ),
    );
    Some(fact_for_node(
        file_path,
        VIEW_DEFINITION_PATTERN_ID,
        "create_view",
        node,
        metadata,
    ))
}

fn trigger_definition_fact(
    file_path: &str,
    content: &str,
    node: Node<'_>,
) -> Option<StructuralFact> {
    let (schema_name, trigger_name) =
        object_reference_parts(content, find_object_reference(node)?)?;
    let timing = first_child_kind(
        node,
        &[
            "keyword_before",
            "keyword_after",
            "keyword_instead",
            "keyword_for",
        ],
    )
    .map(|kind| match kind.as_str() {
        "keyword_instead" => "instead_of".to_string(),
        "keyword_for" => "after".to_string(),
        _ => kind.strip_prefix("keyword_").unwrap_or(&kind).to_string(),
    });
    let events = direct_child_kinds(
        node,
        &[
            "keyword_insert",
            "keyword_update",
            "keyword_delete",
            "keyword_truncate",
        ],
    )
    .into_iter()
    .map(|kind| kind.strip_prefix("keyword_").unwrap_or(kind).to_string())
    .chain(
        node.children_by_field_name("event", &mut node.walk())
            .filter_map(|event| node_text(content, event))
            .map(str::to_ascii_lowercase),
    )
    .collect::<Vec<_>>();
    let function_name = find_child(node, "keyword_execute")
        .filter(|keyword| {
            keyword
                .next_named_sibling()
                .is_some_and(|next| matches!(next.kind(), "keyword_function" | "keyword_procedure"))
        })
        .and_then(|keyword| find_descendant_after(node, "object_reference", keyword.end_byte(), 0))
        .and_then(|reference| object_reference_parts(content, reference))
        .map(|(_, function)| function);
    let target_table = find_child(node, "keyword_on")
        .and_then(|keyword| keyword.next_named_sibling())
        .filter(|target| target.kind() == "object_reference")
        .and_then(|reference| object_reference_parts(content, reference))
        .map(|(_, table)| table);

    let mut metadata = base_metadata("schema_structure");
    insert_string(&mut metadata, "trigger_name", &trigger_name);
    if let Some(schema) = schema_name {
        insert_string(&mut metadata, "schema_name", &schema);
    }
    if let Some(timing) = timing {
        insert_string(&mut metadata, "timing", &timing);
    }
    if let Some(event) = events.first() {
        insert_string(&mut metadata, "event", event);
    }
    if !events.is_empty() {
        insert_string_array(&mut metadata, "events", events);
    }
    if let Some(function) = function_name {
        insert_string(&mut metadata, "function_name", &function);
    }
    if let Some(table) = target_table {
        insert_string(&mut metadata, "target_table", &table);
    }
    Some(fact_for_node(
        file_path,
        TRIGGER_DEFINITION_PATTERN_ID,
        "create_trigger",
        node,
        metadata,
    ))
}

fn trigger_definition_from_error_fact(
    file_path: &str,
    content: &str,
    node: Node<'_>,
) -> Option<StructuralFact> {
    let text = node_text(content, node)?;
    let captures = ERROR_TRIGGER_RE.captures(text)?;
    let trigger_name = captures.get(1)?.as_str().to_string();
    let mut metadata = base_metadata("schema_structure");
    insert_string(&mut metadata, "trigger_name", &trigger_name);
    if let Some(details) = ERROR_TRIGGER_DETAILS_RE.captures(text) {
        if let Some(timing) = details.get(1) {
            insert_string(
                &mut metadata,
                "timing",
                &timing.as_str().to_ascii_lowercase(),
            );
        }
        if let Some(event) = details.get(2) {
            insert_string(&mut metadata, "event", &event.as_str().to_ascii_lowercase());
        }
        if let Some(table) = details.get(3) {
            insert_string(&mut metadata, "target_table", table.as_str());
        }
    } else if let Some(details) = ERROR_TSQL_TRIGGER_DETAILS_RE.captures(text) {
        if let Some(table) = details.get(1) {
            insert_string(&mut metadata, "target_table", table.as_str());
        }
        if let Some(timing) = details.get(2) {
            let timing = timing.as_str().to_ascii_lowercase();
            let timing = match timing.split_whitespace().next() {
                Some("instead") => "instead_of",
                Some("for") => "after",
                _ => "after",
            };
            insert_string(&mut metadata, "timing", timing);
        }
        if let Some(events) = details.get(3) {
            let events = events
                .as_str()
                .split(',')
                .map(|event| event.trim().to_ascii_lowercase())
                .collect::<Vec<_>>();
            if let Some(event) = events.first() {
                insert_string(&mut metadata, "event", event);
            }
            insert_string_array(&mut metadata, "events", events);
        }
    }
    Some(fact_for_node(
        file_path,
        TRIGGER_DEFINITION_PATTERN_ID,
        "error_trigger",
        node,
        metadata,
    ))
}

fn index_definition_fact(file_path: &str, content: &str, node: Node<'_>) -> Option<StructuralFact> {
    let index_name = node
        .child_by_field_name("column")
        .or_else(|| find_child(node, "identifier"))
        .and_then(|name_node| node_text(content, name_node).map(normalize_sql_identifier))?;
    let table_name = find_child(node, "object_reference")
        .and_then(|reference| object_reference_parts(content, reference))
        .map(|(_, table)| table);
    let mut metadata = base_metadata("schema_structure");
    insert_string(&mut metadata, "index_name", &index_name);
    if let Some(table) = table_name {
        insert_string(&mut metadata, "table_name", &table);
    }
    metadata.insert(
        "unique".to_string(),
        Value::Bool(has_child_kind(node, "keyword_unique")),
    );
    Some(fact_for_node(
        file_path,
        INDEX_DEFINITION_PATTERN_ID,
        "create_index",
        node,
        metadata,
    ))
}

fn column_definition_fact(
    file_path: &str,
    content: &str,
    node: Node<'_>,
) -> Option<StructuralFact> {
    let column_name = node
        .child_by_field_name("name")
        .or_else(|| find_child(node, "identifier"))
        .and_then(|name_node| node_text(content, name_node).map(normalize_sql_identifier))?;
    let type_name = column_type_name(content, node);
    let table_name = table_statement(node)
        .and_then(find_object_reference)
        .and_then(|reference| object_reference_parts(content, reference))
        .map(|(_, table)| table);

    let mut metadata = base_metadata("schema_structure");
    insert_string(&mut metadata, "column_name", &column_name);
    if let Some(type_name) = type_name {
        insert_string(&mut metadata, "type_name", &type_name);
    }
    if let Some(table) = table_name {
        insert_string(&mut metadata, "table_name", &table);
    }
    metadata.insert(
        "nullable".to_string(),
        Value::Bool(!column_is_not_null(node)),
    );
    metadata.insert(
        "has_default".to_string(),
        Value::Bool(column_has_default(node)),
    );
    Some(fact_for_node(
        file_path,
        COLUMN_DEFINITION_PATTERN_ID,
        "column_definition",
        node,
        metadata,
    ))
}

fn constraint_fact(file_path: &str, content: &str, node: Node<'_>) -> Option<StructuralFact> {
    let definition = find_child(node, "constraint")
        .or_else(|| find_child(node, "default_constraint"))
        .unwrap_or(node);
    let constraint_type = crate::sql::constraint_type(definition)?;
    let name_node = node
        .child_by_field_name("name")
        .or_else(|| definition.child_by_field_name("name"));
    let constraint_name =
        name_node.and_then(|name_node| node_text(content, name_node).map(normalize_sql_identifier));
    let table_name = table_statement(node)
        .and_then(find_object_reference)
        .and_then(|reference| object_reference_parts(content, reference))
        .map(|(_, table)| table);
    let column_names = match node.parent() {
        Some(column) if node.kind() == "column_index" => column
            .child_by_field_name("name")
            .and_then(|name| node_text(content, name))
            .map(normalize_sql_identifier)
            .into_iter()
            .collect(),
        _ => constraint_column_names(content, definition),
    };

    let mut metadata = base_metadata("schema_structure");
    insert_string(&mut metadata, "constraint_type", constraint_type);
    if let Some(name) = constraint_name {
        insert_string(&mut metadata, "constraint_name", &name);
    }
    if let Some(table) = table_name {
        insert_string(&mut metadata, "table_name", &table);
    }
    if !column_names.is_empty() {
        metadata.insert(
            "column_names".to_string(),
            Value::Array(column_names.into_iter().map(Value::String).collect()),
        );
    }
    Some(fact_for_node(
        file_path,
        CONSTRAINT_PATTERN_ID,
        "constraint",
        node,
        metadata,
    ))
}

fn foreign_key_fact(file_path: &str, content: &str, node: Node<'_>) -> Option<StructuralFact> {
    let table_name = table_statement(node)
        .and_then(find_object_reference)
        .and_then(|reference| object_reference_parts(content, reference))
        .map(|(_, table)| table);
    let column_names = constraint_column_names(content, node);
    let clause = reference_clause(node)?;
    let references = referenced_table(clause)
        .and_then(|reference| object_reference_parts(content, reference))?;
    let referenced_columns = referenced_column_names(content, clause);

    let mut metadata = base_metadata("schema_structure");
    if let Some(table) = table_name {
        insert_string(&mut metadata, "table_name", &table);
    }
    if !column_names.is_empty() {
        metadata.insert(
            "column_names".to_string(),
            Value::Array(column_names.into_iter().map(Value::String).collect()),
        );
    }
    insert_string(&mut metadata, "referenced_table", &references.1);
    if let Some(schema) = references.0 {
        insert_string(&mut metadata, "referenced_schema", &schema);
    }
    if !referenced_columns.is_empty() {
        metadata.insert(
            "referenced_columns".to_string(),
            Value::Array(referenced_columns.into_iter().map(Value::String).collect()),
        );
    }
    Some(fact_for_node(
        file_path,
        FOREIGN_KEY_PATTERN_ID,
        "foreign_key",
        node,
        metadata,
    ))
}

/// `clauses` holds the siblings after the `SELECT`. The clauses of a query
/// follow it in the tree, up to the next `SELECT` of a set operation.
fn select_query_fact(file_path: &str, node: Node<'_>, clauses: &[Node<'_>]) -> StructuralFact {
    let end = clauses
        .iter()
        .position(|clause| matches!(clause.kind(), "select" | "statement" | ";"))
        .unwrap_or(clauses.len());
    let clauses = &clauses[..end];
    let mut flags = SelectClauseFlags::default();
    let mut source_count = 0;
    for clause in clauses {
        flags.record(clause.kind());
        if clause.kind() == "from" {
            let mut cursor = clause.walk();
            for inner in clause.named_children(&mut cursor) {
                flags.record(inner.kind());
            }
            source_count += query_sources(*clause).len();
        }
    }

    let mut metadata = base_metadata("query_structure");
    metadata.insert(
        "projection_count".to_string(),
        Value::Number(Number::from(count_select_projections(node))),
    );
    metadata.insert(
        "source_count".to_string(),
        Value::Number(Number::from(source_count)),
    );
    metadata.insert("has_where".to_string(), Value::Bool(flags.has_where));
    metadata.insert("has_group_by".to_string(), Value::Bool(flags.has_group_by));
    metadata.insert("has_order_by".to_string(), Value::Bool(flags.has_order_by));
    fact_for_node(file_path, SELECT_QUERY_PATTERN_ID, "select", node, metadata)
}

/// The sources a `FROM` reads, in order: each `relation`, and each joined
/// source without one, such as `CROSS APPLY f(x)`. A join in parentheses
/// counts as the sources inside it.
fn query_sources(from: Node<'_>) -> Vec<Node<'_>> {
    let mut sources = Vec::new();
    let mut pending: Vec<Node<'_>> = vec![from];
    while let Some(node) = pending.pop() {
        let mut cursor = node.walk();
        let mut inner: Vec<Node<'_>> = node
            .named_children(&mut cursor)
            .filter(|child| child.kind() == "relation" || is_join(child.kind()))
            .collect();
        if inner.is_empty() && node.id() != from.id() {
            sources.push(node);
        }
        inner.reverse();
        pending.extend(inner);
    }
    sources
}

fn is_join(kind: &str) -> bool {
    matches!(
        kind,
        "join" | "cross_join" | "apply_join" | "lateral_join" | "lateral_cross_join"
    )
}

#[derive(Default)]
struct SelectClauseFlags {
    has_where: bool,
    has_group_by: bool,
    has_order_by: bool,
}

impl SelectClauseFlags {
    fn record(&mut self, kind: &str) {
        match kind {
            "where" => self.has_where = true,
            "group_by" => self.has_group_by = true,
            "order_by" => self.has_order_by = true,
            _ => {}
        }
    }
}

fn cte_fact(
    file_path: &str,
    content: &str,
    node: Node<'_>,
    earlier: &[Node<'_>],
) -> Option<StructuralFact> {
    let cte_name = cte_name(content, node)?;
    let recursive = earlier
        .iter()
        .rev()
        .take_while(|sibling| sibling.kind() != "keyword_with")
        .any(|sibling| sibling.kind() == "keyword_recursive");

    let mut metadata = base_metadata("query_structure");
    insert_string(&mut metadata, "cte_name", &cte_name);
    metadata.insert("recursive".to_string(), Value::Bool(recursive));
    Some(fact_for_node(
        file_path,
        CTE_PATTERN_ID,
        "cte",
        node,
        metadata,
    ))
}

/// The first identifier of a CTE. The names in its column list follow.
fn cte_name(content: &str, cte: Node<'_>) -> Option<String> {
    find_child(cte, "identifier")
        .and_then(|name| node_text(content, name))
        .map(normalize_sql_identifier)
}

fn join_fact(
    file_path: &str,
    content: &str,
    node: Node<'_>,
    earlier: &[Node<'_>],
) -> StructuralFact {
    let join_type = join_type_name(node);
    let left_table = earlier
        .iter()
        .rfind(|sibling| sibling.kind() == "relation" || is_join(sibling.kind()))
        .and_then(|left| query_sources(*left).last().copied().or(Some(*left)))
        .and_then(|source| source_table_name(content, source));
    let right_table = find_child(node, "relation")
        .and_then(|right| query_sources(right).first().copied().or(Some(right)))
        .and_then(|source| source_table_name(content, source));

    let mut metadata = base_metadata("query_structure");
    insert_string(&mut metadata, "join_type", &join_type);
    if let Some(left) = left_table {
        insert_string(&mut metadata, "left_table", &left);
    }
    if let Some(right) = right_table {
        insert_string(&mut metadata, "right_table", &right);
    }
    fact_for_node(file_path, JOIN_PATTERN_ID, "join", node, metadata)
}

fn transaction_fact(file_path: &str, _content: &str, node: Node<'_>) -> Option<StructuralFact> {
    let transaction_kind = if has_child_kind(node, "keyword_begin")
        || has_child_kind(node, "keyword_start")
    {
        "begin"
    } else if has_child_kind(node, "keyword_commit") {
        "commit"
    } else if has_child_kind(node, "keyword_rollback") {
        "rollback"
    } else if has_child_kind(node, "keyword_release") {
        "release_savepoint"
    } else if has_child_kind(node, "keyword_save") || has_child_kind(node, "keyword_savepoint") {
        "savepoint"
    } else {
        "transaction"
    };

    let mut metadata = base_metadata("transaction_structure");
    insert_string(&mut metadata, "transaction_kind", transaction_kind);
    Some(fact_for_node(
        file_path,
        TRANSACTION_PATTERN_ID,
        "transaction",
        node,
        metadata,
    ))
}

fn update_statement_fact(file_path: &str, content: &str, node: Node<'_>) -> Option<StructuralFact> {
    let target = find_child(node, "relation").or_else(|| find_child(node, "object_reference"));
    let table_name = target.and_then(|target| {
        let reference = find_child(target, "object_reference").unwrap_or(target);
        written_table_name(content, reference, find_child(node, "from"))
    });
    let mut metadata = base_metadata("mutation_structure");
    if let Some(table) = table_name {
        insert_string(&mut metadata, "table_name", &table);
    }
    metadata.insert("has_where".to_string(), Value::Bool(has_where_clause(node)));
    Some(fact_for_node(
        file_path,
        UPDATE_STATEMENT_PATTERN_ID,
        "update",
        node,
        metadata,
    ))
}

fn insert_statement_fact(file_path: &str, content: &str, node: Node<'_>) -> Option<StructuralFact> {
    let table_name = node
        .child_by_field_name("name")
        .or_else(|| find_child(node, "object_reference"))
        .or_else(|| find_child(node, "relation"))
        .and_then(|relation| relation_table_name(content, relation));
    let mut metadata = base_metadata("mutation_structure");
    if let Some(table) = table_name {
        insert_string(&mut metadata, "table_name", &table);
    }
    metadata.insert(
        "has_values".to_string(),
        Value::Bool(has_child_kind(node, "keyword_values")),
    );
    metadata.insert(
        "has_select".to_string(),
        Value::Bool(has_child_kind(node, "select")),
    );
    Some(fact_for_node(
        file_path,
        INSERT_STATEMENT_PATTERN_ID,
        "insert",
        node,
        metadata,
    ))
}

/// Whether a write has its own `WHERE`, directly or in its `FROM`. The `WHERE`
/// of a subquery does not count.
fn has_where_clause(node: Node<'_>) -> bool {
    find_child(node, "where").is_some() || find_child(node, "from").is_some_and(has_where_clause)
}

/// The table a write changes. T-SQL `DELETE a FROM accounts a JOIN ...` and
/// `UPDATE a SET ... FROM accounts a` name it through an alias in `FROM`.
fn written_table_name(content: &str, target: Node<'_>, from: Option<Node<'_>>) -> Option<String> {
    let (schema, name) = object_reference_parts(content, target)?;
    if schema.is_some() {
        return Some(name);
    }
    from.and_then(|from| aliased_table_name(content, from, &name))
        .or(Some(name))
}

fn aliased_table_name(content: &str, from: Node<'_>, alias: &str) -> Option<String> {
    query_sources(from)
        .into_iter()
        .find(|relation| {
            relation
                .child_by_field_name("alias")
                .and_then(|name| node_text(content, name))
                .is_some_and(|name| normalize_sql_identifier(name).eq_ignore_ascii_case(alias))
        })
        .and_then(|relation| relation_table_name(content, relation))
}

fn delete_statement_fact(file_path: &str, content: &str, node: Node<'_>) -> Option<StructuralFact> {
    // Grammar places FROM/WHERE as siblings under `statement`, not under `delete`.
    let statement = node
        .parent()
        .filter(|parent| matches!(parent.kind(), "statement" | "subquery"))
        .unwrap_or(node);
    let from = find_child(statement, "from");
    let table_name = match statement.child_by_field_name("target") {
        Some(target) => written_table_name(content, target, from),
        None => from.and_then(|from| {
            let target =
                find_child(from, "object_reference").or_else(|| find_child(from, "relation"))?;
            if target.kind() == "relation" {
                return relation_table_name(content, target);
            }
            written_table_name(content, target, find_child(from, "from"))
        }),
    };
    let mut metadata = base_metadata("mutation_structure");
    if let Some(table) = table_name {
        insert_string(&mut metadata, "table_name", &table);
    }
    metadata.insert(
        "has_where".to_string(),
        Value::Bool(has_where_clause(statement)),
    );
    Some(fact_for_node(
        file_path,
        DELETE_STATEMENT_PATTERN_ID,
        "delete",
        statement,
        metadata,
    ))
}

fn procedure_definition_fact(
    file_path: &str,
    content: &str,
    node: Node<'_>,
) -> Option<StructuralFact> {
    let routine_name = routine_name(content, find_object_reference(node)?)?;
    let mut metadata = base_metadata("schema_structure");
    insert_string(&mut metadata, "routine_name", &routine_name);
    metadata.insert(
        "parameter_count".to_string(),
        Value::Number(Number::from(count_routine_parameters(content, node))),
    );
    Some(fact_for_node(
        file_path,
        PROCEDURE_DEFINITION_PATTERN_ID,
        "create_procedure",
        node,
        metadata,
    ))
}

fn function_definition_fact(
    file_path: &str,
    content: &str,
    node: Node<'_>,
) -> Option<StructuralFact> {
    let routine_name = routine_name(content, find_object_reference(node)?)?;
    let mut metadata = base_metadata("schema_structure");
    insert_string(&mut metadata, "routine_name", &routine_name);
    metadata.insert(
        "parameter_count".to_string(),
        Value::Number(Number::from(count_routine_parameters(content, node))),
    );
    Some(fact_for_node(
        file_path,
        FUNCTION_DEFINITION_PATTERN_ID,
        "create_function",
        node,
        metadata,
    ))
}

fn count_routine_parameters(content: &str, node: Node<'_>) -> usize {
    if let Some(parameters) = find_child(node, "tsql_parameter_declarations") {
        return count_direct_children(parameters, "tsql_parameter");
    }
    if let Some(arguments) = find_child(node, "function_arguments") {
        let declared = count_direct_children(arguments, "function_argument");
        if declared > 0 || !arguments.has_error() {
            return declared;
        }
    }
    let body_start = find_child(node, "function_body").map(|child| child.start_byte());
    let returns_start = find_child(node, "keyword_returns").map(|child| child.start_byte());
    let region_end = [body_start, returns_start]
        .into_iter()
        .flatten()
        .min()
        .unwrap_or_else(|| node.end_byte());
    let start = node.start_byte().min(content.len());
    let end = region_end.min(content.len()).max(start);
    count_parameter_sigils(&content[start..end])
}

fn count_parameter_sigils(region: &str) -> usize {
    let bytes = region.as_bytes();
    (0..bytes.len())
        .filter(|&index| {
            bytes[index] == b'@'
                && bytes
                    .get(index + 1)
                    .is_some_and(|next| next.is_ascii_alphanumeric() || *next == b'_')
                && match index.checked_sub(1) {
                    None => true,
                    Some(prev) => {
                        bytes[prev].is_ascii_whitespace()
                            || bytes[prev] == b'('
                            || bytes[prev] == b','
                    }
                }
        })
        .count()
}

fn window_definition_fact(
    file_path: &str,
    content: &str,
    node: Node<'_>,
) -> Option<StructuralFact> {
    let mut metadata = base_metadata("query_structure");
    match node.kind() {
        "window_clause" => {
            insert_string(&mut metadata, "window_kind", "window_clause");
            if let Some(name) = find_child(node, "identifier")
                .and_then(|identifier| node_text(content, identifier))
                .map(str::trim)
                .filter(|name| !name.is_empty())
                .map(normalize_sql_identifier)
            {
                insert_string(&mut metadata, "window_name", &name);
            }
        }
        "window_function" => {
            insert_string(&mut metadata, "window_kind", "window_function");
            if let Some(name) = find_child(node, "invocation")
                .and_then(|invocation| find_child(invocation, "object_reference"))
                .or_else(|| find_child(node, "identifier"))
                .and_then(|name_node| {
                    if name_node.kind() == "object_reference" {
                        object_reference_parts(content, name_node).map(|(_, table)| table)
                    } else {
                        node_text(content, name_node)
                            .map(str::trim)
                            .filter(|value| !value.is_empty())
                            .map(normalize_sql_identifier)
                    }
                })
            {
                insert_string(&mut metadata, "function_name", &name);
            }
        }
        _ => return None,
    }
    metadata.insert(
        "has_partition_by".to_string(),
        Value::Bool(has_child_kind(node, "partition_by")),
    );
    metadata.insert(
        "has_order_by".to_string(),
        Value::Bool(has_child_kind(node, "order_by")),
    );
    Some(fact_for_node(
        file_path,
        WINDOW_DEFINITION_PATTERN_ID,
        "window",
        node,
        metadata,
    ))
}

fn merge_statement_fact(file_path: &str, content: &str, node: Node<'_>) -> Option<StructuralFact> {
    let target_table = node
        .child_by_field_name("target")
        .and_then(|target| object_reference_parts(content, target))
        .map(|(_, table)| table)?;
    let source = node.child_by_field_name("source")?;
    if source.kind() != "merge_values_source" {
        return None;
    }

    let mut has_when_matched = false;
    let mut has_when_not_matched = false;
    let mut cursor = node.walk();
    for child in node.children(&mut cursor) {
        if child.kind() != "when_clause" || !has_child_kind(child, "keyword_matched") {
            continue;
        }
        if has_child_kind(child, "keyword_not") {
            has_when_not_matched = true;
        } else {
            has_when_matched = true;
        }
    }

    let mut metadata = base_metadata("mutation_structure");
    insert_string(&mut metadata, "target_table", &target_table);
    insert_string(&mut metadata, "source_kind", "values");
    metadata.insert(
        "has_when_matched".to_string(),
        Value::Bool(has_when_matched),
    );
    metadata.insert(
        "has_when_not_matched".to_string(),
        Value::Bool(has_when_not_matched),
    );
    Some(fact_for_node(
        file_path,
        MERGE_STATEMENT_PATTERN_ID,
        "merge",
        node,
        metadata,
    ))
}

/// `MERGE` with a table or query source: the grammar inlines this form into
/// its `statement` node.
fn inline_merge_statement_fact(
    file_path: &str,
    content: &str,
    node: Node<'_>,
) -> Option<StructuralFact> {
    let mut cursor = node.walk();
    let references = node
        .children(&mut cursor)
        .filter(|child| child.kind() == "object_reference")
        .collect::<Vec<_>>();
    let target_table = object_reference_parts(content, *references.first()?)?.1;
    let (source_kind, source_table) = match find_child(node, "subquery") {
        Some(_) => ("query", None),
        None => (
            "table",
            references
                .get(1)
                .and_then(|reference| object_reference_parts(content, *reference))
                .map(|(_, table)| table),
        ),
    };
    let mut when_matched = false;
    let mut when_not_matched = false;
    let mut cursor = node.walk();
    for clause in node
        .children(&mut cursor)
        .filter(|child| child.kind() == "when_clause")
    {
        if find_child(clause, "keyword_not").is_some() {
            when_not_matched = true;
        } else {
            when_matched = true;
        }
    }
    let mut metadata = base_metadata("mutation_structure");
    insert_string(&mut metadata, "target_table", &target_table);
    insert_string(&mut metadata, "source_kind", source_kind);
    if let Some(source_table) = source_table {
        insert_string(&mut metadata, "source_table", &source_table);
    }
    metadata.insert("has_when_matched".to_string(), Value::Bool(when_matched));
    metadata.insert(
        "has_when_not_matched".to_string(),
        Value::Bool(when_not_matched),
    );
    Some(fact_for_node(
        file_path,
        MERGE_STATEMENT_PATTERN_ID,
        "merge",
        node,
        metadata,
    ))
}

/// Facts for PostgreSQL DDL objects: policies, extensions, sequences,
/// types, and roles.
fn ddl_object_fact(file_path: &str, content: &str, node: Node<'_>) -> Option<StructuralFact> {
    let mut cursor = node.walk();
    let references = node
        .children(&mut cursor)
        .filter(|child| child.kind() == "object_reference")
        .collect::<Vec<_>>();
    let named = |reference: Option<&Node<'_>>| {
        reference.and_then(|reference| object_reference_parts(content, *reference))
    };
    let identifier = || {
        find_child(node, "identifier")
            .and_then(|name| node_text(content, name))
            .map(normalize_sql_identifier)
    };
    let mut metadata = base_metadata("schema_structure");
    let (pattern_id, capture) = match node.kind() {
        "create_policy" => {
            let (_, policy) = named(references.first())?;
            insert_string(&mut metadata, "policy_name", &policy);
            if let Some((schema, table)) = named(references.get(1)) {
                insert_string(&mut metadata, "table_name", &table);
                if let Some(schema) = schema {
                    insert_string(&mut metadata, "schema_name", &schema);
                }
            }
            (POLICY_DEFINITION_PATTERN_ID, "create_policy")
        }
        "create_extension" => {
            insert_string(&mut metadata, "extension_name", &identifier()?);
            metadata.insert(
                "if_not_exists".to_string(),
                Value::Bool(find_child(node, "keyword_exists").is_some()),
            );
            (EXTENSION_PATTERN_ID, "create_extension")
        }
        "create_sequence" => {
            let (schema, sequence) = named(references.first())?;
            insert_string(&mut metadata, "sequence_name", &sequence);
            if let Some(schema) = schema {
                insert_string(&mut metadata, "schema_name", &schema);
            }
            if let Some(start) = node
                .child_by_field_name("start")
                .and_then(|start| node_text(content, start))
                .and_then(|start| start.trim().parse::<i64>().ok())
            {
                metadata.insert("start".to_string(), Value::Number(Number::from(start)));
            }
            (SEQUENCE_DEFINITION_PATTERN_ID, "create_sequence")
        }
        "create_type" => {
            let (schema, type_name) = named(references.first())?;
            insert_string(&mut metadata, "type_name", &type_name);
            if let Some(schema) = schema {
                insert_string(&mut metadata, "schema_name", &schema);
            }
            let type_kind = if let Some(elements) = find_child(node, "enum_elements") {
                let mut cursor = elements.walk();
                let values = elements
                    .children_by_field_name("enum_element", &mut cursor)
                    .filter_map(|value| node_text(content, value))
                    .filter_map(crate::sql::helpers::sql_string_literal_text)
                    .collect::<Vec<_>>();
                insert_string_array(&mut metadata, "enum_values", values);
                "enum"
            } else if find_child(node, "column_definitions").is_some() {
                "composite"
            } else {
                "other"
            };
            insert_string(&mut metadata, "type_kind", type_kind);
            (TYPE_DEFINITION_PATTERN_ID, "create_type")
        }
        "create_role" => {
            let name = node
                .named_children(&mut node.walk())
                .find(|child| matches!(child.kind(), "identifier" | "literal"))
                .and_then(|name| node_text(content, name))?;
            let name = normalize_sql_identifier(name.trim_matches('\''));
            insert_string(&mut metadata, "role_name", &name);
            (ROLE_DEFINITION_PATTERN_ID, "create_role")
        }
        _ => return None,
    };
    Some(fact_for_node(
        file_path, pattern_id, capture, node, metadata,
    ))
}

fn join_type_name(node: Node<'_>) -> String {
    if find_child(node, "keyword_apply").is_some() {
        return if find_child(node, "keyword_outer").is_some() {
            "outer_apply".to_string()
        } else {
            "cross_apply".to_string()
        };
    }
    for kind in [
        "keyword_inner",
        "keyword_left",
        "keyword_right",
        "keyword_full",
        "keyword_cross",
    ] {
        if find_child(node, kind).is_some() {
            return kind.strip_prefix("keyword_").unwrap_or(kind).to_string();
        }
    }
    "inner".to_string()
}

/// The nodes of a column's own constraints: its children, and the children of
/// each `CONSTRAINT name ...` wrapper. Nodes inside a `CHECK` expression or a
/// type are not constraints of the column.
fn column_constraint_nodes(column: Node<'_>) -> Vec<Node<'_>> {
    let mut nodes = Vec::new();
    let mut cursor = column.walk();
    for child in column
        .children(&mut cursor)
        .filter(|child| !child.is_missing())
    {
        if child.kind() == "named_column_constraint" {
            let mut cursor = child.walk();
            nodes.extend(child.children(&mut cursor));
        } else {
            nodes.push(child);
        }
    }
    nodes
}

fn column_is_not_null(node: Node<'_>) -> bool {
    let nodes = column_constraint_nodes(node);
    nodes.iter().any(|node| node.kind() == "keyword_primary")
        || nodes
            .windows(2)
            .any(|pair| pair[0].kind() == "keyword_not" && pair[1].kind() == "keyword_null")
}

fn column_has_default(node: Node<'_>) -> bool {
    let nodes = column_constraint_nodes(node);
    nodes.iter().enumerate().any(|(index, node)| {
        node.kind() == "keyword_default" && !(index > 0 && nodes[index - 1].kind() == "keyword_set")
    })
}

fn column_type_name(content: &str, node: Node<'_>) -> Option<String> {
    crate::sql::types::column_type(content, node)
}

/// The node that directly holds `REFERENCES`: the constraint, the column, or
/// the column's `CONSTRAINT name ...` wrapper.
fn reference_clause(node: Node<'_>) -> Option<Node<'_>> {
    if find_child(node, "keyword_references").is_some() {
        return Some(node);
    }
    let mut cursor = node.walk();
    node.children(&mut cursor).find(|child| {
        child.kind() == "named_column_constraint"
            && find_child(*child, "keyword_references").is_some()
    })
}

fn referenced_table(clause: Node<'_>) -> Option<Node<'_>> {
    let mut cursor = clause.walk();
    clause
        .children(&mut cursor)
        .skip_while(|child| child.kind() != "keyword_references")
        .find(|child| child.kind() == "object_reference")
}

fn constraint_column_names(content: &str, node: Node<'_>) -> Vec<String> {
    if let Some(columns) = find_child(node, "ordered_columns") {
        return collect_ordered_column_names(content, columns);
    }
    let mut cursor = node.walk();
    let excluded = node
        .children(&mut cursor)
        .filter(|child| child.kind() == "field");
    std::iter::once(node)
        .chain(excluded)
        .filter_map(|owner| owner.child_by_field_name("column"))
        .filter_map(|column| node_text(content, column))
        .map(normalize_sql_identifier)
        .collect()
}

fn collect_ordered_column_names(content: &str, node: Node<'_>) -> Vec<String> {
    let mut names = Vec::new();
    let mut cursor = node.walk();
    for child in node.children(&mut cursor) {
        if child.kind() == "column"
            && let Some(name) = child
                .child_by_field_name("name")
                .or_else(|| find_child(child, "identifier"))
            && let Some(name) = node_text(content, name)
        {
            names.push(normalize_sql_identifier(name));
        }
    }
    names
}

fn referenced_column_names(content: &str, node: Node<'_>) -> Vec<String> {
    let mut names = Vec::new();
    let mut after_reference = false;
    let mut cursor = node.walk();
    for child in node.children(&mut cursor) {
        match child.kind() {
            "keyword_references" => after_reference = true,
            "object_reference" if after_reference => {}
            "identifier" if after_reference => {
                if let Some(name) = node_text(content, child) {
                    names.push(normalize_sql_identifier(name));
                }
            }
            _ => {}
        }
    }
    names
}

fn collect_identifier_names(content: &str, node: Node<'_>) -> Vec<String> {
    if node.kind() == "identifier" {
        return node_text(content, node)
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(normalize_sql_identifier)
            .into_iter()
            .collect();
    }

    let mut names = Vec::new();
    let mut cursor = node.walk();
    for child in node.children(&mut cursor) {
        if child.kind() == "identifier"
            && let Some(name) = node_text(content, child)
                .map(str::trim)
                .filter(|s| !s.is_empty())
        {
            names.push(normalize_sql_identifier(name));
        }
    }
    names
}

fn collect_source_tables_in_node(node: Node<'_>, content: &str) -> Vec<String> {
    let mut tables = Vec::new();
    collect_relation_names(node, content, &[], &mut tables, 0);
    tables.sort();
    tables.dedup();
    tables
}

/// Collect the tables a query reads: `relation` nodes, and table references
/// written directly in a `FROM`, `JOIN`, or `TABLE t` query. Column qualifiers, function names,
/// and cast types are not tables, and a name in `query_names` is a CTE.
fn collect_relation_names(
    node: Node<'_>,
    content: &str,
    query_names: &[String],
    tables: &mut Vec<String>,
    depth: u32,
) {
    if !should_visit_tree_depth(depth) {
        return;
    }
    let Some(child_depth) = child_tree_depth(depth) else {
        return;
    };
    let children: Vec<Node<'_>> = node.children(&mut node.walk()).collect();
    let mut query_names = query_names.to_vec();
    if children
        .iter()
        .any(|child| child.kind() == "keyword_recursive")
    {
        query_names.extend(
            children
                .iter()
                .filter(|child| child.kind() == "cte")
                .filter_map(|cte| cte_name(content, *cte)),
        );
    }
    let reads_whole_table = children.iter().any(|child| child.kind() == "keyword_table");
    let holds_sources =
        matches!(node.kind(), "from" | "relation") || is_join(node.kind()) || reads_whole_table;
    for child in children {
        if child.kind() == "object_reference"
            && holds_sources
            && let Some((schema, name)) = object_reference_parts(content, child)
        {
            let is_query_name = schema.is_none()
                && query_names
                    .iter()
                    .any(|query_name| query_name.eq_ignore_ascii_case(&name));
            if !is_query_name {
                tables.push(name);
            }
            continue;
        }
        if child.kind() != "cte" {
            collect_relation_names(child, content, &query_names, tables, child_depth);
            continue;
        }
        let name = cte_name(content, child);
        let reads_itself = has_child_kind(child, "set_operation");
        if reads_itself {
            query_names.extend(name.clone());
        }
        collect_relation_names(child, content, &query_names, tables, child_depth);
        if !reads_itself {
            query_names.extend(name);
        }
    }
}

/// The table of a `relation`, or of the `relation` a join holds.
fn source_table_name(content: &str, source: Node<'_>) -> Option<String> {
    let relation = match source.kind() {
        "relation" => source,
        _ => find_child(source, "relation")?,
    };
    relation_table_name(content, relation)
}

fn relation_table_name(content: &str, node: Node<'_>) -> Option<String> {
    if node.kind() == "relation" {
        return find_child(node, "object_reference")
            .and_then(|reference| object_reference_parts(content, reference))
            .map(|(_, table)| table);
    }
    object_reference_parts(content, node).map(|(_, table)| table)
}

fn object_reference_parts(content: &str, node: Node<'_>) -> Option<(Option<String>, String)> {
    if let Some(schema_node) = node.child_by_field_name("schema") {
        let schema = normalize_sql_identifier(node_text(content, schema_node)?);
        let name_node = node
            .child_by_field_name("name")
            .or_else(|| find_child(node, "identifier"))?;
        let name = normalize_sql_identifier(node_text(content, name_node)?);
        return Some((Some(schema), name));
    }

    let identifiers = collect_identifier_names(content, node);
    match identifiers.as_slice() {
        [name] => Some((None, name.clone())),
        [schema, name] => Some((Some(schema.clone()), name.clone())),
        _ => node_text(content, node).map(|text| (None, normalize_sql_identifier(text))),
    }
}

fn count_select_projections(node: Node<'_>) -> usize {
    let mut count = 0;
    let mut cursor = node.walk();
    for child in node.children(&mut cursor) {
        if child.kind() == "select_expression" {
            count += count_select_expression_projections(child);
        }
    }
    count
}

fn count_select_expression_projections(node: Node<'_>) -> usize {
    let terms = count_direct_children(node, "term");
    let all_fields = count_direct_children(node, "all_fields");
    terms.max(all_fields).max(1)
}

/// The CREATE TABLE or ALTER TABLE statement a column or constraint belongs to.
fn table_statement(node: Node<'_>) -> Option<Node<'_>> {
    ancestor_of_kind(node, "create_table").or_else(|| ancestor_of_kind(node, "alter_table"))
}

/// A routine's declared name. A T-SQL parameter list without parentheses makes
/// the grammar recover inside the reference, so the name is then the first
/// dotted token of its text.
fn routine_name(content: &str, reference: Node<'_>) -> Option<String> {
    if reference.has_error() {
        let token = node_text(content, reference)?.split_whitespace().next()?;
        let name = token.rsplit('.').next()?;
        return (!name.is_empty()).then(|| normalize_sql_identifier(name));
    }
    object_reference_parts(content, reference).map(|(_, name)| name)
}

fn ancestor_of_kind<'a>(mut node: Node<'a>, kind: &str) -> Option<Node<'a>> {
    while let Some(parent) = node.parent() {
        if parent.kind() == kind {
            return Some(parent);
        }
        node = parent;
    }
    None
}

fn find_object_reference(node: Node<'_>) -> Option<Node<'_>> {
    find_child(node, "object_reference")
}

fn find_child<'a>(node: Node<'a>, kind: &str) -> Option<Node<'a>> {
    let mut cursor = node.walk();
    node.children(&mut cursor)
        .find(|&child| child.kind() == kind)
}

fn find_descendant<'a>(node: Node<'a>, kind: &str) -> Option<Node<'a>> {
    find_descendant_at_depth(node, kind, 0)
}

fn find_descendant_at_depth<'a>(node: Node<'a>, kind: &str, depth: u32) -> Option<Node<'a>> {
    if !should_visit_tree_depth(depth) {
        return None;
    }
    if node.kind() == kind {
        return Some(node);
    }
    let child_depth = child_tree_depth(depth)?;
    let mut cursor = node.walk();
    for child in node.children(&mut cursor) {
        if let Some(found) = find_descendant_at_depth(child, kind, child_depth) {
            return Some(found);
        }
    }
    None
}

fn find_descendant_after<'a>(
    node: Node<'a>,
    kind: &str,
    after_byte: usize,
    depth: u32,
) -> Option<Node<'a>> {
    if !should_visit_tree_depth(depth) {
        return None;
    }
    let child_depth = child_tree_depth(depth)?;
    let mut cursor = node.walk();
    for child in node.children(&mut cursor) {
        if child.end_byte() <= after_byte {
            continue;
        }
        if child.kind() == kind && child.start_byte() >= after_byte {
            return Some(child);
        }
        if let Some(found) = find_descendant_after(child, kind, after_byte, child_depth) {
            return Some(found);
        }
    }
    None
}

fn first_child_kind(node: Node<'_>, kinds: &[&str]) -> Option<String> {
    let mut cursor = node.walk();
    for child in node.children(&mut cursor) {
        if kinds.contains(&child.kind()) {
            return Some(child.kind().to_string());
        }
    }
    None
}

fn direct_child_kinds<'a>(node: Node<'_>, kinds: &[&'a str]) -> Vec<&'a str> {
    let mut cursor = node.walk();
    node.children(&mut cursor)
        .filter_map(|child| kinds.iter().copied().find(|kind| *kind == child.kind()))
        .collect()
}

fn insert_string_array(metadata: &mut HashMap<String, Value>, key: &str, values: Vec<String>) {
    metadata.insert(
        key.to_string(),
        Value::Array(values.into_iter().map(Value::String).collect()),
    );
}

fn has_child_kind(node: Node<'_>, child_kind: &str) -> bool {
    has_child_kind_at_depth(node, child_kind, 0)
}

fn has_child_kind_at_depth(node: Node<'_>, child_kind: &str, depth: u32) -> bool {
    if !should_visit_tree_depth(depth) {
        return false;
    }
    if node.kind() == child_kind {
        return true;
    }
    let Some(child_depth) = child_tree_depth(depth) else {
        return false;
    };
    let mut cursor = node.walk();
    for child in node.children(&mut cursor) {
        if has_child_kind_at_depth(child, child_kind, child_depth) {
            return true;
        }
    }
    false
}

fn count_direct_children(node: Node<'_>, child_kind: &str) -> usize {
    let mut cursor = node.walk();
    node.children(&mut cursor)
        .filter(|child| child.kind() == child_kind)
        .count()
}

fn fact_for_node(
    file_path: &str,
    pattern_id: &str,
    capture_name: &str,
    node: Node<'_>,
    metadata: HashMap<String, Value>,
) -> StructuralFact {
    shared_fact_for_node(file_path, "sql", pattern_id, capture_name, node, metadata)
}

fn node_text<'a>(content: &'a str, node: Node<'_>) -> Option<&'a str> {
    content.get(node.start_byte()..node.end_byte())
}

#[cfg(test)]
mod parameter_count_tests {
    use super::*;
    use tree_sitter::Parser;

    fn parameter_count(source: &str, routine_name: &str) -> u64 {
        let mut parser = Parser::new();
        parser
            .set_language(&tree_sitter_sequel::LANGUAGE.into())
            .expect("load SQL grammar");
        let tree = parser.parse(source, None).expect("parse SQL");
        let facts = collect_sql_structural_facts("sql", &tree, "x.sql", source, &[]);
        facts
            .into_iter()
            .filter_map(|fact| fact.metadata)
            .find(|metadata| {
                metadata.get("routine_name").and_then(Value::as_str) == Some(routine_name)
            })
            .and_then(|metadata| metadata.get("parameter_count").and_then(Value::as_u64))
            .unwrap_or_else(|| panic!("no parameter_count for {routine_name}"))
    }

    #[test]
    fn parenless_procedure_one_parameter_counts_one() {
        let source = "CREATE PROCEDURE dbo.MarkWorker\n    @Id INT\nAS\nBEGIN\n    SELECT 1;\nEND;";
        assert_eq!(parameter_count(source, "MarkWorker"), 1);
    }

    #[test]
    fn parenthesized_procedure_two_parameters_counts_two() {
        let source = "CREATE PROCEDURE dbo.TwoParams (@Id INT, @Name NVARCHAR(50))\nAS\nBEGIN\n    SELECT 1;\nEND;";
        assert_eq!(parameter_count(source, "TwoParams"), 2);
    }

    #[test]
    fn parenthesized_procedure_one_parameter_counts_one() {
        let source = "CREATE PROCEDURE dbo.OneParen (@Id INT)\nAS\nBEGIN\n    SELECT 1;\nEND;";
        assert_eq!(parameter_count(source, "OneParen"), 1);
    }

    #[test]
    fn parenless_procedure_no_parameters_counts_zero() {
        let source = "CREATE PROCEDURE dbo.NoParams\nAS\nBEGIN\n    SELECT 1;\nEND;";
        assert_eq!(parameter_count(source, "NoParams"), 0);
    }

    #[test]
    fn function_one_parameter_counts_one() {
        let source = "CREATE FUNCTION dbo.WorkerLabel(@Id INT)\nRETURNS NVARCHAR(100)\nAS\nBEGIN\n    RETURN N'worker';\nEND;";
        assert_eq!(parameter_count(source, "WorkerLabel"), 1);
    }

    #[test]
    fn function_two_parameters_counts_two() {
        let source = "CREATE FUNCTION dbo.TwoArg(@Id INT, @N NVARCHAR(50))\nRETURNS INT\nAS\nBEGIN\n    RETURN 1;\nEND;";
        assert_eq!(parameter_count(source, "TwoArg"), 2);
    }
}
