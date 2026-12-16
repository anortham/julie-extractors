WITH candidates AS (
    SELECT language, body_hash, path, start_line, name,
           body_end_line - body_start_line + 1 AS body_lines
    FROM symbols
    WHERE kind IN ('function', 'method')
      AND is_test = 0
      AND body_hash IS NOT NULL
      AND body_end_line - body_start_line + 1 >= 15
),
matches AS (
    SELECT language, body_hash, COUNT(*) AS copies, MIN(body_lines) AS shortest
    FROM candidates
    GROUP BY language, body_hash
    HAVING COUNT(DISTINCT path) > 1
)
SELECT m.copies, c.language, c.path, c.start_line, c.name, c.body_lines, c.body_hash
FROM matches AS m
JOIN candidates AS c USING (language, body_hash)
ORDER BY (m.copies - 1) * m.shortest DESC, c.language, c.body_hash, c.path, c.start_line;
