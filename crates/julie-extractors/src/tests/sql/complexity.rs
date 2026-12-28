use std::path::Path;

fn extract(file_path: &str, source: &str) -> crate::ExtractionResults {
    crate::pipeline::extract_canonical(file_path, source, Path::new("/repo"))
        .expect("canonical SQL extraction should succeed")
}

const FIXTURE_SOURCE: &str =
    include_str!("../../../../../fixtures/extraction/sql/basic/source.sql");

#[test]
fn sql_complexity_metrics_emit_file_and_symbol_scopes() {
    // Hand-tallied expectations for fixtures/extraction/sql/basic/source.sql:
    //   decisions (5): 1 join, 4 WHERE predicates (view, CTE, UPDATE, trigger body)
    //   loops (0): no WHILE nodes in fixture
    //   max nesting depth (2): outer SELECT + CTE SELECT containers
    let results = extract("fixtures/extraction/sql/basic/source.sql", FIXTURE_SOURCE);

    let file_metric = results
        .complexity_metrics
        .iter()
        .find(|metric| metric.scope == "file")
        .expect("expected file complexity metric");
    assert_eq!(file_metric.algorithm_id, "julie-sql-complexity-v1");
    assert_eq!(file_metric.language, "sql");
    assert_eq!(file_metric.symbol_id, None);
    assert_eq!(file_metric.decision_count, 5);
    assert_eq!(file_metric.loop_count, 0);
    assert_eq!(file_metric.max_nesting_depth, 2);
    assert_eq!(file_metric.parameter_count, None);

    let trigger = results
        .symbols
        .iter()
        .find(|symbol| symbol.name == "refresh_active_workers")
        .expect("expected trigger symbol");
    let trigger_metric = results
        .complexity_metrics
        .iter()
        .find(|metric| metric.scope == "symbol" && metric.symbol_id.as_deref() == Some(&trigger.id))
        .expect("expected trigger symbol complexity metric");
    assert_eq!(trigger_metric.algorithm_id, "julie-sql-complexity-v1");
    let trigger_body = trigger
        .body_span
        .expect("trigger should expose a callable body span for complexity analysis");
    assert_eq!(
        trigger_metric.start_byte, trigger_body.start_byte,
        "symbol complexity should analyze the callable body span"
    );
    assert!(
        trigger_metric.end_byte >= trigger_body.end_byte,
        "metric span should cover the trigger body: body_end={} metric_end={}",
        trigger_body.end_byte,
        trigger_metric.end_byte
    );
    assert!(
        trigger_metric.decision_count > 0,
        "trigger INSERT ... SELECT ... WHERE should emit predicate complexity: {trigger_metric:?}"
    );
    assert_eq!(trigger_metric.loop_count, 0);
}

#[test]
fn sql_callable_symbol_complexity_uses_body_span_with_predicate_evidence() {
    let source = r#"
CREATE FUNCTION count_active_workers()
RETURNS INTEGER
BEGIN
    DECLARE v_count INTEGER;
    SELECT COUNT(*) INTO v_count
    FROM workers
    WHERE id > 0;
    RETURN v_count;
END;
"#;

    let results = extract("count_active_workers.sql", source);
    let function = results
        .symbols
        .iter()
        .find(|symbol| symbol.name == "count_active_workers")
        .expect("expected function symbol");
    let function_metric = results
        .complexity_metrics
        .iter()
        .find(|metric| {
            metric.scope == "symbol" && metric.symbol_id.as_deref() == Some(&function.id)
        })
        .expect("expected function symbol complexity metric");

    let body = function.body_span.expect("function body span");
    assert!(source[body.start_byte as usize..body.end_byte as usize].ends_with("END"));
    assert_eq!(
        (function_metric.start_byte, function_metric.end_byte),
        (body.start_byte, body.end_byte),
        "metric span should cover the whole BEGIN ... END body"
    );
    assert!(
        function_metric.decision_count > 0,
        "function body should include WHERE complexity: function={function:?}, metric={function_metric:?}"
    );
    assert_eq!(function_metric.max_nesting_depth, 1);
}

#[test]
fn adjacent_routines_keep_separate_parameters_and_decisions() {
    let source = "CREATE PROCEDURE dbo.a @x int AS BEGIN SELECT 1; END;\r\nGO\r\n\
                  CREATE PROCEDURE dbo.b @x int, @y int AS BEGIN SELECT 2 WHERE @x = @y; END;\r\nGO";
    let results = extract("adjacent.sql", source);
    assert!(results.parse_diagnostics.is_empty());
    for (name, parameters, decisions) in [("a", 1, 0), ("b", 2, 1)] {
        let symbol = results.symbols.iter().find(|s| s.name == name).unwrap();
        let metric = results
            .complexity_metrics
            .iter()
            .find(|m| m.symbol_id.as_ref() == Some(&symbol.id))
            .unwrap();
        assert_eq!(metric.parameter_count, Some(parameters));
        assert_eq!(metric.decision_count, decisions);
    }
}
