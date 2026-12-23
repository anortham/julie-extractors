/// Function and method extraction
/// Handles regular functions, async functions, lambdas, and method detection
use super::super::base::{Symbol, SymbolKind, SymbolOptions, Visibility, normalize_annotations};
use super::PythonExtractor;
use super::{decorators, helpers, signatures, type_facts};
use crate::test_detection::apply_callable_test_metadata;
use std::collections::HashMap;
use tree_sitter::Node;

/// Extract a regular function definition
pub fn extract_function(extractor: &mut PythonExtractor, node: Node) -> Option<Symbol> {
    // Extract function name from 'name' field
    let name_node = node.child_by_field_name("name")?;
    let name = extractor.base_mut().get_node_text(&name_node);

    // Check if it's an async function
    let is_async = signatures::has_async_keyword(&node);

    // Extract parameters from 'parameters' field
    let parameters_node = node.child_by_field_name("parameters");
    let params = if let Some(parameters_node) = parameters_node {
        signatures::extract_parameters(extractor, &parameters_node)
    } else {
        Vec::new()
    };

    let return_type = node
        .child_by_field_name("return_type")
        .map(|return_type_node| extractor.base_mut().get_node_text(&return_type_node))
        .unwrap_or_default();
    let inferred_return_type = if return_type.is_empty() {
        extractor
            .return_types
            .inferred_function_return_type(extractor.base(), node)
    } else {
        None
    };
    let return_arrow = if return_type.is_empty() {
        String::new()
    } else {
        format!(" -> {return_type}")
    };

    // Extract decorators
    let decorators_list = decorators::extract_decorators(extractor, &node);
    let decorator_texts = decorators::extract_decorator_texts(extractor, &node);
    let annotations = normalize_annotations(&decorator_texts, "python");
    let annotation_keys: Vec<String> = annotations
        .iter()
        .map(|marker| marker.annotation_key.clone())
        .collect();
    let decorator_info = decorators::signature_prefix(&decorator_texts);

    // Build signature
    let async_prefix = if is_async { "async " } else { "" };
    let type_parameters = node
        .child_by_field_name("type_parameters")
        .map(|type_parameters| extractor.base().get_node_text(&type_parameters))
        .unwrap_or_default();
    let signature = format!(
        "{}{}def {}{}({}){}",
        decorator_info,
        async_prefix,
        name,
        type_parameters,
        params.join(", "),
        return_arrow
    );

    // Determine if it's a method or function based on context
    let (symbol_kind, parent_id, nested_in_function) =
        determine_function_kind(extractor, &node, &name, &decorators_list);

    // Extract docstring
    let doc_comment = super::types::extract_docstring(extractor, &node);

    // Infer visibility from name
    let visibility = signatures::infer_visibility(&name);

    let mut metadata = HashMap::new();
    if name == "__new__"
        && !is_async
        && decorators_list.is_empty()
        && returns_allocation(extractor, node) == Some(true)
    {
        metadata.insert("returns_allocation".into(), true.into());
    }
    metadata.insert("decorators".to_string(), serde_json::json!(decorators_list));
    metadata.insert("isAsync".to_string(), serde_json::json!(is_async));
    metadata.insert("returnType".to_string(), serde_json::json!(return_type));
    if let Some(inferred_return_type) = inferred_return_type {
        metadata.insert(
            "inferredReturnType".to_string(),
            serde_json::json!(inferred_return_type),
        );
    }

    // pytest and unittest collect only module- and class-level callables.
    if !nested_in_function {
        apply_callable_test_metadata(
            "python",
            &name,
            &extractor.base().file_path,
            &symbol_kind,
            &annotation_keys,
            doc_comment.as_deref(),
            &mut metadata,
        );
    }

    let symbol = extractor.base_mut().create_symbol(
        &node,
        name,
        symbol_kind,
        SymbolOptions {
            signature: Some(signature),
            visibility: Some(visibility),
            parent_id,
            metadata: Some(metadata),
            doc_comment,
            annotations,
        },
    );
    if let Some(return_type_node) = node.child_by_field_name("return_type") {
        type_facts::record_annotation_fact(extractor.base_mut(), &symbol.id, return_type_node);
    }
    Some(symbol)
}

/// Extract an async function definition
pub fn extract_async_function(extractor: &mut PythonExtractor, node: Node) -> Option<Symbol> {
    // Async functions are handled the same way as regular functions
    // The has_async_keyword check will detect the async keyword
    extract_function(extractor, node)
}

