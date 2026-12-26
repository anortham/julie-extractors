use super::init_test_parser;
use crate::base::ParseDiagnosticKind;
use crate::pipeline::parse_diagnostics_for_tree;

fn parse_sql_diagnostics(source: &str) -> Vec<crate::base::ParseDiagnostic> {
    let tree = init_test_parser()
        .parse(source, None)
        .expect("SQL parse should return a tree (possibly with ERROR nodes)");
    let mut diagnostics = parse_diagnostics_for_tree(&tree);
    diagnostics.extend(crate::sql::diagnostics::hidden_missing_tokens(&tree));
    diagnostics
}

fn assert_clean_parse(label: &str, source: &str) {
    let diagnostics = parse_sql_diagnostics(source);
    assert!(
        diagnostics.is_empty(),
        "{label}: expected zero parse diagnostics, got {} ({:?})",
        diagnostics.len(),
        diagnostics
    );
}

fn assert_has_parse_diagnostic(label: &str, source: &str) {
    let diagnostics = parse_sql_diagnostics(source);
    assert!(
        !diagnostics.is_empty(),
        "{label}: expected at least one parse diagnostic for malformed SQL"
    );
    assert!(
        diagnostics.iter().any(|d| matches!(
            d.kind,
            ParseDiagnosticKind::Error | ParseDiagnosticKind::Missing
        )),
        "{label}: expected error or missing diagnostic, got {:?}",
        diagnostics
    );
}

#[test]
fn tsql_bracketed_multipart_table_name_parses_cleanly() {
    assert_clean_parse(
        "bracketed multipart name",
        "CREATE TABLE [edr].[EdrForms] ([Id] int NOT NULL);",
    );
}

#[test]
fn tsql_go_batch_separator_parses_cleanly() {
    assert_clean_parse(
        "GO batch separator",
        "CREATE TABLE dbo.T (Id int);\nGO\nCREATE TABLE dbo.U (Id int);",
    );
}

#[test]
fn tsql_identity_bare_and_seeded_parses_cleanly() {
    assert_clean_parse(
        "IDENTITY bare",
        "CREATE TABLE dbo.T ([Id] int NOT NULL IDENTITY);",
    );
    assert_clean_parse(
        "IDENTITY seeded",
        "CREATE TABLE dbo.T ([Id] int NOT NULL IDENTITY(1, 1));",
    );
}

#[test]
fn tsql_max_length_types_parses_cleanly() {
    assert_clean_parse(
        "nvarchar(max)",
        "CREATE TABLE dbo.T ([Note] nvarchar(max) NOT NULL);",
    );
    assert_clean_parse(
        "varbinary(max)",
        "CREATE TABLE dbo.T ([Payload] varbinary(max) NULL);",
    );
}

#[test]
fn tsql_computed_persisted_column_parses_cleanly() {
    assert_clean_parse(
        "computed persisted column",
        "CREATE TABLE dbo.T (\n  [AdGroup] nvarchar(256) NOT NULL,\n  [AdGroupNormalized] AS UPPER([AdGroup]) PERSISTED\n);",
    );
}

#[test]
fn tsql_named_inline_constraints_parses_cleanly() {
    assert_clean_parse(
        "named inline PK",
        "CREATE TABLE dbo.T (\n  [A] int NOT NULL,\n  [B] int NOT NULL,\n  CONSTRAINT PK_T PRIMARY KEY ([A], [B])\n);",
    );
    assert_clean_parse(
        "named inline DEFAULT",
        "CREATE TABLE dbo.T (\n  [Status] nvarchar(50) NOT NULL CONSTRAINT DF_T_Status DEFAULT (N'open')\n);",
    );
}

#[test]
fn tsql_set_statements_parses_cleanly() {
    assert_clean_parse("SET NOCOUNT", "SET NOCOUNT ON;");
    assert_clean_parse("SET XACT_ABORT", "SET XACT_ABORT ON;");
}

