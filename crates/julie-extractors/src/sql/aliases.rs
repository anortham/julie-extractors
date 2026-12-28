//! Table aliases in query scopes.
//!
//! A column reference names its table through an alias (`o.total`), the
//! table name itself (`orders.total`), or nothing when the query reads one
//! table. Each statement and each query inside it is a scope; an inner scope
//! sees the aliases of the scopes around it.

use crate::base::BaseExtractor;
use crate::sql::helpers::normalize_sql_identifier;
use crate::tree_traversal::{child_tree_depth, should_visit_tree_depth};
use std::collections::{HashMap, HashSet};
use tree_sitter::Node;

/// The table names each query of a file can use, from one walk of the tree.
#[derive(Default)]
pub(super) struct QueryScopes {
    scopes: Vec<QueryScope>,
    columns: HashMap<usize, ColumnSite>,
    written_columns: HashMap<usize, WrittenTable>,
    written_aliases: HashSet<usize>,
    created_tables: HashSet<usize>,
}

#[derive(Default)]
struct QueryScope {
    parent: Option<usize>,
    tables: Vec<TableBinding>,
    only_table: Option<String>,
    written_name: Option<String>,
}

/// `table` is `None` for a derived table (`FROM (SELECT ...) sub`) or a
/// table variable. An `explicit` alias outranks a bare table name, so
/// `UPDATE a ... FROM accounts a` binds `a` to `accounts`.
struct TableBinding {
    alias: String,
    table: Option<String>,
    explicit: bool,
    written_by: Option<usize>,
}

struct ColumnSite {
    scope: usize,
    assigned: bool,
}

enum WrittenTable {
    OfScope(usize),
    Named(Option<String>),
}

#[derive(Clone, Copy)]
struct Position {
    scope: usize,
    assigned: bool,
    /// Inside a `$$` body, where `SELECT ... INTO` fills variables.
    dollar_quoted: bool,
    /// Inside one side of a `UNION`, whose `ORDER BY` names result columns.
    set_operand: bool,
}

impl QueryScopes {
    pub(super) fn from_tree(base: &BaseExtractor, root: Node) -> Self {
        let mut scopes = Self::default();
        let scope = scopes.open(None);
        let position = Position {
            scope,
            assigned: false,
            dollar_quoted: false,
            set_operand: false,
        };
        scopes.visit(base, root, position, 0);
        scopes.settle();
        scopes
    }

    /// The table a `field` node reads or writes, from its qualifier or from
    /// the only table its query reads.
    pub(super) fn column_table(&self, base: &BaseExtractor, field: Node) -> Option<String> {
        let site = self.columns.get(&field.id())?;
        if let Some(qualifier) = column_qualifier(base, field) {
            return self.named_table(site.scope, &qualifier);
        }
        if site.assigned
            && let Some(table) = self.written_table(site.scope)
        {
            return Some(table);
        }
        self.scopes[site.scope].only_table.clone()
    }

    /// The table that owns the columns of a written column list, as in
    /// `INSERT INTO orders (id)` and `OUTPUT inserted.id INTO audit (id)`.
    pub(super) fn column_list_table(&self, column_list: Node) -> Option<String> {
        match self.written_columns.get(&column_list.id())? {
            WrittenTable::OfScope(scope) => self.written_table(*scope),
            WrittenTable::Named(table) => table.clone(),
        }
    }

    /// Whether a write names its table through an alias of its `FROM`, as in
    /// T-SQL `UPDATE a SET ... FROM accounts a` and `DELETE a FROM accounts a`.
    /// The `FROM` holds the reference to the real table.
    pub(super) fn names_written_alias(&self, reference: Node) -> bool {
        self.written_aliases.contains(&reference.id())
    }

    /// Whether a `field` node is the target of T-SQL `SELECT ... INTO table`.
    /// The same syntax fills a variable when the routine declares that name.
    pub(super) fn names_created_table(&self, field: Node) -> bool {
        self.created_tables.contains(&field.id())
    }

    fn open(&mut self, parent: Option<usize>) -> usize {
        self.scopes.push(QueryScope {
            parent,
            ..QueryScope::default()
        });
        self.scopes.len() - 1
    }

    fn named_table(&self, scope: usize, name: &str) -> Option<String> {
        let mut scope = Some(scope);
        while let Some(current) = scope {
            let current = &self.scopes[current];
            let matching = |explicit: bool| {
                current.tables.iter().find(|binding| {
                    binding.explicit == explicit && binding.alias.eq_ignore_ascii_case(name)
                })
            };
            if let Some(binding) = matching(true).or_else(|| matching(false)) {
                return binding.table.clone();
            }
            scope = current.parent;
        }
        None
    }

    fn written_table(&self, scope: usize) -> Option<String> {
        let mut scope = Some(scope);
        while let Some(current) = scope {
            if let Some(name) = &self.scopes[current].written_name {
                return self.named_table(current, name);
            }
            scope = self.scopes[current].parent;
        }
        None
    }

