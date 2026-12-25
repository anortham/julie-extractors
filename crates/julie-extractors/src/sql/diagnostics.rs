//! Parse diagnostics for the hidden tokens of the SQL grammar.

use crate::base::{ParseDiagnostic, ParseDiagnosticKind};
use crate::pipeline::parse_diagnostic_for_node;
use crate::tree_traversal::{child_tree_depth, should_visit_tree_depth};
use tree_sitter::{Node, Tree};

/// Report each node whose parse error no child shows. The parser inserts a
/// missing token there, and the grammar hides it: a string after `COLLATE`, or
/// the end of a statement that runs into the next one.
pub(crate) fn hidden_missing_tokens(tree: &Tree) -> Vec<ParseDiagnostic> {
    let mut diagnostics = Vec::new();
    collect(tree.root_node(), &mut diagnostics, 0);
    diagnostics
}

fn collect(node: Node<'_>, diagnostics: &mut Vec<ParseDiagnostic>, depth: u32) {
    if !should_visit_tree_depth(depth) || !node.has_error() || node.is_missing() {
        return;
    }
    let Some(child_depth) = child_tree_depth(depth) else {
        return;
    };
    let mut cursor = node.walk();
    let mut child_shows_error = false;
    for child in node.children(&mut cursor) {
        child_shows_error |= child.has_error() || child.is_missing();
        collect(child, diagnostics, child_depth);
    }
    if !child_shows_error && !node.is_error() {
        diagnostics.push(parse_diagnostic_for_node(
            node,
            ParseDiagnosticKind::Missing,
        ));
    }
}
