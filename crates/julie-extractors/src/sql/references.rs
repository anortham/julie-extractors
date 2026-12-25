//! Table and routine references inside SQL objects.
//!
//! Every `object_reference` that names a table or view (FROM, JOIN, UPDATE,
//! DELETE, INSERT, MERGE, TRUNCATE, CREATE TABLE AS, a trigger's ON target) or
//! a routine (function invocation, EXEC, a trigger's EXECUTE FUNCTION) becomes
//! an edge from the routine, view, trigger, or table that holds it: a
//! relationship when the target is declared in this file, a structured pending
//! relationship otherwise.

use crate::base::{
    BaseExtractor, Relationship, RelationshipKind, Symbol, SymbolKind, UnresolvedTarget,
};
use crate::sql::aliases::QueryScopes;
use crate::sql::helpers::normalize_sql_identifier;
use crate::tree_traversal::{child_tree_depth, should_visit_tree_depth};
use serde_json::Value;
use std::collections::HashMap;
use tree_sitter::Node;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum ObjectReferenceRole {
    Table,
    TriggerTarget,
    Call,
}

/// What an `object_reference` names, judged by where it sits.
pub(super) fn object_reference_role(node: Node, parent: Node) -> Option<ObjectReferenceRole> {
    match parent.kind() {
        "relation"
        | "from"
        | "insert"
        | "create_index"
        | "like_clause"
        | "refresh_statement"
        | "bulk_insert_statement"
        | "load_data_statement"
        | "tsql_output_clause"
        | "update_statistics_statement" => Some(ObjectReferenceRole::Table),
        "create_table" => is_child_named(parent, "parent", node)
            .or_else(|| is_child_named(parent, "template", node)),
        "create_query" | "cursor_query" | "subquery" | "set_operation" => {
            holds_child(parent, &["keyword_table"]).then_some(ObjectReferenceRole::Table)
        }
        "table_action" => holds_child(
            parent,
            &["keyword_inherit", "keyword_partition", "keyword_switch"],
        )
        .then_some(ObjectReferenceRole::Table),
        "toggle_trigger_statement" => is_child_named(parent, "table", node),
        // `CAST(a AS xml).value(...)` calls a method of a value, not a routine.
        "invocation" if parent.child_by_field_name("receiver").is_some() => None,
        "invocation" | "execute_statement" => Some(ObjectReferenceRole::Call),
        "statement" => holds_child(
            parent,
            &[
                "keyword_merge",
                "keyword_truncate",
                "keyword_table",
                "delete",
            ],
        )
        .then_some(ObjectReferenceRole::Table),
        "create_trigger" | "alter_trigger" => match node.prev_named_sibling()?.kind() {
            "keyword_on" => Some(ObjectReferenceRole::TriggerTarget),
            "keyword_function" | "keyword_procedure" => Some(ObjectReferenceRole::Call),
            _ => None,
        },
        _ => returns_whole_table(node).then_some(ObjectReferenceRole::Table),
    }
}

/// PL/pgSQL `RETURN QUERY TABLE orders`
fn returns_whole_table(reference: Node) -> bool {
    reference
        .prev_sibling()
        .filter(|table| table.kind() == "keyword_table")
        .and_then(|table| table.prev_sibling())
        .is_some_and(|query| query.kind() == "keyword_query")
}

fn holds_child(parent: Node, kinds: &[&str]) -> bool {
    parent
        .named_children(&mut parent.walk())
        .any(|child| kinds.contains(&child.kind()))
}

fn is_child_named(parent: Node, field: &str, node: Node) -> Option<ObjectReferenceRole> {
    parent
        .child_by_field_name(field)
        .is_some_and(|child| child.id() == node.id())
        .then_some(ObjectReferenceRole::Table)
}

/// `[server, database, schema, name]` parts of an object reference, outermost
/// first.
pub(super) fn object_reference_parts(base: &BaseExtractor, node: Node) -> Vec<String> {
    let mut parts = ["server", "database", "schema", "name"]
        .into_iter()
        .filter_map(|field| node.child_by_field_name(field))
        .map(|part| normalize_sql_identifier(&base.get_node_text(&part)))
        .collect::<Vec<_>>();
    if parts.is_empty() {
        let mut cursor = node.walk();
        parts.extend(
            node.named_children(&mut cursor)
                .filter(|child| child.kind() == "identifier")
                .map(|child| normalize_sql_identifier(&base.get_node_text(&child))),
        );
    }
    parts
}

