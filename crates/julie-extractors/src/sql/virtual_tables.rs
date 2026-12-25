//! Columns of SQLite virtual tables. A module reads its arguments as free
//! text, so the grammar keeps them as a flat list of words and sizes.

use tree_sitter::Node;

/// Words after a column name that start an option or a constraint.
const COLUMN_OPTIONS: &[&str] = &[
    "UNINDEXED",
    "PRIMARY",
    "NOT",
    "NULL",
    "UNIQUE",
    "DEFAULT",
    "CHECK",
    "COLLATE",
    "REFERENCES",
    "CONSTRAINT",
    "GENERATED",
    "HIDDEN",
    "PARTITION",
    "AUXILIARY",
];

pub(crate) struct VirtualColumn<'tree> {
    pub(crate) argument: Node<'tree>,
    pub(crate) name: Node<'tree>,
    /// `float[768]` in `embedding float[768]`; `None` for an untyped column.
    pub(crate) type_text: Option<String>,
}

/// The columns a `create_virtual_table` declares. `tokenize = 'porter'` is a
/// module option; `embedding float[8] distance_metric=cosine` is a column.
pub(crate) fn virtual_columns<'tree>(
    content: &str,
    table: Node<'tree>,
) -> Vec<VirtualColumn<'tree>> {
    let mut cursor = table.walk();
    table
        .named_children(&mut cursor)
        .filter(|child| child.kind() == "module_argument")
        .filter_map(|argument| virtual_column(content, argument))
        .collect()
}

fn virtual_column<'tree>(content: &str, argument: Node<'tree>) -> Option<VirtualColumn<'tree>> {
    let mut cursor = argument.walk();
    let words: Vec<Node> = argument
        .children(&mut cursor)
        .filter(|child| !child.is_extra())
        .take_while(|child| child.kind() != "=")
        .collect();
    let (name, mut rest) = words.split_first()?;
    if name.kind() != "identifier" || name.is_missing() {
        return None;
    }
    if argument.child_by_field_name("value").is_some() {
        let (_option, declaration) = rest.split_last()?;
        rest = declaration;
    }
    let type_nodes: Vec<&Node> = rest
        .iter()
        .take_while(|word| {
            content
                .get(word.byte_range())
                .is_some_and(|text| !COLUMN_OPTIONS.contains(&text.to_ascii_uppercase().as_str()))
        })
        .collect();
    let type_text = type_nodes
        .first()
        .zip(type_nodes.last())
        .and_then(|(first, last)| super::types::span_text(content, first, last));
    Some(VirtualColumn {
        argument,
        name: *name,
        type_text,
    })
}
