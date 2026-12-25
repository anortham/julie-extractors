//! Schema object extraction (tables, views, indexes, triggers, domains, types).
//!
//! Handles extraction of CREATE statements for schema-level database objects:
//! - Tables (with column extraction delegated to constraints module)
//! - Views
//! - Indexes
//! - Triggers
//! - Schemas
//! - Domains
//! - Types (including ENUMs)

use crate::base::{BaseExtractor, NormalizedSpan, Symbol, SymbolKind, SymbolOptions};
use crate::sql::body_spans;
use crate::sql::helpers::{CREATE_VIEW_RE, normalize_sql_identifier};
use crate::sql::virtual_tables::virtual_columns;
use regex::Regex;
use serde_json::Value;
use std::collections::HashMap;
use std::sync::LazyLock;
use tree_sitter::Node;

// Invariant for every `expect` below: the pattern is a compile-time regex
// literal validated by the test suite, so `Regex::new` cannot fail at runtime.
static DOMAIN_CHECK_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)CHECK\s*\(([^)]+(?:\([^)]*\)[^)]*)*)\)")
        .expect("DOMAIN_CHECK_RE literal regex must compile")
});
static SEQUENCE_START_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"START\s+WITH\s+(\d+)").expect("SEQUENCE_START_RE literal regex must compile")
});
static SEQUENCE_INCREMENT_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"INCREMENT\s+BY\s+(\d+)").expect("SEQUENCE_INCREMENT_RE literal regex must compile")
});
static SEQUENCE_MIN_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"MINVALUE\s+(\d+)").expect("SEQUENCE_MIN_RE literal regex must compile")
});
static SEQUENCE_MAX_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"MAXVALUE\s+(\d+)").expect("SEQUENCE_MAX_RE literal regex must compile")
});
static SEQUENCE_CACHE_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"CACHE\s+(\d+)").expect("SEQUENCE_CACHE_RE literal regex must compile")
});

/// Extract table definition from CREATE TABLE statement
pub(super) fn extract_table_definition(
    base: &mut BaseExtractor,
    node: Node,
    parent_id: Option<&str>,
) -> Option<Symbol> {
    let table_name_node = declared_object_name_node(base, node)
        .or_else(|| base.find_child_by_type(&node, "identifier"))
        .or_else(|| base.find_child_by_type(&node, "table_name"))?;
    let table_name = normalize_sql_identifier(&base.get_node_text(&table_name_node));

    let signature = extract_table_signature(base, node);

    let mut metadata = HashMap::new();
    metadata.insert("isTable".to_string(), Value::Bool(true));

    let options = SymbolOptions {
        signature,
        visibility: Some(crate::base::Visibility::Public),
        parent_id: parent_id.map(|s| s.to_string()),
        doc_comment: base.find_doc_comment(&node),
        metadata: Some(metadata),
        annotations: Vec::new(),
    };

    let mut symbol = base.create_symbol(&node, table_name, SymbolKind::Class, options);
    if let Some(columns) = base.find_child_by_type(&node, "column_definitions") {
        base.set_body_span(&mut symbol, Some(NormalizedSpan::from_node(&columns)));
    }
    Some(symbol)
}

/// Extract table signature showing column count
pub(super) fn extract_table_signature(base: &mut BaseExtractor, node: Node) -> Option<String> {
    let name_node = declared_object_name_node(base, node)
        .or_else(|| base.find_child_by_type(&node, "identifier"))
        .or_else(|| base.find_child_by_type(&node, "table_name"))?;
    let table_name = normalize_sql_identifier(&base.get_node_text(&name_node));

    // Count columns for a brief signature
    let mut column_count = 0;
    base.traverse_tree(&node, &mut |child_node| {
        if child_node.kind() == "column_definition" {
            column_count += 1;
        }
    });

    Some(format!(
        "CREATE TABLE {} ({} columns)",
        table_name, column_count
    ))
}