/// The identifier node that names the referenced object.
pub(super) fn object_reference_name_node(node: Node) -> Option<Node> {
    node.child_by_field_name("name").or_else(|| {
        let mut cursor = node.walk();
        node.named_children(&mut cursor)
            .filter(|child| child.kind() == "identifier")
            .last()
    })
}

pub(super) fn is_table_like(symbol: &Symbol) -> bool {
    metadata_flag(symbol, "isTable") || metadata_flag(symbol, "isView")
}

pub(super) fn is_routine(symbol: &Symbol) -> bool {
    metadata_flag(symbol, "isStoredProcedure") || metadata_flag(symbol, "isFunction")
}

/// The one same-file symbol a qualified or bare reference names. A schema on
/// both sides must agree; an unqualified side matches any schema.
pub(super) fn find_declared_object<'a>(
    symbols: &'a [Symbol],
    parts: &[String],
    accepts: impl Fn(&Symbol) -> bool,
) -> Option<&'a Symbol> {
    let (name, qualifiers) = parts.split_last()?;
    let schema = qualifiers.last();
    let mut matches = symbols.iter().filter(|symbol| {
        symbol.name == *name
            && accepts(symbol)
            && match (schema, metadata_str(symbol, "schema")) {
                (Some(wanted), Some(declared)) => wanted == declared,
                _ => true,
            }
    });
    let first = matches.next()?;
    matches.next().is_none().then_some(first)
}

pub(super) fn extract_object_reference_relationships(
    base: &mut BaseExtractor,
    root: Node,
    symbols: &[Symbol],
    relationships: &mut Vec<Relationship>,
) {
    let scopes = QueryScopes::from_tree(base, root);
    visit(base, root, None, &scopes, symbols, relationships, 0);
}

fn visit(
    base: &mut BaseExtractor,
    node: Node,
    parent: Option<Node>,
    scopes: &QueryScopes,
    symbols: &[Symbol],
    relationships: &mut Vec<Relationship>,
    depth: u32,
) {
    if !should_visit_tree_depth(depth) {
        return;
    }
    if node.kind() == "object_reference"
        && !scopes.names_written_alias(node)
        && let Some(role) = parent.and_then(|parent| object_reference_role(node, parent))
    {
        let parts = object_reference_parts(base, node);
        record_reference(base, node, parts, role, symbols, relationships);
    }
    if node.kind() == "field" && scopes.names_created_table(node) {
        let parts = created_table_parts(base, node);
        if !is_routine_variable(symbols, node, &parts) {
            let role = ObjectReferenceRole::Table;
            record_reference(base, node, parts, role, symbols, relationships);
        }
    }
    let Some(child_depth) = child_tree_depth(depth) else {
        return;
    };
    let mut cursor = node.walk();
    for child in node.children(&mut cursor) {
        visit(
            base,
            child,
            Some(node),
            scopes,
            symbols,
            relationships,
            child_depth,
        );
    }
}

/// The parts of the table name in `SELECT ... INTO schema.name`, which the
/// grammar reads as a column.
fn created_table_parts(base: &BaseExtractor, field: Node) -> Vec<String> {
    let mut parts = field
        .named_children(&mut field.walk())
        .find(|child| child.kind() == "object_reference")
        .map(|qualifier| object_reference_parts(base, qualifier))
        .unwrap_or_default();
    if let Some(name) = field.child_by_field_name("name") {
        parts.push(normalize_sql_identifier(&base.get_node_text(&name)));
    }
    parts
}

/// `SELECT ... INTO total` fills a variable when the routine declares it.
fn is_routine_variable(symbols: &[Symbol], node: Node, parts: &[String]) -> bool {
    let [name] = parts else {
        return false;
    };
    owning_object(symbols, node).is_some_and(|owner| {
        symbols.iter().any(|symbol| {
            symbol.kind == SymbolKind::Variable
                && symbol.parent_id.as_ref() == Some(&owner.id)
                && symbol.name.eq_ignore_ascii_case(name)
        })
    })
}

