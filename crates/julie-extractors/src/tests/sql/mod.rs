use crate::base::{Relationship, Symbol};
use crate::sql::SqlExtractor;
use std::path::PathBuf;
use tree_sitter::Parser;

pub use crate::base::{RelationshipKind, SymbolKind};

fn init_test_parser() -> Parser {
    let mut parser = Parser::new();
    parser
        .set_language(&tree_sitter_sequel::LANGUAGE.into())
        .expect("Error loading SQL grammar");
    parser
}

pub fn extract_symbols(code: &str) -> Vec<Symbol> {
    let mut parser = init_test_parser();
    let tree = parser.parse(code, None).unwrap();

    let workspace_root = PathBuf::from("/tmp/test");
    let mut extractor = SqlExtractor::new(
        "sql".to_string(),
        "test.sql".to_string(),
        code.to_string(),
        &workspace_root,
    );
    extractor.extract_symbols(&tree)
}

pub fn extract_symbols_and_relationships(code: &str) -> (Vec<Symbol>, Vec<Relationship>) {
    let mut parser = init_test_parser();
    let tree = parser.parse(code, None).unwrap();

    let workspace_root = PathBuf::from("/tmp/test");
    let mut extractor = SqlExtractor::new(
        "sql".to_string(),
        "test.sql".to_string(),
        code.to_string(),
        &workspace_root,
    );
    let symbols = extractor.extract_symbols(&tree);
    let relationships = extractor.extract_relationships(&tree, &symbols);
    (symbols, relationships)
}

pub mod body_spans;
pub mod complexity;
pub mod cross_file_pending;
pub mod ddl;
mod dialect_facts;
mod dialect_forms;
mod dialect_queries;
mod dialect_statements;
pub mod dml;
pub mod doc_comments;
mod identifier_access_coverage;
pub mod identifier_extraction;
pub mod indexes;
pub mod object_references;
pub mod parse_quality;
pub mod procedures;
mod query_scopes;
pub mod relationships;
pub mod schema;
pub mod security;
pub mod structural_facts;
mod table_members;
pub mod test_detection;
pub mod transactions;
mod types;
mod wave2_gaps; // Phase 4: Type extraction verification tests