#[test]
fn tsql_variable_assignments_support_compound_operators() {
    assert_clean_parse(
        "T-SQL variable assignments",
        "CREATE PROCEDURE dbo.p @Balance int AS BEGIN SET @Balance = @Balance + 1; SET @Balance += 1; END;",
    );
}

#[test]
fn tsql_malformed_compound_assignment_stays_diagnostic() {
    assert_has_parse_diagnostic(
        "malformed T-SQL compound assignment",
        "CREATE PROCEDURE dbo.p @Balance int AS BEGIN SET @Balance +== 1; END;",
    );
}

#[test]
fn tsql_if_object_id_and_exists_parses_cleanly() {
    assert_clean_parse(
        "IF OBJECT_ID",
        "IF OBJECT_ID(N'dbo.T', N'U') IS NOT NULL DROP TABLE dbo.T;",
    );
    assert_clean_parse(
        "IF SCHEMA_ID",
        "IF SCHEMA_ID(N'edr') IS NULL EXEC(N'CREATE SCHEMA [edr];');",
    );
    assert_clean_parse(
        "IF COL_LENGTH",
        "IF COL_LENGTH('dbo.T', 'Col') IS NULL ALTER TABLE dbo.T ADD Col int;",
    );
    assert_clean_parse(
        "IF NOT EXISTS",
        "IF NOT EXISTS (SELECT 1 FROM sys.tables WHERE name = 'T') CREATE TABLE dbo.T (Id int);",
    );
}

#[test]
fn tsql_begin_end_block_parses_cleanly() {
    assert_clean_parse(
        "BEGIN/END",
        "IF OBJECT_ID(N'dbo.T', N'U') IS NULL\nBEGIN\n  CREATE TABLE dbo.T (Id int NOT NULL);\nEND",
    );
}

#[test]
fn tsql_declare_with_initializer_parses_cleanly() {
    assert_clean_parse(
        "DECLARE with initializer",
        "DECLARE @AdGroup NVARCHAR(256) = N'example';",
    );
}

#[test]
fn tsql_table_variable_declaration_after_statement_parses_cleanly() {
    assert_clean_parse(
        "table variable after SET",
        "CREATE PROCEDURE dbo.p AS BEGIN SET NOCOUNT ON; DECLARE @Rows AS TABLE (Id int PRIMARY KEY); SELECT 1; END;",
    );
}

#[test]
fn tsql_declaration_initializer_accepts_function_calls() {
    assert_clean_parse(
        "variable initializer function call",
        "CREATE PROCEDURE dbo.p AS BEGIN SET NOCOUNT ON; DECLARE @StartedWhen datetime2(7) = SYSDATETIME(); SELECT @StartedWhen; END;",
    );
}

#[test]
fn tsql_insert_output_parses_cleanly() {
    assert_clean_parse(
        "INSERT OUTPUT",
        "INSERT dbo.T (Id) OUTPUT inserted.Id AS Id VALUES (1);",
    );
}

#[test]
fn tsql_system_variables_parse_cleanly() {
    assert_clean_parse("system variable", "SELECT @@ROWCOUNT;");
}

#[test]
fn tsql_select_assigns_into_a_variable() {
    assert_clean_parse(
        "SELECT TOP variable assignment",
        "CREATE PROCEDURE dbo.p @Value int AS BEGIN SELECT TOP 1 @Value = t.Value FROM dbo.T AS t; END;",
    );
}

#[test]
fn tsql_if_statement_inside_procedure_parses_cleanly() {
    assert_clean_parse(
        "IF inside procedure",
        "CREATE PROCEDURE dbo.p AS BEGIN IF @@ROWCOUNT = 0 SELECT 1; END;",
    );
}

#[test]
fn tsql_native_compilation_procedure_options_parse_cleanly() {
    assert_clean_parse(
        "native compilation procedure options",
        "CREATE PROCEDURE dbo.p @Batch AS dbo.MeterRows READONLY, @BatchSize int WITH NATIVE_COMPILATION, SCHEMABINDING AS BEGIN SELECT @BatchSize; END;",
    );
}

