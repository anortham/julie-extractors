//! Stored procedure and function extraction.
//!
//! Handles extraction of CREATE PROCEDURE and CREATE FUNCTION statements,
//! including parameter extraction and function signatures.

use crate::base::{BaseExtractor, Symbol, SymbolKind, SymbolOptions};
use crate::sql::body_spans;
use crate::sql::helpers::normalize_sql_identifier;
use crate::sql::test_detection::{PgTapContext, classify_routine};
use crate::test_detection::apply_test_role;
use regex::Regex;
use serde_json::Value;
use std::collections::HashMap;
use std::sync::LazyLock;
use tree_sitter::Node;

static DECLARE_VARIABLE_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"DECLARE\s+([a-zA-Z_][a-zA-Z0-9_]*)\s+(DECIMAL\([^)]+\)|JSONB|INT|BIGINT|VARCHAR\([^)]+\)|TEXT|BOOLEAN)").unwrap()
});
static ERROR_PROCEDURE_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?i)\bCREATE\s+(?:OR\s+ALTER\s+)?PROC(?:EDURE)?\s+(?:\[?[A-Za-z_][\w]*\]?\.)?\[?([A-Za-z_][\w]*)\]?",
    )
    .unwrap()
});
static ERROR_FUNCTION_SIGNATURE_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"CREATE\s+(?:OR\s+REPLACE\s+)?FUNCTION\s+([a-zA-Z_][a-zA-Z0-9_]*)\s*\([^)]*\)\s*RETURNS?\s+([A-Z0-9(),\s]+)",
    )
    .unwrap()
});
static ERROR_FUNCTION_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"CREATE\s+(?:OR\s+REPLACE\s+)?FUNCTION\s+([a-zA-Z_][a-zA-Z0-9_]*)").unwrap()
});
static AGGREGATE_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r#"(?i)^\s*CREATE\s+(?:OR\s+REPLACE\s+)?AGGREGATE\s+(?:[\w"]+\.)?"?([a-z_]\w*)"?\s*\(([^)]*)\)"#,
    )
    .unwrap()
});
static ERROR_PARAMETER_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(IN|OUT|INOUT)?\s*([a-zA-Z_][a-zA-Z0-9_]*)\s+(BIGINT|INT|VARCHAR|DECIMAL|DATE|BOOLEAN|TEXT|JSONB)").unwrap()
});

/// Extract stored procedure or function from CREATE PROCEDURE/FUNCTION statement
pub(super) fn extract_stored_procedure(
    base: &mut BaseExtractor,
    node: Node,
    parent_id: Option<&str>,
    pgtap_context: &PgTapContext,
) -> Option<Symbol> {
    let name = routine_name(base, &node)?;
    let is_function = node.kind().contains("function");

    let signature = extract_procedure_signature(base, &node)?;

    let mut metadata = HashMap::new();
    metadata.insert("isFunction".to_string(), Value::Bool(is_function));
    metadata.insert("isStoredProcedure".to_string(), Value::Bool(!is_function));

    let doc_comment = base.find_doc_comment(&node);

    if let Some(role) = classify_routine(base, node, &name, pgtap_context) {
        apply_test_role(&mut metadata, role);
    }

    let options = SymbolOptions {
        signature: Some(signature),
        visibility: Some(crate::base::Visibility::Public),
        parent_id: parent_id.map(|s| s.to_string()),
        doc_comment,
        metadata: Some(metadata),
        annotations: Vec::new(),
    };

    let mut symbol = base.create_symbol(&node, name, SymbolKind::Function, options);
    match base.find_child_by_type(&node, "function_body") {
        Some(body) if body_spans::is_complete_body(body) => {
            body_spans::set_syntax_body(base, &mut symbol, body)
        }
        _ => body_spans::finalize_sql_callable_symbol(base, &mut symbol),
    }
    Some(symbol)
}