/// Extract view from CREATE VIEW statement
pub(super) fn extract_view(
    base: &mut BaseExtractor,
    node: Node,
    parent_id: Option<&str>,
) -> Option<Symbol> {
    if matches!(
        node.kind(),
        "create_view" | "create_materialized_view" | "alter_view"
    ) && let Some(name_node) = declared_object_name_node(base, node)
        .or_else(|| base.find_child_by_type(&node, "identifier"))
        .or_else(|| base.find_child_by_type(&node, "view_name"))
    {
        let name = normalize_sql_identifier(&base.get_node_text(&name_node));
        let materialized = node.kind() == "create_materialized_view";
        let mut metadata = HashMap::new();
        metadata.insert("isView".to_string(), serde_json::Value::Bool(true));
        if materialized {
            metadata.insert("isMaterialized".to_string(), serde_json::Value::Bool(true));
        }
        let keyword = match node.kind() {
            "create_materialized_view" => "CREATE MATERIALIZED VIEW",
            "alter_view" => "ALTER VIEW",
            _ => "CREATE VIEW",
        };

        let options = SymbolOptions {
            signature: Some(format!("{keyword} {name}")),
            visibility: Some(crate::base::Visibility::Public),
            parent_id: parent_id.map(|s| s.to_string()),
            doc_comment: base.find_doc_comment(&node),
            metadata: Some(metadata),
            annotations: Vec::new(),
        };

        let mut symbol = base.create_symbol(&node, name, SymbolKind::Interface, options);
        body_spans::finalize_sql_callable_symbol(base, &mut symbol);
        return Some(symbol);
    }

    let node_text = base.get_node_text(&node);

    // Extract views from ERROR nodes
    if let Some(captures) = CREATE_VIEW_RE.captures(&node_text)
        && let Some(view_name) = captures.get(1)
    {
        let name = view_name.as_str().to_string();

        let mut metadata = HashMap::new();
        metadata.insert("isView".to_string(), serde_json::Value::Bool(true));
        metadata.insert(
            "extractedFromError".to_string(),
            serde_json::Value::Bool(true),
        );

        let options = SymbolOptions {
            signature: Some(format!("CREATE VIEW {}", name)),
            visibility: Some(crate::base::Visibility::Public),
            parent_id: parent_id.map(|s| s.to_string()),
            doc_comment: base.find_doc_comment(&node),
            metadata: Some(metadata),
            annotations: Vec::new(),
        };

        let mut symbol = base.create_symbol(&node, name, SymbolKind::Interface, options);
        body_spans::finalize_sql_callable_symbol(base, &mut symbol);
        return Some(symbol);
    }

    None
}

/// Extract index from CREATE INDEX statement. The signature is rebuilt from
/// the grammar: `CREATE [UNIQUE] INDEX name ON schema.table [USING method]
/// (columns) [INCLUDE (columns)] [WHERE predicate]`.
pub(super) fn extract_index(
    base: &mut BaseExtractor,
    node: Node,
    parent_id: Option<&str>,
) -> Option<Symbol> {
    let name_node = node
        .child_by_field_name("column")
        .or_else(|| base.find_child_by_type(&node, "identifier"))
        .or_else(|| base.find_child_by_type(&node, "index_name"))?;
    let name = normalize_sql_identifier(&base.get_node_text(&name_node));
    let is_unique = base.find_child_by_type(&node, "keyword_unique").is_some();

    let mut signature = if is_unique {
        format!("CREATE UNIQUE INDEX {}", name)
    } else {
        format!("CREATE INDEX {}", name)
    };
    let table = base.find_child_by_type(&node, "object_reference");
    if let Some(table) = table {
        let parts = super::references::object_reference_parts(base, table);
        signature.push_str(&format!(" ON {}", parts.join(".")));
    }
    if let Some(using) = base.find_child_by_type(&node, "keyword_using")
        && let Some(method) = using.next_named_sibling()
        && method.kind() != "index_fields"
    {
        signature.push_str(&format!(" USING {}", base.get_node_text(&method)));
    }
    let compact = |node: &Node| {
        base.get_node_text(node)
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
    };
    if let Some(fields) = base.find_child_by_type(&node, "index_fields") {
        signature.push_str(&format!(" {}", compact(&fields)));
    }
    if let Some(covering) = base.find_child_by_type(&node, "covering_columns") {
        signature.push_str(&format!(" {}", compact(&covering)));
    }
    if let Some(filter) = base.find_child_by_type(&node, "where") {
        signature.push_str(&format!(" {}", compact(&filter)));
    }

    let mut metadata = HashMap::new();
    metadata.insert("isIndex".to_string(), serde_json::Value::Bool(true));
    metadata.insert("isUnique".to_string(), serde_json::Value::Bool(is_unique));
    if let Some(table_name) =
        table.and_then(|table| super::references::object_reference_parts(base, table).pop())
    {
        metadata.insert("table".to_string(), serde_json::Value::String(table_name));
    }

    let options = SymbolOptions {
        signature: Some(signature),
        visibility: Some(crate::base::Visibility::Public),
        parent_id: parent_id.map(|s| s.to_string()),
        doc_comment: base.find_doc_comment(&node),
        metadata: Some(metadata),
        annotations: Vec::new(),
    };

    Some(base.create_symbol(&node, name, SymbolKind::Property, options))
}

