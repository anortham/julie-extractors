/// JSON extractor - Extract keys and objects as symbols
///
/// Extracts JSON key-value pairs as symbols for semantic search and navigation.
/// - Top-level keys and nested object keys are extracted
/// - Objects and arrays are treated as SymbolKind::Module (containers)
/// - Primitive values are treated as SymbolKind::Variable
use crate::base::{
    BaseExtractor, Identifier, NormalizedSpan, PendingRelationship, Relationship,
    StructuredPendingRelationship, Symbol, SymbolKind,
};
use crate::test_detection::apply_test_role;
use crate::tree_traversal::{child_tree_depth, should_visit_tree_depth};
use std::collections::HashMap;
use std::path::Path;
use tree_sitter::Tree;

mod comments;
pub(crate) mod manifest;
pub(crate) mod relationships;
mod test_detection;

pub(crate) use comments::comment_documents_following_value;

const MAX_DOC_CHARS: usize = 2000;
const MAX_SIGNATURE_CHARS: usize = 80;

pub struct JsonExtractor {
    pub(crate) base: BaseExtractor,
    config_keys: crate::base::config_literals::ConfigKeyIndex,
    has_comments: bool,
}

impl JsonExtractor {
    pub fn new(
        language: String,
        file_path: String,
        source_code: String,
        workspace_root: &Path,
    ) -> Self {
        let has_comments = source_code.contains("//") || source_code.contains("/*");
        let base = BaseExtractor::new(language, file_path, source_code, workspace_root);
        Self {
            base,
            config_keys: Default::default(),
            has_comments,
        }
    }

    pub fn extract_symbols(&mut self, tree: &tree_sitter::Tree) -> Vec<Symbol> {
        let mut symbols = Vec::new();
        self.walk_tree_for_symbols(tree.root_node(), &mut symbols, None, None, 0);
        symbols
    }

    /// Walk the tree and extract key-value pair symbols
    fn walk_tree_for_symbols(
        &mut self,
        node: tree_sitter::Node,
        symbols: &mut Vec<Symbol>,
        parent_id: Option<String>,
        array_index: Option<usize>,
        depth: u32,
    ) {
        if !should_visit_tree_depth(depth) {
            return;
        }

        let symbol =
            self.extract_symbol_from_node(node, parent_id.as_deref(), array_index, symbols);
        let mut current_parent_id = parent_id;

        if let Some(sym) = symbol {
            current_parent_id = Some(sym.id.clone());
            symbols.push(sym);
        }

        // Recursively process child nodes
        let Some(child_depth) = child_tree_depth(depth) else {
            return;
        };
        let is_array = node.kind() == "array";
        let mut element_index = 0usize;
        let mut cursor = node.walk();
        for child in node.children(&mut cursor) {
            let child_array_index = if is_array && child.is_named() && child.kind() != "comment" {
                let idx = element_index;
                element_index += 1;
                Some(idx)
            } else {
                None
            };
            self.walk_tree_for_symbols(
                child,
                symbols,
                current_parent_id.clone(),
                child_array_index,
                child_depth,
            );
        }
    }

    /// Extract symbol from a node based on its type
    fn extract_symbol_from_node(
        &mut self,
        node: tree_sitter::Node,
        parent_id: Option<&str>,
        array_index: Option<usize>,
        symbols: &[Symbol],
    ) -> Option<Symbol> {
        match node.kind() {
            "pair" => self.extract_pair(node, parent_id, symbols),
            "object" => self.extract_array_element_object(node, parent_id, array_index),
            _ => None,
        }
    }

    /// An object inside an array has no key, so it gets a container symbol named
    /// by its element index (`[0]`), matching the `$.items[0]` fact paths.
    fn extract_array_element_object(
        &mut self,
        node: tree_sitter::Node,
        parent_id: Option<&str>,
        array_index: Option<usize>,
    ) -> Option<Symbol> {
        let index = match array_index {
            Some(index) => index,
            None => {
                let array = node.parent().filter(|parent| parent.kind() == "array")?;
                array_element_index(array, node)?
            }
        };
        let options = crate::base::SymbolOptions {
            parent_id: parent_id.map(str::to_string),
            doc_comment: self.value_doc(node, node),
            ..Default::default()
        };
        let symbol = self.base.create_symbol_with_body_span(
            &node,
            format!("[{index}]"),
            SymbolKind::Module,
            options,
            Some(NormalizedSpan::from_node(&node)),
        );
        Some(symbol)
    }