#[test]
fn tsql_atomic_block_options_parse_cleanly() {
    assert_clean_parse(
        "atomic procedure block options",
        "CREATE PROCEDURE dbo.p AS BEGIN ATOMIC WITH (TRANSACTION ISOLATION LEVEL=SNAPSHOT, LANGUAGE=N'English') SELECT 1; END;",
    );
}

#[test]
fn tsql_atomic_compilation_procedure_parses_cleanly() {
    assert_clean_parse(
        "native compiled atomic procedure",
        "CREATE PROCEDURE dbo.p @Batch AS dbo.MeterRows READONLY, @BatchSize int WITH NATIVE_COMPILATION, SCHEMABINDING AS BEGIN ATOMIC WITH (TRANSACTION ISOLATION LEVEL=SNAPSHOT, LANGUAGE=N'English') INSERT INTO dbo.MeterMeasurement (MeterID) SELECT MeterID FROM @Batch; END;",
    );
}

#[test]
fn tsql_atomic_block_allows_an_unterminated_final_statement() {
    assert_clean_parse(
        "atomic block without final statement terminator",
        "CREATE PROCEDURE dbo.p @Batch AS dbo.MeterRows READONLY WITH NATIVE_COMPILATION, SCHEMABINDING AS BEGIN ATOMIC WITH (TRANSACTION ISOLATION LEVEL=SNAPSHOT, LANGUAGE=N'English') INSERT INTO dbo.MeterMeasurement (MeterID) SELECT MeterID FROM @Batch END;",
    );
}

#[test]
fn tsql_atomic_block_without_end_stays_diagnostic() {
    assert_has_parse_diagnostic(
        "atomic block missing END",
        "CREATE PROCEDURE dbo.p AS BEGIN ATOMIC WITH (TRANSACTION ISOLATION LEVEL=SNAPSHOT, LANGUAGE=N'English') SELECT 1;",
    );
}

#[test]
fn tsql_utf8_bom_before_procedure_parses_cleanly() {
    assert_clean_parse(
        "UTF-8 BOM before T-SQL procedure",
        "\u{feff}CREATE PROCEDURE dbo.p @Id int AS BEGIN SELECT @Id; END;",
    );
}

#[test]
fn tsql_inline_select_with_where_clause_and_nested_role_query_parses_cleanly() {
    assert_clean_parse(
        "inline TVF WHERE and nested role query",
        "CREATE FUNCTION dbo.f(@CustomerID int) RETURNS TABLE AS RETURN (SELECT 1 AS AccessResult WHERE IS_ROLEMEMBER(N'db_owner') <> 0 OR IS_ROLEMEMBER((SELECT u.RoleName FROM dbo.Users AS u WHERE u.CustomerID = @CustomerID)) <> 0);",
    );
}

#[test]
fn tsql_if_not_exists_join_and_try_catch_parse_cleanly() {
    assert_clean_parse(
        "IF NOT EXISTS with joins and TRY/CATCH",
        "CREATE PROCEDURE dbo.p @RoleName sysname, @UserName sysname AS BEGIN IF NOT EXISTS (SELECT 1 FROM sys.database_role_members AS drm INNER JOIN sys.database_principals AS dpr ON drm.role_principal_id = dpr.principal_id AND dpr.type = N'R' INNER JOIN sys.database_principals AS dpu ON drm.member_principal_id = dpu.principal_id AND dpu.type = N'S' WHERE dpr.name = @RoleName AND dpu.name = @UserName) BEGIN BEGIN TRY EXECUTE (N'ALTER ROLE'); END TRY BEGIN CATCH THROW; END CATCH; END; END;",
    );
}

#[test]
fn tsql_throw_statement_parses_cleanly() {
    assert_clean_parse("THROW", "THROW 50001, N'validation failed', 1;");
}

