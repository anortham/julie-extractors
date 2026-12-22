use std::collections::{HashMap, HashSet};

use rusqlite::{Connection, Transaction, params};

use crate::model::{
    ArtifactCapabilitySnapshot, ArtifactLanguageCapabilityFixtureRow,
    ArtifactLanguageCapabilityGapRow, ArtifactLanguageCapabilityRow, ArtifactParserInventoryRow,
};
use crate::reports::RowDomainCounts;

/// Returns `true` when the four capability tables in `conn` already match
/// `snapshot` row-for-row, allowing read-only no-change fast paths to skip
/// opening a write transaction while still repairing any drifted rows.
pub fn capability_snapshot_matches(
    conn: &Connection,
    snapshot: &ArtifactCapabilitySnapshot,
) -> rusqlite::Result<bool> {
    {
        let mut expected = HashMap::with_capacity(snapshot.parser_inventory.len());
        for row in &snapshot.parser_inventory {
            let metadata_json = row.metadata.as_ref().map(json_string).transpose()?;
            expected.insert(
                (row.language.as_str(), row.parser_package.as_str()),
                (
                    row.parser_version.as_deref(),
                    row.grammar_version.as_deref(),
                    row.source.as_deref(),
                    metadata_json,
                ),
            );
        }
        let mut stmt = conn.prepare(
            "SELECT language, parser_package, parser_version, grammar_version, source, metadata_json
             FROM parser_inventory",
        )?;
        let mut rows = stmt.query([])?;
        let mut count = 0usize;
        while let Some(row) = rows.next()? {
            let lang: String = row.get(0)?;
            let pkg: String = row.get(1)?;
            let Some(exp) = expected.get(&(lang.as_str(), pkg.as_str())) else {
                return Ok(false);
            };
            let pv: Option<String> = row.get(2)?;
            let gv: Option<String> = row.get(3)?;
            let src: Option<String> = row.get(4)?;
            let meta: Option<String> = row.get(5)?;
            if pv.as_deref() != exp.0
                || gv.as_deref() != exp.1
                || src.as_deref() != exp.2
                || meta != exp.3
            {
                return Ok(false);
            }
            count += 1;
        }
        if count != expected.len() {
            return Ok(false);
        }
    }

    {
        let mut expected = HashMap::with_capacity(snapshot.languages.len());
        for row in &snapshot.languages {
            let ext_json = json_string(&row.extensions)?;
            let kind_json = json_string(&row.kind_coverage)?;
            expected.insert(
                row.language.as_str(),
                (
                    row.parser_package.as_str(),
                    ext_json,
                    row.dependency_status.as_str(),
                    bool_int(row.target_capabilities.symbols),
                    bool_int(row.target_capabilities.relationships),
                    bool_int(row.target_capabilities.pending_relationships),
                    bool_int(row.target_capabilities.identifiers),
                    bool_int(row.target_capabilities.types),
                    bool_int(row.actual_capabilities.symbols),
                    bool_int(row.actual_capabilities.relationships),
                    bool_int(row.actual_capabilities.pending_relationships),
                    bool_int(row.actual_capabilities.identifiers),
                    bool_int(row.actual_capabilities.types),
                    kind_json,
                ),
            );
        }
        let mut stmt = conn.prepare(
            "SELECT language, parser_package, extensions_json, dependency_status,
                    target_symbols, target_relationships, target_pending_relationships,
                    target_identifiers, target_types, actual_symbols, actual_relationships,
                    actual_pending_relationships, actual_identifiers, actual_types,
                    kind_coverage_json
             FROM language_capabilities",
        )?;
        let mut rows = stmt.query([])?;
        let mut count = 0usize;
        while let Some(row) = rows.next()? {
            let lang: String = row.get(0)?;
            let Some(exp) = expected.get(lang.as_str()) else {
                return Ok(false);
            };
            let pkg: String = row.get(1)?;
            let ext: String = row.get(2)?;
            let dep: String = row.get(3)?;
            let kind: String = row.get(14)?;
            if pkg != exp.0
                || ext != exp.1
                || dep != exp.2
                || row.get::<_, i64>(4)? != exp.3
                || row.get::<_, i64>(5)? != exp.4
                || row.get::<_, i64>(6)? != exp.5
                || row.get::<_, i64>(7)? != exp.6
                || row.get::<_, i64>(8)? != exp.7
                || row.get::<_, i64>(9)? != exp.8
                || row.get::<_, i64>(10)? != exp.9
                || row.get::<_, i64>(11)? != exp.10
                || row.get::<_, i64>(12)? != exp.11
                || row.get::<_, i64>(13)? != exp.12
                || kind != exp.13
            {
                return Ok(false);
            }
            count += 1;
        }
        if count != expected.len() {
            return Ok(false);
        }
    }

    {
        let mut expected = HashMap::new();
        for row in &snapshot.languages {
            for f in &row.fixtures {
                expected.insert(
                    (row.language.as_str(), f.fixture_name.as_str()),
                    (f.source_path.as_str(), f.expected_path.as_str()),
                );
            }
        }
        let mut stmt = conn.prepare(
            "SELECT language, fixture_name, source_path, expected_path
             FROM language_capability_fixtures",
        )?;
        let mut rows = stmt.query([])?;
        let mut count = 0usize;
        while let Some(row) = rows.next()? {
            let lang: String = row.get(0)?;
            let name: String = row.get(1)?;
            let Some(exp) = expected.get(&(lang.as_str(), name.as_str())) else {
                return Ok(false);
            };
            let sp: String = row.get(2)?;
            let ep: String = row.get(3)?;
            if sp != exp.0 || ep != exp.1 {
                return Ok(false);
            }
            count += 1;
        }
        if count != expected.len() {
            return Ok(false);
        }
    }

    {
        let mut expected = HashMap::new();
        for row in &snapshot.languages {
            for g in &row.gaps {
                let ev_json = json_string(&g.evidence)?;
                expected.insert(
                    g.gap_id.as_str(),
                    (
                        row.language.as_str(),
                        g.capability.as_str(),
                        g.status.as_str(),
                        g.reason.as_str(),
                        g.required_closure.as_str(),
                        ev_json,
                    ),
                );
            }
        }
        let mut stmt = conn.prepare(
            "SELECT gap_id, language, capability, status, reason, required_closure, evidence_json
             FROM language_capability_gaps",
        )?;
        let mut rows = stmt.query([])?;
        let mut count = 0usize;
        while let Some(row) = rows.next()? {
            let id: String = row.get(0)?;
            let Some(exp) = expected.get(id.as_str()) else {
                return Ok(false);
            };
            let lang: String = row.get(1)?;
            let cap: String = row.get(2)?;
            let status: String = row.get(3)?;
            let reason: String = row.get(4)?;
            let closure: String = row.get(5)?;
            let ev: String = row.get(6)?;
            if lang != exp.0
                || cap != exp.1
                || status != exp.2
                || reason != exp.3
                || closure != exp.4
                || ev != exp.5
            {
                return Ok(false);
            }
            count += 1;
        }
        if count != expected.len() {
            return Ok(false);
        }
    }

    Ok(true)
}

