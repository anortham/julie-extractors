//! Declared SQL types: the grammar's type node for columns, parameters, and
//! local variables, and the `RETURNS` clause of functions.

use crate::base::types::TypeNameRules;
use crate::base::{BaseExtractor, Symbol, SymbolKind};
use crate::tree_traversal::{child_tree_depth, should_visit_tree_depth};
use std::collections::HashMap;
use tree_sitter::Node;

use super::SqlExtractor;

/// `SETOF orders` resolves to `orders`; `NUMERIC(12,2)` and `TEXT[]` resolve
/// to their base names and keep the full text as `declared`. So does
/// PL/pgSQL `orders%ROWTYPE`.
const SQL_TYPE_RULES: TypeNameRules = TypeNameRules {
    nullable_suffixes: &[],
    reference_prefixes: &["SETOF", "setof", "Setof"],
    generic_open: &['(', '[', '%'],
};

impl SqlExtractor {
    pub(super) fn record_declared_types(&mut self, root: Node, symbols: &[Symbol]) {
        let mut declared = HashMap::new();
        collect_declared_types(&self.base, root, &mut declared, 0);
        for symbol in symbols {
            let declared_type = declared
                .get(&(symbol.start_byte, symbol_slot(symbol)))
                .cloned()
                .or_else(|| bare_parameter_type(symbol));
            if let Some(declared_type) = declared_type {
                self.base.record_declared_type_fact_with_declared(
                    &symbol.id,
                    &type_name(&declared_type),
                    &declared_type,
                    &SQL_TYPE_RULES,
                    false,
                );
            }
        }
    }
}

/// The type a declaration names, without the words around it: the variable in
/// `RETURNS @rows TABLE (...)` and the fields in `interval day to second`.
fn type_name(declared: &str) -> String {
    let declared = match declared.split_once(' ') {
        Some((variable, declared)) if variable.starts_with('@') => declared,
        Some((interval, _)) if interval.eq_ignore_ascii_case("interval") => interval,
        _ => declared,
    };
    without_name_quotes(declared)
}

