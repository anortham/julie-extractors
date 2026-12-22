// C# Identifier Extraction Tests (TDD RED phase)
//
// These tests validate the extract_identifiers() functionality which extracts:
// - Function calls (invocation_expression)
// - Member access (member_access_expression)
// - Proper containing symbol tracking (file-scoped)
//
// Following the Rust extractor reference implementation pattern

#![allow(unused_imports)]

use crate::base::{Identifier, IdentifierKind, Symbol, SymbolKind};
use crate::csharp::CSharpExtractor;
use crate::tests::csharp::init_test_parser;
use std::path::PathBuf;

#[cfg(test)]
mod identifier_extraction_tests {
    use super::*;

    #[test]
    fn test_csharp_pointer_misparse_multiplication_emits_variable_refs() {
        // tree-sitter-c-sharp resolves `identifier * identifier` in argument/expression
        // position as a pointer-type declaration_expression. C# pointer types are legal
        // ONLY in `unsafe` contexts, so with no enclosing unsafe context this is really a
        // multiplication: BOTH operands are value reads. See identifiers.rs LOCKED CONTRACT.
        let csharp_code = r#"
public class Calc {
    // (a) argument-position multiplication misparsed as `pointer_type limit` / name `K`
    public int Score(int limit, int K) {
        int s = System.Math.Max(limit * K, 24);
        return s;
    }

    // (c) literal RHS cannot be a declarator, so this already parses as multiplication
    public int Twice(int limit) {
        int t = limit * 3;
        return t;
    }
}
"#;

        let (_symbols, identifiers) = extract_all(csharp_code);

        let var_refs: Vec<&str> = identifiers
            .iter()
            .filter(|id| id.kind == IdentifierKind::VariableRef)
            .map(|id| id.name.as_str())
            .collect();

        // (a) BOTH operands of `limit * K` are value reads.
        assert!(
            var_refs.contains(&"limit"),
            "expected variable_ref for `limit`; got {var_refs:?}"
        );
        assert!(
            var_refs.contains(&"K"),
            "expected variable_ref for `K` (declaration_expression name of the misparse); got {var_refs:?}"
        );

        // (a) `limit` must NOT be emitted as a bogus type usage (kind honesty).
        assert!(
            !identifiers
                .iter()
                .any(|id| id.name == "limit" && id.kind == IdentifierKind::TypeUsage),
            "`limit` must not be a type_usage in the misparse shape"
        );

        // (a)+(c) `limit` appears once in Score (`limit * K`) and once in Twice
        // (`limit * 3`); BOTH are value reads, no bogus type_usage, no duplicates.
        let limit_rows: Vec<&IdentifierKind> = identifiers
            .iter()
            .filter(|id| id.name == "limit")
            .map(|id| &id.kind)
            .collect();
        assert_eq!(
            limit_rows.len(),
            2,
            "expected exactly one `limit` row per usage (Score + Twice); got {limit_rows:?}"
        );
        assert!(
            limit_rows
                .iter()
                .all(|k| **k == IdentifierKind::VariableRef),
            "every `limit` usage must be a variable_ref; got {limit_rows:?}"
        );
    }

    #[test]
    fn test_csharp_unsafe_pointer_declaration_unchanged() {
        // Genuine unsafe pointer syntax must be left exactly as today: the pointee is a
        // type usage and the declarator name is excluded. The unsafe-context gate must
        // ALSO suppress the multiplication-recovery on the misparse shape.
        let csharp_code = r#"
public class Node {}

public class Ptr {
    // Genuine pointer declaration inside an unsafe method: `Node` is a type usage.
    public unsafe void Use(int seed) {
        Node* p = null;
    }

    // Misparse shape wrapped in an unsafe block: gate honored, behavior unchanged.
    public void Guarded(int limit, int K) {
        unsafe {
            int s = System.Math.Max(limit * K, 24);
        }
    }
}
"#;

        let (_symbols, identifiers) = extract_all(csharp_code);

        // Genuine unsafe pointer: pointee `Node` stays a type usage.
        assert!(
            identifiers
                .iter()
                .any(|id| id.name == "Node" && id.kind == IdentifierKind::TypeUsage),
            "genuine unsafe pointer pointee `Node` must remain a type_usage"
        );

        // tree-sitter-c-sharp 0.25+ parses `limit * K` in an argument list as
        // multiplication even inside `unsafe` (only preferring a declaration
        // after `out`), so both operands are variable_refs.
        let var_refs: Vec<&str> = identifiers
            .iter()
            .filter(|id| id.kind == IdentifierKind::VariableRef)
            .map(|id| id.name.as_str())
            .collect();
        assert!(
            var_refs.contains(&"limit") && var_refs.contains(&"K"),
            "multiplication inside unsafe argument list must emit variable_refs for both operands; got {var_refs:?}"
        );
    }

    fn extract_all(csharp_code: &str) -> (Vec<Symbol>, Vec<Identifier>) {
        let mut parser = init_test_parser();
        let tree = parser.parse(csharp_code, None).unwrap();
        let workspace_root = PathBuf::from("/tmp/test");
        let mut extractor = CSharpExtractor::new(
            "csharp".to_string(),
            "test.cs".to_string(),
            csharp_code.to_string(),
            &workspace_root,
        );
        let symbols = extractor.extract_symbols(&tree);
        let identifiers = extractor.extract_identifiers(&tree, &symbols);
        (symbols, identifiers)
    }