fn load_parser_inventory_keys(tx: &Transaction<'_>) -> rusqlite::Result<HashSet<(String, String)>> {
    let mut statement = tx.prepare("SELECT language, parser_package FROM parser_inventory")?;
    statement
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
        .collect()
}

fn load_language_capability_keys(tx: &Transaction<'_>) -> rusqlite::Result<HashSet<String>> {
    let mut statement = tx.prepare("SELECT language FROM language_capabilities")?;
    statement.query_map([], |row| row.get(0))?.collect()
}

fn load_language_capability_fixture_keys(
    tx: &Transaction<'_>,
) -> rusqlite::Result<HashSet<(String, String)>> {
    let mut statement =
        tx.prepare("SELECT language, fixture_name FROM language_capability_fixtures")?;
    statement
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
        .collect()
}

fn load_language_capability_gap_keys(tx: &Transaction<'_>) -> rusqlite::Result<HashSet<String>> {
    let mut statement = tx.prepare("SELECT gap_id FROM language_capability_gaps")?;
    statement.query_map([], |row| row.get(0))?.collect()
}

pub(super) fn sync_optional_capability_snapshot_in_tx(
    tx: &Transaction<'_>,
    snapshot: Option<&ArtifactCapabilitySnapshot>,
) -> rusqlite::Result<RowDomainCounts> {
    match snapshot {
        Some(snapshot) => sync_capability_snapshot_in_tx(tx, snapshot),
        None => Ok(RowDomainCounts::default()),
    }
}

