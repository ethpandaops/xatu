-- EIP-8037 meters execution and state separately and makes a block's gas_used
-- the larger of the two sums, while a receipt keeps charging their total, so
-- canonical_execution_block.gas_used and the gas_used of the transactions in it
-- stop reconciling: the block holds max(execution, state) while a receipt keeps
-- charging one number for the transaction. This table is the only place the
-- split exists, because no receipt or block field carries it. It comes from the
-- top-level frame of the call tracer, one row per transaction.
--
-- The dimensions are not shares of gas_used and do not add up to it. What holds
-- at every height is the block identity: a block's gas_used is the larger of
-- the two sums over its transactions.
--
-- It is its own table and its own deriver because the collection calls
-- debug_traceBlockByNumber, which not every node serves.
CREATE TABLE IF NOT EXISTS canonical_execution_transaction_gas_local ON CLUSTER '{cluster}'
(
    `updated_date_time` DateTime COMMENT 'Timestamp when the record was last updated' CODEC(DoubleDelta, ZSTD(1)),
    `block_number` UInt64 COMMENT 'The block number' CODEC(DoubleDelta, ZSTD(1)),
    `transaction_index` UInt64 COMMENT 'The transaction index' CODEC(DoubleDelta, ZSTD(1)),
    `transaction_hash` FixedString(66) COMMENT 'The transaction hash' CODEC(ZSTD(1)),
    `gas_used` UInt64 COMMENT 'The gas the receipt charges for the transaction' CODEC(DoubleDelta, ZSTD(1)),
    `execution_gas_used` Nullable(UInt64) COMMENT 'What the transaction contributed to the block''s execution dimension (EIP-8037), before gas_refund is taken off it. Not a share of gas_used, and not an amount that adds up to it with state_gas_used. Null when the node reports no split, which is every block before the fork' CODEC(ZSTD(1)),
    `state_gas_used` Nullable(UInt64) COMMENT 'What the transaction contributed to the block''s state dimension (EIP-8037), with state_gas_refund already taken off it, unlike execution_gas_used. Null when the node reports no split, which is every block before the fork' CODEC(ZSTD(1)),
    `gas_refund` Nullable(UInt64) COMMENT 'The transaction''s execution gas refund (EIP-8037), which execution_gas_used does not have taken off it. Null when the node reports no split, which is every block before the fork' CODEC(ZSTD(1)),
    `state_gas_refund` Nullable(UInt64) COMMENT 'The transaction''s state gas refund (EIP-8037), which state_gas_used already has taken off it, so subtracting it again understates the state dimension. Null when the node reports no split, which is every block before the fork' CODEC(ZSTD(1)),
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

-- The two gas_used columns that already exist stop meaning the same kind of
-- number after EIP-8037, and neither comment said so. Comments are metadata,
-- so these rewrite no data.
ALTER TABLE canonical_execution_block_local ON CLUSTER '{cluster}'
    COMMENT COLUMN `gas_used` 'The block gas used, which after EIP-8037 is max(sum of execution gas, sum of state gas) over the transactions rather than the total of their gas_used. canonical_execution_transaction_gas holds the split';
ALTER TABLE canonical_execution_block ON CLUSTER '{cluster}'
    COMMENT COLUMN `gas_used` 'The block gas used, which after EIP-8037 is max(sum of execution gas, sum of state gas) over the transactions rather than the total of their gas_used. canonical_execution_transaction_gas holds the split';

ALTER TABLE canonical_execution_transaction_local ON CLUSTER '{cluster}'
    COMMENT COLUMN `gas_used` 'The transaction gas used, as the receipt charges it, which is not the sum of the EIP-8037 dimensions in canonical_execution_transaction_gas. The block''s gas_used is the larger of the two sums over its transactions, so the block and its transactions no longer add up either';
ALTER TABLE canonical_execution_transaction ON CLUSTER '{cluster}'
    COMMENT COLUMN `gas_used` 'The transaction gas used, as the receipt charges it, which is not the sum of the EIP-8037 dimensions in canonical_execution_transaction_gas. The block''s gas_used is the larger of the two sums over its transactions, so the block and its transactions no longer add up either';

-- An ETH transfer log (EIP-7708) is not an ERC-20 transfer, and the collection
-- stopped recording it as one, so rows from before and after the upgrade mean
-- different things on a chain past Glamsterdam.
ALTER TABLE canonical_execution_erc20_transfers_local ON CLUSTER '{cluster}'
    MODIFY COMMENT 'Contains canonical execution ERC20 transfers data. Rows collected before this migration on a chain past Glamsterdam also hold EIP-7708 ETH transfer logs, which are not ERC-20 transfers and are no longer collected here';
ALTER TABLE canonical_execution_erc20_transfers ON CLUSTER '{cluster}'
    MODIFY COMMENT 'Contains canonical execution ERC20 transfers data. Rows collected before this migration on a chain past Glamsterdam also hold EIP-7708 ETH transfer logs, which are not ERC-20 transfers and are no longer collected here';