/// `[dbo].[OrderList]` names the type `dbo.OrderList`. A `[` directly after a
/// name, or before a size, is an array suffix and stays.
fn without_name_quotes(declared: &str) -> String {
    let mut name = String::with_capacity(declared.len());
    let mut closer = None;
    let mut chars = declared.chars().peekable();
    while let Some(c) = chars.next() {
        let is_array_size = c == '['
            && !name.is_empty()
            && chars
                .peek()
                .is_some_and(|next| *next == ']' || next.is_ascii_digit());
        let starts_name = !is_array_size && (name.is_empty() || name.ends_with(['.', ' ']));
        match (closer, c) {
            (Some(end), _) if c == end => closer = None,
            (Some(_), _) => name.push(c),
            (None, '[') if starts_name => closer = Some(']'),
            (None, '"' | '`') if starts_name => closer = Some(c),
            (None, _) => name.push(c),
        }
    }
    name
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Slot {
    Column,
    Variable,
    Routine,
    Other,
}

fn symbol_slot(symbol: &Symbol) -> Slot {
    match symbol.kind {
        SymbolKind::Field => Slot::Column,
        SymbolKind::Variable => Slot::Variable,
        SymbolKind::Function => Slot::Routine,
        _ => Slot::Other,
    }
}

fn collect_declared_types(
    base: &BaseExtractor,
    node: Node,
    declared: &mut HashMap<(u32, Slot), String>,
    depth: u32,
) {
    if !should_visit_tree_depth(depth) {
        return;
    }
    if node.kind() == "create_virtual_table" {
        for column in super::virtual_tables::virtual_columns(&base.content, node) {
            if let Some(declared_type) = column.type_text {
                let start = column.argument.start_byte() as u32;
                declared.insert((start, Slot::Column), declared_type);
            }
        }
    }
    let entry = match node.kind() {
        "column_definition" => column_type(&base.content, node).map(|ty| (Slot::Column, ty)),
        "create_domain" => column_type(&base.content, node).map(|ty| (Slot::Other, ty)),
        "function_argument"
        | "function_declaration"
        | "var_declaration"
        | "declare_cursor_statement" => {
            named_declaration_type(base, node).map(|ty| (Slot::Variable, ty))
        }
        "create_function" | "alter_function" => {
            routine_return_type(base, &node).map(|ty| (Slot::Routine, ty))
        }
        _ => None,
    };
    if let Some((slot, declared_type)) = entry {
        declared.insert((node.start_byte() as u32, slot), declared_type);
    }
    let Some(child_depth) = child_tree_depth(depth) else {
        return;
    };
    let mut cursor = node.walk();
    for child in node.children(&mut cursor) {
        collect_declared_types(base, child, declared, child_depth);
    }
}

/// The declared type of a column or a domain, with its size and array suffix.
pub(crate) fn column_type(content: &str, column: Node) -> Option<String> {
    let mut cursor = column.walk();
    let mut type_nodes: Vec<Node> = column
        .children_by_field_name("type", &mut cursor)
        .chain(column.child_by_field_name("custom_type"))
        .collect();
    type_nodes.sort_by_key(Node::start_byte);
    span_text(content, type_nodes.first()?, &type_end(*type_nodes.last()?))
}

/// The last node of a type: its size (`[varchar](32)`), array suffix
/// (`TEXT[]`), or `%ROWTYPE` can follow the type name as separate nodes.
fn type_end(type_node: Node) -> Node {
    let mut end = type_node;
    while let Some(next) = end.next_sibling() {
        end = match next.kind() {
            "(" => {
                let mut close = next;
                while close.kind() != ")" {
                    let Some(sibling) = close.next_sibling() else {
                        return end;
                    };
                    close = sibling;
                }
                close
            }
            "%" => match next.next_sibling() {
                Some(anchor) => anchor,
                None => return end,
            },
            "array_size_definition" => next,
            _ => return end,
        };
    }
    end
}

/// `name TYPE ...`: the type is the node after the name. `ALIAS FOR` declares
/// no type.
pub(super) fn named_declaration_type(base: &BaseExtractor, declaration: Node) -> Option<String> {
    if declaration.kind() == "declare_cursor_statement" {
        return Some("CURSOR".to_string());
    }
    let name = *declared_name_nodes(declaration).last()?;
    let mut type_node = name.next_named_sibling()?;
    while matches!(type_node.kind(), "keyword_as" | "keyword_constant") {
        type_node = type_node.next_named_sibling()?;
    }
    if matches!(
        type_node.kind(),
        "literal" | "keyword_default" | "keyword_alias"
    ) {
        return None;
    }
    span_text(&base.content, &type_node, &type_end(type_node))
}

/// The names a declaration gives one type: `a` and `b` in MySQL
/// `DECLARE a, b INT`.
pub(super) fn declared_name_nodes(declaration: Node) -> Vec<Node> {
    let mut cursor = declaration.walk();
    let children: Vec<Node> = declaration.children(&mut cursor).collect();
    let Some(first) = children
        .iter()
        .position(|child| child.kind() == "identifier")
    else {
        return Vec::new();
    };
    let others = children[first + 1..]
        .as_chunks::<2>()
        .0
        .iter()
        .take_while(|[separator, name]| separator.kind() == "," && name.kind() == "identifier")
        .map(|[_, name]| *name);
    std::iter::once(children[first]).chain(others).collect()
}

/// The type after `RETURNS`: `TEXT`, `NUMERIC(12,2)`, `SETOF orders`,
/// `TABLE(id INT, name TEXT)`.
pub(super) fn routine_return_type(base: &BaseExtractor, routine: &Node) -> Option<String> {
    let mut cursor = routine.walk();
    let mut children = routine.children(&mut cursor);
    children.find(|child| child.kind() == "keyword_returns")?;
    let parts: Vec<Node> = children
        .take_while(|child| !ends_return_clause(child.kind()))
        .collect();
    span_text(&base.content, parts.first()?, parts.last()?)
}

fn ends_return_clause(kind: &str) -> bool {
    kind.starts_with("function_")
        || matches!(
            kind,
            "keyword_as" | "keyword_language" | "keyword_begin" | "keyword_with" | "ERROR"
        )
}

pub(super) fn span_text(content: &str, first: &Node, last: &Node) -> Option<String> {
    let text = content.get(first.start_byte()..last.end_byte())?;
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    (!text.is_empty()).then_some(text)
}

/// A T-SQL parameter declared without parentheses keeps its declaration as
/// its signature (`@UserId INT = 0 OUTPUT`).
fn bare_parameter_type(symbol: &Symbol) -> Option<String> {
    if symbol.kind != SymbolKind::Variable || !symbol.name.starts_with('@') {
        return None;
    }
    let signature = symbol.signature.as_deref()?;
    let rest = signature.strip_prefix(symbol.name.as_str())?;
    let words: Vec<&str> = rest
        .split('=')
        .next()?
        .split_whitespace()
        .filter(|word| {
            !matches!(
                word.to_ascii_uppercase().as_str(),
                "AS" | "OUT" | "OUTPUT" | "READONLY"
            )
        })
        .collect();
    let rest = words.join(" ");
    (!rest.is_empty()).then_some(rest)
}
