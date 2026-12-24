SET QUOTED_IDENTIFIER ON;
SET ANSI_NULLS ON;
GO

IF OBJECT_ID(N'[app].[Connections]', N'U') IS NULL
BEGIN
    CREATE TABLE [app].[Connections] (
        [Id] int NOT NULL IDENTITY,
        [Kind] nvarchar(20) NOT NULL CONSTRAINT [CK_Connections_Kind] CHECK ([Kind] IN (N'webhook', N'queue')),
        [TimeoutSeconds] int NOT NULL,
        [OwnerType] nvarchar(20) NOT NULL,
        [ConfigJson] nvarchar(max) NOT NULL,
        CONSTRAINT [PK_Connections] PRIMARY KEY ([Id]),
        CONSTRAINT [CK_Connections_Timeout] CHECK ([TimeoutSeconds] BETWEEN 5 AND 100),
        CONSTRAINT [CK_Connections_Owner] CHECK ([OwnerType] COLLATE Latin1_General_BIN2 IN (N'Group', N'Person')),
        CONSTRAINT [CK_Connections_Json] CHECK (ISJSON([ConfigJson]) = 1)
    );
    CREATE UNIQUE INDEX [UX_Connections_Kind] ON [app].[Connections] ([Kind]);
END;
GO

SET XACT_ABORT ON;
BEGIN TRANSACTION;
IF COL_LENGTH(N'app.Connections', N'ClosesAt') IS NULL
    ALTER TABLE [app].[Connections] ADD [ClosesAt] datetime2 NULL;
IF NOT EXISTS (SELECT 1 FROM sys.indexes WHERE name = N'IX_Connections_ClosesAt')
    CREATE INDEX [IX_Connections_ClosesAt] ON [app].[Connections] ([ClosesAt]) WHERE [ClosesAt] IS NOT NULL;
COMMIT;
GO

ALTER TABLE [app].[Connections] WITH CHECK
    ADD CONSTRAINT [CK_Connections_Closed]
    CHECK ([ClosesAt] IS NULL OR [TimeoutSeconds] > 0);
ALTER TABLE [app].[Connections] NOCHECK CONSTRAINT [CK_Connections_Closed];
GO

SET IDENTITY_INSERT [app].[Connections] ON;
INSERT INTO [app].[Connections] ([Id], [Kind], [TimeoutSeconds], [OwnerType], [ConfigJson])
VALUES (1, N'queue', 30, N'Group', N'{}');
SET IDENTITY_INSERT [app].[Connections] OFF;
GO

GRANT SELECT, INSERT ON [app].[Connections] TO [audit_role];
DENY UPDATE, DELETE ON [app].[Connections] TO [audit_role];
GRANT EXECUTE ON SCHEMA::app TO [audit_role];
GO

UPDATE [app].[Connections]
SET [ClosesAt] = CAST(([ClosesAt] AT TIME ZONE 'Central Standard Time') AT TIME ZONE 'UTC' AS datetime2)
WHERE [ClosesAt] IS NOT NULL;