/// Extract trigger from CREATE TRIGGER statement
pub(super) fn extract_trigger(
    base: &mut BaseExtractor,
    node: Node,
    parent_id: Option<&str>,
) -> Option<Symbol> {
    let name_node = declared_object_name_node(base, node)
        .or_else(|| base.find_child_by_type(&node, "identifier"))
        .or_else(|| base.find_child_by_type(&node, "trigger_name"))?;
    let name = normalize_sql_identifier(&base.get_node_text(&name_node));

    let mut metadata = HashMap::new();
    metadata.insert("isTrigger".to_string(), Value::Bool(true));

    let options = SymbolOptions {
        signature: Some(trigger_signature(base, node, &name)),
        visibility: Some(crate::base::Visibility::Public),
        parent_id: parent_id.map(|s| s.to_string()),
        doc_comment: base.find_doc_comment(&node),
        metadata: Some(metadata),
        annotations: Vec::new(),
    };

    let mut symbol = base.create_symbol(&node, name, SymbolKind::Method, options);
    body_spans::finalize_sql_trigger_symbol(base, &mut symbol, node);
    Some(symbol)
}

/// A MySQL event: a body that the server runs on a schedule.
pub(super) fn extract_event(
    base: &mut BaseExtractor,
    node: Node,
    parent_id: Option<&str>,
) -> Option<Symbol> {
    let name_node = declared_object_name_node(base, node)?;
    let name = normalize_sql_identifier(&base.get_node_text(&name_node));
    let options = SymbolOptions {
        signature: Some(format!("CREATE EVENT {name}")),
        visibility: Some(crate::base::Visibility::Public),
        parent_id: parent_id.map(str::to_string),
        doc_comment: base.find_doc_comment(&node),
        metadata: Some(HashMap::from([("isEvent".to_string(), Value::Bool(true))])),
        annotations: Vec::new(),
    };
    let mut symbol = base.create_symbol(&node, name, SymbolKind::Method, options);
    if let Some(body) = base.find_child_by_type(&node, "function_body") {
        body_spans::set_syntax_body(base, &mut symbol, body);
    }
    Some(symbol)
}

