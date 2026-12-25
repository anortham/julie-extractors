// Tests for SQL type extraction through the factory

#[cfg(test)]
mod tests {
    use crate::factory::extract_symbols_and_relationships;
    use std::path::PathBuf;
    use tree_sitter::Parser;

    #[test]
    fn test_factory_extracts_sql_types() {
        let code = r#"
CREATE TABLE users (
    id INT PRIMARY KEY,
    name VARCHAR(100) NOT NULL,
    email VARCHAR(255) UNIQUE,
    created_at TIMESTAMP DEFAULT CURRENT_TIMESTAMP
);

CREATE FUNCTION get_user_count() RETURNS INTEGER AS $$
BEGIN
    RETURN (SELECT COUNT(*) FROM users);
END;
$$ LANGUAGE plpgsql;
"#;

        let mut parser = Parser::new();
        parser
            .set_language(&tree_sitter_sequel::LANGUAGE.into())
            .expect("Error loading SQL grammar");
        let tree = parser.parse(code, None).expect("Error parsing code");

        let workspace_root = PathBuf::from("/tmp/test");
        let results =
            extract_symbols_and_relationships(&tree, "test.sql", code, "sql", &workspace_root)
                .expect("Extraction failed");

        let type_of = |name: &str| {
            let symbol = results
                .symbols
                .iter()
                .find(|symbol| symbol.name == name)
                .unwrap_or_else(|| panic!("missing symbol {name}"));
            let info = &results.types[&symbol.id];
            assert_eq!(info.language, "sql");
            (info.resolved_type.as_str(), info.is_inferred)
        };
        assert_eq!(type_of("id"), ("INT", false));
        assert_eq!(type_of("name"), ("VARCHAR", false));
        assert_eq!(type_of("created_at"), ("TIMESTAMP", false));
        assert_eq!(type_of("get_user_count"), ("INTEGER", false));
        assert_eq!(type_of("users"), ("TABLE", true));
    }

    #[test]
    fn declared_types_keep_size_array_suffix_and_anchor() {
        let code = "CREATE TABLE [dbo].[s] ([code] [varchar](32) COLLATE Latin1_General_BIN2 NOT NULL, tags TEXT[], [ids] [dbo].[OrderList], total \"numeric\"(9, 2));
CREATE TYPE dbo.id_table AS TABLE (id decimal(9, 2) NOT NULL);
CREATE TYPE pair AS (left_id int, label varchar(5));
CREATE FUNCTION f() RETURNS int LANGUAGE plpgsql AS $$ DECLARE r s%ROWTYPE; c s.code%TYPE; BEGIN RETURN 1; END; $$;";
        let results =
            crate::pipeline::extract_canonical("source.sql", code, std::path::Path::new("/repo"))
                .expect("SQL extraction should succeed");
        let declared = |name: &str| {
            let symbol = results
                .symbols
                .iter()
                .find(|symbol| symbol.name == name)
                .unwrap_or_else(|| panic!("missing symbol {name}"));
            results
                .types
                .get(&symbol.id)
                .unwrap_or_else(|| panic!("no type for {symbol:?}"))
                .metadata
                .as_ref()
                .and_then(|metadata| metadata["declared"].as_str())
                .map(str::to_string)
                .unwrap_or_else(|| results.types[&symbol.id].resolved_type.clone())
        };
        assert_eq!(declared("code"), "[varchar](32)");
        assert_eq!(declared("tags"), "TEXT[]");
        assert_eq!(declared("id"), "decimal(9, 2)");
        assert_eq!(declared("left_id"), "int");
        assert_eq!(declared("label"), "varchar(5)");
        assert_eq!(declared("r"), "s%ROWTYPE");
        assert_eq!(declared("c"), "s.code%TYPE");
        let resolved = |name: &str| {
            let symbol = results.symbols.iter().find(|symbol| symbol.name == name);
            results.types[&symbol.expect("symbol exists").id]
                .resolved_type
                .as_str()
        };
        assert_eq!(resolved("code"), "varchar");
        assert_eq!(resolved("tags"), "TEXT");
        assert_eq!(resolved("ids"), "dbo.OrderList");
        assert_eq!(resolved("total"), "numeric");
        assert_eq!(resolved("r"), "s");
    }
}