    fn settle(&mut self) {
        for scope in &mut self.scopes {
            let aliases: HashSet<String> = scope
                .tables
                .iter()
                .filter(|binding| binding.explicit)
                .map(|binding| binding.alias.to_ascii_lowercase())
                .collect();
            let written_aliases = &mut self.written_aliases;
            scope.tables.retain(|binding| {
                let Some(reference) = binding.written_by.filter(|_| {
                    !binding.explicit && aliases.contains(&binding.alias.to_ascii_lowercase())
                }) else {
                    return true;
                };
                written_aliases.insert(reference);
                false
            });
            scope.only_table = scope.tables.first().and_then(|first| {
                scope
                    .tables
                    .iter()
                    .all(|binding| binding.table == first.table)
                    .then(|| first.table.clone())
                    .flatten()
            });
        }
    }

    fn visit(&mut self, base: &BaseExtractor, node: Node, mut position: Position, depth: u32) {
        if !should_visit_tree_depth(depth) {
            return;
        }
        let Some(child_depth) = child_tree_depth(depth) else {
            return;
        };
        let kind = node.kind();
        if is_scope(node) {
            position.scope = self.open(Some(position.scope));
            position.assigned = false;
            position.set_operand = false;
        }
        match kind {
            "field" => {
                self.columns.insert(
                    node.id(),
                    ColumnSite {
                        scope: position.scope,
                        assigned: position.assigned,
                    },
                );
            }
            "invocation" => {
                if let Some(column) = leading_column(base, node) {
                    self.columns.insert(
                        column.id(),
                        ColumnSite {
                            scope: position.scope,
                            assigned: false,
                        },
                    );
                }
            }
            "relation" => self.bind_relation(base, node, position.scope),
            "lateral_join" | "lateral_cross_join" => {
                let alias = alias_name(base, node);
                self.bind_derived(alias, position.scope);
            }
            _ => {}
        }

        if node.child_count() == 0 && kind != "insert" {
            return;
        }
        let has = |wanted: &str| {
            node.children(&mut node.walk())
                .any(|child| child.kind() == wanted)
        };
        position.dollar_quoted |= has("dollar_quote");
        let is_merge = kind == "statement" && has("keyword_merge");
        let binds_references = matches!(kind, "from" | "insert" | "create_index")
            || is_merge
            || (kind == "statement" && has("delete"));
        let writes_one_table = kind == "insert"
            || is_merge
            || (kind == "update"
                && !has("join")
                && node
                    .children(&mut node.walk())
                    .filter(|child| child.kind() == "relation")
                    .take(2)
                    .count()
                    == 1);

        let mut query = None;
        let mut open_binding = None;
        let mut follows_into = false;
        for child in node.children(&mut node.walk()) {
            let child_kind = child.kind();
            match child_kind {
                "select" | "keyword_return" => query = Some(self.open(Some(position.scope))),
                ";" | "keyword_on" => query = None,
                _ => {}
            }
            let mut inner = position;
            inner.scope = query.unwrap_or(position.scope);
            inner.set_operand = kind == "set_operation";

            match child_kind {
                "object_reference" if binds_references => {
                    let written = matches!(kind, "from" | "statement") && !is_merge;
                    self.bind(base, child, None, inner.scope, written);
                    open_binding = Some(self.scopes[inner.scope].tables.len() - 1);
                }
                "subquery" if is_merge => {
                    self.bind_derived(String::new(), inner.scope);
                    open_binding = Some(self.scopes[inner.scope].tables.len() - 1);
                }
                "identifier" => {
                    if let Some(binding) = open_binding.take() {
                        let binding = &mut self.scopes[inner.scope].tables[binding];
                        binding.alias = normalize_sql_identifier(&base.get_node_text(&child));
                        binding.explicit = true;
                    }
                }
                "keyword_as" | "keyword_with" | "table_hint" | "comment" | "marginalia" => {}
                _ => open_binding = None,
            }

            match (kind, child_kind) {
                ("insert" | "when_clause", "list") => {
                    if holds_columns(child) {
                        self.written_columns
                            .insert(child.id(), WrittenTable::OfScope(position.scope));
                    } else {
                        inner.scope = self.open(Some(position.scope));
                    }
                }
                ("tsql_output_clause", "list") => {
                    let table = node
                        .children(&mut node.walk())
                        .find(|sibling| sibling.kind() == "object_reference")
                        .and_then(|reference| reference_name(base, reference))
                        .filter(|table| !table.starts_with('@'));
                    self.written_columns
                        .insert(child.id(), WrittenTable::Named(table));
                }
                ("from", "order_by") if position.set_operand => inner.scope = self.open(None),
                ("set_operation", "order_by") => inner.scope = self.open(None),
                ("assignment", _)
                    if node
                        .child_by_field_name("left")
                        .is_some_and(|left| left.id() == child.id()) =>
                {
                    inner.assigned = true;
                    self.written_columns
                        .insert(child.id(), WrittenTable::OfScope(position.scope));
                }
                (_, "select_expression") if follows_into => {
                    if !position.dollar_quoted
                        && let Some(target) = only_field(child)
                    {
                        self.created_tables.insert(target.id());
                    }
                    inner.scope = self.open(None);
                }
                _ => {}
            }
            follows_into = child_kind == "keyword_into"
                || (follows_into && (child.is_extra() || is_into_option(child_kind)));

            self.visit(base, child, inner, child_depth);
        }

        if writes_one_table {
            let scope = &mut self.scopes[position.scope];
            scope.written_name = scope.tables.first().map(|binding| binding.alias.clone());
        }
    }

