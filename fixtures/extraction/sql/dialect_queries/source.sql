-- Query forms of T-SQL and PostgreSQL.
CREATE VIEW dbo.LatestReading AS
SELECT
  r.SensorId,
  LAST_VALUE(r.Reading) IGNORE NULLS OVER (PARTITION BY r.SensorId ORDER BY r.TakenAt) AS LastReading
FROM dbo.Readings AS r;
GO

CREATE PROCEDURE dbo.ReadHistory @Moment datetime2 AS
BEGIN
  DECLARE @Total int
  SELECT @Total = COUNT(*)
  FROM dbo.Sensors FOR SYSTEM_TIME AS OF @Moment AS s
  WHERE s.Active = 1
  SELECT p.SensorId
  FROM dbo.Readings AS p TABLESAMPLE (10 PERCENT)
END
GO

CREATE VIEW all_accounts AS TABLE accounts;

CREATE VIEW weekdays AS
WITH RECURSIVE days(n) AS (
  VALUES (1)
  UNION ALL
  SELECT n + 1 FROM days WHERE n < 7
)
SELECT n FROM days;

CREATE MATERIALIZED VIEW revenue AS
SELECT o.customer_id, sum(o.total) AS revenue
FROM orders AS o
GROUP BY o.customer_id
WITH NO DATA;

CREATE FUNCTION open_orders(p_customer int) RETURNS bigint
LANGUAGE plpgsql AS $$
DECLARE
  v_count bigint;
BEGIN
  v_count := count(*) FROM orders o WHERE o.customer_id = p_customer;
  IF v_count ISNULL THEN
    RETURN max(i.quantity) FROM items i;
  END IF;
  RETURN v_count;
END;
$$;

CREATE FUNCTION close_orders() RETURNS SETOF bigint
LANGUAGE plpgsql AS $$
DECLARE
  v_open bigint;
BEGIN
  SELECT count(*) FROM orders o WHERE o.closed_at IS NULL INTO v_open;
  RETURN QUERY UPDATE orders SET tags[1] = 'closed' RETURNING id;
END;
$$;

CREATE VIEW labels AS
(SELECT l.name FROM labels_old l) UNION TABLE labels_new ORDER BY name;
GO

CREATE TABLE dbo.Documents (
  Id int NOT NULL INDEX ix_id NONCLUSTERED,
  Body xml(CONTENT dbo.BodySchema) NULL,
  Views int NOT NULL,
  INDEX cci CLUSTERED COLUMNSTORE
)
GO

CREATE PROCEDURE dbo.CountViews @Id int AS
BEGIN
  UPDATE dbo.Documents SET Views += 1 WHERE Id = @Id
  SELECT CAST(d.Body AS xml).value('(/title)[1]', 'nvarchar(80)') AS Title
  FROM dbo.Documents AS d
  WHERE d.Id = @Id
END
GO