/// The routine's declared name. When a T-SQL parameter list without
/// parentheses makes the grammar recover inside the name (`dbo.RenameUser
/// @UserId INT, @Name NVARCHAR(100)`), the name is the first dotted token of
/// the reference, never the recovered `name` field.
pub(super) fn routine_name(base: &BaseExtractor, node: &Node) -> Option<String> {
    let Some(reference) = base.find_child_by_type(node, "object_reference") else {
        let name_node = base
            .find_child_by_type(node, "identifier")
            .or_else(|| base.find_child_by_type(node, "procedure_name"))
            .or_else(|| base.find_child_by_type(node, "function_name"))?;
        return Some(normalize_sql_identifier(&base.get_node_text(&name_node)));
    };
    if reference.has_error() {
        let text = base.get_node_text(&reference);
        let token = text.split_whitespace().next()?;
        let name = token.rsplit('.').next()?;
        return (!name.is_empty()).then(|| normalize_sql_identifier(name));
    }
    let name_node = reference
        .child_by_field_name("name")
        .or_else(|| base.find_child_by_type(&reference, "identifier"))?;
    Some(normalize_sql_identifier(&base.get_node_text(&name_node)))
}

struct BareParameter {
    start: usize,
    text: String,
    name: String,
}

/// Parameters of a T-SQL routine declared without parentheses: the text
/// between the name and the body, split on top-level commas.
fn bare_tsql_parameters(base: &BaseExtractor, routine_node: &Node) -> Vec<BareParameter> {
    let Some(declarations) = base.find_child_by_type(routine_node, "tsql_parameter_declarations")
    else {
        return Vec::new();
    };
    base.find_children_by_type(&declarations, "tsql_parameter")
        .into_iter()
        .filter_map(|parameter| {
            let name = parameter
                .child_by_field_name("name")
                .map(|name| base.get_node_text(&name))?;
            Some(BareParameter {
                start: parameter.start_byte(),
                text: base.get_node_text(&parameter).trim().to_string(),
                name,
            })
        })
        .collect()
}

pub(super) fn extract_bare_tsql_parameters(
    base: &mut BaseExtractor,
    routine_node: Node,
    symbols: &mut Vec<Symbol>,
    parent_id: &str,
) {
    let Some(reference) = base.find_child_by_type(&routine_node, "object_reference") else {
        return;
    };
    for parameter in bare_tsql_parameters(base, &routine_node) {
        let Some(span) = crate::base::NormalizedSpan::from_content_range_with_line_starts(
            &base.content,
            base.line_starts(),
            parameter.start,
            parameter.start + parameter.text.len(),
        ) else {
            continue;
        };
        let mut metadata = HashMap::new();
        metadata.insert("isParameter".to_string(), Value::Bool(true));
        let options = SymbolOptions {
            signature: Some(parameter.text),
            visibility: Some(crate::base::Visibility::Public),
            parent_id: Some(parent_id.to_string()),
            doc_comment: None,
            metadata: Some(metadata),
            annotations: Vec::new(),
        };
        symbols.push(base.create_symbol_from_span(
            &reference,
            span,
            parameter.name,
            SymbolKind::Variable,
            options,
        ));
    }
}

/// Extract procedure/function signature with parameters
pub(super) fn extract_procedure_signature(base: &BaseExtractor, node: &Node) -> Option<String> {
    let name = routine_name(base, node)?;

    let bare = bare_tsql_parameters(base, node);
    let params = match direct_routine_arguments(base, node) {
        _ if !bare.is_empty() => bare.into_iter().map(|parameter| parameter.text).collect(),
        Some(arguments) => arguments
            .into_iter()
            .map(|argument| base.get_node_text(&argument).trim().to_string())
            .collect(),
        None => legacy_routine_parameters(base, node),
    };

    let is_function = node.kind().contains("function");
    let keyword = if is_function { "FUNCTION" } else { "PROCEDURE" };
    let verb = if node.kind().starts_with("alter") {
        "ALTER"
    } else {
        "CREATE"
    };

    // For functions, try to extract the RETURNS clause and LANGUAGE
    let mut return_clause = String::new();
    let mut language_clause = String::new();
    let mut declaration_option_clause = String::new();
    if is_function {
        if let Some(return_type) = super::types::routine_return_type(base, node) {
            return_clause = format!(" RETURNS {}", return_type);
        }

        // Look for LANGUAGE clause (PostgreSQL functions)
        if let Some(language_node) = base.find_child_by_type(node, "function_language") {
            let language_text = base.get_node_text(&language_node);
            language_clause = format!(" {}", language_text);
        }
    }

    let mut declaration_options = base
        .find_nodes_by_type(node, "function_execute_as")
        .into_iter()
        .chain(base.find_nodes_by_type(node, "function_schema_binding"))
        .chain(base.find_nodes_by_type(node, "function_native_compilation"))
        .chain(base.find_nodes_by_type(node, "function_option"))
        .collect::<Vec<_>>();
    declaration_options.sort_by_key(|option| option.start_byte());
    for option in declaration_options {
        declaration_option_clause.push(' ');
        declaration_option_clause.push_str(base.get_node_text(&option).trim());
    }

    Some(format!(
        "{} {} {}({}){}{}{}",
        verb,
        keyword,
        name,
        params.join(", "),
        return_clause,
        language_clause,
        declaration_option_clause,
    ))
}

