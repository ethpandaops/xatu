-- EIP-8037 meters execution and state separately and makes a block's gas_used
-- the larger of the two sums, while a receipt keeps charging their total, so
-- canonical_execution_block.gas_used and the gas_used of the transactions in it
-- stop reconciling: the block holds max(execution, state) and a transaction
-- holds the receipt's total of both. This table is the only place the split
-- exists, because no receipt or block field carries it. It comes from the
-- top-level frame of the call tracer, one row per transaction.
--
-- It is its own table and its own deriver because the collection calls
-- debug_traceBlockByNumber, which not every node serves.
CREATE TABLE IF NOT EXISTS canonical_execution_transaction_gas_local ON CLUSTER '{cluster}'
(
    `updated_date_time` DateTime COMMENT 'Timestamp when the record was last updated' CODEC(DoubleDelta, ZSTD(1)),
    `block_number` UInt64 COMMENT 'The block number' CODEC(DoubleDelta, ZSTD(1)),
    `transaction_index` UInt64 COMMENT 'The transaction index' CODEC(DoubleDelta, ZSTD(1)),
    `transaction_hash` FixedString(66) COMMENT 'The transaction hash' CODEC(ZSTD(1)),
    `gas_used` UInt256 COMMENT 'The gas the receipt charges, which is the total of both dimensions' CODEC(ZSTD(1)),
    `execution_gas_used` Nullable(UInt256) COMMENT 'What the transaction contributed to the block''s execution dimension, before the refund and including the calldata floor, so not a share of gas_used (EIP-8037). Null when the node reports no split, which is every block before the fork' CODEC(ZSTD(1)),
    `state_gas_used` Nullable(UInt256) COMMENT 'What the transaction contributed to the block''s state dimension (EIP-8037). Null when the node reports no split, which is every block before the fork' CODEC(ZSTD(1)),
    `gas_refund` Nullable(UInt256) COMMENT 'The transaction''s execution gas refund (EIP-8037). Null when the node reports no split, which is every block before the fork' CODEC(ZSTD(1)),
    `state_gas_refund` Nullable(UInt256) COMMENT 'The transaction''s state gas refund (EIP-8037). Null when the node reports no split, which is every block before the fork' CODEC(ZSTD(1)),
    `meta_network_name` LowCardinality(String) COMMENT 'Ethereum network name'
)
ENGINE = ReplicatedReplacingMergeTree('/clickhouse/{installation}/{cluster}/tables/{shard}/{database}/{table}', '{replica}', updated_date_time)
PARTITION BY (meta_network_name, intDiv(block_number, 5000000))
ORDER BY (meta_network_name, block_number, transaction_hash)
COMMENT 'Contains the execution and state gas of each canonical execution transaction (EIP-8037). The only place the split exists: canonical_execution_block.gas_used is max(execution, state) and canonical_execution_transaction.gas_used is the receipt total of both';

CREATE TABLE IF NOT EXISTS canonical_execution_transaction_gas ON CLUSTER '{cluster}'
AS canonical_execution_transaction_gas_local
ENGINE = Distributed('{cluster}', currentDatabase(), 'canonical_execution_transaction_gas_local', cityHash64(block_number, meta_network_name, transaction_hash))
COMMENT 'Contains the execution and state gas of each canonical execution transaction (EIP-8037). The only place the split exists: canonical_execution_block.gas_used is max(execution, state) and canonical_execution_transaction.gas_used is the receipt total of both';