    #[test]
    fn conditional_access_emits_member_and_call_identifiers() {
        let source = r#"
public class ResultReader {
    public object? Read(ResultModel result) {
        result?.Refresh();
        return result?.UploadFailures;
    }
}
"#;
        let results =
            crate::pipeline::extract_canonical("test.cs", source, &PathBuf::from("/tmp/test"))
                .expect("canonical C# extraction should succeed");

        assert!(results.parse_diagnostics.is_empty());
        assert!(results.identifiers.iter().any(|identifier| {
            identifier.name == "UploadFailures" && identifier.kind == IdentifierKind::MemberAccess
        }));
        assert!(results.identifiers.iter().any(|identifier| {
            identifier.name == "Refresh" && identifier.kind == IdentifierKind::Call
        }));
    }

    #[test]
    fn test_extract_function_calls() {
        let csharp_code = r#"
using System;

public class Calculator {
    public int Add(int a, int b) {
        return a + b;
    }

    public int Calculate() {
        int result = Add(5, 3);      // Function call to Add
        Console.WriteLine(result);    // Function call to WriteLine
        return result;
    }
}
"#;

        let mut parser = init_test_parser();
        let tree = parser.parse(csharp_code, None).unwrap();

        let workspace_root = PathBuf::from("/tmp/test");
        let mut extractor = CSharpExtractor::new(
            "csharp".to_string(),
            "test.cs".to_string(),
            csharp_code.to_string(),
            &workspace_root,
        );

        // Extract symbols first
        let symbols = extractor.extract_symbols(&tree);

        // NOW extract identifiers (this will FAIL until we implement it)
        let identifiers = extractor.extract_identifiers(&tree, &symbols);

        // Verify we found the function calls
        let add_call = identifiers.iter().find(|id| id.name == "Add");
        assert!(
            add_call.is_some(),
            "Should extract 'Add' function call identifier"
        );
        let add_call = add_call.unwrap();
        assert_eq!(add_call.kind, IdentifierKind::Call);

        let writeline_call = identifiers.iter().find(|id| id.name == "WriteLine");
        assert!(
            writeline_call.is_some(),
            "Should extract 'WriteLine' function call identifier"
        );
        let writeline_call = writeline_call.unwrap();
        assert_eq!(writeline_call.kind, IdentifierKind::Call);

        // Verify containing symbol is set correctly (should be inside Calculate method)
        assert!(
            add_call.containing_symbol_id.is_some(),
            "Function call should have containing symbol"
        );

        // Find the Calculate method symbol
        let calculate_method = symbols.iter().find(|s| s.name == "Calculate").unwrap();

        // Verify the Add call is contained within Calculate method
        assert_eq!(
            add_call.containing_symbol_id.as_ref(),
            Some(&calculate_method.id),
            "Add call should be contained within Calculate method"
        );
    }

    #[test]
    fn test_extract_member_access() {
        let csharp_code = r#"
public class User {
    public string Name { get; set; }
    public string Email { get; set; }

    public void PrintInfo() {
        Console.WriteLine(this.Name);   // Member access: this.Name
        var email = this.Email;          // Member access: this.Email
    }
}
"#;

        let mut parser = init_test_parser();
        let tree = parser.parse(csharp_code, None).unwrap();

        let workspace_root = PathBuf::from("/tmp/test");
        let mut extractor = CSharpExtractor::new(
            "csharp".to_string(),
            "test.cs".to_string(),
            csharp_code.to_string(),
            &workspace_root,
        );

        let symbols = extractor.extract_symbols(&tree);
        let identifiers = extractor.extract_identifiers(&tree, &symbols);

        // Verify we found member access identifiers
        let name_access = identifiers
            .iter()
            .filter(|id| id.name == "Name" && id.kind == IdentifierKind::MemberAccess)
            .count();
        assert!(
            name_access > 0,
            "Should extract 'Name' member access identifier"
        );

        let email_access = identifiers
            .iter()
            .filter(|id| id.name == "Email" && id.kind == IdentifierKind::MemberAccess)
            .count();
        assert!(
            email_access > 0,
            "Should extract 'Email' member access identifier"
        );
    }

    #[test]
    fn test_file_scoped_containing_symbol() {
        // This test ensures we ONLY match symbols from the SAME FILE
        // Critical bug fix from Rust implementation (line 1311-1318 in rust.rs)
        let csharp_code = r#"
public class Service {
    public void Process() {
        Helper();              // Call to Helper in same file
    }

    private void Helper() {
        // Helper method
    }
}
"#;

        let mut parser = init_test_parser();
        let tree = parser.parse(csharp_code, None).unwrap();

        let workspace_root = PathBuf::from("/tmp/test");
        let mut extractor = CSharpExtractor::new(
            "csharp".to_string(),
            "test.cs".to_string(),
            csharp_code.to_string(),
            &workspace_root,
        );

        let symbols = extractor.extract_symbols(&tree);
        let identifiers = extractor.extract_identifiers(&tree, &symbols);

        // Find the Helper call
        let helper_call = identifiers.iter().find(|id| id.name == "Helper");
        assert!(helper_call.is_some());
        let helper_call = helper_call.unwrap();

        // Verify it has a containing symbol (the Process method)
        assert!(
            helper_call.containing_symbol_id.is_some(),
            "Helper call should have containing symbol from same file"
        );

        // Verify the containing symbol is the Process method
        let process_method = symbols.iter().find(|s| s.name == "Process").unwrap();
        assert_eq!(
            helper_call.containing_symbol_id.as_ref(),
            Some(&process_method.id),
            "Helper call should be contained within Process method"
        );
    }