/// Extract a lambda expression
pub(super) fn extract_lambda(extractor: &mut PythonExtractor, node: Node) -> Symbol {
    // Extract lambda parameters
    let parameters_node = node.child_by_field_name("parameters");
    let params = if let Some(parameters_node) = parameters_node {
        signatures::extract_parameters(extractor, &parameters_node)
    } else {
        Vec::new()
    };

    // Extract lambda body (simplified)
    let body_node = node.child_by_field_name("body");
    let body = if let Some(body_node) = body_node {
        extractor.base_mut().get_node_text(&body_node)
    } else {
        String::new()
    };

    // Create signature: lambda params: body
    let signature = format!("lambda {}: {}", params.join(", "), body);

    // One-based like every displayed line number, with no angle brackets for search tokenization
    let start_pos = node.start_position();
    let name = format!("lambda_{}", start_pos.row + 1);

    // Extract doc comment (preceding comments)
    let doc_comment = extractor.base().find_doc_comment(&node);
    let parent_id = helpers::find_enclosing_callable_id(extractor, &node);

    extractor.base_mut().create_symbol(
        &node,
        name,
        SymbolKind::Function,
        SymbolOptions {
            signature: Some(signature),
            visibility: Some(Visibility::Public),
            parent_id,
            metadata: None,
            doc_comment,
            annotations: Vec::new(),
        },
    )
}

/// Classify a def by its nearest enclosing definition: a class body makes it a
/// method of that class, a function body makes it a nested function of that
/// function, and the module makes it a top-level function. The flag reports
/// the nested-function case.
fn determine_function_kind(
    extractor: &PythonExtractor,
    node: &Node,
    name: &str,
    decorators: &[String],
) -> (SymbolKind, Option<String>, bool) {
    let mut current = *node;
    while let Some(parent) = current.parent() {
        current = parent;
        let is_class = match parent.kind() {
            "class_definition" => true,
            "function_definition" | "async_function_definition" => false,
            _ => continue,
        };
        let Some(name_node) = parent.child_by_field_name("name") else {
            continue;
        };
        let parent_name = extractor.base().get_node_text(&name_node);
        let parent_id = Some(extractor.base().generate_id_for_node(&parent_name, &parent));
        if !is_class {
            return (SymbolKind::Function, parent_id, true);
        }
        let symbol_kind = if name == "__init__" {
            SymbolKind::Constructor
        } else if is_property_decorator(decorators) {
            SymbolKind::Property
        } else {
            SymbolKind::Method
        };
        return (symbol_kind, parent_id, false);
    }

    (SymbolKind::Function, None, false)
}

/// Check if any decorator indicates this is a property
fn is_property_decorator(decorators: &[String]) -> bool {
    decorators.iter().any(|d| {
        d == "property"
            || d.ends_with(".setter")
            || d.ends_with(".getter")
            || d.ends_with(".deleter")
    })
}

fn returns_allocation(extractor: &PythonExtractor, node: Node) -> Option<bool> {
    let text = |n: Node| extractor.base().get_node_text(&n);
    let class = node.parent()?.parent()?;
    if class.kind() != "class_definition" || node.has_error() {
        return None;
    }
    let owner = text(class.child_by_field_name("name")?);
    let first = node.child_by_field_name("parameters")?.named_child(0)?;
    if first.kind() != "identifier" {
        return None;
    }
    let cls = text(first);
    let body = node.child_by_field_name("body")?;
    let mut cursor = body.walk();
    let mut statements = body.named_children(&mut cursor).filter(|n| !n.is_extra());
    let mut init = statements.next()?;
    if init.named_child(0)?.kind() == "string" {
        init = statements.next()?;
    }
    let assignment = init.named_child(0)?;
    if init.kind() != "expression_statement"
        || assignment.kind() != "assignment"
        || statements.last()?.kind() != "return_statement"
    {
        return None;
    }
    let target = assignment.child_by_field_name("left")?;
    let value = assignment.child_by_field_name("right")?;
    if target.kind() != "identifier" || value.kind() != "call" {
        return None;
    }
    let local = text(target);
    let allocation = text(value).split_whitespace().collect::<String>();
    if local == cls
        || ![
            format!("object.__new__({cls})"),
            format!("super().__new__({cls})"),
            format!("super({owner},{cls}).__new__({cls})"),
        ]
        .contains(&allocation)
    {
        return None;
    }
    let mut pending = vec![body];
    while let Some(n) = pending.pop() {
        match n.kind() {
            "yield"
            | "function_definition"
            | "class_definition"
            | "lambda"
            | "global_statement"
            | "nonlocal_statement" => return None,
            "return_statement"
                if n.named_child(0)?.kind() != "identifier" || text(n.named_child(0)?) != local =>
            {
                return None;
            }
            "identifier" if n != target && text(n) == local => {
                let parent = n.parent()?;
                if parent.kind() != "return_statement"
                    && !(parent.kind() == "attribute"
                        && parent.child_by_field_name("object") == Some(n))
                {
                    return None;
                }
            }
            _ => {}
        }
        pending.extend(n.named_children(&mut n.walk()));
    }
    Some(true)
}
