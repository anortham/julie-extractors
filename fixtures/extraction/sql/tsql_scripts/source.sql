USE [Warehouse]
GO
SET ANSI_NULLS ON
GO
CREATE TABLE [dbo].[Shipment](
	[ShipmentId] [int] IDENTITY(1,1) NOT NULL,
	[Code] [varchar](32) COLLATE Latin1_General_BIN2 NOT NULL,
	[CreatedAt] [datetime2](7) NOT NULL,
 CONSTRAINT [PK_Shipment] PRIMARY KEY CLUSTERED
(
	[ShipmentId] ASC
)WITH (PAD_INDEX = OFF, STATISTICS_NORECOMPUTE = OFF, FILLFACTOR = 80) ON [PRIMARY]
) ON [PRIMARY] TEXTIMAGE_ON [PRIMARY]
GO
ALTER TABLE [dbo].[Shipment] ADD CONSTRAINT [DF_Shipment_CreatedAt] DEFAULT (sysutcdatetime()) FOR [CreatedAt]
GO
ALTER TABLE [dbo].[Shipment] ALTER COLUMN [Code] nvarchar(64) NOT NULL
GO
CREATE TYPE dbo.ShipmentIds AS TABLE (ShipmentId int NOT NULL PRIMARY KEY)
GO
CREATE OR ALTER TRIGGER dbo.trg_ShipmentAudit ON dbo.Shipment AFTER INSERT, UPDATE AS
BEGIN
	SET NOCOUNT ON
	INSERT INTO dbo.ShipmentAudit (ShipmentId) SELECT i.ShipmentId FROM inserted i
END
GO
CREATE PROC dbo.usp_ListShipments @Status int, @Total int OUTPUT AS
SET NOCOUNT ON
SELECT s.ShipmentId, c.Name
FROM dbo.Shipment s WITH (NOLOCK)
CROSS APPLY dbo.fn_Carrier(s.ShipmentId) c
WHERE s.Status = @Status
ORDER BY s.ShipmentId OFFSET 5 ROWS FETCH NEXT 10 ROWS ONLY
OPTION (RECOMPILE)
SET @Total = @@ROWCOUNT
GO
CREATE OR ALTER PROCEDURE dbo.usp_ClaimShipments
	@BatchSize int = 10
WITH EXECUTE AS OWNER, RECOMPILE
AS
BEGIN
	DECLARE @Claimed TABLE (ShipmentId int NOT NULL)
	DECLARE @Attempt int = 0, @Message nvarchar(200)
	BEGIN TRY
		BEGIN TRANSACTION
		UPDATE TOP (@BatchSize) dbo.Shipment WITH (READPAST, UPDLOCK)
		SET Status = 1
		OUTPUT INSERTED.ShipmentId INTO @Claimed
		WHERE Status = 0
		IF @@ROWCOUNT = 0
		BEGIN
			PRINT 'nothing to claim'
		END
		ELSE IF @Attempt > 1
			EXEC @Attempt = dbo.usp_Notify @Batch = @BatchSize, @Text = @Message OUTPUT
		ELSE
			DELETE a FROM dbo.ShipmentAudit a JOIN @Claimed c ON c.ShipmentId = a.ShipmentId
		WHILE @Attempt < 3
		BEGIN
			SET @Attempt += 1
			IF @Attempt = 2 BREAK
		END
		COMMIT TRANSACTION
	END TRY
	BEGIN CATCH
		IF @@TRANCOUNT > 0 ROLLBACK TRANSACTION
		SET @Message = ERROR_MESSAGE()
		RAISERROR(@Message, 16, 1)
		;THROW
	END CATCH
END
GO
CREATE FUNCTION dbo.fn_OpenShipments (@Limit int) RETURNS @Result TABLE (ShipmentId int NOT NULL) AS
BEGIN
	INSERT INTO @Result SELECT TOP (10) ShipmentId FROM dbo.Shipment WHERE Status = 0
	RETURN
END
GO
CREATE TABLE #Work (ShipmentId int NOT NULL)
INSERT INTO #Work (ShipmentId) SELECT ShipmentId FROM dbo.Shipment
DELETE dbo.Shipment WHERE Status = 9
DROP TABLE IF EXISTS #Work
GO 2
DECLARE @ShipmentId int
DECLARE pending CURSOR LOCAL FAST_FORWARD FOR SELECT ShipmentId FROM dbo.Shipment
OPEN pending
FETCH NEXT FROM pending INTO @ShipmentId
WHILE @@FETCH_STATUS = 0
BEGIN
	EXEC dbo.usp_ClaimShipments @BatchSize = @ShipmentId
	FETCH NEXT FROM pending INTO @ShipmentId
END
CLOSE pending
DEALLOCATE pending
GO