    #[test]
    fn test_chained_member_access() {
        let csharp_code = r#"
public class DataService {
    public void Execute() {
        var result = user.Account.Balance;   // Chained member access
        var name = customer.Profile.Name;     // Chained member access
    }
}
"#;

        let mut parser = init_test_parser();
        let tree = parser.parse(csharp_code, None).unwrap();

        let workspace_root = PathBuf::from("/tmp/test");
        let mut extractor = CSharpExtractor::new(
            "csharp".to_string(),
            "test.cs".to_string(),
            csharp_code.to_string(),
            &workspace_root,
        );

        let symbols = extractor.extract_symbols(&tree);
        let identifiers = extractor.extract_identifiers(&tree, &symbols);

        // Should extract the rightmost identifiers in chains
        let balance_access = identifiers
            .iter()
            .find(|id| id.name == "Balance" && id.kind == IdentifierKind::MemberAccess);
        assert!(
            balance_access.is_some(),
            "Should extract 'Balance' from chained member access"
        );

        let name_access = identifiers
            .iter()
            .find(|id| id.name == "Name" && id.kind == IdentifierKind::MemberAccess);
        assert!(
            name_access.is_some(),
            "Should extract 'Name' from chained member access"
        );
    }

    #[test]
    fn test_no_duplicate_identifiers() {
        let csharp_code = r#"
public class Test {
    public void Run() {
        Process();
        Process();  // Same call twice
    }

    private void Process() {
    }
}
"#;

        let mut parser = init_test_parser();
        let tree = parser.parse(csharp_code, None).unwrap();

        let workspace_root = PathBuf::from("/tmp/test");
        let mut extractor = CSharpExtractor::new(
            "csharp".to_string(),
            "test.cs".to_string(),
            csharp_code.to_string(),
            &workspace_root,
        );

        let symbols = extractor.extract_symbols(&tree);
        let identifiers = extractor.extract_identifiers(&tree, &symbols);

        // Should extract BOTH calls (they're at different locations)
        let process_calls: Vec<_> = identifiers
            .iter()
            .filter(|id| id.name == "Process" && id.kind == IdentifierKind::Call)
            .collect();

        assert_eq!(
            process_calls.len(),
            2,
            "Should extract both Process calls at different locations"
        );

        // Verify they have different line numbers
        assert_ne!(
            process_calls[0].start_line, process_calls[1].start_line,
            "Duplicate calls should have different line numbers"
        );
    }

    #[test]
    fn agent_usefulness_return_types_have_exact_spans_without_duplicates() {
        for (path, prefix) in [
            ("Example.cs", "class Factory {"),
            ("Example.razor", "@code {"),
        ] {
            let source = format!(
                "{prefix}\n public Result Bare() => new Result();\n public Result? Nullable() => null;\n public Result[] Array() => null;\n public Box<Result> Generic() => null;\n public Models.Result Qualified() => null;\n}}\n"
            );
            let results =
                crate::pipeline::extract_canonical(path, &source, std::path::Path::new("/repo"))
                    .unwrap();
            for marker in [
                "Result Bare",
                "Result? Nullable",
                "Result[] Array",
                "Result> Generic",
                "Result Qualified",
            ] {
                let offset = source.find(marker).unwrap() as u32;
                let rows: Vec<_> = results
                    .identifiers
                    .iter()
                    .filter(|id| {
                        id.kind == IdentifierKind::TypeUsage
                            && id.name == "Result"
                            && id.start_byte == offset
                    })
                    .collect();
                assert_eq!(
                    rows.len(),
                    1,
                    "{path}: missing or duplicated {marker}: {:?}",
                    results.identifiers
                );
                assert_eq!(rows[0].end_byte, offset + 6);
            }
            let constructor_offset = source.find("new Result").unwrap() as u32 + 4;
            let constructor_rows: Vec<_> = results
                .identifiers
                .iter()
                .filter(|id| id.name == "Result" && id.start_byte == constructor_offset)
                .collect();
            let kinds: std::collections::HashSet<_> = constructor_rows
                .iter()
                .map(|id| format!("{:?}", id.kind))
                .collect();
            assert_eq!(
                constructor_rows.len(),
                kinds.len(),
                "{path}: duplicate constructor identifiers"
            );
            assert_eq!(
                constructor_rows
                    .iter()
                    .filter(|id| id.kind == IdentifierKind::TypeUsage)
                    .count(),
                1
            );
            if path.ends_with(".cs") {
                assert_eq!(
                    constructor_rows
                        .iter()
                        .filter(|id| id.kind == IdentifierKind::Call)
                        .count(),
                    1
                );
            }
        }
    }