fn direct_routine_arguments<'tree>(
    base: &BaseExtractor,
    routine_node: &Node<'tree>,
) -> Option<Vec<Node<'tree>>> {
    base.find_child_by_type(routine_node, "function_arguments")
        .map(|arguments| base.find_children_by_type(&arguments, "function_argument"))
}

fn legacy_routine_parameters(base: &BaseExtractor, routine_node: &Node) -> Vec<String> {
    let mut parameters = Vec::new();
    base.traverse_tree(routine_node, &mut |child_node| {
        if child_node.kind() != "parameter_declaration" && child_node.kind() != "parameter" {
            return;
        }

        let name_node = base
            .find_child_by_type(child_node, "identifier")
            .or_else(|| base.find_child_by_type(child_node, "parameter_name"));
        let type_node = base
            .find_child_by_type(child_node, "data_type")
            .or_else(|| base.find_child_by_type(child_node, "type_name"));

        if let Some(name_node) = name_node {
            let name = normalize_sql_identifier(&base.get_node_text(&name_node));
            let parameter_type = type_node
                .map(|node| base.get_node_text(&node))
                .unwrap_or_default();
            parameters.push(if parameter_type.is_empty() {
                name
            } else {
                format!("{}: {}", name, parameter_type)
            });
        }
    });
    parameters
}

pub(super) fn extract_parameters_from_routine_node(
    base: &mut BaseExtractor,
    function_node: Node,
    symbols: &mut Vec<Symbol>,
    parent_id: &str,
) {
    for argument in direct_routine_arguments(base, &function_node).unwrap_or_default() {
        let Some(name_node) = base.find_child_by_type(&argument, "identifier") else {
            continue;
        };
        let name = normalize_sql_identifier(&base.get_node_text(&name_node));
        let signature = base.get_node_text(&argument).trim().to_string();
        let mut metadata = HashMap::new();
        metadata.insert("isParameter".to_string(), Value::Bool(true));
        let options = SymbolOptions {
            signature: Some(signature),
            visibility: Some(crate::base::Visibility::Public),
            parent_id: Some(parent_id.to_string()),
            doc_comment: None,
            metadata: Some(metadata),
            annotations: Vec::new(),
        };
        symbols.push(base.create_symbol(&argument, name, SymbolKind::Variable, options));
    }
}

/// Extract declared variables from a function or procedure body: PL/pgSQL
/// `function_declaration` nodes, T-SQL/MySQL `var_declaration` nodes, and T-SQL
/// cursors, one symbol per declaration. A routine recovered from an ERROR node has no
/// declaration nodes, so its text is scanned instead.
pub(super) fn extract_declare_variables(
    base: &mut BaseExtractor,
    function_node: Node,
    symbols: &mut Vec<Symbol>,
    parent_id: &str,
) {
    let declarations = base
        .find_nodes_by_type(&function_node, "function_declaration")
        .into_iter()
        .chain(base.find_nodes_by_type(&function_node, "var_declaration"))
        .chain(base.find_nodes_by_type(&function_node, "declare_cursor_statement"))
        .collect::<Vec<_>>();
    for declaration in &declarations {
        let names = super::types::declared_name_nodes(*declaration);
        let declared_type = super::types::named_declaration_type(base, *declaration);
        for name_node in names {
            let name = normalize_sql_identifier(&base.get_node_text(&name_node));
            let signature = match &declared_type {
                Some(declared_type)
                    if base
                        .find_child_by_type(declaration, "keyword_constant")
                        .is_some() =>
                {
                    format!("DECLARE {name} CONSTANT {declared_type}")
                }
                Some(declared_type) => format!("DECLARE {name} {declared_type}"),
                None if base
                    .find_child_by_type(declaration, "keyword_alias")
                    .is_some() =>
                {
                    let text = base.get_node_text(declaration);
                    format!("DECLARE {}", text.trim_end_matches(';').trim())
                }
                None => format!("DECLARE {name}"),
            };
            push_declared_variable(base, declaration, name, signature, symbols, parent_id);
        }
    }
    if !declarations.is_empty() || function_node.kind() != "ERROR" {
        return;
    }

    let function_text = base.get_node_text(&function_node);
    for captures in DECLARE_VARIABLE_RE.captures_iter(&function_text) {
        let variable_name = captures.get(1).map_or("", |m| m.as_str());
        let variable_type = captures.get(2).map_or("", |m| m.as_str());
        if variable_name.is_empty() || variable_type.is_empty() {
            continue;
        }
        if symbols
            .iter()
            .any(|s| s.name == variable_name && s.parent_id.as_deref() == Some(parent_id))
        {
            continue;
        }
        push_declared_variable(
            base,
            &function_node,
            variable_name.to_string(),
            format!("DECLARE {} {}", variable_name, variable_type),
            symbols,
            parent_id,
        );
    }
}

