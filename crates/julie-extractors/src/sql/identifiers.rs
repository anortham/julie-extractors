//! Identifier extraction for SQL files.
//!
//! Handles walking the AST to extract identifier usages including:
//! - Function/procedure invocations
//! - Column references
//! - Qualified names (schema.table.column)

use crate::base::variable_access::Access;
use crate::base::{ContainingSymbolIndex, IdentifierKind, Symbol, SymbolKind};
use crate::sql::helpers::normalize_sql_identifier;
use crate::tree_traversal::{child_tree_depth, should_visit_tree_depth};
use std::collections::{HashMap, HashSet};

use super::SqlExtractor;
use super::aliases::{QueryScopes, is_into_option, leading_column};
use super::references::{ObjectReferenceRole, object_reference_role};

/// The nodes around a node, passed down the walk. `Node::parent` walks from
/// the root, so a lookup for each column is slow in long expressions.
#[derive(Clone, Copy)]
pub(super) struct Surroundings<'tree> {
    parent: Option<tree_sitter::Node<'tree>>,
    grandparent: Option<tree_sitter::Node<'tree>>,
    access: Access,
}

impl Surroundings<'_> {
    pub(super) const ROOT: Self = Self {
        parent: None,
        grandparent: None,
        access: Access::Read,
    };

    fn parent_kind(&self) -> &'static str {
        self.parent.map_or("", |parent| parent.kind())
    }
}

/// Parameter and local variable names of each routine or trigger, lowercased.
pub(super) fn routine_variables(symbols: &[Symbol]) -> HashMap<String, HashSet<String>> {
    let routines: HashSet<&str> = symbols
        .iter()
        .filter(|symbol| matches!(symbol.kind, SymbolKind::Function | SymbolKind::Method))
        .map(|symbol| symbol.id.as_str())
        .collect();
    let mut variables: HashMap<String, HashSet<String>> = HashMap::new();
    for symbol in symbols
        .iter()
        .filter(|symbol| symbol.kind == SymbolKind::Variable)
    {
        if let Some(routine) = symbol
            .parent_id
            .as_deref()
            .filter(|parent| routines.contains(parent))
        {
            variables
                .entry(routine.to_string())
                .or_default()
                .insert(symbol.name.to_ascii_lowercase());
        }
    }
    variables
}

/// An `EXEC proc @Name = value` argument name belongs to the callee.
fn is_named_argument(field: tree_sitter::Node, around: Surroundings) -> bool {
    around.parent.is_some_and(|assignment| {
        assignment.kind() == "binary_expression"
            && assignment
                .child_by_field_name("left")
                .is_some_and(|left| left.id() == field.id())
    }) && around
        .grandparent
        .is_some_and(|statement| statement.kind() == "execute_statement")
}

fn is_custom_type(reference: tree_sitter::Node, parent: tree_sitter::Node) -> bool {
    parent
        .child_by_field_name("custom_type")
        .is_some_and(|ty| ty.id() == reference.id())
}

/// What an assignment does to the names in `child`.
fn child_access(
    source: &str,
    node: tree_sitter::Node,
    child: tree_sitter::Node,
    around: Surroundings,
) -> Access {
    let inherited = around.access;
    let is_left = || {
        node.child_by_field_name("left")
            .is_some_and(|left| left.id() == child.id())
    };
    let is_first = |kind: &str| {
        child.kind() == kind
            && node
                .children(&mut node.walk())
                .find(|sibling| sibling.kind() == kind)
                .is_some_and(|first| first.id() == child.id())
    };
    match node.kind() {
        "assignment" if is_left() => {
            let mut cursor = node.walk();
            node.children(&mut cursor)
                .find_map(|operator| assignment_access(source, operator))
                .unwrap_or(Access::Write)
        }
        "list" if child.kind() == "column" && holds_target_columns(around.parent_kind()) => {
            Access::Write
        }
        "binary_expression"
            if is_selected_value(around) && is_left() && is_equals_assignment(source, node) =>
        {
            Access::Write
        }
        "set_statement" if is_first("object_reference") => {
            let mut cursor = node.walk();
            node.children(&mut cursor)
                .find_map(|operator| assignment_access(source, operator))
                .unwrap_or(inherited)
        }
        "binary_expression" | "term" if is_left() => node
            .child_by_field_name("operator")
            .filter(|operator| operator.kind() != "=")
            .and_then(|operator| assignment_access(source, operator))
            .unwrap_or(inherited),
        _ if fills_variable(node, child) => Access::Write,
        _ => inherited,
    }
}