    #[test]
    fn test_csharp_type_usage_identifiers_cover_fields_params_returns_and_generics() {
        let csharp_code = r#"
using System.Collections.Generic;

public class User {}
public class UserRequest {}
public class Result<T> {}
public class Repository<T> {}

public class Controller {
    private Repository<User> repository;

    public Result<User> Load(UserRequest request, List<User> users) {
        return new Result<User>();
    }
}
"#;

        let (_symbols, identifiers) = extract_all(csharp_code);
        let type_names: Vec<&str> = identifiers
            .iter()
            .filter(|id| id.kind == IdentifierKind::TypeUsage)
            .map(|id| id.name.as_str())
            .collect();

        for expected in ["Repository", "User", "Result", "UserRequest", "List"] {
            assert!(
                type_names.contains(&expected),
                "missing C# type usage {expected}; got {type_names:?}"
            );
        }
    }

    #[test]
    fn test_csharp_variable_ref_emission() {
        let csharp_code = r#"
namespace Demo;

using System;

public static class GraphTraversal {
    public static int Reach() => 0;
}

public class Sample {
    private int count;
    public int Bar;

    // GhostToken appears only in this comment and must never be an identifier.
    public int Evaluate(int seed, int unusedParam) {
        count += 1;                          // compound assignment -> read count
        int x = 5;                           // declaration name, no ref
        x = 7;                               // plain write target
        var total = seed;                    // seed on RHS -> read
        var g = GraphTraversal.Reach();      // GraphTraversal receiver -> read; Reach -> call
        var f = new Sample { Bar = seed };   // Bar initializer member -> read
        var n = nameof(VisibilityUnknown);   // nameof operand -> read
        var w = Filter(IsUserType);          // method-group arg -> read
        return total > 0 ? total : VisibilityUnknown; // bare read of VisibilityUnknown
    }

    private bool IsUserType(int a) => true;
    private int Filter(Func<int, bool> p) => 0;
    private const int VisibilityUnknown = 3;

    // Return-type identifier is a type usage, not a value read.
    public Widget Build() => null;
}

public sealed class Widget {}

public sealed class FooAttribute : Attribute {
    public int Baz;
}

public class Decorated {
    [Foo(Baz = 1)]                           // attribute named arg -> read Baz
    public void M() {}
}
"#;

        let (symbols, identifiers) = extract_all(csharp_code);

        let var_refs: Vec<&str> = identifiers
            .iter()
            .filter(|id| id.kind == IdentifierKind::VariableRef)
            .map(|id| id.name.as_str())
            .collect();

        // --- Positive cases (rule 1/4) ---
        for expected in [
            "GraphTraversal",    // static-access receiver
            "VisibilityUnknown", // nameof operand + bare return read
            "IsUserType",        // method-group argument
            "Bar",               // object-initializer member LHS
            "Baz",               // attribute named argument
            "count",             // compound-assignment target
            "x",                 // plain assignment target
            "seed",              // RHS / argument value read
        ] {
            assert!(
                var_refs.contains(&expected),
                "expected variable_ref for {expected}; got {var_refs:?}"
            );
        }

        // Receiver + call coexist: GraphTraversal.Reach()
        assert!(
            identifiers
                .iter()
                .any(|id| id.name == "Reach" && id.kind == IdentifierKind::Call),
            "GraphTraversal.Reach() must still yield a call named Reach"
        );

        // --- Negative cases (rules 2/3/4/5) ---
        for forbidden in [
            "unusedParam", // parameter name only
            "int",         // builtin type
            "GhostToken",  // comment-only mention
            "Sample",      // type/declaration name, never a value read
            "Evaluate",    // method declaration name
            "Demo",        // file-scoped namespace name
            "Widget",      // method return type -> type usage, not a value read
        ] {
            assert!(
                !var_refs.contains(&forbidden),
                "{forbidden} must NOT be a variable_ref; got {var_refs:?}"
            );
        }
        // GhostToken must not appear as ANY identifier kind.
        assert!(
            !identifiers.iter().any(|id| id.name == "GhostToken"),
            "comment-only GhostToken must not be extracted at all"
        );

        let plain_write_start = csharp_code.find("x = 7").unwrap() as u32;
        let declaration_start = csharp_code.find("int x = 5").unwrap() as u32 + 4;
        assert!(identifiers.iter().any(|id| {
            id.start_byte == plain_write_start
                && id.kind == IdentifierKind::VariableRef
                && id
                    .metadata
                    .as_ref()
                    .and_then(|metadata| metadata.get("access"))
                    .and_then(|access| access.as_str())
                    == Some("write")
        }));
        assert!(
            !identifiers
                .iter()
                .any(|id| id.start_byte == declaration_start)
        );

        // No duplicate rows: each (name, kind, span) is unique.
        let mut keys: Vec<(String, String, u32, u32)> = identifiers
            .iter()
            .map(|id| {
                (
                    id.name.clone(),
                    id.kind.to_string(),
                    id.start_byte,
                    id.end_byte,
                )
            })
            .collect();
        let before = keys.len();
        keys.sort();
        keys.dedup();
        assert_eq!(before, keys.len(), "duplicate identifier rows detected");

        // containing_symbol_id is populated on a variable_ref.
        let evaluate = symbols
            .iter()
            .find(|s| s.name == "Evaluate")
            .expect("Evaluate method extracted");
        let graph_ref = identifiers
            .iter()
            .find(|id| id.name == "GraphTraversal" && id.kind == IdentifierKind::VariableRef)
            .expect("GraphTraversal variable_ref");
        assert_eq!(
            graph_ref.containing_symbol_id.as_deref(),
            Some(evaluate.id.as_str()),
            "receiver variable_ref should be contained in Evaluate"
        );
    }