fn record_reference(
    base: &mut BaseExtractor,
    node: Node,
    parts: Vec<String>,
    role: ObjectReferenceRole,
    symbols: &[Symbol],
    relationships: &mut Vec<Relationship>,
) {
    let Some(owner) = owning_object(symbols, node) else {
        return;
    };
    let Some(terminal_name) = parts.last().cloned() else {
        return;
    };
    if terminal_name.starts_with('@') {
        return;
    }
    let (kind, target) = match role {
        ObjectReferenceRole::Call => (
            RelationshipKind::Calls,
            find_declared_object(symbols, &parts, is_routine),
        ),
        ObjectReferenceRole::Table | ObjectReferenceRole::TriggerTarget => {
            if is_query_local_name(symbols, owner, &terminal_name)
                || (metadata_flag(owner, "isTrigger") && is_trigger_pseudo_table(&terminal_name))
            {
                return;
            }
            (
                RelationshipKind::References,
                find_declared_object(symbols, &parts, is_table_like),
            )
        }
    };
    let line_number = node.start_position().row as u32 + 1;

    let Some(target) = target else {
        let target = UnresolvedTarget {
            display_name: parts.join("."),
            terminal_name,
            receiver: None,
            namespace_path: parts[..parts.len() - 1].to_vec(),
            import_context: None,
        };
        let pending = base.create_pending_relationship(
            owner.id.clone(),
            target,
            kind,
            &node,
            Some(owner.id.clone()),
            None,
        );
        base.add_structured_pending_relationship(pending);
        return;
    };

    let metadata = (kind == RelationshipKind::References).then(|| {
        HashMap::from([
            (
                "relationshipType".to_string(),
                Value::String(table_relationship_type(owner, role).to_string()),
            ),
            (
                "targetTable".to_string(),
                Value::String(target.name.clone()),
            ),
            ("isExternal".to_string(), Value::Bool(false)),
        ])
    });
    relationships.push(Relationship {
        id: format!(
            "{}_{}_{:?}_{}",
            owner.id,
            target.id,
            kind,
            node.start_byte()
        ),
        from_symbol_id: owner.id.clone(),
        to_symbol_id: target.id.clone(),
        kind,
        file_path: base.file_path.clone(),
        line_number,
        span: Some(crate::base::NormalizedSpan::from_node(&node)),
        reference_site_is_exact: false,
        confidence: 0.95,
        metadata,
    });
}

fn table_relationship_type(owner: &Symbol, role: ObjectReferenceRole) -> &'static str {
    if role == ObjectReferenceRole::TriggerTarget {
        "trigger_target"
    } else if metadata_flag(owner, "isView") {
        "view_source"
    } else if metadata_flag(owner, "isIndex") {
        "index_table"
    } else {
        "table_reference"
    }
}

/// The innermost routine, view, trigger, event, index, or table whose span holds
/// `node`.
fn owning_object<'a>(symbols: &'a [Symbol], node: Node) -> Option<&'a Symbol> {
    let (start, end) = (node.start_byte() as u32, node.end_byte() as u32);
    symbols
        .iter()
        .filter(|symbol| {
            (is_routine(symbol)
                || is_table_like(symbol)
                || metadata_flag(symbol, "isTrigger")
                || metadata_flag(symbol, "isEvent")
                || metadata_flag(symbol, "isIndex"))
                && !metadata_flag(symbol, "isCte")
                && symbol.start_byte <= start
                && end <= symbol.end_byte
        })
        .min_by_key(|symbol| symbol.end_byte - symbol.start_byte)
}

/// A CTE declared inside the owning object shadows any table of that name.
fn is_query_local_name(symbols: &[Symbol], owner: &Symbol, name: &str) -> bool {
    symbols.iter().any(|symbol| {
        symbol.name == name
            && metadata_flag(symbol, "isCte")
            && owner.start_byte <= symbol.start_byte
            && symbol.end_byte <= owner.end_byte
    })
}

/// T-SQL `inserted`/`deleted` rows exist only inside a trigger body.
fn is_trigger_pseudo_table(name: &str) -> bool {
    name.eq_ignore_ascii_case("inserted") || name.eq_ignore_ascii_case("deleted")
}

fn metadata_flag(symbol: &Symbol, key: &str) -> bool {
    symbol
        .metadata
        .as_ref()
        .and_then(|metadata| metadata.get(key))
        .and_then(Value::as_bool)
        .unwrap_or(false)
}

fn metadata_str<'a>(symbol: &'a Symbol, key: &str) -> Option<&'a str> {
    symbol
        .metadata
        .as_ref()
        .and_then(|metadata| metadata.get(key))
        .and_then(Value::as_str)
}