fn push_declared_variable(
    base: &mut BaseExtractor,
    node: &Node,
    name: String,
    signature: String,
    symbols: &mut Vec<Symbol>,
    parent_id: &str,
) {
    let mut metadata = HashMap::new();
    metadata.insert("isLocalVariable".to_string(), Value::Bool(true));
    metadata.insert("isDeclaredVariable".to_string(), Value::Bool(true));
    let options = SymbolOptions {
        signature: Some(signature),
        visibility: Some(crate::base::Visibility::Private),
        parent_id: Some(parent_id.to_string()),
        doc_comment: None,
        metadata: Some(metadata),
        annotations: Vec::new(),
    };
    symbols.push(base.create_symbol(node, name, SymbolKind::Variable, options));
}

/// Extract procedures from ERROR node text
pub(super) fn extract_procedures_from_error(
    error_text: &str,
    base: &mut BaseExtractor,
    node: &Node,
    symbols: &mut Vec<Symbol>,
    parent_id: Option<&str>,
) {
    if let Some(captures) = ERROR_PROCEDURE_RE.captures(error_text)
        && let Some(procedure_name) = captures.get(1)
    {
        let name = procedure_name.as_str().to_string();

        let mut metadata = HashMap::new();
        metadata.insert(
            "isStoredProcedure".to_string(),
            serde_json::Value::Bool(true),
        );
        metadata.insert(
            "extractedFromError".to_string(),
            serde_json::Value::Bool(true),
        );

        let options = SymbolOptions {
            signature: Some(format!("CREATE PROCEDURE {}(...)", name)),
            visibility: Some(crate::base::Visibility::Public),
            parent_id: parent_id.map(|s| s.to_string()),
            doc_comment: None,
            metadata: Some(metadata),
            annotations: Vec::new(),
        };

        let mut procedure_symbol =
            base.create_symbol(node, name.clone(), SymbolKind::Function, options);
        body_spans::finalize_sql_callable_symbol(base, &mut procedure_symbol);
        symbols.push(procedure_symbol.clone());
        extract_parameters_from_error_node(base, *node, symbols, &procedure_symbol.id);
    }
}

/// Extract functions from ERROR node text
pub(super) fn extract_functions_from_error(
    error_text: &str,
    base: &mut BaseExtractor,
    node: &Node,
    symbols: &mut Vec<Symbol>,
    parent_id: Option<&str>,
) {
    if let Some(captures) = ERROR_FUNCTION_SIGNATURE_RE.captures(error_text)
        && let Some(function_name) = captures.get(1)
    {
        let name = function_name.as_str().to_string();
        let return_type = captures
            .get(2)
            .map(|m| m.as_str().trim().to_string())
            .unwrap_or_default();

        let mut metadata = HashMap::new();
        metadata.insert("isFunction".to_string(), serde_json::Value::Bool(true));
        metadata.insert(
            "extractedFromError".to_string(),
            serde_json::Value::Bool(true),
        );
        metadata.insert(
            "returnType".to_string(),
            serde_json::Value::String(return_type.clone()),
        );

        let options = SymbolOptions {
            signature: Some(format!(
                "CREATE FUNCTION {}(...) RETURNS {}",
                name, return_type
            )),
            visibility: Some(crate::base::Visibility::Public),
            parent_id: parent_id.map(|s| s.to_string()),
            doc_comment: None,
            metadata: Some(metadata),
            annotations: Vec::new(),
        };

        let mut function_symbol =
            base.create_symbol(node, name.clone(), SymbolKind::Function, options);
        body_spans::finalize_sql_callable_symbol(base, &mut function_symbol);
        symbols.push(function_symbol.clone());
        extract_declare_variables(base, *node, symbols, &function_symbol.id);
        return;
    }

    // Fallback: Extract any CREATE FUNCTION
    if let Some(captures) = ERROR_FUNCTION_RE.captures(error_text)
        && let Some(function_name) = captures.get(1)
    {
        let name = function_name.as_str().to_string();

        let mut metadata = HashMap::new();
        metadata.insert("isFunction".to_string(), serde_json::Value::Bool(true));
        metadata.insert(
            "extractedFromError".to_string(),
            serde_json::Value::Bool(true),
        );

        let options = SymbolOptions {
            signature: Some(format!("CREATE FUNCTION {}(...)", name)),
            visibility: Some(crate::base::Visibility::Public),
            parent_id: parent_id.map(|s| s.to_string()),
            doc_comment: None,
            metadata: Some(metadata),
            annotations: Vec::new(),
        };

        let mut function_symbol =
            base.create_symbol(node, name.clone(), SymbolKind::Function, options);
        body_spans::finalize_sql_callable_symbol(base, &mut function_symbol);
        symbols.push(function_symbol.clone());
        extract_declare_variables(base, *node, symbols, &function_symbol.id);
    }
}

