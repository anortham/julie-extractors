//! View and SELECT alias extraction.
//!
//! Handles extraction of:
//! - SELECT query aliases (expression AS name)
//! - View columns from CREATE VIEW statements
//! - View columns from ERROR nodes containing CREATE VIEW

use crate::base::{BaseExtractor, Symbol, SymbolKind, SymbolOptions};
use crate::sql::body_spans;
use regex::Regex;
use std::collections::HashMap;
use std::sync::LazyLock;
use tree_sitter::Node;

use super::SqlExtractor;
use crate::sql::helpers::{
    CREATE_VIEW_RE, is_tsql, normalize_sql_identifier, sql_string_literal_text,
};

static VIEW_FROM_ALIAS_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\bFROM\s+[a-zA-Z_][a-zA-Z0-9_]*\s+[a-zA-Z_]").unwrap());
static VIEW_SELECT_ALIAS_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?:^|,|\s)\s*(.+?)\s+(?:[Aa][Ss]\s+)?([a-zA-Z_][a-zA-Z0-9_]*)\s*(?:,|$)").unwrap()
});

impl SqlExtractor {
    /// Extract SELECT query aliases as fields
    pub(super) fn extract_select_aliases(
        &mut self,
        select_node: tree_sitter::Node,
        symbols: &mut Vec<Symbol>,
        parent_id: Option<&str>,
    ) {
        let is_tsql = is_tsql(&self.base.content);
        for term in self.base.find_nodes_by_type(&select_node, "term") {
            let Some((alias, expression)) = written_alias(term)
                .or_else(|| assigned_alias(term, &self.base.content).filter(|_| is_tsql))
            else {
                continue;
            };
            let alias_text = self.base.get_node_text(&alias);
            let alias_name = sql_string_literal_text(&alias_text)
                .unwrap_or_else(|| normalize_sql_identifier(&alias_text));
            let signature = format!("{} AS {}", self.alias_expression(expression), alias_name);

            let mut metadata = HashMap::new();
            metadata.insert("isSelectAlias".to_string(), serde_json::Value::Bool(true));
            metadata.insert("isComputedField".to_string(), serde_json::Value::Bool(true));

            let options = SymbolOptions {
                signature: Some(signature),
                visibility: Some(crate::base::Visibility::Public),
                parent_id: parent_id.map(|s| s.to_string()),
                doc_comment: None,
                metadata: Some(metadata),
                annotations: Vec::new(),
            };
            symbols.push(
                self.base
                    .create_symbol(&term, alias_name, SymbolKind::Field, options),
            );
        }
    }

    /// The expression in the signature of an alias: a window function up to
    /// the end of its `OVER (...)`, the name of an aggregate, or the full text.
    fn alias_expression(&self, expression: Node) -> String {
        if expression.kind() == "case" {
            return "CASE expression".to_string();
        }
        let text = self.base.get_node_text(&expression);
        if let Some(over) = text.find("OVER (") {
            return match text[over..].find(')') {
                Some(end) => text[..=over + end].to_string(),
                None => text,
            };
        }
        let is_aggregate = ["COUNT", "SUM", "AVG", "MAX", "MIN"]
            .iter()
            .any(|name| text.contains(name));
        if is_aggregate && expression.kind() != "window_function" {
            return format!("{}()", text.split('(').next().unwrap_or(&text));
        }
        text
    }

    /// Extract view columns from CREATE VIEW statement
    pub(super) fn extract_view_columns(
        &mut self,
        view_node: tree_sitter::Node,
        symbols: &mut Vec<Symbol>,
        parent_view_id: &str,
    ) {
        let select_nodes = self.base.find_nodes_by_type(&view_node, "select");
        for select_node in select_nodes {
            if alias_owner_kind(select_node) == Some(view_node.kind()) {
                self.extract_select_aliases(select_node, symbols, Some(parent_view_id));
            }
        }
    }

