//! # julie-extractors
//!
//! Tree-sitter-backed code extraction for 42 language and variant entries.
//! Produces a stable [`ExtractionResults`] shape: symbols, relationships,
//! structured pending relationships, identifiers, type info, source regions,
//! structural facts, complexity metrics, and parse diagnostics. Used by
//! `julie-extract` and consumable from Rust callers that want in-process
//! extraction.
//!
//! ## Quickstart
//!
//! ```
//! use julie_extractors::{extract_canonical, capability_snapshot};
//! use std::path::Path;
//!
//! let source = "fn main() { println!(\"hi\"); }";
//! let result = extract_canonical(
//!     "hello.rs",
//!     source,
//!     Path::new("."),
//! ).unwrap();
//! assert!(!result.symbols.is_empty());
//!
//! // Inspect what the crate guarantees for this language:
//! let cap = capability_snapshot().get("rust").unwrap();
//! assert!(cap.target_capabilities.symbols);
//! ```
//!
//! See [`EXTRACTION_CONTRACT_VERSION`] for drift detection. The capability
//! contract lives in `fixtures/extraction/capabilities.json` and is exposed
//! to downstream consumers via [`capability_snapshot()`].
//!
//! ## Supported Languages
//!
//! **Systems**: Rust, C, C++, Go, Zig
//! **Web**: TypeScript/TSX, JavaScript/JSX, HTML, CSS, Vue, QML
//! **Backend**: Python, Java, C#, VB.NET, PHP, Ruby, Swift, Kotlin, Dart
//! **Functional**: Elixir, Erlang, F#, Scala
//! **Scripting**: Lua, R, Bash, PowerShell
//! **Specialized**: GDScript, Razor, SQL, Regex
//! **Documentation and manifests**: Markdown, JSON, TOML, YAML, XML, go.mod, go.sum, qmldir

#![allow(dead_code)]

// Core infrastructure
pub(crate) mod base;
pub mod capability_snapshot;
pub(crate) mod ecmascript_imports;
pub(crate) mod embedded;
#[cfg(test)]
mod factory;
pub(crate) mod language;
pub mod language_policy;
mod language_spec;
pub(crate) mod pipeline;
pub(crate) mod preprocess;
pub(crate) mod registry;
pub(crate) mod test_calls;
pub(crate) mod test_detection;
pub(crate) mod tree_traversal;
pub(crate) mod utils;

#[cfg(feature = "syntax-api")]
pub mod syntax;

// Language extractors (33 concrete extractors, plus JSX/TSX aliases in the registry)
pub(crate) mod bash;
pub(crate) mod c;
pub(crate) mod cpp;
pub(crate) mod csharp;
pub(crate) mod css;
pub(crate) mod dart;
pub(crate) mod elixir;
pub(crate) mod erlang;
pub(crate) mod fsharp;
pub(crate) mod gdscript;
pub(crate) mod go;
pub(crate) mod gomod;
pub(crate) mod gosum;
pub(crate) mod html;
pub(crate) mod java;
pub(crate) mod javascript;
pub(crate) mod json;
pub(crate) mod kotlin;
pub(crate) mod lua;
pub(crate) mod markdown;
pub(crate) mod php;
pub(crate) mod powershell;
pub(crate) mod python;
pub(crate) mod qml;
pub(crate) mod qmldir;
pub(crate) mod r;
pub(crate) mod razor;
pub(crate) mod regex;
pub(crate) mod ruby;
pub(crate) mod rust;
pub(crate) mod scala;
pub(crate) mod sql;
pub(crate) mod swift;
pub(crate) mod toml;
pub(crate) mod typescript;
pub(crate) mod vbnet;
pub(crate) mod vue;
pub(crate) mod xml;
pub(crate) mod yaml;
pub(crate) mod zig;

// Re-export the public API - Core types
pub use base::relationship_resolution::{PendingSpan, UnresolvedTarget};
pub use base::{
    AnnotationMarker, ComplexityMetric, ExtractionLevel, ExtractionResults, Identifier,
    IdentifierKind, Literal, LiteralKind, NormalizedSpan, ParseDiagnostic, ParseDiagnosticKind,
    PendingRelationship, Relationship, RelationshipKind, SourceRegion, SourceRegionKind,
    StructuralFact, StructuredPendingRelationship, Symbol, SymbolKind, SymbolOptions, TestRole,
    TypeArgument, TypeArgumentUsage, TypeInfo, Visibility, extract_type_arguments,
    normalize_annotations, structural_fact_patterns_json,
};