    #[test]
    fn this_receiver_call_records_enclosing_type_as_receiver_type() {
        let source = r#"
public class OrderService : ServiceBase
{
    public void Process()
    {
        this.Persist();
        base.Restore();
        Log();
    }
}
"#;
        let results =
            crate::extract_canonical("OrderService.cs", source, std::path::Path::new("/tmp/test"))
                .expect("canonical C# extraction must succeed");

        let call = |name: &str| {
            results
                .identifiers
                .iter()
                .find(|id| id.name == name && id.kind == IdentifierKind::Call)
                .unwrap_or_else(|| panic!("missing call identifier {name}"))
        };
        assert_eq!(
            call("Persist").receiver_type.as_deref(),
            Some("OrderService")
        );
        assert_eq!(
            call("Restore").receiver_type.as_deref(),
            Some("ServiceBase")
        );
        assert_eq!(call("Log").receiver_type, None);

        let pending = |name: &str| {
            results
                .structured_pending_relationships
                .iter()
                .find(|p| p.target.terminal_name == name)
                .unwrap_or_else(|| panic!("missing structured pending for {name}"))
        };
        assert_eq!(
            pending("Persist").receiver_type.as_deref(),
            Some("OrderService")
        );
        assert_eq!(
            pending("Restore").receiver_type.as_deref(),
            Some("ServiceBase")
        );
        assert_eq!(
            pending("Log").receiver_type.as_deref(),
            Some("OrderService")
        );
    }

    #[test]
    fn base_receiver_without_declared_base_type_records_no_receiver_type() {
        let source = r#"
public class Standalone
{
    public void Run()
    {
        base.Finish();
    }
}
"#;
        let results =
            crate::extract_canonical("Standalone.cs", source, std::path::Path::new("/tmp/test"))
                .expect("canonical C# extraction must succeed");

        let finish = results
            .identifiers
            .iter()
            .find(|id| id.name == "Finish" && id.kind == IdentifierKind::Call)
            .expect("missing call identifier Finish");
        assert_eq!(finish.receiver_type, None);
        let pending = results
            .structured_pending_relationships
            .iter()
            .find(|p| p.target.terminal_name == "Finish")
            .expect("missing structured pending for Finish");
        assert_eq!(pending.receiver_type, None);
    }

    #[test]
    fn test_csharp_object_creation_emits_constructor_call_identifier() {
        let csharp_code = r#"
public class User {}
public class Result<T> {}

public class Controller {
    public Result<User> Build() {
        var user = new User();
        return new Result<User>();
    }
}
"#;

        let (symbols, identifiers) = extract_all(csharp_code);
        let build = symbols
            .iter()
            .find(|symbol| symbol.name == "Build")
            .expect("Build method should be extracted");

        for expected in ["User", "Result"] {
            let call = identifiers
                .iter()
                .find(|id| id.name == expected && id.kind == IdentifierKind::Call)
                .unwrap_or_else(|| {
                    panic!(
                        "missing constructor call identifier {expected}; got {:?}",
                        identifiers
                            .iter()
                            .map(|id| (&id.name, &id.kind))
                            .collect::<Vec<_>>()
                    )
                });
            assert_eq!(
                call.containing_symbol_id.as_deref(),
                Some(build.id.as_str())
            );
        }
    }