/// `CREATE TRIGGER name AFTER INSERT, UPDATE ON table`, in one order for every
/// dialect.
fn trigger_signature(base: &BaseExtractor, node: Node, name: &str) -> String {
    let mut signature = match node.kind() {
        "alter_trigger" => format!("ALTER TRIGGER {name}"),
        _ => format!("CREATE TRIGGER {name}"),
    };
    let mut cursor = node.walk();
    let children: Vec<_> = node.children(&mut cursor).collect();
    let timing = children.iter().find_map(|child| match child.kind() {
        "keyword_before" => Some("BEFORE"),
        "keyword_after" | "keyword_for" => Some("AFTER"),
        "keyword_instead" => Some("INSTEAD OF"),
        _ => None,
    });
    let events: Vec<_> = children
        .iter()
        .filter_map(|child| match child.kind() {
            "keyword_insert" => Some("INSERT".to_string()),
            "keyword_update" => Some("UPDATE".to_string()),
            "keyword_delete" => Some("DELETE".to_string()),
            "keyword_truncate" => Some("TRUNCATE".to_string()),
            _ => None,
        })
        .chain(
            node.children_by_field_name("event", &mut node.walk())
                .map(|event| base.get_node_text(&event).to_uppercase()),
        )
        .collect();
    let target = children
        .iter()
        .skip_while(|child| child.kind() != "keyword_on")
        .find_map(|child| match child.kind() {
            "object_reference" => Some(base.get_node_text(child)),
            "keyword_database" => Some("DATABASE".to_string()),
            "keyword_server" => Some("ALL SERVER".to_string()),
            _ => None,
        });
    if let Some(timing) = timing {
        signature.push_str(&format!(" {timing}"));
    }
    if !events.is_empty() {
        signature.push_str(&format!(" {}", events.join(", ")));
    }
    if let Some(target) = target {
        signature.push_str(&format!(" ON {target}"));
    }
    signature
}

/// Extract a SQLite `CREATE VIRTUAL TABLE` statement.
pub(super) fn extract_virtual_table(
    base: &mut BaseExtractor,
    node: Node,
    parent_id: Option<&str>,
) -> Option<Symbol> {
    let name_node = declared_object_name_node(base, node)?;
    let name = normalize_sql_identifier(&base.get_node_text(&name_node));
    let module =
        normalize_sql_identifier(&base.get_node_text(&node.child_by_field_name("module")?));

    let mut metadata = HashMap::new();
    metadata.insert("isTable".to_string(), Value::Bool(true));
    metadata.insert("isVirtual".to_string(), Value::Bool(true));
    metadata.insert("module".to_string(), Value::String(module.clone()));
    let options = SymbolOptions {
        signature: Some(format!("CREATE VIRTUAL TABLE {name} USING {module}")),
        visibility: Some(crate::base::Visibility::Public),
        parent_id: parent_id.map(str::to_string),
        doc_comment: base.find_doc_comment(&node),
        metadata: Some(metadata),
        annotations: Vec::new(),
    };
    Some(base.create_symbol(&node, name, SymbolKind::Class, options))
}

/// Extract the columns a SQLite virtual table declares.
pub(super) fn extract_virtual_table_columns(
    base: &mut BaseExtractor,
    node: Node,
    symbols: &mut Vec<Symbol>,
    table_id: &str,
) {
    for column in virtual_columns(&base.content, node) {
        let argument = column.argument;
        let column_name = normalize_sql_identifier(&base.get_node_text(&column.name));
        let options = SymbolOptions {
            signature: Some(base.get_node_text(&argument)),
            visibility: Some(crate::base::Visibility::Public),
            parent_id: Some(table_id.to_string()),
            ..SymbolOptions::default()
        };
        symbols.push(base.create_symbol(&argument, column_name, SymbolKind::Field, options));
    }
}

/// Extract schema from CREATE SCHEMA statement
pub(super) fn extract_schema(
    base: &mut BaseExtractor,
    node: Node,
    parent_id: Option<&str>,
) -> Option<Symbol> {
    let name = base
        .find_child_by_type(&node, "identifier")
        .map(|name| normalize_sql_identifier(&base.get_node_text(&name)))?;

    let mut metadata = HashMap::new();
    metadata.insert("isSchema".to_string(), serde_json::Value::Bool(true));
    let options = SymbolOptions {
        signature: Some(format!("CREATE SCHEMA {}", name)),
        visibility: Some(crate::base::Visibility::Public),
        parent_id: parent_id.map(|s| s.to_string()),
        doc_comment: base.find_doc_comment(&node),
        metadata: Some(metadata),
        annotations: Vec::new(),
    };

    Some(base.create_symbol(&node, name, SymbolKind::Namespace, options))
}

