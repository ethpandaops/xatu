-- A transaction type that signs a gas price rather than a fee cap, which is
-- types 0 and 1, has no max fee and no max priority fee. max_fee_per_gas and
-- max_priority_fee_per_gas are UInt64, so those transactions record a cap of
-- zero, which is also what a type 2 transaction that genuinely tips nothing
-- records, and nothing downstream can tell the two apart.
--
-- The two values that can say so are added as new columns rather than by making
-- the existing ones nullable. Narrowing a column's type rewrites it for every
-- consumer: the generated pkg/proto/clickhouse would keep field numbers 24 and
-- 25 and change their wire type, so a Go consumer built against either side
-- reads the other's bytes as a cap of zero or as absent, with no error. That is
-- the confusion this migration exists to remove, moved onto the wire.
--
-- The UInt64 columns stay and keep their meaning, which is "a cap, or no cap,
-- and the table cannot say which". A later migration drops them once consumers
-- have moved to the _value columns.
ALTER TABLE canonical_execution_transaction_local ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS max_priority_fee_per_gas_value Nullable(UInt64)
        COMMENT 'The transaction max priority fee per gas. Null on a transaction type that signs a gas price instead, which is types 0 and 1. Supersedes max_priority_fee_per_gas, which cannot tell that from a tip of zero' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS max_fee_per_gas_value Nullable(UInt64)
        COMMENT 'The transaction max fee per gas. Null on a transaction type that signs a gas price instead, which is types 0 and 1. Supersedes max_fee_per_gas, which cannot tell that from a cap of zero' CODEC(ZSTD(1));

ALTER TABLE canonical_execution_transaction ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS max_priority_fee_per_gas_value Nullable(UInt64)
        COMMENT 'The transaction max priority fee per gas. Null on a transaction type that signs a gas price instead, which is types 0 and 1. Supersedes max_priority_fee_per_gas, which cannot tell that from a tip of zero' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS max_fee_per_gas_value Nullable(UInt64)
        COMMENT 'The transaction max fee per gas. Null on a transaction type that signs a gas price instead, which is types 0 and 1. Supersedes max_fee_per_gas, which cannot tell that from a cap of zero' CODEC(ZSTD(1));
