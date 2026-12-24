use std::collections::BTreeMap;
use std::str::FromStr;

use julie_extract_artifact::model::{
    ArtifactCapabilityFlags, ArtifactCapabilitySnapshot, ArtifactLanguageCapabilityFixtureRow,
    ArtifactLanguageCapabilityGapRow, ArtifactLanguageCapabilityRow, ArtifactParserInventoryRow,
    CapabilityGapStatus,
};
use julie_extractors::{CapabilityFlags, CapabilityKindCoverage, capability_snapshot};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

const CARGO_LOCK: &str = include_str!("../../../Cargo.lock");

pub(crate) fn current_capability_fingerprints() -> (String, String) {
    let snapshot = artifact_capability_snapshot();
    (
        parser_inventory_fingerprint(&snapshot.parser_inventory),
        capability_snapshot_fingerprint(&snapshot.languages),
    )
}

pub(crate) fn artifact_capability_snapshot() -> ArtifactCapabilitySnapshot {
    let snapshot = capability_snapshot();
    let lock_packages = cargo_lock_packages();
    let languages = snapshot
        .languages()
        .map(|row| ArtifactLanguageCapabilityRow {
            language: row.language.clone(),
            parser_package: row.parser_crate.clone(),
            extensions: row.extensions.clone(),
            dependency_status: row.dependency_status.clone(),
            target_capabilities: artifact_flags(row.target_capabilities),
            actual_capabilities: artifact_flags(row.capabilities),
            kind_coverage: kind_coverage_json(&row.kind_coverage),
            fixtures: row
                .fixtures
                .iter()
                .map(|fixture| ArtifactLanguageCapabilityFixtureRow {
                    fixture_name: fixture.name.clone(),
                    source_path: fixture.source.clone(),
                    expected_path: fixture.expected.clone(),
                })
                .collect(),
            gaps: row
                .capability_gaps
                .iter()
                .map(|gap| ArtifactLanguageCapabilityGapRow {
                    gap_id: format!("{}:{}", row.language, gap.capability),
                    capability: gap.capability.clone(),
                    status: CapabilityGapStatus::from_str(gap.status.as_str())
                        .unwrap_or_else(|error| panic!("{error}")),
                    reason: gap.reason.clone(),
                    required_closure: gap.required_closure.clone(),
                    evidence: gap.evidence.clone(),
                })
                .collect(),
        })
        .collect::<Vec<_>>();
    let parser_inventory = languages
        .iter()
        .map(|row| {
            let lock_package = lock_packages.get(&row.parser_package);
            let parser_version = lock_package.map(|package| package.version.clone());
            ArtifactParserInventoryRow {
                language: row.language.clone(),
                parser_package: row.parser_package.clone(),
                parser_version: parser_version.clone(),
                grammar_version: parser_version,
                source: lock_package
                    .and_then(|package| package.source.clone())
                    .or_else(|| Some("cargo_lock".to_string())),
                metadata: Some(json!({
                    "dependency_status": row.dependency_status,
                    "cargo_lock_source": lock_package.and_then(|package| package.source.as_ref()),
                })),
            }
        })
        .collect();

    ArtifactCapabilitySnapshot {
        parser_inventory,
        languages,
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct CargoLockPackage {
    version: String,
    source: Option<String>,
}

fn cargo_lock_packages() -> BTreeMap<String, CargoLockPackage> {
    #[derive(Default)]
    struct PartialPackage {
        name: Option<String>,
        version: Option<String>,
        source: Option<String>,
    }

    fn push_package(packages: &mut BTreeMap<String, CargoLockPackage>, package: PartialPackage) {
        let (Some(name), Some(version)) = (package.name, package.version) else {
            return;
        };
        packages.insert(
            name,
            CargoLockPackage {
                version,
                source: package.source,
            },
        );
    }

    let mut packages = BTreeMap::new();
    let mut current: Option<PartialPackage> = None;

    for line in CARGO_LOCK.lines() {
        if line == "[[package]]" {
            if let Some(package) = current.take() {
                push_package(&mut packages, package);
            }
            current = Some(PartialPackage::default());
            continue;
        }

        let Some(package) = current.as_mut() else {
            continue;
        };
        let Some((key, value)) = line.split_once(" = ") else {
            continue;
        };
        let value = value.trim().trim_matches('"').to_string();
        match key {
            "name" => package.name = Some(value),
            "version" => package.version = Some(value),
            "source" => package.source = Some(value),
            _ => {}
        }
    }

    if let Some(package) = current {
        push_package(&mut packages, package);
    }

    packages
}

pub(crate) fn parser_inventory_fingerprint(rows: &[ArtifactParserInventoryRow]) -> String {
    let mut canonical_rows = rows
        .iter()
        .map(|row| {
            (
                row.language.clone(),
                row.parser_package.clone(),
                json!({
                    "language": row.language,
                    "parser_package": row.parser_package,
                    "parser_version": row.parser_version,
                    "grammar_version": row.grammar_version,
                    "source": row.source,
                    "metadata": row.metadata,
                }),
            )
        })
        .collect::<Vec<_>>();
    canonical_rows.sort_by(|left, right| left.0.cmp(&right.0).then_with(|| left.1.cmp(&right.1)));
    fingerprint_json(&json!({
        "domain": "parser_inventory",
        "version": 1,
        "rows": canonical_rows
            .into_iter()
            .map(|(_, _, value)| value)
            .collect::<Vec<_>>(),
    }))
}

pub(crate) fn capability_snapshot_fingerprint(rows: &[ArtifactLanguageCapabilityRow]) -> String {
    capability_snapshot_fingerprint_for_contract(
        rows,
        julie_extractors::EXTRACTION_CONTRACT_VERSION,
    )
}

fn capability_snapshot_fingerprint_for_contract(
    rows: &[ArtifactLanguageCapabilityRow],
    extraction_contract_version: &str,
) -> String {
    let mut canonical_rows = rows
        .iter()
        .map(|row| {
            let mut extensions = row.extensions.clone();
            extensions.sort();
            let mut fixtures = row
                .fixtures
                .iter()
                .map(|fixture| {
                    (
                        fixture.fixture_name.clone(),
                        json!({
                            "fixture_name": fixture.fixture_name,
                            "source_path": fixture.source_path,
                            "expected_path": fixture.expected_path,
                        }),
                    )
                })
                .collect::<Vec<_>>();
            fixtures.sort_by(|left, right| left.0.cmp(&right.0));
            let mut gaps = row
                .gaps
                .iter()
                .map(|gap| {
                    (
                        gap.gap_id.clone(),
                        json!({
                            "gap_id": gap.gap_id,
                            "capability": gap.capability,
                            "status": gap.status,
                            "reason": gap.reason,
                            "required_closure": gap.required_closure,
                            "evidence": gap.evidence,
                        }),
                    )
                })
                .collect::<Vec<_>>();
            gaps.sort_by(|left, right| left.0.cmp(&right.0));
            (
                row.language.clone(),
                json!({
                    "language": row.language,
                    "parser_package": row.parser_package,
                    "extensions": extensions,
                    "dependency_status": row.dependency_status,
                    "target_capabilities": capability_flags_json(row.target_capabilities),
                    "actual_capabilities": capability_flags_json(row.actual_capabilities),
                    "kind_coverage": row.kind_coverage,
                    "fixtures": fixtures
                        .into_iter()
                        .map(|(_, value)| value)
                        .collect::<Vec<_>>(),
                    "gaps": gaps
                        .into_iter()
                        .map(|(_, value)| value)
                        .collect::<Vec<_>>(),
                }),
            )
        })
        .collect::<Vec<_>>();
    canonical_rows.sort_by(|left, right| left.0.cmp(&right.0));
    fingerprint_json(&json!({
        "domain": "capability_snapshot",
        "version": 2,
        "extraction_contract_version": extraction_contract_version,
        "rows": canonical_rows
            .into_iter()
            .map(|(_, value)| value)
            .collect::<Vec<_>>(),
    }))
}

fn capability_flags_json(flags: ArtifactCapabilityFlags) -> Value {
    json!({
        "symbols": flags.symbols,
        "relationships": flags.relationships,
        "pending_relationships": flags.pending_relationships,
        "identifiers": flags.identifiers,
        "types": flags.types,
    })
}

fn fingerprint_json(value: &Value) -> String {
    let bytes = serde_json::to_vec(value).expect("capability fingerprint input must serialize");
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    format!("sha256:{:x}", hasher.finalize())
}

fn artifact_flags(flags: CapabilityFlags) -> ArtifactCapabilityFlags {
    ArtifactCapabilityFlags {
        symbols: flags.symbols,
        relationships: flags.relationships,
        pending_relationships: flags.pending_relationships,
        identifiers: flags.identifiers,
        types: flags.types,
    }
}

pub(crate) fn kind_coverage_json(kind_coverage: &CapabilityKindCoverage) -> Value {
    serde_json::to_value(kind_coverage).expect("capability coverage always serializes")
}

pub(crate) fn flags(flags: CapabilityFlags) -> Value {
    json!({
        "symbols": flags.symbols,
        "relationships": flags.relationships,
        "pending_relationships": flags.pending_relationships,
        "identifiers": flags.identifiers,
        "types": flags.types,
    })
}

/// Structural-fact pattern registry section for the `languages --json` report.
///
/// Direct passthrough of the single extractor-side serializer so the report
/// section stays byte-equivalent to the checked-in
/// `docs/contracts/structural-fact-patterns.json` contract. No re-serialization
/// through CLI structs — the registry is the sole source of truth.
pub(crate) fn structural_fact_patterns_json() -> Value {
    julie_extractors::structural_fact_patterns_json()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn capability_fingerprint_changes_with_extraction_semantics() {
        assert_ne!(
            capability_snapshot_fingerprint_for_contract(&[], "old-semantics"),
            capability_snapshot_fingerprint_for_contract(&[], "new-semantics")
        );
    }

    #[test]
    fn capability_fingerprint_is_stable_when_language_rows_are_reordered() {
        let mut rows = artifact_capability_snapshot().languages;
        let before = capability_snapshot_fingerprint(&rows);
        rows.reverse();
        assert_eq!(capability_snapshot_fingerprint(&rows), before);
    }
}
