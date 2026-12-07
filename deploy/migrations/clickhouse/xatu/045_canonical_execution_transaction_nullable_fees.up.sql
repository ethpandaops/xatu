-- A transaction type that signs a gas price rather than a fee cap, which is
-- types 0 and 1, has no max fee and no max priority fee. Both columns were
-- UInt64, so those transactions recorded a cap of zero, which is also what a
-- type 2 transaction that genuinely tips nothing records. Nullable tells the
-- two apart.
--
-- Rows already in the table keep the zero they were written with: a zero in
-- either column is "no cap or no tip, and we cannot say which" before this
-- migration, and a real zero after it.
ALTER TABLE canonical_execution_transaction_local ON CLUSTER '{cluster}'
    MODIFY COLUMN `max_priority_fee_per_gas` Nullable(UInt64)
        COMMENT 'The transaction max priority fee per gas. Null on a transaction type that signs a gas price instead, which is types 0 and 1' CODEC(ZSTD(1)),
    MODIFY COLUMN `max_fee_per_gas` Nullable(UInt64)
        COMMENT 'The transaction max fee per gas. Null on a transaction type that signs a gas price instead, which is types 0 and 1' CODEC(ZSTD(1));

ALTER TABLE canonical_execution_transaction ON CLUSTER '{cluster}'
    MODIFY COLUMN `max_priority_fee_per_gas` Nullable(UInt64)
        COMMENT 'The transaction max priority fee per gas. Null on a transaction type that signs a gas price instead, which is types 0 and 1' CODEC(ZSTD(1)),
    MODIFY COLUMN `max_fee_per_gas` Nullable(UInt64)
        COMMENT 'The transaction max fee per gas. Null on a transaction type that signs a gas price instead, which is types 0 and 1' CODEC(ZSTD(1));
