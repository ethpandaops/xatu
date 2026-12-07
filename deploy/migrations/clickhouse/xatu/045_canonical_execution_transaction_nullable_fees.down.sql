-- Reverse of 045.
--
-- The NULLs are written back as zero before the type is narrowed, because
-- ClickHouse will not narrow a column that still holds a NULL. A transaction
-- with no fee cap becomes a transaction that caps at zero again, which is what
-- the column meant before 045.
--
-- mutations_sync = 2 because a mutation is asynchronous by default and the
-- narrowing below would race it.

---------------------------------------------------------------------
-- NULL back to zero
---------------------------------------------------------------------

ALTER TABLE canonical_execution_transaction_local ON CLUSTER '{cluster}'
    UPDATE `max_priority_fee_per_gas` = 0, `max_fee_per_gas` = 0
        WHERE `max_priority_fee_per_gas` IS NULL OR `max_fee_per_gas` IS NULL
        SETTINGS mutations_sync = 2;

---------------------------------------------------------------------
-- The fee columns back to UInt64
---------------------------------------------------------------------

ALTER TABLE canonical_execution_transaction_local ON CLUSTER '{cluster}'
    MODIFY COLUMN `max_priority_fee_per_gas` UInt64
        COMMENT 'The transaction max priority fee per gas' CODEC(ZSTD(1)),
    MODIFY COLUMN `max_fee_per_gas` UInt64
        COMMENT 'The transaction max fee per gas' CODEC(ZSTD(1));

ALTER TABLE canonical_execution_transaction ON CLUSTER '{cluster}'
    MODIFY COLUMN `max_priority_fee_per_gas` UInt64
        COMMENT 'The transaction max priority fee per gas' CODEC(ZSTD(1)),
    MODIFY COLUMN `max_fee_per_gas` UInt64
        COMMENT 'The transaction max fee per gas' CODEC(ZSTD(1));