/// Extract domain from CREATE DOMAIN statement
pub(super) fn extract_domain(
    base: &mut BaseExtractor,
    node: Node,
    parent_id: Option<&str>,
) -> Option<Symbol> {
    let name_node = declared_object_name_node(base, node)
        .or_else(|| base.find_child_by_type(&node, "identifier"))
        .or_else(|| base.find_child_by_type(&node, "domain_name"))?;
    let name = normalize_sql_identifier(&base.get_node_text(&name_node));

    let node_text = base.get_node_text(&node);
    let mut signature = format!("CREATE DOMAIN {}", name);
    if let Some(base_type) = super::types::column_type(&base.content, node) {
        signature.push_str(&format!(" AS {base_type}"));
    }
    if let Some(check_expr) = DOMAIN_CHECK_RE.captures(&node_text).and_then(|c| c.get(1)) {
        signature.push_str(&format!(" CHECK ({})", check_expr.as_str().trim()));
    }

    let mut metadata = HashMap::new();
    metadata.insert("isDomain".to_string(), serde_json::Value::Bool(true));

    let options = SymbolOptions {
        signature: Some(signature),
        visibility: Some(crate::base::Visibility::Public),
        parent_id: parent_id.map(|s| s.to_string()),
        doc_comment: base.find_doc_comment(&node),
        metadata: Some(metadata),
        annotations: Vec::new(),
    };

    Some(base.create_symbol(&node, name, SymbolKind::Class, options))
}

/// Extract type from CREATE TYPE statement (including ENUMs)
pub(super) fn extract_type(
    base: &mut BaseExtractor,
    node: Node,
    parent_id: Option<&str>,
) -> Option<Symbol> {
    // Port extractType logic
    // Look for type name in object_reference
    let name_node = declared_object_name_node(base, node)
        .or_else(|| base.find_child_by_type(&node, "identifier"))?;
    let name = normalize_sql_identifier(&base.get_node_text(&name_node));

    // Check if this is an ENUM type
    let node_text = base.get_node_text(&node);
    if node_text.contains("AS ENUM") {
        // Extract enum values from enum_elements
        let enum_elements_node = base.find_child_by_type(&node, "enum_elements");
        let enum_values = if let Some(elements) = enum_elements_node {
            base.get_node_text(&elements)
        } else {
            String::new()
        };

        let signature = format!("CREATE TYPE {} AS ENUM {}", name, enum_values);

        let mut metadata = HashMap::new();
        metadata.insert("isEnum".to_string(), serde_json::Value::Bool(true));
        metadata.insert("isType".to_string(), serde_json::Value::Bool(true));

        let options = SymbolOptions {
            signature: Some(signature),
            visibility: Some(crate::base::Visibility::Public),
            parent_id: parent_id.map(|s| s.to_string()),
            doc_comment: base.find_doc_comment(&node),
            metadata: Some(metadata),
            annotations: Vec::new(),
        };

        return Some(base.create_symbol(&node, name, SymbolKind::Class, options));
    }

    // Handle other types (non-enum)
    let signature = format!("CREATE TYPE {}", name);

    let mut metadata = HashMap::new();
    metadata.insert("isType".to_string(), serde_json::Value::Bool(true));

    let options = SymbolOptions {
        signature: Some(signature),
        visibility: Some(crate::base::Visibility::Public),
        parent_id: parent_id.map(|s| s.to_string()),
        doc_comment: base.find_doc_comment(&node),
        metadata: Some(metadata),
        annotations: Vec::new(),
    };

    Some(base.create_symbol(&node, name, SymbolKind::Class, options))
}