// Re-export the public API - canonical extraction functions
pub use pipeline::{
    extract_canonical, extract_canonical_at, extract_canonical_for_language_at,
    extract_canonical_with_language_at,
};

// Re-export language detection utilities
pub use language::{detect_language_for_path, detect_language_for_source};

// Re-export registry and capabilities
pub use registry::{LanguageCapabilities, supported_languages};

// Re-export policy helper
pub use language_policy::classify_literals_by_carrier;

// Re-export Pillar 3 stable capability snapshot API
pub use capability_snapshot::{
    CapabilityFlags, CapabilityGap, CapabilityKindCoverage, CapabilityRow, CapabilitySnapshot,
    FixtureRef, KindCoverage, KindCoverageGap, capability_snapshot,
};

/// Stable extraction-contract version string. Downstream consumers and
/// upstream index engines compose this into their own engine version so that
/// schema/shape drift in extractor outputs triggers a visible mismatch.
///
/// **Stable.** Bump the suffix after `v` when the canonical extraction shape
/// changes in a way downstream consumers must observe.
pub const EXTRACTION_CONTRACT_VERSION: &str = "2026-06-30.ecmascript-swift-shape-v3.source-regions-v1.structural-facts-v1.complexity-metrics-v1.file-derived-component-symbols-v1.framework-route-facts-v1.react-nextjs-route-facts-v1.nuxt-route-facts-v1.web-route-facts-v3.http-boundary-facts-v1.containing-symbol-binding-v2.backend-http-boundary-v1.backend-http-boundary-v2.sql-tsql-facts-v1.test-role-strings-v2.csharp-visibility-v2.go-subtests-v1.rust-doc-test-facts-v1.fsharp-v1.marker-razorback-v1.receiver-type-facts-v1.receiver-type-facts-v2.qt-qml-v1.qt-cpp-v1.qt-reference-corrections-v1.language-gap-closure-v1.step-definition-role-v1.go-module-manifest-v1.go-sum-checksums-v1.call-initializer-type-facts-v1.python-instance-attribute-signature-v1.python-return-arrow-v1.flask-methods-tuple-v1.python-cls-binding-v1.python-decorator-args-v1.python-annotation-only-v1.python-isinstance-type-v1.python-lambda-line-v1.python-attribute-docs-v1.python-property-init-v1.ecmascript-instanceof-type-usage-v1.typescript-decorator-signature-arguments-v1.cpp-anonymous-union-naming-v1.javascript-property-init-coexistence-v1.typescript-constructor-assigned-properties-v1.flask-route-endpoint-v1.reference-occurrence-identity-v2.canonical-receiver-facts-v1.reference-integrity-v1.regex-branch-reset-v1.flask-route-decorator-span-v1.csharp-interpolated-verbatim-v1.python-inferred-return-type-v1.rust-type-fact-base-names-v1.call-argument-counts-v1.javascript-assigned-properties-v1.csharp-argument-types-v2.csharp-preprocessor-conditions-v1.c-cpp-subscript-callee-v1.import-source-v1.java-star-import-v1.anonymous-class-owner-v1.call-argument-types-v1.dart-library-directive-v1.c-unity-tests-v1.r-superassignment-v1.package-module-facts-v1.css-custom-function-calls-v1.test-label-decoding-v1.ruby-sub-test-case-v1.annotations-at-references-v1.variable-write-sites-v1.html-external-script-body-v1.declaration-body-ownership-v1.programming-parameter-body-v1.language-coverage-corrections-v1.syntax-aware-body-hash-v1.razor-comment-extras-v1.property-accessor-container-v1.msbuild-source-includes-v1.razor-unquoted-bindings-v1.razor-blazor-syntax-v1.razor-aspnetcore-v1.sql-administration-syntax-v1.sql-script-syntax-v1.ecmascript-dispatch-v1.typescript-commonjs-bindings-v1.python-allocation-return-v1";

/// Epoch used in input-keyed file-version identity.
pub const EXTRACTION_IDENTITY_EPOCH: u32 = 10;

// Tests module (only compiled during testing)
#[cfg(test)]
pub mod tests;