/// Whether a statement stores a value in `child`: `SELECT a INTO x FROM t`,
/// `FETCH c INTO x`, `EXEC @status = p`, `FOR x IN ...`.
fn fills_variable(node: tree_sitter::Node, child: tree_sitter::Node) -> bool {
    if child.kind() == "select_expression" {
        return std::iter::successors(child.prev_sibling(), |earlier| earlier.prev_sibling())
            .find(|earlier| !earlier.is_extra() && !is_into_option(earlier.kind()))
            .is_some_and(|earlier| earlier.kind() == "keyword_into");
    }
    holds_variable_targets(node.kind())
        && matches!(child.kind(), "identifier" | "field")
        && ["target", "return_status", "variable"].iter().any(|name| {
            node.children_by_field_name(name, &mut node.walk())
                .any(|target| target.id() == child.id())
        })
}

fn holds_variable_targets(statement: &str) -> bool {
    matches!(
        statement,
        "select"
            | "returning"
            | "execute_statement"
            | "fetch_cursor_statement"
            | "get_diagnostics_statement"
            | "for_statement"
    )
}

/// Parents of an `INSERT INTO t (a, b)` or `OUTPUT ... INTO t (a, b)` column list.
fn holds_target_columns(statement: &str) -> bool {
    matches!(statement, "insert" | "when_clause" | "tsql_output_clause")
}

fn is_selected_value(around: Surroundings) -> bool {
    around.parent_kind() == "term"
        && around
            .grandparent
            .is_some_and(|list| list.kind() == "select_expression")
}

/// T-SQL: `SELECT @total = amount` assigns the variable.
fn is_equals_assignment(source: &str, comparison: tree_sitter::Node) -> bool {
    let left = comparison.child_by_field_name("left");
    let operator = comparison.child_by_field_name("operator");
    operator.is_some_and(|operator| operator.kind() == "=")
        && left.is_some_and(|left| source[left.byte_range()].starts_with('@'))
}

/// `@a = 1` and `@a := 1` write the name. `@a += 1` also reads it.
fn assignment_access(source: &str, operator: tree_sitter::Node) -> Option<Access> {
    match operator.kind() {
        "=" | ":=" => Some(Access::Write),
        "tsql_compound_assignment_operator" => {
            match operator.utf8_text(source.as_bytes()).ok()?.trim() {
                ":=" => Some(Access::Write),
                text => text.ends_with('=').then_some(Access::ReadWrite),
            }
        }
        _ => None,
    }
}

/// The table that `accounts%ROWTYPE` or `accounts.balance%TYPE` names.
/// `total%TYPE` names a variable, not a table.
fn type_anchor_table(reference: tree_sitter::Node) -> Option<tree_sitter::Node> {
    let percent = reference.next_sibling().filter(|next| next.kind() == "%")?;
    let field = match percent.next_sibling()?.kind() {
        "keyword_rowtype" => "name",
        _ => "schema",
    };
    reference.child_by_field_name(field)
}

fn has_qualifier(field: tree_sitter::Node) -> bool {
    field
        .named_children(&mut field.walk())
        .any(|child| child.kind() == "object_reference")
}

fn is_variable_declaration(parent: &str) -> bool {
    matches!(
        parent,
        "function_argument"
            | "tsql_parameter"
            | "var_declaration"
            | "function_declaration"
            | "declare_statement"
    )
}