    /// Extract a key-value pair as a symbol
    fn extract_pair(
        &mut self,
        node: tree_sitter::Node,
        parent_id: Option<&str>,
        symbols: &[Symbol],
    ) -> Option<Symbol> {
        use crate::base::SymbolOptions;

        let (key_node, value_node) = match (
            node.child_by_field_name("key"),
            node.child_by_field_name("value"),
        ) {
            (Some(k), Some(v)) => (k, v),
            _ => {
                if node.child_count() < 3 {
                    return None;
                }
                let k = node.child(0)?;
                let v = node.child((node.child_count() - 1) as u32)?;
                (k, v)
            }
        };

        let key_name = decode_json_string(self.base.get_node_text(&key_node).as_str());

        let symbol_kind = match value_node.kind() {
            "object" | "array" => SymbolKind::Module,
            _ => SymbolKind::Variable,
        };

        let options = SymbolOptions {
            signature: scalar_signature(&self.base, key_node, value_node),
            visibility: None,
            parent_id: parent_id.map(|s| s.to_string()),
            doc_comment: self.value_doc(node, value_node),
            ..Default::default()
        };

        let body_span = matches!(value_node.kind(), "object" | "array")
            .then(|| NormalizedSpan::from_node(&value_node));
        let mut symbol = self.base.create_symbol_with_body_span(
            &node,
            key_name.clone(),
            symbol_kind,
            options,
            body_span,
        );

        if let Some(role) = test_detection::role_for_description_pair(&self.base, node, &key_name) {
            apply_test_role(symbol.metadata.get_or_insert_with(HashMap::new), role);
        }

        if value_node.kind() == "string" {
            let literal_text = decode_json_string(&self.base.get_node_text(&value_node));
            if !literal_text.is_empty() {
                let carrier = self.config_keys.carrier(symbols, parent_id, &key_name);
                self.base.record_literal(
                    &value_node,
                    literal_text,
                    Some(carrier),
                    0,
                    Some(symbol.id.clone()),
                );
            }
        }

        Some(symbol)
    }

    /// The doc of a pair or array element: a JSONC comment that documents it,
    /// else the `description`/`summary`/`title` of an object value, else the
    /// decoded text of a string value (truncated for semantic search).
    fn value_doc(&self, holder: tree_sitter::Node, value: tree_sitter::Node) -> Option<String> {
        let content = &self.base.content;
        let text = if self.has_comments {
            comments::leading_doc(content, holder)
                .or_else(|| comments::trailing_doc(content, holder))
        } else {
            None
        }
        .or_else(|| match value.kind() {
            "object" => schema_description(content, value),
            "string" => Some(decode_json_string(&self.base.get_node_text(&value))),
            _ => None,
        })?;
        if text.is_empty() {
            return None;
        }
        if text.len() <= MAX_DOC_CHARS {
            Some(text)
        } else {
            Some(text.chars().take(MAX_DOC_CHARS).collect())
        }
    }
    pub fn extract_identifiers(
        &mut self,
        _tree: &tree_sitter::Tree,
        _symbols: &[Symbol],
    ) -> Vec<Identifier> {
        // JSON is configuration data - no code identifiers
        Vec::new()
    }

    pub fn infer_types(&self, _symbols: &[Symbol]) -> HashMap<String, String> {
        HashMap::new()
    }

    /// Extract JSON Schema `$ref` relationships and package-manifest edges.
    /// Local pointers resolve to concrete `Relationship`s; references into
    /// other documents emit structured pending relationships.
    pub fn extract_relationships(&mut self, tree: &Tree, symbols: &[Symbol]) -> Vec<Relationship> {
        let mut relationships = Vec::new();
        relationships::extract_relationships_internal(
            &mut self.base,
            tree.root_node(),
            symbols,
            &mut relationships,
        );
        relationships
    }

    pub fn get_pending_relationships(&self) -> Vec<PendingRelationship> {
        self.base.get_pending_relationships()
    }