    #[test]
    fn test_csharp_variable_access_facts() {
        let code = r#"
class Box { public int Value; public int Order; }
class Sample {
    int Call(int value) => value;
    void Ref(ref int value) { }
    void Out(out int value) { value = 0; }
    int GetIndex(int value) => value;
    int GetIndexRef(ref int value) => value;
    void Run(Box box, Box? customer, int seed, int[] values) {
        int plain = seed;
        plain = Call(seed);
        int compound = seed;
        compound += 1;
        compound++;
        box.Value = compound;
        customer?.Order = compound;
        Ref(ref box.Value);
        Out(out compound);
        values[GetIndex(seed)] = compound;
        values[GetIndexRef(ref seed)] = compound;
        values[seed] = compound;
        if (seed is int captured) { Call(captured); }
    }
}
"#;
        let (symbols, identifiers) = extract_all(code);
        let plain_start = code.find("plain = Call").unwrap() as u32;
        let compound_start = code.find("compound +=").unwrap() as u32;
        let increment_start = code.find("compound++").unwrap() as u32;
        let member_start = code.find("box.Value =").unwrap() as u32 + 4;
        let member_receiver_start = code.find("box.Value =").unwrap() as u32;
        let nullable_target_start =
            code.find("customer?.Order").unwrap() as u32 + "customer?.".len() as u32;
        let nullable_receiver_start = code.find("customer?.Order").unwrap() as u32;
        let ref_member_start = code.find("Ref(ref box.Value)").unwrap() as u32 + 12;
        let ref_receiver_start = code.find("Ref(ref box.Value)").unwrap() as u32 + 8;
        let out_start = code.find("Out(out compound)").unwrap() as u32 + 8;
        let call_target_argument_start =
            code.find("GetIndex(seed)").unwrap() as u32 + "GetIndex(".len() as u32;
        let ref_call_target_argument_start =
            code.find("GetIndexRef(ref seed)").unwrap() as u32 + "GetIndexRef(ref ".len() as u32;
        let array_start = code.find("values[seed]").unwrap() as u32;
        let index_start = array_start + 7;
        let argument_start = code.find("Call(seed)").unwrap() as u32 + 5;
        let pattern_use_start = code.find("Call(captured)").unwrap() as u32 + 5;
        let access = |start: u32, name: &str, kind: IdentifierKind| {
            identifiers
                .iter()
                .find(|id| id.start_byte == start && id.name == name && id.kind == kind)
                .and_then(|id| id.metadata.as_ref()?.get("access")?.as_str())
                .map(str::to_owned)
        };
        assert_eq!(
            access(plain_start, "plain", IdentifierKind::VariableRef).as_deref(),
            Some("write")
        );
        assert_eq!(
            access(compound_start, "compound", IdentifierKind::VariableRef).as_deref(),
            Some("read_write")
        );
        assert_eq!(
            access(increment_start, "compound", IdentifierKind::VariableRef).as_deref(),
            Some("write")
        );
        assert_eq!(
            access(member_start, "Value", IdentifierKind::MemberAccess).as_deref(),
            Some("write")
        );
        assert_eq!(
            access(nullable_target_start, "Order", IdentifierKind::MemberAccess).as_deref(),
            Some("write")
        );
        assert_eq!(
            access(
                nullable_receiver_start,
                "customer",
                IdentifierKind::VariableRef
            )
            .as_deref(),
            Some("read")
        );
        assert_eq!(
            identifiers
                .iter()
                .filter(|id| {
                    id.start_byte == nullable_target_start
                        && id.name == "Order"
                        && id.kind == IdentifierKind::MemberAccess
                })
                .count(),
            1
        );
        assert!(!identifiers.iter().any(|id| {
            id.start_byte == nullable_target_start
                && id.name == "Order"
                && id.kind == IdentifierKind::VariableRef
        }));
        assert_eq!(
            access(member_receiver_start, "box", IdentifierKind::VariableRef).as_deref(),
            Some("read")
        );
        assert_eq!(
            access(ref_member_start, "Value", IdentifierKind::MemberAccess).as_deref(),
            Some("write")
        );
        assert_eq!(
            access(ref_receiver_start, "box", IdentifierKind::VariableRef).as_deref(),
            Some("read")
        );
        assert_eq!(
            access(out_start, "compound", IdentifierKind::VariableRef).as_deref(),
            Some("write")
        );
        assert_eq!(
            access(
                call_target_argument_start,
                "seed",
                IdentifierKind::VariableRef
            )
            .as_deref(),
            Some("read")
        );
        assert_eq!(
            access(
                ref_call_target_argument_start,
                "seed",
                IdentifierKind::VariableRef
            )
            .as_deref(),
            Some("write")
        );
        assert_eq!(
            access(array_start, "values", IdentifierKind::VariableRef).as_deref(),
            Some("read")
        );
        assert_eq!(
            access(index_start, "seed", IdentifierKind::VariableRef).as_deref(),
            Some("read")
        );
        assert_eq!(
            access(argument_start, "seed", IdentifierKind::VariableRef).as_deref(),
            Some("read")
        );
        assert_eq!(
            access(pattern_use_start, "captured", IdentifierKind::VariableRef).as_deref(),
            Some("read")
        );
        let pattern_start =
            code.find("seed is int captured").unwrap() as u32 + "seed is int ".len() as u32;
        let pattern_identifier = identifiers.iter().find(|id| {
            id.start_byte == pattern_start
                && id.name == "captured"
                && id.kind == IdentifierKind::VariableRef
        });
        let pattern_symbol = symbols.iter().any(|symbol| {
            symbol.name == "captured"
                && symbol.start_byte <= pattern_start
                && symbol.end_byte >= pattern_start + "captured".len() as u32
        });
        let pattern_identifier_is_write = pattern_identifier.is_some_and(|id| {
            id.metadata
                .as_ref()
                .and_then(|metadata| metadata.get("access"))
                .and_then(|access| access.as_str())
                == Some("write")
        });
        assert!(pattern_identifier_is_write || pattern_symbol);
        assert!(!(pattern_identifier.is_some() && pattern_symbol));
        let call_start = code.find("Call(seed)").unwrap() as u32;
        assert_eq!(access(call_start, "Call", IdentifierKind::Call), None);
        let type_start = code.find("Box box").unwrap() as u32;
        assert_eq!(access(type_start, "Box", IdentifierKind::TypeUsage), None);
    }