impl SqlExtractor {
    /// Recursively walk tree extracting identifiers from each node
    pub(super) fn walk_tree_for_identifiers(
        &mut self,
        node: tree_sitter::Node,
        containing_symbols: &ContainingSymbolIndex<'_>,
        scopes: &QueryScopes,
        around: Surroundings,
        depth: u32,
    ) {
        if !should_visit_tree_depth(depth) {
            return;
        }

        self.extract_identifier_from_node(node, containing_symbols, scopes, around);

        let Some(child_depth) = child_tree_depth(depth) else {
            return;
        };
        let mut cursor = node.walk();
        for child in node.children(&mut cursor) {
            let around = Surroundings {
                parent: Some(node),
                grandparent: around.parent,
                access: child_access(&self.base.content, node, child, around),
            };
            self.walk_tree_for_identifiers(child, containing_symbols, scopes, around, child_depth);
        }
    }

    /// Extract identifier from a single node based on its kind
    fn extract_identifier_from_node(
        &mut self,
        node: tree_sitter::Node,
        containing_symbols: &ContainingSymbolIndex<'_>,
        scopes: &QueryScopes,
        around: Surroundings,
    ) {
        match node.kind() {
            "object_reference" => {
                if let Some(name_node) = node.child_by_field_name("name")
                    && self.base.get_node_text(&name_node).starts_with('@')
                {
                    if around.parent_kind() != "field" {
                        let name = normalize_sql_identifier(&self.base.get_node_text(&name_node));
                        let scope = self.find_containing_symbol_id(node, containing_symbols);
                        self.base.create_identifier_with_access(
                            &name_node,
                            name,
                            IdentifierKind::VariableRef,
                            scope,
                            None,
                            around.access,
                        );
                    }
                    return;
                }
                if around.parent_kind() == "set_statement"
                    && let Some(name_node) = node.child_by_field_name("name")
                {
                    let name = normalize_sql_identifier(&self.base.get_node_text(&name_node));
                    let scope = self.find_containing_symbol_id(node, containing_symbols);
                    if node.named_child_count() == 1 && self.declares(scope.as_deref(), &name) {
                        self.base.create_identifier_with_access(
                            &name_node,
                            name,
                            IdentifierKind::VariableRef,
                            scope,
                            None,
                            around.access,
                        );
                    }
                    return;
                }
                if scopes.names_written_alias(node) {
                    return;
                }
                if let Some(invocation) = around.parent
                    && leading_column(&self.base, invocation)
                        .is_some_and(|column| column.id() == node.id())
                {
                    self.extract_leading_column(node, containing_symbols, scopes);
                    return;
                }
                let role = around
                    .parent
                    .and_then(|parent| object_reference_role(node, parent));
                let kind = match role {
                    Some(ObjectReferenceRole::Table | ObjectReferenceRole::TriggerTarget) => {
                        IdentifierKind::TypeUsage
                    }
                    Some(ObjectReferenceRole::Call) if around.parent_kind() != "invocation" => {
                        IdentifierKind::Call
                    }
                    _ => return,
                };
                if let Some(name_node) = super::references::object_reference_name_node(node) {
                    let name = normalize_sql_identifier(&self.base.get_node_text(&name_node));
                    let containing_symbol_id =
                        self.find_containing_symbol_id(node, containing_symbols);
                    if kind == IdentifierKind::Call
                        && let Some(metadata) = self.receiver_metadata(node)
                    {
                        self.base.create_identifier_with_metadata(
                            &name_node,
                            name,
                            kind,
                            containing_symbol_id,
                            metadata,
                        );
                    } else {
                        self.base
                            .create_identifier(&name_node, name, kind, containing_symbol_id);
                    }
                }
            }
            "invocation" => {
                let object_reference = self.base.find_child_by_type(&node, "object_reference");
                let name_node = if let Some(obj_ref) = object_reference {
                    obj_ref
                        .child_by_field_name("name")
                        .or_else(|| self.base.find_child_by_type(&obj_ref, "identifier"))
                } else {
                    self.base.find_child_by_type(&node, "identifier")
                };

                if let Some(name_node) = name_node {
                    let name = normalize_sql_identifier(&self.base.get_node_text(&name_node));
                    let containing_symbol_id =
                        self.find_containing_symbol_id(node, containing_symbols);

                    if let Some(metadata) =
                        object_reference.and_then(|reference| self.receiver_metadata(reference))
                    {
                        self.base.create_identifier_with_metadata(
                            &name_node,
                            name,
                            IdentifierKind::Call,
                            containing_symbol_id,
                            metadata,
                        );
                    } else {
                        self.base.create_identifier(
                            &name_node,
                            name,
                            IdentifierKind::Call,
                            containing_symbol_id,
                        );
                    }
                }
            }

            "identifier"
                if self.base.get_node_text(&node).starts_with('@')
                    && !matches!(around.parent_kind(), "field" | "object_reference" | "ERROR")
                    && !is_variable_declaration(around.parent_kind()) =>
            {
                let name = normalize_sql_identifier(&self.base.get_node_text(&node));
                let scope = self.find_containing_symbol_id(node, containing_symbols);
                self.base.create_identifier_with_access(
                    &node,
                    name,
                    IdentifierKind::VariableRef,
                    scope,
                    None,
                    around.access,
                );
            }

            "identifier"
                if around.access == Access::Write
                    && holds_variable_targets(around.parent_kind()) =>
            {
                let name = normalize_sql_identifier(&self.base.get_node_text(&node));
                let scope = self.find_containing_symbol_id(node, containing_symbols);
                if self.declares(scope.as_deref(), &name) {
                    self.base.create_identifier_with_access(
                        &node,
                        name,
                        IdentifierKind::VariableRef,
                        scope,
                        None,
                        around.access,
                    );
                }
            }

            "column"
                if around.parent_kind() == "list"
                    && !around
                        .grandparent
                        .is_some_and(|holder| holder.kind() == "permission_statement")
                    && let Some(name_node) = self.base.find_child_by_type(&node, "identifier") =>
            {
                let name = normalize_sql_identifier(&self.base.get_node_text(&name_node));
                let scope = self.find_containing_symbol_id(node, containing_symbols);
                let table = around
                    .parent
                    .and_then(|list| scopes.column_list_table(list));
                self.base.create_identifier_with_access(
                    &name_node,
                    name,
                    IdentifierKind::MemberAccess,
                    scope,
                    table,
                    around.access,
                );
            }

            "identifier" => {
                let is_type_name = around.parent.is_some_and(|reference| {
                    reference.kind() == "object_reference"
                        && if around
                            .grandparent
                            .is_some_and(|parent| is_custom_type(reference, parent))
                        {
                            reference.child_by_field_name("name")
                        } else {
                            type_anchor_table(reference)
                        }
                        .is_some_and(|name| name.id() == node.id())
                });
                let kind = if is_type_name {
                    IdentifierKind::TypeUsage
                } else if matches!(
                    around.parent_kind(),
                    "field" | "object_reference" | "column"
                ) {
                    return;
                } else if node
                    .next_sibling()
                    .is_some_and(|next| next.kind() == "function_arguments")
                {
                    IdentifierKind::Call
                } else if matches!(around.parent_kind(), "select_expression" | "field_access") {
                    IdentifierKind::MemberAccess
                } else {
                    return;
                };
                let name = normalize_sql_identifier(&self.base.get_node_text(&node));
                if name.is_empty() {
                    return;
                }
                let scope = self.find_containing_symbol_id(node, containing_symbols);
                self.base.create_identifier(&node, name, kind, scope);
            }

            "field" => {
                let Some(name_node) = node
                    .child_by_field_name("name")
                    .or_else(|| node.child_by_field_name("column"))
                else {
                    return;
                };
                let name = normalize_sql_identifier(&self.base.get_node_text(&name_node));
                if name.is_empty() {
                    return;
                }
                if self.is_assigned_alias(node, around) {
                    return;
                }
                let scope = self.find_containing_symbol_id(node, containing_symbols);
                let is_variable = name.starts_with('@')
                    || (!has_qualifier(node) && self.declares(scope.as_deref(), &name));
                if name.starts_with('@') && is_named_argument(node, around) {
                    return;
                }
                let (kind, table) = if is_variable {
                    (IdentifierKind::VariableRef, None)
                } else if scopes.names_created_table(node) {
                    self.base
                        .create_identifier(&name_node, name, IdentifierKind::TypeUsage, scope);
                    return;
                } else {
                    (
                        IdentifierKind::MemberAccess,
                        scopes.column_table(&self.base, node),
                    )
                };
                self.base.create_identifier_with_access(
                    &name_node,
                    name,
                    kind,
                    scope,
                    table,
                    around.access,
                );
            }

            "qualified_name" => {
                let mut rightmost_identifier = None;
                let mut cursor = node.walk();
                for child in node.children(&mut cursor) {
                    if child.kind() == "identifier" {
                        rightmost_identifier = Some(child);
                    }
                }

                if let Some(name_node) = rightmost_identifier {
                    let name = normalize_sql_identifier(&self.base.get_node_text(&name_node));
                    let containing_symbol_id =
                        self.find_containing_symbol_id(node, containing_symbols);

                    self.base.create_identifier(
                        &name_node,
                        name,
                        IdentifierKind::MemberAccess,
                        containing_symbol_id,
                    );
                }
            }

            _ => {}
        }
    }

