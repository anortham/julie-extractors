WITH edits AS (
    SELECT file_id, COUNT(*) AS file_updates
    FROM revision_file_changes
    WHERE change_kind = 'updated'
    GROUP BY file_id
)
SELECT s.path, s.start_line, s.name, m.decision_count, m.max_nesting_depth,
       m.covered_lines, COALESCE(e.file_updates, 0) AS file_updates
FROM complexity_metrics AS m
JOIN symbols AS s ON s.symbol_id = m.symbol_id
LEFT JOIN edits AS e ON e.file_id = s.file_id
WHERE m.scope = 'symbol'
  AND s.kind IN ('function', 'method')
  AND s.is_test = 0
ORDER BY file_updates DESC, m.decision_count DESC, m.covered_lines DESC,
         s.path, s.start_line, s.name
LIMIT 25;