    fn bind_relation(&mut self, base: &BaseExtractor, relation: Node, scope: usize) {
        let mut cursor = relation.walk();
        let mut children = relation.named_children(&mut cursor);
        let source = children.find(|child| {
            matches!(child.kind(), "object_reference" | "relation") && !child.is_extra()
        });
        match source {
            Some(source) if source.kind() == "object_reference" => {
                let written = relation
                    .parent()
                    .is_some_and(|parent| parent.kind() == "update");
                let alias = relation.child_by_field_name("alias");
                self.bind(base, source, alias, scope, written);
            }
            Some(_) => {}
            None => {
                self.bind_derived(alias_name(base, relation), scope);
            }
        }
    }

    fn bind(
        &mut self,
        base: &BaseExtractor,
        reference: Node,
        alias: Option<Node>,
        scope: usize,
        written: bool,
    ) {
        let table = reference_name(base, reference);
        let explicit = alias.is_some();
        let alias = alias
            .map(|alias| normalize_sql_identifier(&base.get_node_text(&alias)))
            .or_else(|| table.clone())
            .unwrap_or_default();
        let qualified = super::references::object_reference_parts(base, reference).len() > 1;
        self.scopes[scope].tables.push(TableBinding {
            alias,
            table: table.filter(|table| !table.starts_with('@')),
            explicit,
            written_by: (written && !qualified).then(|| reference.id()),
        });
    }

    fn bind_derived(&mut self, alias: String, scope: usize) {
        self.scopes[scope].tables.push(TableBinding {
            alias,
            table: None,
            explicit: true,
            written_by: None,
        });
    }
}

/// Words between `INTO` and its target, as in `SELECT a INTO TEMP TABLE b`.
pub(super) fn is_into_option(kind: &str) -> bool {
    matches!(
        kind,
        "keyword_strict"
            | "keyword_temp"
            | "keyword_temporary"
            | "keyword_unlogged"
            | "keyword_table"
    )
}

/// The column in `substring(name FROM 1)`. The grammar reads it as the unit
/// of `EXTRACT(year FROM placed_at)`, which is not a column.
pub(super) fn leading_column<'tree>(
    base: &BaseExtractor,
    invocation: Node<'tree>,
) -> Option<Node<'tree>> {
    let column = invocation.child_by_field_name("unit")?;
    let function = invocation
        .named_children(&mut invocation.walk())
        .find(|child| child.kind() == "object_reference")
        .and_then(|function| reference_name(base, function))?;
    (!function.eq_ignore_ascii_case("extract")).then_some(column)
}

fn column_qualifier(base: &BaseExtractor, column: Node) -> Option<String> {
    if column.kind() == "object_reference" {
        return column
            .child_by_field_name("schema")
            .map(|qualifier| normalize_sql_identifier(&base.get_node_text(&qualifier)));
    }
    let qualifier = column
        .named_children(&mut column.walk())
        .find(|child| child.kind() == "object_reference")?;
    reference_name(base, qualifier)
}

fn is_scope(node: Node) -> bool {
    match node.kind() {
        "statement" | "subquery" | "create_query" | "cursor_query" | "perform_statement"
        | "return_statement" => true,
        // PL/pgSQL: `total := count(*) FROM orders`
        "assignment" => node
            .named_children(&mut node.walk())
            .any(|child| child.kind() == "from"),
        _ => false,
    }
}

fn alias_name(base: &BaseExtractor, source: Node) -> String {
    source
        .child_by_field_name("alias")
        .map(|alias| normalize_sql_identifier(&base.get_node_text(&alias)))
        .unwrap_or_default()
}

fn reference_name(base: &BaseExtractor, reference: Node) -> Option<String> {
    reference
        .child_by_field_name("name")
        .map(|name| normalize_sql_identifier(&base.get_node_text(&name)))
}

fn holds_columns(list: Node) -> bool {
    list.named_children(&mut list.walk())
        .find(|child| !child.is_extra())
        .is_some_and(|child| child.kind() == "column")
}

/// The `field` of a select list that holds that one name and nothing else.
fn only_field(select_expression: Node) -> Option<Node> {
    let mut cursor = select_expression.walk();
    let mut terms = select_expression.named_children(&mut cursor);
    let term = terms.next()?;
    if terms.next().is_some() || term.kind() != "term" || term.named_child_count() != 1 {
        return None;
    }
    term.child_by_field_name("value")
        .filter(|value| value.kind() == "field")
}