    #[test]
    fn test_csharp_pointer_dereference_assignment_reads_pointer_operand() {
        let code = r#"
class C {
    unsafe class Holder { public int* Pointer; }
    unsafe void Observe(ref int* value) { }
    unsafe void Update(Holder holder, int* ptr) {
        int offset = 0;
        *ptr = 1;
        *ptr += 1;
        *(ptr) = 2;
        *(holder.Pointer) = 3;
        ++offset;
        ptr = ptr;
        ptr += 1;
        Observe(ref ptr);
    }
}
"#;
        let mut parser = init_test_parser();
        let tree = parser.parse(code, None).unwrap();
        assert!(!tree.root_node().has_error());
        let (_, identifiers) = extract_all(code);
        let dereference_write_start = code.find("*ptr =").unwrap() as u32 + 1;
        let dereference_compound_start = code.find("*ptr +=").unwrap() as u32 + 1;
        let parenthesized_pointer_start = code.find("*(ptr)").unwrap() as u32 + 2;
        let member_pointer_start = code.find("*(holder.Pointer)").unwrap() as u32 + 2;
        let member_pointer_field_start = member_pointer_start + "holder.".len() as u32;
        let prefix_increment_start = code.find("++offset").unwrap() as u32 + 2;
        let rebind_write_start = code.find("ptr = ptr").unwrap() as u32;
        let rebind_compound_start = code.rfind("ptr +=").unwrap() as u32;
        let reference_argument_start =
            code.find("Observe(ref ptr)").unwrap() as u32 + "Observe(ref ".len() as u32;
        let access = |start: u32, name: &str| {
            identifiers
                .iter()
                .find(|id| {
                    id.start_byte == start
                        && id.name == name
                        && id.kind == IdentifierKind::VariableRef
                })
                .and_then(|id| id.metadata.as_ref()?.get("access")?.as_str())
        };
        assert_eq!(access(dereference_write_start, "ptr"), Some("read"));
        assert_eq!(access(dereference_compound_start, "ptr"), Some("read"));
        assert_eq!(access(parenthesized_pointer_start, "ptr"), Some("read"));
        assert_eq!(access(member_pointer_start, "holder"), Some("read"));
        assert_eq!(
            identifiers
                .iter()
                .find(|id| {
                    id.start_byte == member_pointer_field_start
                        && id.name == "Pointer"
                        && id.kind == IdentifierKind::MemberAccess
                })
                .and_then(|id| id.metadata.as_ref()?.get("access")?.as_str()),
            Some("read")
        );
        assert_eq!(access(prefix_increment_start, "offset"), Some("write"));
        assert_eq!(access(rebind_write_start, "ptr"), Some("write"));
        assert_eq!(access(rebind_compound_start, "ptr"), Some("read_write"));
        assert_eq!(access(reference_argument_start, "ptr"), Some("write"));
    }

    #[test]
    fn shadowed_bindings_keep_exact_access_and_non_access_facts() {
        let code = r#"
class Marker {}
class Sample {
    private int count;
    private void Consume(int value) {}
    private void Update(Marker marker) {
        Consume(count);
        if (true) {
            int count = 0;
            count += 1;
            Consume(count);
        }
        Consume(count);
    }
}
"#;
        let mut parser = init_test_parser();
        let tree = parser.parse(code, None).unwrap();
        assert!(!tree.root_node().has_error());
        let workspace_root = PathBuf::from("/tmp/test");
        let mut extractor = CSharpExtractor::new(
            "csharp".to_string(),
            "test.cs".to_string(),
            code.to_string(),
            &workspace_root,
        );
        let symbols = extractor.extract_symbols(&tree);
        let identifiers = extractor.extract_identifiers(&tree, &symbols);

        let call_name = "Consume";
        let call_expression = format!("{call_name}(count)");
        let call_starts: Vec<usize> = code
            .match_indices(&call_expression)
            .map(|(start, _)| start)
            .collect();
        assert_eq!(call_starts.len(), 3);
        let calls: Vec<_> = identifiers
            .iter()
            .filter(|identifier| {
                identifier.name == call_name && identifier.kind == IdentifierKind::Call
            })
            .collect();
        assert_eq!(calls.len(), call_starts.len());
        assert!(calls.iter().all(|identifier| {
            identifier
                .metadata
                .as_ref()
                .and_then(|metadata| metadata.get("access"))
                .is_none()
        }));

        let outer_before_start = call_starts[0] + call_name.len() + 1;
        let inner_read_start = call_starts[1] + call_name.len() + 1;
        let outer_after_start = call_starts[2] + call_name.len() + 1;
        let compound_start = code.find("count += 1").unwrap();
        let access_at = |start: usize| {
            identifiers
                .iter()
                .find(|identifier| {
                    identifier.name == "count"
                        && identifier.kind == IdentifierKind::VariableRef
                        && identifier.start_byte as usize == start
                })
                .and_then(|identifier| identifier.metadata.as_ref())
                .and_then(|metadata| metadata.get("access"))
                .and_then(serde_json::Value::as_str)
        };
        assert_eq!(access_at(outer_before_start), Some("read"));
        assert_eq!(access_at(compound_start), Some("read_write"));
        assert_eq!(access_at(inner_read_start), Some("read"));
        assert_eq!(access_at(outer_after_start), Some("read"));

        let owner_id = identifiers
            .iter()
            .find(|identifier| {
                identifier.name == "count"
                    && identifier.kind == IdentifierKind::VariableRef
                    && identifier.start_byte as usize == outer_before_start
            })
            .and_then(|identifier| identifier.containing_symbol_id.as_deref())
            .expect("outer variable reference should have a containing function");
        for start in [compound_start, inner_read_start, outer_after_start] {
            let identifier = identifiers
                .iter()
                .find(|identifier| {
                    identifier.name == "count"
                        && identifier.kind == IdentifierKind::VariableRef
                        && identifier.start_byte as usize == start
                })
                .expect("shadowed variable occurrence");
            assert_eq!(identifier.containing_symbol_id.as_deref(), Some(owner_id));
        }
        let owner = symbols
            .iter()
            .find(|symbol| symbol.id.as_str() == owner_id)
            .expect("containing function should be extracted");
        assert_eq!(owner.name, "Update");

        let type_usages: Vec<_> = identifiers
            .iter()
            .filter(|identifier| identifier.kind == IdentifierKind::TypeUsage)
            .collect();
        assert!(!type_usages.is_empty());
        let type_start = code.find("Marker marker").unwrap();
        let type_usage = type_usages
            .iter()
            .find(|identifier| {
                identifier.name == "Marker" && identifier.start_byte as usize == type_start
            })
            .expect("Marker type usage at exact source offset");
        assert!(
            type_usage
                .metadata
                .as_ref()
                .and_then(|metadata| metadata.get("access"))
                .is_none()
        );
    }