#[test]
fn tsql_merge_using_values_parses_cleanly() {
    assert_clean_parse(
        "MERGE USING VALUES",
        r#"MERGE dbo.Target AS t
USING (VALUES (N'a', N'b')) AS s (ColA, ColB)
ON t.ColA = s.ColA
WHEN NOT MATCHED THEN INSERT (ColA, ColB) VALUES (s.ColA, s.ColB);"#,
    );
}

#[test]
fn tsql_supported_unicode_literal_parses_cleanly() {
    assert_clean_parse(
        "Unicode N' literal",
        "INSERT INTO dbo.T (Name) VALUES (N'example');",
    );
}

#[test]
fn tsql_supported_rowversion_parses_cleanly() {
    assert_clean_parse(
        "rowversion column",
        "ALTER TABLE dbo.T ADD RowVer rowversion NOT NULL;",
    );
}

#[test]
fn tsql_supported_alter_add_parses_cleanly() {
    assert_clean_parse(
        "ALTER TABLE ADD",
        "ALTER TABLE dbo.T ADD ExtraCol int NULL;",
    );
}

#[test]
fn tsql_supported_drop_create_index_parses_cleanly() {
    assert_clean_parse("DROP INDEX", "DROP INDEX IX_T_Col ON dbo.T;");
    assert_clean_parse(
        "CREATE UNIQUE INDEX",
        "CREATE UNIQUE INDEX IX_T_Col ON dbo.T (Col);",
    );
}

#[test]
fn tsql_nonclustered_index_parses_cleanly() {
    assert_clean_parse(
        "CREATE NONCLUSTERED INDEX",
        "CREATE NONCLUSTERED INDEX IX_T_Col ON dbo.T (Col ASC);",
    );
}

#[test]
fn tsql_supported_add_fk_parses_cleanly() {
    assert_clean_parse(
        "ADD CONSTRAINT FK",
        "ALTER TABLE dbo.Child ADD CONSTRAINT FK_Child_Parent FOREIGN KEY (ParentId) REFERENCES dbo.Parent (Id);",
    );
}

#[test]
fn tsql_supported_drop_schema_parses_cleanly() {
    assert_clean_parse("DROP SCHEMA", "DROP SCHEMA IF EXISTS scratch;");
}

#[test]
fn tsql_malformed_bracket_identifier_still_diagnostic() {
    assert_has_parse_diagnostic(
        "unclosed bracket identifier",
        "CREATE TABLE [dbo.T (Id int);",
    );
}

#[test]
fn tsql_malformed_unterminated_begin_still_diagnostic() {
    assert_has_parse_diagnostic("unterminated BEGIN", "BEGIN\n  SELECT 1;");
}

#[test]
fn tsql_malformed_identity_args_still_diagnostic() {
    assert_has_parse_diagnostic(
        "invalid IDENTITY args",
        "CREATE TABLE dbo.T (Id int IDENTITY(1,));",
    );
}

#[test]
fn tsql_malformed_merge_still_diagnostic() {
    assert_has_parse_diagnostic(
        "malformed MERGE",
        "MERGE dbo.T USING (VALUES (1)) AS s (Id) ON 1=1 WHEN;",
    );
}

#[test]
fn tsql_malformed_throw_still_diagnostic() {
    assert_has_parse_diagnostic("incomplete THROW", "THROW 50001, N'message';");
}

#[test]
fn tsql_coverage_regressions_fixture_parses_cleanly() {
    assert_clean_parse(
        "SQL coverage regressions",
        include_str!("../../../../../fixtures/extraction/sql/tsql_coverage_regressions/source.sql"),
    );
}

#[test]
fn tsql_procedure_try_catch_transactions_parse_cleanly() {
    assert_clean_parse(
        "procedure transaction control flow",
        r#"CREATE PROCEDURE dbo.p
@Input int
WITH EXECUTE AS OWNER
AS
BEGIN
    DECLARE @Rows AS TABLE (Id int PRIMARY KEY);
    BEGIN TRY
        BEGIN TRAN;
        SELECT @Input;
        COMMIT;
    END TRY
    BEGIN CATCH
        IF XACT_STATE() <> 0 ROLLBACK;
        PRINT N'failed';
        THROW;
        RETURN -1;
    END CATCH;
END;"#,
    );
}