    fn extract_leading_column(
        &mut self,
        column: tree_sitter::Node,
        containing_symbols: &ContainingSymbolIndex<'_>,
        scopes: &QueryScopes,
    ) {
        let Some(name_node) = column.child_by_field_name("name") else {
            return;
        };
        let name = normalize_sql_identifier(&self.base.get_node_text(&name_node));
        let scope = self.find_containing_symbol_id(column, containing_symbols);
        let is_variable = column.named_child_count() == 1 && self.declares(scope.as_deref(), &name);
        let (kind, table) = if is_variable {
            (IdentifierKind::VariableRef, None)
        } else {
            (
                IdentifierKind::MemberAccess,
                scopes.column_table(&self.base, column),
            )
        };
        self.base
            .create_identifier_with_access(&name_node, name, kind, scope, table, Access::Read);
    }

    /// Find the ID of the symbol that contains this node
    fn find_containing_symbol_id(
        &self,
        node: tree_sitter::Node,
        containing_symbols: &ContainingSymbolIndex<'_>,
    ) -> Option<String> {
        containing_symbols.find(node).map(|s| s.id.clone())
    }

    /// Whether a name is the new column of T-SQL `SELECT Total = SUM(q)`.
    fn is_assigned_alias(&self, field: tree_sitter::Node, around: Surroundings) -> bool {
        self.is_tsql
            && around.parent_kind() == "binary_expression"
            && around
                .grandparent
                .filter(|term| term.kind() == "term")
                .and_then(|term| super::views::assigned_alias(term, &self.base.content))
                .is_some_and(|(alias, _)| alias.id() == field.id())
    }

    /// Whether a routine declares a variable or a parameter of this name.
    fn declares(&self, routine: Option<&str>, name: &str) -> bool {
        routine
            .and_then(|routine| self.routine_variables.get(routine))
            .is_some_and(|variables| variables.contains(&name.to_ascii_lowercase()))
    }

    /// The qualifier of a called routine.
    fn receiver_metadata(
        &self,
        node: tree_sitter::Node,
    ) -> Option<HashMap<String, serde_json::Value>> {
        let parts = super::references::object_reference_parts(&self.base, node);
        let receiver_index = parts.len().checked_sub(2)?;
        let mut metadata =
            HashMap::from([("receiver".to_string(), parts[receiver_index].clone().into())]);
        if receiver_index > 0 {
            metadata.insert(
                "receiver_qualifier".to_string(),
                parts[..receiver_index].join(".").into(),
            );
        }
        Some(metadata)
    }
}