pub(super) fn sync_capability_snapshot_in_tx(
    tx: &Transaction<'_>,
    snapshot: &ArtifactCapabilitySnapshot,
) -> rusqlite::Result<RowDomainCounts> {
    let mut counts = RowDomainCounts::default();

    let parser_keys = snapshot
        .parser_inventory
        .iter()
        .map(|row| (row.language.clone(), row.parser_package.clone()))
        .collect::<HashSet<_>>();
    for (language, parser_package) in load_parser_inventory_keys(tx)? {
        if !parser_keys.contains(&(language.clone(), parser_package.clone())) {
            counts.parser_inventory += tx.execute(
                "DELETE FROM parser_inventory WHERE language = ?1 AND parser_package = ?2",
                params![language, parser_package],
            )? as i64;
        }
    }

    let language_keys = snapshot
        .languages
        .iter()
        .map(|row| row.language.clone())
        .collect::<HashSet<_>>();
    let fixture_keys = snapshot
        .languages
        .iter()
        .flat_map(|row| {
            row.fixtures
                .iter()
                .map(|fixture| (row.language.clone(), fixture.fixture_name.clone()))
        })
        .collect::<HashSet<_>>();
    let gap_keys = snapshot
        .languages
        .iter()
        .flat_map(|row| row.gaps.iter().map(|gap| gap.gap_id.clone()))
        .collect::<HashSet<_>>();

    for (language, fixture_name) in load_language_capability_fixture_keys(tx)? {
        if !fixture_keys.contains(&(language.clone(), fixture_name.clone())) {
            counts.language_capability_fixtures += tx.execute(
                "DELETE FROM language_capability_fixtures
                 WHERE language = ?1 AND fixture_name = ?2",
                params![language, fixture_name],
            )? as i64;
        }
    }
    for gap_id in load_language_capability_gap_keys(tx)? {
        if !gap_keys.contains(&gap_id) {
            counts.language_capability_gaps += tx.execute(
                "DELETE FROM language_capability_gaps WHERE gap_id = ?1",
                [gap_id],
            )? as i64;
        }
    }
    for language in load_language_capability_keys(tx)? {
        if !language_keys.contains(&language) {
            counts.language_capabilities += tx.execute(
                "DELETE FROM language_capabilities WHERE language = ?1",
                [language],
            )? as i64;
        }
    }

    for row in &snapshot.parser_inventory {
        counts.parser_inventory += upsert_parser_inventory(tx, row)? as i64;
    }
    for row in &snapshot.languages {
        counts.language_capabilities += upsert_language_capability(tx, row)? as i64;
        for fixture in &row.fixtures {
            counts.language_capability_fixtures +=
                upsert_language_capability_fixture(tx, &row.language, fixture)? as i64;
        }
        for gap in &row.gaps {
            counts.language_capability_gaps +=
                upsert_language_capability_gap(tx, &row.language, gap)? as i64;
        }
    }

    Ok(counts)
}

fn upsert_parser_inventory(
    tx: &Transaction<'_>,
    row: &ArtifactParserInventoryRow,
) -> rusqlite::Result<usize> {
    let metadata_json = row.metadata.as_ref().map(json_string).transpose()?;
    let mut stmt = tx.prepare_cached(
        "INSERT INTO parser_inventory
         (language, parser_package, parser_version, grammar_version, source, metadata_json)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)
         ON CONFLICT(language, parser_package) DO UPDATE SET
           parser_version = excluded.parser_version,
           grammar_version = excluded.grammar_version,
           source = excluded.source,
           metadata_json = excluded.metadata_json
         WHERE parser_inventory.parser_version IS NOT excluded.parser_version
            OR parser_inventory.grammar_version IS NOT excluded.grammar_version
            OR parser_inventory.source IS NOT excluded.source
            OR parser_inventory.metadata_json IS NOT excluded.metadata_json",
    )?;
    stmt.execute(params![
        row.language,
        row.parser_package,
        row.parser_version,
        row.grammar_version,
        row.source,
        metadata_json,
    ])
}