/// Extract CTE (Common Table Expression) from WITH clause
pub(super) fn extract_cte(
    base: &mut BaseExtractor,
    node: Node,
    parent_id: Option<&str>,
) -> Option<Symbol> {
    // Implementation of extractCte method
    // Extract CTE name from identifier child
    let name_node = base.find_child_by_type(&node, "identifier")?;
    let name = normalize_sql_identifier(&base.get_node_text(&name_node));

    // Check if this is a recursive CTE by looking for RECURSIVE keyword in the parent context
    let mut signature = format!("WITH {} AS (...)", name);
    let parent_node = node.parent();
    if let Some(parent) = parent_node {
        let parent_text = base.get_node_text(&parent);
        if parent_text.contains("RECURSIVE") {
            signature = format!("WITH RECURSIVE {} AS (...)", name);
        }
    }

    let mut metadata = HashMap::new();
    metadata.insert("isCte".to_string(), serde_json::Value::Bool(true));
    metadata.insert("isTemporaryView".to_string(), serde_json::Value::Bool(true));

    let options = SymbolOptions {
        signature: Some(signature),
        visibility: Some(crate::base::Visibility::Public),
        parent_id: parent_id.map(|s| s.to_string()),
        doc_comment: base.find_doc_comment(&node),
        metadata: Some(metadata),
        annotations: Vec::new(),
    };

    Some(base.create_symbol(&node, name, SymbolKind::Interface, options))
}

/// Extract sequence from CREATE SEQUENCE statement
pub(super) fn extract_sequence(
    base: &mut BaseExtractor,
    node: Node,
    parent_id: Option<&str>,
) -> Option<Symbol> {
    // Port extractSequence logic
    // Look for sequence name - it may be inside an object_reference
    let name_node = declared_object_name_node(base, node)
        .or_else(|| base.find_child_by_type(&node, "identifier"))
        .or_else(|| base.find_child_by_type(&node, "sequence_name"))?;
    let name = normalize_sql_identifier(&base.get_node_text(&name_node));

    // Build sequence signature with options
    let node_text = base.get_node_text(&node);
    let mut signature = format!("CREATE SEQUENCE {}", name);

    // Add sequence options if present; each absent option is skipped
    let mut options_vec = Vec::new();

    if let Some(start) = SEQUENCE_START_RE
        .captures(&node_text)
        .and_then(|c| c.get(1))
    {
        options_vec.push(format!("START WITH {}", start.as_str()));
    }

    if let Some(inc) = SEQUENCE_INCREMENT_RE
        .captures(&node_text)
        .and_then(|c| c.get(1))
    {
        options_vec.push(format!("INCREMENT BY {}", inc.as_str()));
    }

    if let Some(min) = SEQUENCE_MIN_RE.captures(&node_text).and_then(|c| c.get(1)) {
        options_vec.push(format!("MINVALUE {}", min.as_str()));
    }

    if let Some(max) = SEQUENCE_MAX_RE.captures(&node_text).and_then(|c| c.get(1)) {
        options_vec.push(format!("MAXVALUE {}", max.as_str()));
    }

    if let Some(cache) = SEQUENCE_CACHE_RE
        .captures(&node_text)
        .and_then(|c| c.get(1))
    {
        options_vec.push(format!("CACHE {}", cache.as_str()));
    }

    if !options_vec.is_empty() {
        signature.push_str(&format!(" ({})", options_vec.join(", ")));
    }

    let mut metadata = HashMap::new();
    metadata.insert("isSequence".to_string(), serde_json::Value::Bool(true));

    let options = SymbolOptions {
        signature: Some(signature),
        visibility: Some(crate::base::Visibility::Public),
        parent_id: parent_id.map(|s| s.to_string()),
        doc_comment: base.find_doc_comment(&node),
        metadata: Some(metadata),
        annotations: Vec::new(),
    };

    Some(base.create_symbol(&node, name, SymbolKind::Variable, options))
}

fn declared_object_name_node<'tree>(
    base: &BaseExtractor,
    node: Node<'tree>,
) -> Option<Node<'tree>> {
    let object_reference = base.find_child_by_type(&node, "object_reference")?;
    object_reference
        .child_by_field_name("name")
        .or_else(|| base.find_child_by_type(&object_reference, "identifier"))
}