/// Extract the aggregate function that `CREATE AGGREGATE` declares. The
/// grammar keeps the statement as raw text, and `node` can also be an ERROR.
pub(super) fn extract_aggregates_from_text(
    text: &str,
    base: &mut BaseExtractor,
    node: &Node,
    symbols: &mut Vec<Symbol>,
    parent_id: Option<&str>,
) {
    if let Some(captures) = AGGREGATE_RE.captures(text)
        && let Some(aggregate_name) = captures.get(1)
    {
        let name = aggregate_name.as_str().to_string();
        let parameters = captures.get(2).map_or("", |m| m.as_str());

        let signature = format!("CREATE AGGREGATE {}({})", name, parameters);

        let mut metadata = HashMap::new();
        metadata.insert("isAggregate".to_string(), serde_json::Value::Bool(true));
        if node.kind() == "ERROR" {
            metadata.insert(
                "extractedFromError".to_string(),
                serde_json::Value::Bool(true),
            );
        }

        let options = SymbolOptions {
            signature: Some(signature),
            visibility: Some(crate::base::Visibility::Public),
            parent_id: parent_id.map(|s| s.to_string()),
            doc_comment: None,
            metadata: Some(metadata),
            annotations: Vec::new(),
        };

        let aggregate_symbol = base.create_symbol(node, name, SymbolKind::Function, options);
        symbols.push(aggregate_symbol);
    }
}

/// Extract parameters from ERROR nodes (for procedures/functions with parse errors)
pub(super) fn extract_parameters_from_error_node(
    base: &mut BaseExtractor,
    node: Node,
    symbols: &mut Vec<Symbol>,
    parent_id: &str,
) {
    // Port extractParametersFromErrorNode logic
    let error_text = base.get_node_text(&node);

    // Extract parameters from procedure/function definitions
    // Look for patterns like "IN p_user_id BIGINT", "OUT p_total_events INT"
    for captures in ERROR_PARAMETER_RE.captures_iter(&error_text) {
        let direction = captures.get(1).map(|m| m.as_str()).unwrap_or("IN"); // Default to IN if not specified
        let param_name = captures.get(2).map_or("", |m| m.as_str());
        let param_type = captures.get(3).map_or("", |m| m.as_str());

        // Skip if param name or type is empty
        if param_name.is_empty() || param_type.is_empty() {
            continue;
        }

        // Don't extract procedure/function names as parameters
        if !error_text.contains(&format!("PROCEDURE {}", param_name))
            && !error_text.contains(&format!("FUNCTION {}", param_name))
        {
            let signature = format!("{} {} {}", direction, param_name, param_type);

            let mut metadata = HashMap::new();
            metadata.insert("isParameter".to_string(), serde_json::Value::Bool(true));
            metadata.insert(
                "extractedFromError".to_string(),
                serde_json::Value::Bool(true),
            );

            let options = SymbolOptions {
                signature: Some(signature),
                visibility: Some(crate::base::Visibility::Public),
                parent_id: Some(parent_id.to_string()),
                doc_comment: None,
                metadata: Some(metadata),
                annotations: Vec::new(),
            };

            let param_symbol =
                base.create_symbol(&node, param_name.to_string(), SymbolKind::Variable, options);
            symbols.push(param_symbol);
        }
    }
}