#[test]
fn tsql_malformed_system_time_period_still_diagnostic() {
    assert_has_parse_diagnostic(
        "malformed system time period",
        "CREATE TABLE dbo.T (ValidFrom datetime2, PERIOD FOR SYSTEM_TIME (ValidFrom, ));",
    );
}

#[test]
fn tsql_incomplete_execute_as_owner_still_diagnostic() {
    assert_has_parse_diagnostic(
        "incomplete EXECUTE AS option",
        "CREATE PROCEDURE dbo.p @Id int WITH EXECUTE AS AS BEGIN SELECT @Id; END;",
    );
}

#[test]
fn tsql_incomplete_inline_tvf_case_still_diagnostic() {
    assert_has_parse_diagnostic(
        "incomplete inline TVF CASE",
        "CREATE FUNCTION dbo.f() RETURNS TABLE AS RETURN SELECT CASE WHEN THEN 1 END;",
    );
}

#[test]
fn tsql_session_options_parse_cleanly() {
    for source in [
        "SET IDENTITY_INSERT [dbo].[Categories] ON;",
        "SET IDENTITY_INSERT dbo.Categories OFF;",
        "SET QUOTED_IDENTIFIER ON;\nSET ANSI_NULLS ON;\nGO",
        "SET ANSI_NULLS, QUOTED_IDENTIFIER, NOCOUNT OFF;",
        "SET TRANSACTION ISOLATION LEVEL READ COMMITTED;",
        "SET TRANSACTION ISOLATION LEVEL SNAPSHOT;",
        "SET TRANSACTION ISOLATION LEVEL SERIALIZABLE READ ONLY DEFERRABLE;",
    ] {
        assert_clean_parse(source, source);
    }
}

#[test]
fn permission_statements_parse_cleanly() {
    for source in [
        "GRANT SELECT, INSERT ON [app].[Events] TO [audit_role];\nDENY UPDATE, DELETE ON [app].[Events] TO [audit_role];",
        "GRANT EXECUTE ON SCHEMA::dbo TO app_role WITH GRANT OPTION;",
        "GRANT SELECT (Id, Name) ON OBJECT::dbo.Teams TO public, app_role;",
        "GRANT VIEW DEFINITION TO app_role;",
        "GRANT ALL PRIVILEGES ON DATABASE app TO admin_role;",
        "GRANT admin_role TO app_user;",
        "REVOKE GRANT OPTION FOR SELECT ON dbo.Teams FROM app_role CASCADE;",
    ] {
        assert_clean_parse(source, source);
    }
}

#[test]
fn check_constraint_predicates_parse_cleanly() {
    for source in [
        "CREATE TABLE dbo.T (Seconds int, CONSTRAINT CK_T CHECK (Seconds BETWEEN 5 AND 100), CONSTRAINT CK_U CHECK (ISJSON(Body) = 1));",
        "CREATE TABLE dbo.T (Kind int, CONSTRAINT CK_T CHECK (Kind COLLATE Latin1_General_BIN2 IN (N'a', N'b')));",
        "CREATE TABLE dbo.T (Id int CONSTRAINT CK_T CHECK (Id > 0), Code int CONSTRAINT UQ_T UNIQUE);",
        "CREATE TABLE t (enabled boolean, CHECK (NOT enabled), CHECK ((enabled)));",
    ] {
        assert_clean_parse(source, source);
    }
}