    #[test]
    fn csharp_025_conditional_access_chains_and_xml_doc_regions() {
        let code = r#"namespace Demo;

public class Service
{
    /// <summary>Runs the pipeline.</summary>
    /// <param name="a">Root handle.</param>
    public void Run(dynamic? a, dynamic? logger)
    {
        a?.Inner.Flush();
        a?.Next?.Commit();
        logger?.LogInformation("saved");
    }
}
"#;
        let results = crate::pipeline::extract_canonical(
            "Service.cs",
            code,
            std::path::Path::new("/tmp/test"),
        )
        .expect("canonical C# extraction should succeed");
        assert!(
            results.parse_diagnostics.is_empty(),
            "{:#?}",
            results.parse_diagnostics
        );

        let run = results
            .symbols
            .iter()
            .find(|symbol| symbol.name == "Run")
            .expect("Run method symbol");
        assert_eq!(
            run.doc_comment.as_deref(),
            Some(
                "/// <summary>Runs the pipeline.</summary>\n/// <param name=\"a\">Root handle.</param>"
            )
        );

        let doc_regions: Vec<_> = results
            .source_regions
            .iter()
            .filter(|region| region.kind == crate::base::SourceRegionKind::DocComment)
            .collect();
        assert_eq!(doc_regions.len(), 1, "expected one XML doc comment region");
        assert_eq!(
            doc_regions[0].containing_symbol_id.as_deref(),
            Some(run.id.as_str())
        );
        assert_eq!(doc_regions[0].start_line, 5);
        assert_eq!(doc_regions[0].end_line, 6);

        let receiver_meta = |name: &str, kind: IdentifierKind| {
            let ident = results
                .identifiers
                .iter()
                .find(|id| id.name == name && id.kind == kind)
                .unwrap_or_else(|| panic!("missing identifier {name} ({kind:?})"));
            let receiver = ident
                .metadata
                .as_ref()
                .and_then(|m| m.get("receiver"))
                .and_then(serde_json::Value::as_str)
                .map(str::to_string);
            let qualifier = ident
                .metadata
                .as_ref()
                .and_then(|m| m.get("receiver_qualifier"))
                .and_then(serde_json::Value::as_str)
                .map(str::to_string);
            (receiver, qualifier)
        };
        assert_eq!(
            receiver_meta("Inner", IdentifierKind::MemberAccess),
            (Some("a".to_string()), None)
        );
        assert_eq!(
            receiver_meta("Flush", IdentifierKind::Call),
            (Some("Inner".to_string()), Some("a".to_string()))
        );
        assert_eq!(
            receiver_meta("Next", IdentifierKind::MemberAccess),
            (Some("a".to_string()), None)
        );
        assert_eq!(
            receiver_meta("Commit", IdentifierKind::Call),
            (Some("Next".to_string()), Some("a".to_string()))
        );
        assert_eq!(
            receiver_meta("LogInformation", IdentifierKind::Call),
            (Some("logger".to_string()), None)
        );

        let commit_pending = results
            .structured_pending_relationships
            .iter()
            .find(|rel| rel.target.terminal_name == "Commit")
            .expect("Commit pending relationship");
        assert_eq!(commit_pending.target.display_name, "a.Next.Commit");
        let commit_span = commit_pending.span.expect("Commit span");
        assert_eq!(
            &code[commit_span.start_byte as usize..commit_span.end_byte as usize],
            "a?.Next?.Commit()"
        );

        let saved_literal = results
            .literals
            .iter()
            .find(|lit| lit.literal_text == "saved")
            .expect("saved literal");
        assert_eq!(saved_literal.carrier.as_deref(), Some("LogInformation"));
    }
}