fn upsert_language_capability(
    tx: &Transaction<'_>,
    row: &ArtifactLanguageCapabilityRow,
) -> rusqlite::Result<usize> {
    let extensions_json = json_string(&row.extensions)?;
    let kind_coverage_json = json_string(&row.kind_coverage)?;
    let mut stmt = tx.prepare_cached(
        "INSERT INTO language_capabilities
         (language, parser_package, extensions_json, dependency_status,
          target_symbols, target_relationships, target_pending_relationships,
          target_identifiers, target_types, actual_symbols, actual_relationships,
          actual_pending_relationships, actual_identifiers, actual_types,
          kind_coverage_json)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15)
         ON CONFLICT(language) DO UPDATE SET
           parser_package = excluded.parser_package,
           extensions_json = excluded.extensions_json,
           dependency_status = excluded.dependency_status,
           target_symbols = excluded.target_symbols,
           target_relationships = excluded.target_relationships,
           target_pending_relationships = excluded.target_pending_relationships,
           target_identifiers = excluded.target_identifiers,
           target_types = excluded.target_types,
           actual_symbols = excluded.actual_symbols,
           actual_relationships = excluded.actual_relationships,
           actual_pending_relationships = excluded.actual_pending_relationships,
           actual_identifiers = excluded.actual_identifiers,
           actual_types = excluded.actual_types,
           kind_coverage_json = excluded.kind_coverage_json
         WHERE language_capabilities.parser_package IS NOT excluded.parser_package
            OR language_capabilities.extensions_json IS NOT excluded.extensions_json
            OR language_capabilities.dependency_status IS NOT excluded.dependency_status
            OR language_capabilities.target_symbols IS NOT excluded.target_symbols
            OR language_capabilities.target_relationships IS NOT excluded.target_relationships
            OR language_capabilities.target_pending_relationships IS NOT excluded.target_pending_relationships
            OR language_capabilities.target_identifiers IS NOT excluded.target_identifiers
            OR language_capabilities.target_types IS NOT excluded.target_types
            OR language_capabilities.actual_symbols IS NOT excluded.actual_symbols
            OR language_capabilities.actual_relationships IS NOT excluded.actual_relationships
            OR language_capabilities.actual_pending_relationships IS NOT excluded.actual_pending_relationships
            OR language_capabilities.actual_identifiers IS NOT excluded.actual_identifiers
            OR language_capabilities.actual_types IS NOT excluded.actual_types
            OR language_capabilities.kind_coverage_json IS NOT excluded.kind_coverage_json",
    )?;
    stmt.execute(params![
        row.language,
        row.parser_package,
        extensions_json,
        row.dependency_status,
        bool_int(row.target_capabilities.symbols),
        bool_int(row.target_capabilities.relationships),
        bool_int(row.target_capabilities.pending_relationships),
        bool_int(row.target_capabilities.identifiers),
        bool_int(row.target_capabilities.types),
        bool_int(row.actual_capabilities.symbols),
        bool_int(row.actual_capabilities.relationships),
        bool_int(row.actual_capabilities.pending_relationships),
        bool_int(row.actual_capabilities.identifiers),
        bool_int(row.actual_capabilities.types),
        kind_coverage_json,
    ])
}

fn upsert_language_capability_fixture(
    tx: &Transaction<'_>,
    language: &str,
    fixture: &ArtifactLanguageCapabilityFixtureRow,
) -> rusqlite::Result<usize> {
    let mut stmt = tx.prepare_cached(
        "INSERT INTO language_capability_fixtures
         (language, fixture_name, source_path, expected_path)
         VALUES (?1, ?2, ?3, ?4)
         ON CONFLICT(language, fixture_name) DO UPDATE SET
           source_path = excluded.source_path,
           expected_path = excluded.expected_path
         WHERE language_capability_fixtures.source_path IS NOT excluded.source_path
            OR language_capability_fixtures.expected_path IS NOT excluded.expected_path",
    )?;
    stmt.execute(params![
        language,
        fixture.fixture_name,
        fixture.source_path,
        fixture.expected_path,
    ])
}

fn upsert_language_capability_gap(
    tx: &Transaction<'_>,
    language: &str,
    gap: &ArtifactLanguageCapabilityGapRow,
) -> rusqlite::Result<usize> {
    let evidence_json = json_string(&gap.evidence)?;
    let mut stmt = tx.prepare_cached(
        "INSERT INTO language_capability_gaps
         (gap_id, language, capability, status, reason, required_closure, evidence_json)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
         ON CONFLICT(gap_id) DO UPDATE SET
           language = excluded.language,
           capability = excluded.capability,
           status = excluded.status,
           reason = excluded.reason,
           required_closure = excluded.required_closure,
           evidence_json = excluded.evidence_json
         WHERE language_capability_gaps.language IS NOT excluded.language
            OR language_capability_gaps.capability IS NOT excluded.capability
            OR language_capability_gaps.status IS NOT excluded.status
            OR language_capability_gaps.reason IS NOT excluded.reason
            OR language_capability_gaps.required_closure IS NOT excluded.required_closure
            OR language_capability_gaps.evidence_json IS NOT excluded.evidence_json",
    )?;
    stmt.execute(params![
        gap.gap_id,
        language,
        gap.capability,
        gap.status.as_str(),
        gap.reason,
        gap.required_closure,
        evidence_json,
    ])
}

fn bool_int(value: bool) -> i64 {
    if value { 1 } else { 0 }
}

fn json_string<T: serde::Serialize + ?Sized>(value: &T) -> rusqlite::Result<String> {
    serde_json::to_string(value)
        .map_err(|source| rusqlite::Error::ToSqlConversionFailure(Box::new(source)))
}