    pub fn get_type_argument_usages(&self) -> Vec<crate::base::TypeArgumentUsage> {
        self.base.get_type_argument_usages()
    }

    /// Clone captured call-argument literals.
    pub fn get_literals(&self) -> Vec<crate::base::Literal> {
        self.base.get_literals()
    }

    pub fn get_structured_pending_relationships(&self) -> Vec<StructuredPendingRelationship> {
        self.base.get_structured_pending_relationships()
    }
}

/// Index of `element` among the value elements of `array`, skipping comments.
pub(crate) fn array_element_index(
    array: tree_sitter::Node,
    element: tree_sitter::Node,
) -> Option<usize> {
    let mut cursor = array.walk();
    array
        .named_children(&mut cursor)
        .filter(|child| child.kind() != "comment")
        .position(|child| child.id() == element.id())
}

/// The value of a JSON string token: escapes decoded, quotes removed. Text that
/// is not a valid JSON string (a parse-error fragment) only loses its quotes.
pub(crate) fn decode_json_string(raw: &str) -> String {
    let raw = raw.trim();
    if let Some(inner) = raw.strip_prefix('"').and_then(|s| s.strip_suffix('"'))
        && !inner.as_bytes().contains(&b'\\')
    {
        return inner.to_string();
    }
    serde_json::from_str::<String>(raw).unwrap_or_else(|_| {
        let inner = raw.strip_prefix('"').unwrap_or(raw);
        inner.strip_suffix('"').unwrap_or(inner).to_string()
    })
}

/// `"key": value` for a scalar pair, as written, truncated like TOML signatures.
fn scalar_signature(
    base: &BaseExtractor,
    key: tree_sitter::Node,
    value: tree_sitter::Node,
) -> Option<String> {
    if matches!(value.kind(), "object" | "array") {
        return None;
    }
    let key_text = base.content.get(key.start_byte()..key.end_byte())?;
    let val_text = base.content.get(value.start_byte()..value.end_byte())?;
    let total_bytes = key_text.len() + 2 + val_text.len();
    let mut signature = String::with_capacity(total_bytes);
    signature.push_str(key_text);
    signature.push_str(": ");
    signature.push_str(val_text);
    if total_bytes <= MAX_SIGNATURE_CHARS || signature.chars().count() <= MAX_SIGNATURE_CHARS {
        return Some(signature);
    }
    let kept: String = signature.chars().take(MAX_SIGNATURE_CHARS - 3).collect();
    Some(format!("{kept}..."))
}

/// The first non-empty `description`, `summary`, or `title` string held
/// directly by a JSON Schema or OpenAPI object.
fn schema_description(content: &str, object: tree_sitter::Node) -> Option<String> {
    let mut summary: Option<String> = None;
    let mut title: Option<String> = None;
    let mut cursor = object.walk();
    for pair in object.named_children(&mut cursor) {
        if pair.kind() != "pair" {
            continue;
        }
        let Some(key) = pair.child_by_field_name("key") else {
            continue;
        };
        let Some(value) = pair.child_by_field_name("value") else {
            continue;
        };
        if value.kind() != "string" {
            continue;
        }
        let Some(key_text) = content.get(key.start_byte()..key.end_byte()) else {
            continue;
        };
        let key_trimmed = key_text.trim();
        let slot = match key_trimmed {
            "\"description\"" => 0,
            "\"summary\"" if summary.is_none() => 1,
            "\"title\"" if summary.is_none() && title.is_none() => 2,
            other if other.as_bytes().contains(&b'\\') => {
                match decode_json_string(other).as_str() {
                    "description" => 0,
                    "summary" if summary.is_none() => 1,
                    "title" if summary.is_none() && title.is_none() => 2,
                    _ => continue,
                }
            }
            _ => continue,
        };
        let Some(value_text) = content.get(value.start_byte()..value.end_byte()) else {
            continue;
        };
        let text = decode_json_string(value_text);
        if text.is_empty() {
            continue;
        }
        match slot {
            0 => return Some(text),
            1 => summary = Some(text),
            2 => title = Some(text),
            _ => {}
        }
    }
    summary.or(title)
}