#[test]
fn tsql_constraint_validation_options_parse_cleanly() {
    for source in [
        "ALTER TABLE dbo.T WITH CHECK ADD CONSTRAINT CK_T CHECK (Kind IN (N'a', N'b'));",
        "ALTER TABLE dbo.T WITH NOCHECK ADD CONSTRAINT FK_T FOREIGN KEY (Id) REFERENCES dbo.U (Id);",
        "ALTER TABLE dbo.T WITH CHECK CHECK CONSTRAINT ALL;",
        "ALTER TABLE dbo.T NOCHECK CONSTRAINT CK_T, CK_U;",
    ] {
        assert_clean_parse(source, source);
    }
}

#[test]
fn collate_and_time_zone_expressions_parse_cleanly() {
    for source in [
        "SELECT Name COLLATE Latin1_General_BIN2 AS Name FROM t WHERE a = b COLLATE Latin1_General_BIN2 ORDER BY Name COLLATE Latin1_General_BIN2 DESC;",
        "SELECT CAST((At AT TIME ZONE 'Central Standard Time') AT TIME ZONE 'UTC' AS datetime2) FROM t;",
        "SELECT Created AT TIME ZONE @Zone AS Local FROM t WHERE Created AT TIME ZONE 'UTC' > @Since;",
        "SELECT at.id FROM alerts at JOIN zones z ON z.id = at.id;",
        "SELECT created at, total AS at FROM t;",
        "SELECT at.id FROM (SELECT id FROM alerts) at;",
        "CREATE TABLE t (at int, [At] datetime2, zone int);",
    ] {
        assert_clean_parse(source, source);
    }
}

#[test]
fn tsql_block_terminators_and_transaction_conditions_parse_cleanly() {
    for source in [
        "IF OBJECT_ID(N'dbo.T', N'U') IS NULL\nBEGIN\n    CREATE TABLE dbo.T (Id int);\nEND;\nGO",
        "SET XACT_ABORT ON;\nBEGIN TRANSACTION;\nIF COL_LENGTH('dbo.T', 'Due') IS NULL\n    ALTER TABLE dbo.T ADD Due datetime2 NULL;\nIF NOT EXISTS (SELECT 1 FROM sys.indexes WHERE name = 'IX_T')\n    CREATE INDEX IX_T ON dbo.T (Due) WHERE Due IS NOT NULL;\nCOMMIT;\nGO",
        "BEGIN; SELECT 1; COMMIT;",
    ] {
        assert_clean_parse(source, source);
    }
}

#[test]
fn malformed_administration_statements_still_diagnostic() {
    for source in [
        "SET IDENTITY_INSERT ON;",
        "GRANT ON dbo.T TO app_role;",
        "GRANT SELECT ON dbo.T;",
        "ALTER TABLE dbo.T WITH CHECK;",
        "CREATE TABLE t (a int, CONSTRAINT c CHECK (a BETWEEN 5));",
        "SELECT a AT ZONE 'UTC';",
        "BEGIN TRANSACTION; IF a = 1; COMMIT;",
    ] {
        assert_has_parse_diagnostic(source, source);
    }
}

#[test]
fn tsql_administration_fixture_parses_cleanly() {
    assert_clean_parse(
        "tsql_administration fixture",
        include_str!("../../../../../fixtures/extraction/sql/tsql_administration/source.sql"),
    );
}

#[test]
fn bracketed_names_and_subscripts_keep_their_roles_after_punctuation() {
    let source = "SELECT f([1], [2]), (a)[1], t.[3] FROM dbo.t;";
    let tree = init_test_parser().parse(source, None).unwrap();
    let root = tree.root_node();
    assert!(!root.has_error(), "{}", root.to_sexp());
    for (text, kind) in [
        ("[1]", "identifier"),
        ("[2]", "identifier"),
        ("(a)[1]", "subscript"),
        ("[3]", "identifier"),
    ] {
        let start = source.find(text).unwrap();
        let node = root
            .named_descendant_for_byte_range(start, start + text.len())
            .unwrap();
        assert_eq!(node.kind(), kind, "{text}");
    }
}

