use std::path::Path;

fn diagnostics(source: &str) -> Vec<crate::base::ParseDiagnostic> {
    crate::pipeline::extract_canonical("script.sql", source, Path::new("/repo"))
        .expect("canonical SQL extraction should succeed")
        .parse_diagnostics
}

fn assert_clean(source: &str) {
    let found = diagnostics(source);
    assert!(found.is_empty(), "{source}\n{found:?}");
}

#[test]
fn tsql_scripts_without_semicolons_parse_cleanly() {
    for source in [
        r"USE Alpha;
GO
USE [Beta]
GO
",
        r"USE [A]
SELECT 1;",
        r"SELECT 1
SELECT a FROM t
UPDATE t SET a = 1
GO
PRINT 'x'
GO
DELETE FROM t WHERE a = 1
INSERT INTO t (a) VALUES (1)
GO",
        r"SET ANSI_NULLS ON
GO
SET QUOTED_IDENTIFIER ON
GO
CREATE TABLE [dbo].[T]([Id] [int] IDENTITY(1,1) NOT NULL, [N] [varchar](32) NULL, [D] [decimal](18, 2) NOT NULL, [M] [nvarchar](max) NULL, CONSTRAINT [PK_T] PRIMARY KEY CLUSTERED 
(
	[Id] ASC
)WITH (PAD_INDEX = OFF, STATISTICS_NORECOMPUTE = OFF, IGNORE_DUP_KEY = OFF, ALLOW_ROW_LOCKS = ON, ALLOW_PAGE_LOCKS = ON, FILLFACTOR = 80) ON [PRIMARY]
) ON [PRIMARY] TEXTIMAGE_ON [PRIMARY]
GO
",
        r"CREATE TABLE a.b ([N] [varchar](32) NULL) ON [PRIMARY]
GO",
        r"ALTER TABLE [dbo].[T] ADD  CONSTRAINT [DF_T]  DEFAULT (getdate()) FOR [D]
GO
ALTER TABLE [dbo].[T] ADD DEFAULT ((0)) FOR [D]
GO",
        r"ALTER TABLE [dbo].[T]  WITH CHECK ADD  CONSTRAINT [FK_T] FOREIGN KEY([A])
REFERENCES [dbo].[U] ([Id])
ON DELETE CASCADE
GO
ALTER TABLE [dbo].[T] CHECK CONSTRAINT [FK_T]
GO",
        r"CREATE TABLE #a (x int NOT NULL PRIMARY KEY);
INSERT INTO #a (x) VALUES (1);
SELECT a.x FROM #a a JOIN ##b b ON a.x = b.x;
DROP TABLE #a;
DROP TABLE IF EXISTS #a;",
        r"SELECT a, b INTO #c FROM t WHERE a = 1;",
        r"DECLARE @t TABLE (a nvarchar(50) NOT NULL PRIMARY KEY, b int);
INSERT @t VALUES (1);
SELECT * FROM @t x;",
        r"DECLARE @a int, @b nvarchar(10) = N'x', @c bit;
DECLARE @a int
DECLARE @b int
SET @a = 1
GO",
        r"DECLARE c CURSOR LOCAL FAST_FORWARD FOR SELECT a FROM t;
OPEN c;
FETCH NEXT FROM c INTO @a, @b;
WHILE @@FETCH_STATUS = 0
BEGIN
 PRINT @a;
 FETCH NEXT FROM c INTO @a, @b;
END
CLOSE c;
DEALLOCATE c;",
        r"SELECT @x += N'a' + QUOTENAME(t.name) FROM sys.tables t;",
        r"SELECT @a = 1, @b = x FROM t;",
        r"IF @a = 1 SELECT 1; ELSE SELECT 2;",
        r"IF @a = 1
BEGIN
 SELECT 1;
END
ELSE
BEGIN
 SELECT 2;
END;",
        r"IF @a = 1
 SELECT 1
ELSE IF @a = 2
BEGIN
 SELECT 2
END
ELSE
 PRINT 'x'
GO",
        r"IF EXISTS (SELECT 1 FROM t)
BEGIN
 IF NOT EXISTS (SELECT 1 FROM u)
 BEGIN
  INSERT INTO t (a) SELECT 1;
 END
 ELSE
 BEGIN
  UPDATE c SET a = o.a, b = o.b FROM dbo.t c JOIN dbo.t o ON o.id = 1 WHERE c.id = 2;
 END;
END;",
        r"IF @a > 0 UPDATE t SET a = 1 WHERE b = 2 ELSE DELETE FROM t WHERE a = 1",
        r"SELECT CASE WHEN a = 1 THEN 2 ELSE -a END, -b, - (c + 1), +d, 1 - -1, a -1, -1.5, a - b FROM t;",
        r"IF CASE WHEN @a = 1 THEN 1 ELSE 0 END = 1 SELECT 1; ELSE SELECT 2;",
        r"WHILE @y <= 2050
BEGIN
 IF NOT EXISTS (SELECT 1 FROM t WHERE n = CONCAT('a', @y))
  INSERT INTO t (n) VALUES (CONCAT('a', @y));
 SET @y = @y + 1;
END
GO",
        r"WHILE 1 = 1
BEGIN
 DELETE TOP (100) FROM t WHERE a < @b;
 IF @@ROWCOUNT = 0 BREAK;
 CONTINUE;
END",
        r"WHILE @a > 0 BEGIN DECLARE @c int = 1; SET @a -= 1; END;",
        r"INSERT INTO t (a) OUTPUT INSERTED.a, INSERTED.b INTO @o (a, b) VALUES (1);",
        r"UPDATE TOP (@n) dbo.t WITH (READPAST, UPDLOCK, ROWLOCK)
 SET a = 1, b = @t
 OUTPUT INSERTED.a, DELETED.b INTO @o
 WHERE s = 0 AND (l IS NULL OR l < SYSUTCDATETIME());",
        r"UPDATE dbo.t SET n = n + 1
 OUTPUT INSERTED.n - 1 AS Allocated INTO @o
 WHERE a = @b;",
        r"UPDATE x SET x.n = 1 OUTPUT INSERTED.n FROM dbo.t AS x WITH (UPDLOCK) JOIN u ON u.a = x.a WHERE u.b = 1;",
        r"DELETE FROM dbo.t OUTPUT DELETED.a INTO @o WHERE b = 1;
DELETE t OUTPUT DELETED.* WHERE a = 1;",
        r"DELETE rc
FROM dbo.R rc
WHERE rc.a IN (1) AND (EXISTS (SELECT 1 FROM #b b WHERE b.r = rc.r));
DELETE a FROM t a JOIN u ON u.a = a.a WHERE u.b = 1;
DELETE dbo.t WHERE a = 1;
DELETE t;
DELETE FROM a FROM t a INNER JOIN u ON u.x = a.x;",
        r"DELETE TOP (10) FROM t WHERE a = 1;
DELETE TOP (10) t WHERE a = 1;",
        r"SELECT 1 FROM dbo.t WITH (UPDLOCK, HOLDLOCK) WHERE n = @n;
SELECT a FROM t AS x WITH (NOLOCK) JOIN u y WITH (NOLOCK, INDEX(ix)) ON x.a = y.a;
SELECT a FROM t (NOLOCK) WHERE b = 1;",
        r"INSERT INTO t WITH (TABLOCK) (a) SELECT 1;
MERGE dbo.t WITH (HOLDLOCK) AS x USING (SELECT 1 AS a) AS s ON x.a = s.a WHEN MATCHED THEN UPDATE SET x.a = s.a WHEN NOT MATCHED THEN INSERT (a) VALUES (s.a);",
        r"SELECT a FROM t WHERE b = 1 OPTION (RECOMPILE);
SELECT a FROM t ORDER BY a OPTION (MAXDOP 1, RECOMPILE);",
        r"ALTER TABLE [dbo].[D]
 ALTER COLUMN [F] nvarchar(20) NULL;
ALTER TABLE events 
ALTER COLUMN is_recurring BIT NOT NULL;
ALTER TABLE t ALTER COLUMN a nvarchar(max) COLLATE Latin1_General_CI_AS NOT NULL;
ALTER TABLE t ALTER COLUMN a [varchar](20);",
        r#"CREATE TABLE t (a nvarchar(5) COLLATE Latin1_General_BIN2 NOT NULL, b text COLLATE "C" DEFAULT 'x');"#,
        r"BEGIN TRANSACTION
GO
ALTER TABLE t ADD a int
GO
UPDATE t SET a = 1
GO
COMMIT TRANSACTION
GO",
        r"BEGIN TRANSACTION;
DECLARE @a int = 1;
UPDATE t SET a = 1;
IF @a = 1
 COMMIT TRANSACTION;
ELSE
 ROLLBACK TRANSACTION;
PRINT 'x';",
        r"EXEC sp_rename 'dbo.a.b', 'c', 'COLUMN'
GO
EXEC dbo.p @a = 1, @b = @c OUTPUT;
EXEC @r = dbo.p @a, 'x';
EXEC sys.sp_executesql @sql, N'@a int OUTPUT', @a = @b OUTPUT;",
        r"EXEC dbo.p
GO
EXEC p;
EXEC p DEFAULT;",
        r"CREATE TRIGGER dbo.trg ON dbo.O AFTER INSERT, UPDATE AS
BEGIN
 SET NOCOUNT ON;
 INSERT INTO a (b) SELECT i.b FROM inserted i;
END
GO
CREATE OR ALTER TRIGGER dbo.trg2 ON dbo.O FOR DELETE AS BEGIN SELECT 1; END;",
        r"CREATE TRIGGER [dbo].[x] ON [dbo].[v] INSTEAD OF UPDATE NOT FOR REPLICATION AS UPDATE t SET a = 1;",
        r"CREATE TRIGGER IF NOT EXISTS r AFTER UPDATE OF a, b ON t FOR EACH ROW WHEN NEW.id > 0 BEGIN UPDATE t SET a = 1 WHERE id = NEW.id; DELETE FROM u WHERE id = OLD.id; END;",
        r"CREATE PROC dbo.p AS SELECT 1;
GO
CREATE PROCEDURE dbo.p2 @a int, @b int OUTPUT, @c nvarchar(5) = NULL AS
SET NOCOUNT ON
SELECT @a
GO
ALTER PROC dbo.p AS SELECT 2
GO",
        r"CREATE OR ALTER PROCEDURE [dbo].[p]
 @a int = 1,
 @b datetime2(7) OUTPUT
WITH EXECUTE AS OWNER, RECOMPILE
AS
BEGIN
 SET NOCOUNT ON
 IF @a = 1
 BEGIN
  RETURN 1
 END
 ELSE
  SET @b = 1
 BEGIN TRAN
 BEGIN
  SELECT 1
 END
 COMMIT TRAN
 RETURN 0
END
GO",
        r"BEGIN TRY
 BEGIN TRAN
 IF @a = 1 SELECT 1 ELSE SELECT 2
 BEGIN
  SELECT 3
 END
 COMMIT TRAN
END TRY
BEGIN CATCH
 IF @@TRANCOUNT > 0 ROLLBACK TRAN
 DECLARE @m nvarchar(10) = ERROR_MESSAGE()
 RAISERROR(@m, 16, 1)
 ;THROW
END CATCH
GO",
        r"RAISERROR('x %s', 16, 1, @a) WITH NOWAIT;
IF @a = 1 BEGIN RAISERROR('m', 16, 1); RETURN; END;",
        r"THROW 50011, @msg, 1;
THROW @n, @msg, @s;",
        r"SELECT a.x, b.y FROM t a CROSS APPLY dbo.f(a.x) b OUTER APPLY (SELECT TOP (1) y FROM u WHERE u.x = a.x ORDER BY y DESC) c;",
        r"SELECT a FROM t ORDER BY a OFFSET @o ROWS FETCH NEXT @n ROWS ONLY;
SELECT a FROM t ORDER BY a OFFSET 5 ROWS;
SELECT a FROM t ORDER BY a LIMIT 5 OFFSET 2;",
        r"SELECT a FROM t FOR JSON PATH, WITHOUT_ARRAY_WRAPPER;
SELECT a FROM t WHERE b = 1 FOR XML PATH(''), TYPE;",
        r"SELECT STUFF((SELECT ',' + a FROM t FOR XML PATH('')), 1, 1, '') AS x;",
        r"SELECT * FROM (SELECT a, b, c FROM t) s PIVOT (SUM(c) FOR b IN ([x], [y])) p;",
        r"SELECT IDENTITY(int, 1, 1) AS id, @@IDENTITY, SCOPE_IDENTITY(), $1 FROM t;",
        r"CREATE NONCLUSTERED INDEX [ix] ON [dbo].[t] ([a] ASC, [b] DESC) INCLUDE ([c]) WHERE ([a] IS NOT NULL) WITH (PAD_INDEX = OFF, ONLINE = ON) ON [PRIMARY]
GO",
        r"DROP INDEX [ix] ON [dbo].[t];
DROP INDEX IF EXISTS ix ON dbo.t;
DROP PROCEDURE IF EXISTS dbo.p;
DROP PROC dbo.p;
DROP TRIGGER dbo.x;",
        r"EXEC sys.sp_addextendedproperty @name=N'MS_Description', @value=N'x' , @level0type=N'SCHEMA',@level0name=N'dbo'
GO",
        r"ALTER DATABASE [x] SET READ_COMMITTED_SNAPSHOT ON WITH ROLLBACK IMMEDIATE;
CREATE DATABASE x;",
        r"CREATE TABLE [dbo].[E] ([Id] [uniqueidentifier] NOT NULL DEFAULT (NEWID()), [D] [datetimeoffset](7) NOT NULL DEFAULT (SYSDATETIMEOFFSET()), [B] [bit] NOT NULL DEFAULT ((0)), [X] AS ([A]+[B]) PERSISTED);",
        r"CREATE TYPE dbo.T AS TABLE (a int NOT NULL, b nvarchar(5));
CREATE TYPE [dbo].[S] FROM [nvarchar](50) NOT NULL;",
        r"WAITFOR DELAY '00:00:01';",
        r"GOTO done;
done:
SELECT 1;",
        r"SELECT a FROM [srv].[db].[dbo].[t];",
        r"CREATE VIEW [dbo].[v] AS SELECT a FROM t
GO
CREATE OR ALTER VIEW dbo.v WITH SCHEMABINDING AS SELECT a FROM dbo.t;
ALTER VIEW dbo.v AS SELECT 1 AS a;",
        r"CREATE FUNCTION dbo.f (@a int) RETURNS int AS BEGIN DECLARE @r int; IF @a = 1 SET @r = 1 ELSE SET @r = 2; RETURN @r; END
GO
CREATE FUNCTION dbo.g (@a int) RETURNS @t TABLE (a int) AS BEGIN INSERT INTO @t SELECT 1; RETURN; END
GO
CREATE FUNCTION dbo.h(@a int) RETURNS TABLE AS RETURN (SELECT 1 AS a);",
        r"SELECT 1
GO 5
SELECT 2",
        r"PRINT 'a' + CAST(@x AS VARCHAR(10)) + ' b'
PRINT ''
GO",
        r"IF OBJECT_ID('tempdb..#t') IS NOT NULL DROP TABLE #t
IF OBJECT_ID(N'dbo.t', N'U') IS NOT NULL
 DROP TABLE dbo.t;
GO",
        r"SELECT Total = SUM(a), [x y] = b FROM t;",
        r"SELECT CONVERT(varchar(10), a, 120), TRY_CAST(a AS int), IIF(a = 1, 2, 3), CAST(a AS nvarchar(max)) FROM t;",
        r"SELECT STRING_AGG(a, ',') WITHIN GROUP (ORDER BY a) FROM t;",
        r"SELECT 1 UNION ALL SELECT 2
SELECT 3
GO",
        r";WITH c AS (SELECT 1 AS a) SELECT * FROM c;
WITH d AS (SELECT 1 AS a) DELETE FROM d;
WITH e AS (SELECT a, ROW_NUMBER() OVER (PARTITION BY a ORDER BY b) AS rn FROM t) DELETE e WHERE rn > 1;",
        r"SELECT * FROM t r CROSS JOIN (VALUES ('a'), ('b')) c(x);",
        r"BEGIN
 DECLARE @a int
 SET @a = 1
 BEGIN
  SELECT 1
 END
END
GO",
        r"TRUNCATE TABLE dbo.t
GO",
        r"SELECT a FROM t WHERE a NOT LIKE 'x%' ESCAPE '\' AND b LIKE 'y';",
        r"SELECT * FROM t USE INDEX (i) WHERE a = 1;
USE db;
DELETE t1, t2 FROM t1 INNER JOIN t2 ON t1.a = t2.a;",
        r"SELECT a AS go FROM t;
SELECT x.output, x.[use], x.query FROM t x;
CREATE TABLE t (output int, query text, break int, fail int, cursor int, fetch int, hint int, proc int);",
        r"SELECT 1
OPEN c
FETCH FROM c INTO @a
WHILE @@FETCH_STATUS = 0
BEGIN
 FETCH NEXT FROM c INTO @a
END
CLOSE c
DEALLOCATE c
SELECT a FROM t ORDER BY a OFFSET 0 ROWS
FETCH NEXT 5 ROWS ONLY
GO",
        r"ALTER TABLE a.b DROP CONSTRAINT [x], [y];
ALTER TABLE a DROP CONSTRAINT x, DROP COLUMN y;",
        r"SELECT a print, b open, c close FROM t break WHERE d = 1;
SELECT t.use, use.a FROM t;
SELECT a go FROM t go;
SELECT call, lock, do, mode, get, exit, loop, type, current, exception FROM t;",
        r"SELECT 1 -- a
/* b */ -- c
SELECT 2 /* SELECT */
-- END
IF 1 = 1 -- x
 SELECT 3 -- y
 -- z
ELSE /* e */ SELECT 4; -- t
SELECT a - b, c / d FROM t",
        r"CREATE PROCEDURE p AS
BEGIN
 SELECT 1
END
SELECT 2
GO
CREATE PROC q AS
IF 1 = 1
 SELECT 1
ELSE
 SELECT 2
DECLARE @x int = 1
BEGIN
 SELECT 3
END
GO
SELECT 4",
    ] {
        assert_clean(source);
    }
}

#[test]
fn postgresql_routines_parse_cleanly() {
    for source in [
        r"SELECT * FROM tempdb..#x;
SELECT * FROM db..t;",
        r"INSERT INTO t (id) VALUES (1) ON CONFLICT (id) DO UPDATE SET a = EXCLUDED.a WHERE t.a <> 1;
INSERT INTO t (id) VALUES (1) ON CONFLICT DO NOTHING;
INSERT INTO t (id) VALUES (1) ON CONFLICT (a, lower(b)) WHERE a > 1 DO NOTHING;
INSERT INTO t (id) VALUES (1) ON CONFLICT ON CONSTRAINT c DO NOTHING RETURNING id;",
        r"CREATE TABLE t (a timestamptz DEFAULT now() NOT NULL, b int DEFAULT 0 NOT NULL, c text DEFAULT 'x' NOT NULL, d date DEFAULT now()::date NOT NULL, e bool DEFAULT false NOT NULL, f timestamptz DEFAULT (now() + interval '1 day') NOT NULL);",
        r"CREATE TABLE t (a int REFERENCES accounts, b int REFERENCES u ON DELETE CASCADE, c int REFERENCES u (id) NOT NULL, FOREIGN KEY (a) REFERENCES x);",
        r"CREATE TABLE t (a vector(1536), b geometry(Point, 4326), c numeric(10, 2)[]);",
        r"CREATE FUNCTION f(a int) RETURNS SETOF t AS $$ BEGIN RETURN QUERY SELECT * FROM t WHERE id = a; END; $$ LANGUAGE plpgsql;",
        r"BEGIN;
SELECT 1;
COMMIT;
BEGIN;
DELETE FROM t;
ROLLBACK;",
        r"SELECT a # b, a #>> '{x}', a #> '{y}' FROM t;",
        r"CREATE OR REPLACE FUNCTION f(a int) RETURNS int LANGUAGE plpgsql AS $$
BEGIN
IF a = 1 THEN RAISE NOTICE 'x %', a; ELSIF a = 2 THEN x := 1; ELSE NULL; END IF; RETURN a;
END;
$$;
SELECT 1;",
        r"CREATE OR REPLACE FUNCTION f(a int) RETURNS int LANGUAGE plpgsql AS $$
BEGIN
RAISE EXCEPTION 'no %' , a USING ERRCODE = '42501', HINT = 'h'; RAISE; RAISE division_by_zero; RAISE SQLSTATE '22012'; RAISE EXCEPTION USING MESSAGE = 'x';
END;
$$;
SELECT 1;",
        r"CREATE OR REPLACE FUNCTION f(a int) RETURNS int LANGUAGE plpgsql AS $$
BEGIN
FOR i IN 1..10 LOOP PERFORM g(i); END LOOP; FOR i IN REVERSE 10..1 BY 2 LOOP NULL; END LOOP; FOR i IN 1 .. array_length(a, 1) LOOP NULL; END LOOP; FOR r IN SELECT * FROM t LOOP RETURN NEXT r; END LOOP; WHILE x < 5 LOOP x := x + 1; EXIT WHEN x = 3; CONTINUE; END LOOP; LOOP EXIT; END LOOP; FOREACH v IN ARRAY arr LOOP NULL; END LOOP; <<outer>> FOR r IN EXECUTE 'SELECT 1' LOOP EXIT outer WHEN true; END LOOP outer;
END;
$$;
SELECT 1;",
        r"CREATE OR REPLACE FUNCTION f(a int) RETURNS int LANGUAGE plpgsql AS $$
DECLARE
 total int := 0;
 r RECORD;
 t accounts%ROWTYPE;
 c accounts.id%TYPE NOT NULL DEFAULT 1;
 k CONSTANT text := 'x';
 cur CURSOR FOR SELECT 1;
 s int := (SELECT 1);
BEGIN
total := total + n;
NEW.updated_at = now();
arr[1] := 2;
END;
$$;
SELECT 1;",
        r"CREATE OR REPLACE FUNCTION f(a int) RETURNS int LANGUAGE plpgsql AS $$
BEGIN
EXECUTE 'SELECT 1' INTO x; EXECUTE format('SELECT %I', a) INTO STRICT x, y USING a, b; EXECUTE ddl; EXECUTE 'x' || quote_ident(a);
END;
$$;
SELECT 1;",
        r"CREATE OR REPLACE FUNCTION f(a int) RETURNS int LANGUAGE plpgsql AS $$
BEGIN
BEGIN INSERT INTO t VALUES (1); EXCEPTION WHEN unique_violation OR foreign_key_violation THEN NULL; WHEN OTHERS THEN GET STACKED DIAGNOSTICS m = MESSAGE_TEXT; RAISE NOTICE '%', SQLERRM; END; GET DIAGNOSTICS n = ROW_COUNT;
END;
$$;
SELECT 1;",
        r"CREATE OR REPLACE FUNCTION f(a int) RETURNS int LANGUAGE plpgsql AS $$
BEGIN
SELECT a, b INTO x, y FROM t WHERE id = 1; SELECT * INTO STRICT r FROM t; INSERT INTO t (a) VALUES (1) RETURNING id INTO x; IF NOT FOUND THEN RETURN NULL; END IF; RETURN QUERY EXECUTE 'x' USING a; RETURN;
END;
$$;
SELECT 1;",
        r"CREATE OR REPLACE FUNCTION f(a int) RETURNS int LANGUAGE plpgsql AS $$
BEGIN
CASE a WHEN 1, 2 THEN NULL; ELSE NULL; END CASE; CASE WHEN a > 1 THEN x := CASE WHEN a = 1 THEN 1 ELSE 2 END; END CASE;
END;
$$;
SELECT 1;",
        r"CREATE FUNCTION f() RETURNS trigger AS $$ BEGIN NEW.a := 1; IF TG_OP = 'INSERT' THEN RETURN NEW; END IF; RETURN OLD; END $$ LANGUAGE plpgsql SECURITY DEFINER SET search_path = public;
CREATE TRIGGER t BEFORE INSERT ON x FOR EACH ROW EXECUTE FUNCTION f();",
        r"CREATE FUNCTION f() RETURNS int LANGUAGE sql SET search_path TO 'public' AS $$ SELECT 1 $$;
CREATE FUNCTION g() RETURNS int LANGUAGE sql AS $$ SELECT 1; SELECT 2; $$;",
        r"DO $$ BEGIN IF NOT EXISTS (SELECT 1 FROM pg_type WHERE typname = 'x') THEN CREATE TYPE x AS ENUM ('a', 'b'); END IF; END $$;
DO $do$ DECLARE r record; BEGIN FOR r IN (SELECT a FROM t) LOOP EXECUTE 'x'; END LOOP; END $do$ LANGUAGE plpgsql;",
        r"CREATE FUNCTION f(a int) RETURNS int AS $$
if a > 1:
  return $1
return a
$$ LANGUAGE plpython3u;
CREATE FUNCTION j() RETURNS int LANGUAGE plv8 AS $js$ return `${a}` + '$$'; $js$;
SELECT 1;",
        r"DO $a$ BEGIN CREATE FUNCTION f() RETURNS int AS $$ BEGIN RETURN 1; END; $$ LANGUAGE plpgsql; EXECUTE $q$ SELECT 1 $q$; END $a$;",
        r"CREATE TABLE t (a timestamptz DEFAULT now() + interval '30 days');
SELECT 1 UNION SELECT 2 ORDER BY 1 LIMIT 1;
SELECT generate_series(1, 5) LIMIT 2;",
        r"CALL dbo.p(1, 'x');
LOCK TABLE a IN EXCLUSIVE MODE;
LOCK a IN ACCESS EXCLUSIVE MODE;",
    ] {
        assert_clean(source);
    }
}

#[test]
fn sqlite_statements_parse_cleanly() {
    for source in [
        r"CREATE TABLE u (id INTEGER PRIMARY KEY AUTOINCREMENT, n TEXT UNIQUE NOT NULL, FOREIGN KEY (n) REFERENCES v (id));",
        r"INSERT OR IGNORE INTO t VALUES (1);
INSERT OR REPLACE INTO t (a) VALUES (1);
INSERT OR ABORT INTO t (a) VALUES (1);
UPDATE OR IGNORE t SET a = 1;",
        r"CREATE INDEX main.i ON t(a);
CREATE UNIQUE INDEX IF NOT EXISTS main.i ON t(a, b) WHERE c = 1;",
        r"CREATE TABLE t (a TEXT PRIMARY KEY, b REAL) WITHOUT ROWID;
CREATE TABLE t2 (a INTEGER) STRICT;
PRAGMA foreign_keys = ON;
PRAGMA user_version;",
        r"CREATE VIRTUAL TABLE f USING fts5(a, b, tokenize='porter');
ATTACH DATABASE 'x' AS y;",
    ] {
        assert_clean(source);
    }
}

#[test]
fn module_scripts_and_routine_bodies_parse_cleanly() {
    for source in [
        r"CREATE FUNCTION f() RETURNS int LANGUAGE plpython3u AS $$return '$'$$;
SELECT 1;",
        r"CREATE FUNCTION f() RETURNS text LANGUAGE plpython3u AS $$return '^a$'$$;
SELECT 1;",
        r#"CREATE FUNCTION f() RETURNS int LANGUAGE plpython3u AS $$return "US$"$$;
SELECT 1;"#,
        r"CREATE FUNCTION f() RETURNS int LANGUAGE plperl AS $$return $_[0]$$;
SELECT 1;",
        r"SELECT $$^a$b$$, 2;",
        r"SELECT a setå FROM t;
SELECT id, namn endå FROM t;
SELECT a ifå, b FROM t;
SELECT a FROM t endå WHERE endå.x = 1;",
        r"SELECT 1
USE Élèves
GO
SELECT 2",
        r"USE [x]
EXEC p
USE Övrigt",
        r"SELECT 1
slutå:
SELECT 2",
        r"CREATE FUNCTION f() RETURNS setof int LANGUAGE sql AS $$ (SELECT a FROM t1) UNION (SELECT b FROM t2) $$;",
        r"CREATE FUNCTION f() RETURNS setof int AS $$ (SELECT a FROM t1) UNION (SELECT b FROM t2) $$ LANGUAGE sql;",
        r"CREATE FUNCTION f() RETURNS void LANGUAGE sql AS $$ COMMENT ON TABLE t IS 'x'; $$;",
        r"CREATE FUNCTION f() RETURNS void LANGUAGE sql AS $$ SET search_path = a; $$;",
        r"CREATE FUNCTION f() RETURNS void LANGUAGE sql AS $$ VACUUM t; $$;",
        r"CREATE FUNCTION f() RETURNS int LANGUAGE plpgsql AS $$
<<outer>>
DECLARE x int;
BEGIN
 RETURN 1;
END outer;
$$;",
        r"DO $$
<<outer>>
DECLARE x int;
BEGIN
 PERFORM 1;
END outer
$$;",
        r"CREATE FUNCTION f() RETURNS int LANGUAGE plpython3u AS $$
with plpy.subtransaction():
    plpy.execute('x')
return 1
$$;
SELECT 1;",
        r"CREATE FUNCTION f() RETURNS int LANGUAGE plperl AS $$ delete $h{a}; return 1; $$;",
        r#"CREATE FUNCTION f() RETURNS int AS $$
with plpy.subtransaction():
    plpy.execute("x")
$$ LANGUAGE plpython3u;
SELECT 2;"#,
        r"DO LANGUAGE plperl $$ delete $h{a}; $$;
DO $$ delete $h{a}; $$ LANGUAGE plperl;",
        r"CREATE FUNCTION f() RETURNS int LANGUAGE 'plpgsql' AS $$ BEGIN RETURN 1; END $$;",
        r"CREATE TABLE t (id int, a int) INHERITS (u);
CREATE TABLE z (b int);",
        r"CREATE TABLE t (id int) TABLESPACE ts;",
        r"CREATE TABLE t (id int) PARTITION BY RANGE (id) TABLESPACE fast;",
        r"CREATE TABLE t (id int) ENGINE=InnoDB CHARACTER SET utf8;",
        r"CREATE TABLE t (id int) ENGINE=InnoDB AUTO_INCREMENT=5 DEFAULT CHARSET=utf8 COLLATE=utf8_bin COMMENT='x';",
        r"CREATE TABLE t (id int) ENGINE=InnoDB COMMENT 'x';",
        r"CREATE TABLE t (id int) PARTITION BY HASH (id) PARTITIONS 4;",
        r"CREATE TEMP TABLE t (id int) ON COMMIT PRESERVE ROWS;
CREATE TEMP TABLE u (id int) ON COMMIT DROP;",
        r"CREATE TABLE t (id int) WITH (DATA_COMPRESSION = PAGE ON PARTITIONS (1 TO 3));",
        r"CREATE TABLE t (a timestamp ON UPDATE CURRENT_TIMESTAMP, b timestamp DEFAULT CURRENT_TIMESTAMP ON UPDATE CURRENT_TIMESTAMP);",
        r"CREATE TABLE t (a int MASKED WITH (FUNCTION = 'default()') NOT NULL);",
        r"CREATE TABLE t (a int PRIMARY KEY ON CONFLICT REPLACE, b int NOT NULL ON CONFLICT IGNORE);",
        r"CREATE DATABASE d DEFAULT CHARACTER SET utf8mb4;
CREATE DATABASE d CHARACTER SET utf8 COLLATE utf8_general_ci;",
        r"SET NAMES utf8;
SET NAMES 'utf8' COLLATE 'utf8_bin';",
        r"CREATE TABLE t (id int, a int CONSTRAINT nn NOT NULL, b int CONSTRAINT mm NULL, c int CONSTRAINT fk REFERENCES b (id) ON DELETE CASCADE, d int);",
        r"CREATE VIEW v AS SELECT id FROM t PIVOT (sum(x) FOR y IN ('a', 'b' AS c)) AS p;
CREATE TABLE after1 (r int, s int);",
        r"SELECT open.a FROM t open UNION SELECT 1;
SELECT * FROM t close LIMIT 1;
SELECT * FROM t open FULL JOIN u ON 1=1;
SELECT * FROM t open HAVING 1=1;
SELECT * FROM t open WINDOW x AS (ORDER BY a);",
        r"CREATE VIEW v AS SELECT max(p) open -- first price
FROM prices;
SELECT a close /* c */, b FROM t;",
        r"SELECT min(ts) begin, max(ts) end FROM t;",
        r"SELECT * FROM t output WHERE a = 1;
SELECT * FROM t option JOIN u ON u.a = option.a;
SELECT * FROM t pivot WHERE a = 1;
SELECT max(a) within FROM t;
SELECT a offset FROM t;",
        r"TRUNCATE TABLE print;
TRUNCATE TABLE close;
TRUNCATE TABLE a, b;",
        r"VACUUM;
VACUUM FULL;
VACUUM t;",
        r"ALTER TABLE t DROP COLUMN a, b;
ALTER TABLE t DROP CONSTRAINT a, b;
ALTER TABLE t DROP COLUMN a, DROP COLUMN b;
ALTER TABLE t ADD a int, b int;",
        r"CREATE FUNCTION f(@s varchar(10)) RETURNS varchar(2) AS
BEGIN
  DECLARE @x varchar(5) = 'a'
  RETURN LEFT(@x, 2)
END",
        r"SELECT a FROM t
PRINT LEFT(@s, 10)",
        r"CREATE FUNCTION f (@s varchar(10)) RETURNS varchar(2) AS
BEGIN
IF @s IS NULL
    RETURN LEFT(@s, 2)
  RETURN RIGHT(@s, 2)
END",
        r"CREATE FUNCTION f() RETURNS int LANGUAGE plpgsql AS $$
DECLARE
  c CURSOR FOR SELECT a FROM t;
  y int;
BEGIN
  RETURN 1;
END;
$$;",
        r"CREATE FUNCTION f() RETURNS int LANGUAGE plpgsql AS $$
DECLARE
  c CURSOR (k int) FOR SELECT a FROM t WHERE x = k;
BEGIN
 IF a THEN RETURN 1; END IF;
END;
$$;",
        r"CREATE PROCEDURE p AS
DECLARE @x int = 1
CHECKPOINT
GO
CREATE PROCEDURE q AS
SELECT 1
GO",
        r"CREATE FUNCTION f() RETURNS int LANGUAGE plpgsql AS $$
#variable_conflict use_column
BEGIN
  INSERT INTO t VALUES (1);
END $$;",
        r"CREATE FUNCTION f() RETURNS void LANGUAGE sql AS $$
REFRESH MATERIALIZED VIEW mv;
INSERT INTO t VALUES (1);
$$;",
        r"CREATE PROCEDURE p AS
BEGIN
  SELECT 1
END
IF @x = 1 SELECT 2
RETURN 0
GO
SELECT 3",
        r"CREATE PROCEDURE p AS
BEGIN
  SELECT 1
END;
SELECT 2;
GO
CREATE PROCEDURE q AS BEGIN SELECT 1 END;
CREATE TABLE a (b int);
CREATE PROCEDURE r AS BEGIN SELECT 1 END
CREATE PROCEDURE s AS BEGIN SELECT 1 END
GO",
        r"BEGIN TRAN t1
UPDATE t SET a = 1
COMMIT TRAN t1
GO
CREATE PROCEDURE q AS SELECT 1
GO
SELECT 2",
        r"BEGIN TRAN
UPDATE t SET a = 1
COMMIT WORK
GO
SELECT 2",
        r"CREATE FUNCTION f() RETURNS decimal(3,2) AS
BEGIN
  DECLARE @x int
  IF @x = 1 SET @x = 2
  RETURN .5
END",
        r"SET @x = 1
PRINT .5",
        r"CREATE PROCEDURE p WITH EXECUTE AS OWNER AS
EXECUTE AS USER = 'x'
SELECT 1
REVERT
GO",
        r"SELECT a FROM t
CHECKPOINT",
        r"EXEC sp_configure 'x', 1
RECONFIGURE WITH OVERRIDE
EXECUTE AS LOGIN = 'x'
EXECUTE AS CALLER
REVERT",
        r"SELECT a go
FROM t",
        r"INSERT INTO t EXEC p
SELECT 1",
        r"INSERT INTO t (a) EXEC p @x = 1, @y OUTPUT
UPDATE u SET a = 1",
        r"WITH c AS (SELECT 1 AS id)
MERGE t USING c ON t.id = c.id WHEN MATCHED THEN DELETE;",
        r"CREATE PROCEDURE p()
BEGIN
  DECLARE done INT DEFAULT FALSE;
  DECLARE CONTINUE HANDLER FOR NOT FOUND SET done = TRUE;
  DECLARE EXIT HANDLER FOR SQLSTATE '23000', SQLEXCEPTION BEGIN ROLLBACK; END;
  SELECT 1;
END;",
        r"BEGIN TRAN
SELECT 1
SAVE TRANSACTION s1
SELECT 2
ROLLBACK TRANSACTION s1
COMMIT",
        r"SELECT 1; /* outer /* inner */ still */
SELECT 2;",
        r"SELECT 1; /* outer /* inner */
SELECT 2; /* x */",
        r"CREATE TABLE a (id int, t timestamptz(3), z int); CREATE TABLE b (id int);",
        r"ALTER TABLE a ADD CONSTRAINT ck CHECK (b1 > 0), CONSTRAINT fk2 FOREIGN KEY (b1) REFERENCES dbo.c (x);",
        r"CREATE VIRTUAL TABLE docs USING vec0(id INTEGER PRIMARY KEY, embedding float[768]);
CREATE VIRTUAL TABLE docs USING fts4(a TEXT, b VARCHAR(20) NOT NULL);
CREATE VIRTUAL TABLE v7 USING m();",
        r"CREATE FUNCTION a2(@x int) RETURNS int WITH SCHEMABINDING, RETURNS NULL ON NULL INPUT AS BEGIN RETURN 1 END",
        r"CREATE FUNCTION a2(@x int) RETURNS int WITH RETURNS NULL ON NULL INPUT, INLINE = OFF AS BEGIN RETURN 1 END",
        r"CREATE TABLE a (g interval day to second(3), h interval year, i interval(6), z int);",
        r"CREATE TABLE a (c varchar(max) NOT NULL, d nvarchar(max));",
        r"SELECT a FROM t open;
SELECT * FROM (SELECT 1) goto;",
        r"SELECT 'a' /* x */ FROM t -- y
WHERE a = 1",
        r"CREATE FUNCTION f() RETURNS int LANGUAGE plpgsql AS $$ BEGIN FOR r IN c LOOP x := r.a; END LOOP; FOR r IN c2(1) LOOP NULL; END LOOP; FOR i IN 1..10 LOOP NULL; END LOOP; FOR i IN a..b LOOP NULL; END LOOP; END; $$;
SELECT 1;",
        r"CREATE FUNCTION f() RETURNS int LANGUAGE plpgsql AS $$ BEGIN OPEN c FOR SELECT a FROM t; OPEN c(1); OPEN c; OPEN c FOR EXECUTE 'x' USING a; END; $$;
SELECT 1;",
        r"CREATE FUNCTION f() RETURNS int LANGUAGE plpgsql AS $$ BEGIN RETURN NEXT; END; $$;
SELECT 1;",
        r"CREATE FUNCTION f() RETURNS int LANGUAGE plpgsql AS $$ BEGIN SELECT INTO x a FROM t; SELECT INTO STRICT x, y a, count(*) FROM t; END; $$;
SELECT 1;",
        r"CREATE FUNCTION f() RETURNS int LANGUAGE plpgsql AS $$ DECLARE y ALIAS FOR $1; z CONSTANT int := 1; BEGIN ASSERT y > 0, 'no'; END; $$;
SELECT 1;",
    ] {
        assert_clean(source);
    }
}

#[test]
fn common_statements_of_each_dialect_parse_cleanly() {
    for source in [
        r"SAVEPOINT s; ROLLBACK TO s; RELEASE s; ROLLBACK TO SAVEPOINT s; RELEASE SAVEPOINT s; ROLLBACK WORK TO SAVEPOINT s; ROLLBACK;",
        r"SELECT release, savepoint FROM t WHERE release = 1;",
        r"CREATE TABLE release (id int, release text, savepoint int);",
        r"SELECT * FROM t, LATERAL (SELECT 1) h; SELECT 1 FROM LATERAL f(1) x;",
        r"SELECT 1 FROM a JOIN b ON a.x=b.x, c; SELECT 1 FROM a CROSS JOIN b, c d JOIN e ON d.x = e.x WHERE 1 = 1;",
        r"SELECT 1 FROM a CROSS APPLY f(a.x) g, b;",
        r"DELETE FROM t USING a, b WHERE t.x = a.x RETURNING *;",
        r"UPDATE t SET (a, b) = (SELECT 1, 2) FROM u, LATERAL (SELECT 1) z WHERE t.id = u.id;",
        r"INSERT INTO t DEFAULT VALUES; INSERT INTO t VALUES (1), (DEFAULT) RETURNING id;",
        r"INSERT OR REPLACE INTO t VALUES (1); REPLACE INTO t VALUES (1);",
        r"PRAGMA foreign_keys = ON; PRAGMA journal_mode(WAL);",
        r"ATTACH DATABASE 'x.db' AS y; DETACH DATABASE y;",
        r"CREATE INDEX i ON t (lower(a)) WHERE a IS NOT NULL;",
        r"CREATE UNIQUE INDEX CONCURRENTLY IF NOT EXISTS i ON t USING gin (a jsonb_path_ops) INCLUDE (b) WITH (fillfactor = 70);",
        r"CREATE TABLE t (id serial PRIMARY KEY, a int GENERATED ALWAYS AS (b * 2) STORED, c int GENERATED BY DEFAULT AS IDENTITY);",
        r"CREATE TABLE p PARTITION OF t FOR VALUES FROM (1) TO (10); CREATE TABLE q (a int) PARTITION BY RANGE (a);",
        r"ALTER TABLE t ENABLE ROW LEVEL SECURITY; ALTER TABLE t OWNER TO x; ALTER TABLE t ALTER COLUMN a SET DEFAULT 1, ALTER COLUMN b DROP NOT NULL;",
        r"COMMENT ON TABLE t IS 'x'; COMMENT ON COLUMN t.a IS NULL; COMMENT ON FUNCTION f(int) IS 'x';",
        r"GRANT SELECT, INSERT ON t TO x WITH GRANT OPTION; REVOKE ALL ON SCHEMA s FROM PUBLIC; GRANT USAGE ON SCHEMA s TO x;",
        r"CREATE SEQUENCE s START WITH 1 INCREMENT BY 1 NO MAXVALUE CACHE 1; ALTER SEQUENCE s OWNED BY t.a; SELECT setval('s', 1, true);",
        r"DO $$ BEGIN PERFORM 1; END $$;",
        r"SELECT a::int, b->>'x', c #> '{a}', d @> '{}'::jsonb FROM t WHERE a = ANY($1) AND b IS DISTINCT FROM c;",
        r"SELECT count(*) FILTER (WHERE a > 1), array_agg(b ORDER BY c), string_agg(DISTINCT d, ',') FROM t GROUP BY ROLLUP (a), GROUPING SETS ((a), (b));",
        r"SELECT DISTINCT ON (a) a, b FROM t ORDER BY a, b DESC NULLS LAST LIMIT 10 OFFSET 5 FOR UPDATE SKIP LOCKED;",
        r"SELECT * FROM a NATURAL JOIN b; SELECT * FROM a JOIN b USING (id); SELECT * FROM a FULL OUTER JOIN b ON a.x = b.x;",
        r"WITH RECURSIVE c(n) AS (SELECT 1 UNION ALL SELECT n + 1 FROM c WHERE n < 5) SELECT * FROM c;",
        r"WITH a AS MATERIALIZED (SELECT 1), b AS NOT MATERIALIZED (SELECT 2) SELECT * FROM a, b;",
        r"SELECT CASE a WHEN 1 THEN 2 ELSE 3 END, CAST(a AS numeric(10, 2)), EXTRACT(epoch FROM b), INTERVAL '1 day' FROM t;",
        r"SELECT TOP (10) WITH TIES a FROM t WITH (NOLOCK) ORDER BY a; SELECT TOP 5 PERCENT a FROM t;",
        r"SELECT a, ROW_NUMBER() OVER (PARTITION BY b ORDER BY c) rn FROM t QUALIFY rn = 1;",
        r"SELECT a FROM t EXCEPT SELECT a FROM u INTERSECT SELECT a FROM v ORDER BY 1;",
        r"SELECT * FROM (VALUES (1, 2), (3, 4)) AS v (a, b); VALUES (1), (2);",
        r"CREATE TRIGGER x AFTER INSERT OR UPDATE OF a ON t FOR EACH ROW WHEN (NEW.a > 1) EXECUTE FUNCTION f();",
        r"CREATE TRIGGER x AFTER INSERT ON t BEGIN UPDATE t SET a = 1 WHERE id = NEW.id; END;",
        r"CREATE TRIGGER x BEFORE INSERT ON t FOR EACH ROW SET NEW.a = 1;",
        r"DROP TABLE IF EXISTS a, b CASCADE; DROP INDEX i; DROP FUNCTION f(int); DROP PROCEDURE IF EXISTS p; DROP TRIGGER x ON t; DROP TYPE y; DROP VIEW v;",
        r"CREATE TYPE e AS ENUM ('a', 'b'); ALTER TYPE e ADD VALUE 'c'; CREATE DOMAIN d AS int CHECK (VALUE > 0);",
        r"CREATE TABLE t (id INT NOT NULL AUTO_INCREMENT, a ENUM('x','y') DEFAULT 'x', b DATETIME DEFAULT CURRENT_TIMESTAMP ON UPDATE CURRENT_TIMESTAMP, PRIMARY KEY (id), KEY k (a), UNIQUE KEY u (b)) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4;",
        r"INSERT INTO t (a) VALUES (1) ON DUPLICATE KEY UPDATE a = VALUES(a);",
        r"INSERT INTO t (a) VALUES (1) ON CONFLICT (a) DO UPDATE SET a = excluded.a WHERE t.a > 1; INSERT INTO t (a) VALUES (1) ON CONFLICT DO NOTHING;",
        r"LOCK TABLES t WRITE; UNLOCK TABLES; LOCK TABLE t IN EXCLUSIVE MODE;",
        r"EXPLAIN ANALYZE SELECT 1; ANALYZE t; VACUUM ANALYZE t; CLUSTER t; REINDEX TABLE t;",
        r"TRUNCATE TABLE a, b RESTART IDENTITY CASCADE;",
        r"COPY t (a, b) FROM stdin WITH (FORMAT csv, HEADER); COPY t TO '/x';",
        r"SELECT a FROM t WHERE a LIKE '%x' ESCAPE '\' AND b ILIKE 'y' AND c SIMILAR TO 'z' AND d ~* 'q' AND e NOT IN (1, 2) AND EXISTS (SELECT 1);",
        r"SELECT a FROM t WHERE (a, b) IN ((1, 2), (3, 4)) AND c BETWEEN 1 AND 2 AND NOT d;",
        r"SELECT ARRAY[1, 2], a[1], a[1:2], ROW(1, 2), (c).x FROM t;",
        r#"SELECT a AT TIME ZONE 'utc', DATE '2020-01-01', b COLLATE "C" FROM t;"#,
        r"CREATE MATERIALIZED VIEW v AS SELECT 1 WITH NO DATA; REFRESH MATERIALIZED VIEW CONCURRENTLY v;",
        r"CREATE POLICY p ON t FOR SELECT TO x USING (a = 1) WITH CHECK (b = 2);",
        r"CREATE SCHEMA IF NOT EXISTS s AUTHORIZATION x; SET search_path TO s, public; SET LOCAL a = 1; RESET a; SHOW a;",
        r#"CREATE EXTENSION IF NOT EXISTS "uuid-ossp" WITH SCHEMA public;"#,
        r"CREATE FUNCTION f(a int DEFAULT 1, OUT b int) RETURNS SETOF record LANGUAGE sql STABLE PARALLEL SAFE SECURITY DEFINER SET search_path = x AS $$ SELECT 1 $$;",
        r"CREATE OR REPLACE PROCEDURE p(INOUT a int) LANGUAGE plpgsql AS $$ BEGIN CALL q(a); COMMIT; END $$;",
        r"CREATE FUNCTION f() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN IF TG_OP = 'INSERT' THEN NEW.a := 1; RETURN NEW; ELSIF TG_OP = 'DELETE' THEN RETURN OLD; END IF; RAISE EXCEPTION 'x %', a USING ERRCODE = 'P0001'; EXCEPTION WHEN unique_violation OR others THEN RAISE NOTICE 'y'; END $$;",
        r"CREATE FUNCTION f() RETURNS int LANGUAGE plpgsql AS $$ DECLARE r record; BEGIN FOR r IN SELECT 1 LOOP CONTINUE WHEN r.a = 1; EXIT; END LOOP; FOREACH x IN ARRAY a LOOP NULL; END LOOP; WHILE a > 1 LOOP a := a - 1; END LOOP; EXECUTE format('x') INTO a USING b; GET DIAGNOSTICS n = ROW_COUNT; RETURN QUERY SELECT 1; END $$;",
        r"CREATE PROCEDURE p(IN a INT, OUT b VARCHAR(20)) BEGIN DECLARE x INT; SET x = 1; IF x = 1 THEN SELECT 1; ELSEIF x = 2 THEN SELECT 2; ELSE SELECT 3; END IF; WHILE x < 5 DO SET x = x + 1; END WHILE; CALL q(x); END;",
        r"BEGIN; UPDATE t SET a = 1; COMMIT;",
        r"CREATE TABLE t (a int) WITHOUT ROWID; CREATE TABLE t (a int) STRICT; CREATE TEMP TABLE t AS SELECT 1;",
        r"SELECT JSON_VALUE(a, '$.x') FROM OPENJSON(@j) WITH (a int '$.a') j; SELECT * FROM STRING_SPLIT(@s, ',');",
        r"SELECT a FROM t FOR JSON PATH, ROOT('x'); SELECT a FROM t FOR XML PATH('');",
        r"DBCC CHECKIDENT ('t', RESEED, 0); KILL 5; UPDATE STATISTICS t;",
        r"CREATE SYNONYM s FOR dbo.t; CREATE LOGIN l WITH PASSWORD = 'x'; CREATE USER u FOR LOGIN l;",
        r"CREATE STATISTICS s ON t (a); CREATE CLUSTERED COLUMNSTORE INDEX i ON t;",
        r"BULK INSERT t FROM 'x' WITH (FIELDTERMINATOR = ',');",
        r"EXPLAIN ANALYZE SELECT 1; EXPLAIN (ANALYZE, BUFFERS) SELECT 1; EXPLAIN QUERY PLAN SELECT 1;",
        r"SELECT a FROM t LIMIT ?; SELECT a FROM t LIMIT 5, 10; SELECT a FROM t LIMIT $1 OFFSET $2; SELECT a FROM t LIMIT ALL; SELECT a FROM t LIMIT @n;",
        r"SELECT a FROM t FETCH FIRST 5 ROWS ONLY; SELECT a FROM t OFFSET 5 ROWS; SELECT a FROM t ORDER BY a OFFSET 0 ROWS FETCH NEXT 5 ROWS ONLY;",
        r"SELECT * FROM json_to_recordset('[]') AS t(a int, b text); SELECT * FROM unnest(a) WITH ORDINALITY AS t(n, a);",
        r"SELECT a, count(*) FROM t GROUP BY 1 HAVING count(*) > 1 WINDOW w AS (PARTITION BY a);",
        r"SELECT sum(a) OVER w, lag(b, 1) OVER (ORDER BY c ROWS BETWEEN UNBOUNDED PRECEDING AND CURRENT ROW) FROM t WINDOW w AS (ORDER BY d);",
        r"SELECT percentile_cont(0.5) WITHIN GROUP (ORDER BY a) FROM t;",
        r"SELECT * FROM ONLY t;",
        r"SELECT * FROM a LEFT JOIN (b JOIN c ON b.x = c.x) ON a.x = b.x; SELECT * FROM (a JOIN b ON a.x = b.x);",
        r"SELECT 'a' || 'b', a % 2, a ^ 2, -a, ~b, a & b, a | b, a # b, a << 1, a <> b, a != b FROM t;",
        r"SELECT E'a
', U&'x', X'1F', B'01', N'x', $$abc$$, 1e5, .5, 1.5e-3;",
        r#"SELECT "a b"."c d", `x`.`y`, [z].[w] FROM "t";"#,
        r"SELECT GROUP_CONCAT(a ORDER BY b SEPARATOR ','), COUNT(DISTINCT a, b), IF(a, 1, 2), DATE_ADD(a, INTERVAL 1 DAY) FROM t;",
        r"SELECT CONVERT(varchar(10), a, 120), TRY_CAST(a AS int), TRY_CONVERT(int, a), DATEADD(day, 1, a), IIF(a = 1, 2, 3) FROM t;",
        r"SELECT a FROM t WHERE a REGEXP 'x' AND b RLIKE 'y' AND c GLOB 'z*';",
        r"SELECT a FROM t WHERE a > ALL (SELECT 1) AND b = SOME (SELECT 2) AND c && d AND e @@ f AND g <-> h < 1;",
        r"SELECT x -> 'a' ->> 'b', x #>> '{a,b}', x ? 'a', x ?| array['a'] FROM t;",
        r"INSERT INTO t SET a = 1, b = 2; INSERT IGNORE INTO t VALUES (1); INSERT INTO t SELECT * FROM u; INSERT INTO t (a) OUTPUT inserted.id VALUES (1);",
        r"INSERT INTO t OVERRIDING SYSTEM VALUE VALUES (1); INSERT INTO t AS x (a) VALUES (1) ON CONFLICT ON CONSTRAINT c DO UPDATE SET a = 1;",
        r"UPDATE t AS a SET b = 1 WHERE c = 2 RETURNING a.*; UPDATE a, b SET a.x = b.x WHERE a.y = b.y; UPDATE a JOIN b ON a.x = b.x SET a.y = 1; UPDATE TOP (5) t SET a = 1 OUTPUT deleted.a;",
        r"DELETE FROM t AS a WHERE a.x = 1; DELETE a, b FROM a JOIN b ON a.x = b.x; DELETE TOP (5) FROM t; DELETE FROM t ORDER BY a LIMIT 5; DELETE FROM t WHERE CURRENT OF c;",
        r"MERGE INTO t USING s ON t.a = s.a WHEN MATCHED AND s.b = 1 THEN UPDATE SET a = 1 WHEN NOT MATCHED BY TARGET THEN INSERT (a) VALUES (1) WHEN NOT MATCHED BY SOURCE THEN DELETE OUTPUT $action, inserted.a;",
        r"CREATE TABLE t (LIKE u INCLUDING ALL);",
        r"CREATE TABLE t (a int, FOREIGN KEY (a) REFERENCES u (a) DEFERRABLE INITIALLY DEFERRED);",
        r#"CREATE TABLE t (a int NOT NULL CHECK (a > 0), b text COLLATE "C", c numeric(10,2) DEFAULT 0.0, d text[] DEFAULT '{}'::text[], e uuid DEFAULT gen_random_uuid(), f jsonb NOT NULL DEFAULT '{}');"#,
        r"CREATE TABLE t (a INTEGER PRIMARY KEY AUTOINCREMENT, b TEXT UNIQUE ON CONFLICT IGNORE, c REAL, d BLOB, e, f DOUBLE PRECISION, g CHARACTER VARYING(5), h BIT VARYING(5));",
        r"CREATE TABLE t (a TINYINT(1) UNSIGNED ZEROFILL, b MEDIUMTEXT CHARACTER SET utf8 COLLATE utf8_bin, c SET('a','b'), d YEAR, e JSON, f VARCHAR(5) COMMENT 'x', INDEX i (a, b DESC), FULLTEXT KEY ft (b), CONSTRAINT c FOREIGN KEY (a) REFERENCES u (a));",
        r"CREATE TABLE t (a int) PARTITION BY RANGE (a) (PARTITION p0 VALUES LESS THAN (10), PARTITION p1 VALUES LESS THAN MAXVALUE); CREATE TABLE t (a int) PARTITION BY LIST (a);",
        r"ALTER TABLE t ADD COLUMN IF NOT EXISTS a int, DROP COLUMN b CASCADE, ALTER COLUMN c TYPE text USING c::text, RENAME TO u; ALTER TABLE t RENAME COLUMN a TO b; ALTER TABLE t ADD a int FIRST, ADD INDEX i (a), MODIFY b text, CHANGE c d int;",
        r"ALTER TABLE t ATTACH PARTITION p FOR VALUES FROM (1) TO (2); ALTER TABLE t DETACH PARTITION p; ALTER TABLE ONLY t ADD CONSTRAINT c PRIMARY KEY (a); ALTER TABLE t VALIDATE CONSTRAINT c; ALTER TABLE t REPLICA IDENTITY FULL;",
        r"ALTER TABLE t DROP PRIMARY KEY; ALTER TABLE t DROP FOREIGN KEY f; ALTER TABLE t DROP INDEX i; ALTER TABLE t ENGINE = InnoDB; ALTER TABLE t DISABLE TRIGGER ALL; ALTER TABLE t SET (fillfactor = 70); ALTER TABLE t CLUSTER ON i;",
        r"ALTER TABLE t ALTER COLUMN a varchar(10) NOT NULL; ALTER TABLE t ADD DEFAULT 0 FOR a; ALTER TABLE t NOCHECK CONSTRAINT ALL; ALTER TABLE t REBUILD; ALTER TABLE t SWITCH TO u;",
        r"ALTER FUNCTION f(int) OWNER TO x; ALTER INDEX i RENAME TO j; ALTER INDEX i ON t REBUILD; ALTER VIEW v OWNER TO x; ALTER SCHEMA s TRANSFER dbo.t; ALTER DEFAULT PRIVILEGES IN SCHEMA s GRANT SELECT ON TABLES TO x;",
        r"ALTER DOMAIN d ADD CONSTRAINT c CHECK (VALUE > 0);",
        r"ALTER DOMAIN d SET NOT NULL;",
        r"ALTER USER u WITH PASSWORD 'x';",
        r"ALTER ROLE r SET search_path = a;",
        r"ALTER ROLE r ADD MEMBER u;",
        r"CREATE VIEW v (a, b) AS SELECT 1, 2 WITH CHECK OPTION;",
        r"CREATE OR REPLACE TEMP VIEW v AS SELECT 1;",
        r"CREATE VIEW v WITH SCHEMABINDING AS SELECT 1 AS a;",
        r"CREATE VIEW IF NOT EXISTS v AS SELECT 1;",
        r"CREATE FOREIGN TABLE t (a int) SERVER s;",
        r"DECLARE @t TABLE (a int PRIMARY KEY, b varchar(5)); DECLARE @a int = 1, @b varchar(max) = 'x'; SET @a += 1; SELECT @a = 1, @b = 'y';",
        r"IF EXISTS (SELECT 1) DROP TABLE t; IF OBJECT_ID('t') IS NOT NULL BEGIN DROP TABLE t; END ELSE PRINT 'x';",
        r"CREATE FUNCTION f(a INT) RETURNS INT DETERMINISTIC READS SQL DATA BEGIN DECLARE x INT DEFAULT 0; SELECT count(*) INTO x FROM t; RETURN x; END;",
        r"CREATE PROCEDURE p() BEGIN DECLARE c CURSOR FOR SELECT 1; OPEN c; l: LOOP FETCH c INTO x; IF d THEN LEAVE l; END IF; END LOOP l; CLOSE c; REPEAT SET x = 1; UNTIL x > 1 END REPEAT; CASE x WHEN 1 THEN SELECT 1; ELSE SELECT 2; END CASE; END;",
        r"CREATE FUNCTION f() RETURNS TABLE (a int, b text) LANGUAGE plpgsql AS $$ BEGIN RETURN QUERY EXECUTE 'x' USING 1; CASE a WHEN 1 THEN NULL; ELSE NULL; END CASE; IF a THEN RETURN; END IF; END $$; CREATE FUNCTION g(a int) RETURNS int RETURN a + 1;",
        r"SHOW TABLES;",
        r"SHOW CREATE TABLE t;",
        r"SHOW COLUMNS FROM t;",
        r"USE db;",
        r"SHOW DATABASES;",
        r"CHECKPOINT;",
        r"EXECUTE p(1);",
        r"DEALLOCATE p;",
        r"SET ROLE x;",
        r"SET SESSION AUTHORIZATION x;",
        r"EXEC sp_rename 'a', 'b', 'COLUMN'; EXEC @r = dbo.p @a = 1, @b = @c OUTPUT WITH RECOMPILE; EXEC ('SELECT 1') AT srv; EXEC sp_executesql N'x', N'@a int', @a = 1;",
        r"GRANT EXECUTE ON FUNCTION f(int) TO x;",
        r"GRANT a TO b;",
        r#"GRANT ALL PRIVILEGES ON DATABASE d TO "u";"#,
        r"GRANT SELECT (a, b) ON t TO x;",
        r"REVOKE a FROM b;",
        r"SELECT a FROM t NATURAL JOIN u USING (id);",
        r"SELECT kill, bulk, dbcc FROM t bulk;",
        r"UPDATE statistics SET a = 1; UPDATE statistics s SET a = 1 WHERE b = 2;",
        "UPDATE STATISTICS dbo.t s WITH FULLSCAN\nUPDATE STATISTICS t\nSET NOCOUNT ON\nSELECT 1\n",
        "SELECT a FROM t\nFETCH NEXT FROM c INTO @x\nFETCH FROM c INTO @x\nFETCH c INTO @y\n",
        "SELECT a FROM t\nDBCC CHECKIDENT ('t', RESEED, 0)\nDBCC FREEPROCCACHE\nKILL 52\nBULK INSERT dbo.t FROM 'x.csv'\nSELECT 1\n",
        r"DENY SELECT ON OBJECT::dbo.t TO x;",
    ] {
        assert_clean(source);
    }
}

#[test]
fn malformed_statements_stay_diagnostic() {
    for source in [
        r"USE;",
        r"SELECT a FROM t WITH (;",
        r"CREATE TABLE # (a int);",
        r"DECLARE @t TABLE;",
        r"INSERT INTO t VALUES (1) ON CONFLICT () DO;",
        r"CREATE TRIGGER x ON t AFTER AS SELECT 1;",
        r"IF 1 = 1 BEGIN SELECT 1;",
        r"ALTER TABLE t ALTER COLUMN;",
        r"DELETE FROM;",
        r"IF @a = 1",
        r"SELECT 1 ELSE SELECT 2;",
        r"WHILE @a < 1 GO",
        r"BEGIN TRY SELECT 1 END TRY",
        r"FETCH NEXT 5 FROM c;",
        r"CREATE VIRTUAL TABLE f USING;",
        r"CREATE FUNCTION f() RETURNS int LANGUAGE plpgsql AS $$ BEGIN IF a THEN RETURN 1; END; $$;",
        r"CREATE FUNCTION f() RETURNS int LANGUAGE plpgsql AS $$ BEGIN FOR i IN 1..3 LOOP NULL; END; $$;",
        r"CREATE FUNCTION f() RETURNS int LANGUAGE plpgsql AS $$ BEGIN RETURN 1 END; $$;",
        r"SELECT a COLLATE;",
    ] {
        assert!(!diagnostics(source).is_empty(), "{source}");
    }
}