    /// Extract view columns from ERROR node
    pub(super) fn extract_view_columns_from_error_node(
        &mut self,
        node: tree_sitter::Node,
        symbols: &mut Vec<Symbol>,
        parent_view_id: &str,
    ) {
        // Port extractViewColumnsFromErrorNode logic
        let error_text = self.base.get_node_text(&node);

        // Only process if this ERROR node contains a CREATE VIEW statement
        if !error_text.contains("CREATE VIEW") {
            return;
        }

        let select_index = match error_text.find("SELECT") {
            Some(idx) => idx,
            None => return,
        };

        // Find the FROM clause to limit our search to the SELECT list only
        let from_index = VIEW_FROM_ALIAS_RE
            .find(&error_text[select_index..])
            .map(|from_match| select_index + from_match.start());

        let select_section = if let Some(from_idx) = from_index {
            if from_idx > select_index
                && error_text.is_char_boundary(select_index)
                && error_text.is_char_boundary(from_idx)
            {
                &error_text[select_index..from_idx]
            } else if error_text.is_char_boundary(select_index) {
                &error_text[select_index..]
            } else {
                &error_text
            }
        } else if error_text.is_char_boundary(select_index) {
            &error_text[select_index..]
        } else {
            &error_text
        };

        // Extract SELECT aliases using regex patterns
        for captures in VIEW_SELECT_ALIAS_RE.captures_iter(select_section) {
            // Safe: if regex matched, capture groups should exist, but handle gracefully
            let full_expression = captures.get(1).map_or("", |m| m.as_str()).trim();
            let alias_name = captures.get(2).map_or("", |m| m.as_str());

            // Skip if capture groups were empty
            if full_expression.is_empty() || alias_name.is_empty() {
                continue;
            }

            // Skip single-character aliases (common table abbreviations like u, t, p)
            // and two-character aliases (common shorthand like ae, ur, ev)
            if alias_name.len() <= 2 {
                continue;
            }

            // Skip if the expression looks like a simple column reference
            if !full_expression.contains('(')
                && !full_expression.contains("COUNT")
                && !full_expression.contains("MIN")
                && !full_expression.contains("MAX")
                && !full_expression.contains("AVG")
                && !full_expression.contains("SUM")
                && !full_expression.contains("EXTRACT")
                && !full_expression.contains("CASE")
                && full_expression.split('.').count() <= 2
            {
                continue;
            }

            let signature = format!("{} AS {}", full_expression, alias_name);

            let mut metadata = HashMap::new();
            metadata.insert("isSelectAlias".to_string(), serde_json::Value::Bool(true));
            metadata.insert("isComputedField".to_string(), serde_json::Value::Bool(true));
            metadata.insert(
                "extractedFromError".to_string(),
                serde_json::Value::Bool(true),
            );

            let options = SymbolOptions {
                signature: Some(signature),
                visibility: Some(crate::base::Visibility::Public),
                parent_id: Some(parent_view_id.to_string()),
                doc_comment: None,
                metadata: Some(metadata),
                annotations: Vec::new(),
            };

            let alias_symbol =
                self.base
                    .create_symbol(&node, alias_name.to_string(), SymbolKind::Field, options);
            symbols.push(alias_symbol);
        }
    }
}

/// The alias and the expression of `expression AS name` or `expression name`.
fn written_alias(term: Node) -> Option<(Node, Node)> {
    let expression = term.child_by_field_name("value")?;
    Some((term.child_by_field_name("alias")?, expression))
}

/// The alias and the expression of T-SQL `name = expression`, which other
/// dialects read as a comparison.
pub(super) fn assigned_alias<'tree>(
    term: Node<'tree>,
    content: &str,
) -> Option<(Node<'tree>, Node<'tree>)> {
    if term.parent()?.kind() != "select_expression" {
        return None;
    }
    let comparison = term
        .child_by_field_name("value")
        .filter(|value| value.kind() == "binary_expression")?;
    let alias = comparison.child_by_field_name("left")?;
    let operator = comparison.child_by_field_name("operator")?;
    let is_name = match alias.kind() {
        "field" => alias.named_child_count() == 1,
        "literal" => true,
        _ => false,
    };
    let is_variable = content.as_bytes().get(alias.start_byte()) == Some(&b'@');
    if operator.kind() != "=" || !is_name || is_variable {
        return None;
    }
    Some((alias, comparison.child_by_field_name("right")?))
}

/// The nearest view or CTE that owns a SELECT's result columns. A SELECT
/// outside every view and CTE declares no columns, so its aliases are not
/// symbols. A `statement` that is not part of a query ends the search.
pub(super) fn alias_owner_kind(select: Node) -> Option<&'static str> {
    let mut current = select.parent();
    while let Some(node) = current {
        match node.kind() {
            "cte" => return Some("cte"),
            "create_view" => return Some("create_view"),
            "create_materialized_view" => return Some("create_materialized_view"),
            "alter_view" => return Some("alter_view"),
            "subquery" | "create_function" | "create_procedure" | "alter_function"
            | "alter_procedure" | "create_trigger" | "alter_trigger" => return None,
            "statement" => {
                let parent = node.parent()?;
                if !matches!(parent.kind(), "cte" | "create_query") {
                    return None;
                }
                current = Some(parent);
            }
            _ => current = node.parent(),
        }
    }
    None
}

/// Extract views from ERROR node text
pub(super) fn extract_views_from_error(
    error_text: &str,
    base: &mut BaseExtractor,
    node: &Node,
    symbols: &mut Vec<Symbol>,
    parent_id: Option<&str>,
) {
    if let Some(captures) = CREATE_VIEW_RE.captures(error_text)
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
            doc_comment: None,
            metadata: Some(metadata),
            annotations: Vec::new(),
        };

        let mut view_symbol =
            base.create_symbol(node, name.clone(), SymbolKind::Interface, options);
        body_spans::finalize_sql_callable_symbol(base, &mut view_symbol);
        symbols.push(view_symbol.clone());
    }
}