#[test]
fn numeric_type_modifiers_preserve_size_precision_and_scale() {
    let source = "CREATE TABLE t (x int(8) unsigned zerofill, y int zerofill, z decimal(10,2));";
    let tree = init_test_parser().parse(source, None).unwrap();
    let root = tree.root_node();
    assert!(!root.has_error(), "{}", root.to_sexp());
    for (text, fields) in [
        ("int(8) unsigned zerofill", &[("size", "8")][..]),
        ("decimal(10,2)", &[("precision", "10"), ("scale", "2")][..]),
    ] {
        let start = source.find(text).unwrap();
        let ty = root
            .named_descendant_for_byte_range(start, start + text.len())
            .unwrap();
        for &(field, value) in fields {
            let literal = ty.child_by_field_name(field).unwrap();
            assert_eq!(literal.kind(), "literal");
            assert_eq!(&source[literal.byte_range()], value);
        }
    }
}

#[test]
fn missing_closing_parenthesis_points_to_the_end_of_the_expression() {
    let diagnostics = parse_sql_diagnostics("SELECT (a+b*2 FROM x;");
    assert_eq!(diagnostics.len(), 1, "{diagnostics:?}");
    let missing = &diagnostics[0];
    assert_eq!(missing.kind, ParseDiagnosticKind::Missing);
    assert_eq!((missing.start_byte, missing.end_byte), (13, 13));
}

/// Tree-sitter stores a parse action index in 16 bits. The generator does not
/// stop at a larger table, and the parser then reads the wrong actions.
#[test]
fn vendored_grammar_parse_table_fits_its_index_type() {
    let parser = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../vendor/tree-sitter-sequel-tsql/src/parser.c");
    let mut file = std::fs::File::open(parser).unwrap();
    let mut header = [0; 1024];
    std::io::Read::read_exact(&mut file, &mut header).unwrap();
    let header = String::from_utf8_lossy(&header);
    for (name, budget) in [("STATE_COUNT", 47_536), ("LARGE_STATE_COUNT", 15_058)] {
        let prefix = format!("#define {name} ");
        let count: usize = header
            .lines()
            .find_map(|line| line.strip_prefix(&prefix))
            .unwrap()
            .trim()
            .parse()
            .unwrap();
        assert!(count <= usize::from(u16::MAX));
        assert!(
            count <= budget,
            "SQL {name} grew to {count}. Review parser size before raising the budget."
        );
    }

    std::io::Seek::seek(&mut file, std::io::SeekFrom::End(-1_000_000)).unwrap();
    let mut tail = Vec::new();
    std::io::Read::read_to_end(&mut file, &mut tail).unwrap();
    let tail = String::from_utf8_lossy(&tail);
    let (actions, _) = tail.rsplit_once("] = {.entry = ").unwrap();
    let (_, index) = actions.rsplit_once("  [").unwrap();
    let last_action_index: usize = index.parse().unwrap();
    assert!(last_action_index <= usize::from(u16::MAX));
    const REVIEWED_LAST_INDEX: usize = 51_331;
    assert!(
        last_action_index <= REVIEWED_LAST_INDEX,
        "SQL parse action index grew to {last_action_index}. Review the grammar and remaining space before raising the budget."
    );
}

#[test]
fn client_commands_at_file_start_allow_a_byte_order_mark() {
    for command in [":r test.sql", ":setvar A 1", "DELIMITER //"] {
        let terminator = if command.starts_with("DELIMITER") {
            "//"
        } else {
            ";"
        };
        let source = format!("\u{feff}{command}\r\nSELECT 1{terminator}");
        let tree = init_test_parser().parse(&source, None).unwrap();
        let root = tree.root_node();
        assert!(!root.has_error(), "{}", root.to_sexp());
        assert_eq!(root.named_child(0).unwrap().kind(), "client_command");
    }
}

#[test]
fn delimiter_columns_do_not_start_client_commands() {
    assert_clean_parse(
        "delimiter names",
        "SELECT delimiter, delimiter, delimiter FROM t;",
    );
}
