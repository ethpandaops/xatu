-- Code changes, the state diff the other three diff tables have no counterpart
-- for. An EIP-7702 delegation shows up here and nowhere else in execution-layer
-- state: setting one writes 0xef0100 followed by the delegate address as the
-- account's code, replacing one writes different code over it, and clearing one
-- writes empty code. canonical_beacon_block_execution_transaction carries the
-- authorisation a transaction signed, which is the intent, not the effect.
--
-- A transaction with no row here changed no account code. That covers a
-- contract created and self-destructed within the same transaction, which
-- starts and ends with empty code and so is not a diff.
CREATE TABLE IF NOT EXISTS canonical_execution_code_diffs_local ON CLUSTER '{cluster}'
(
    `updated_date_time` DateTime COMMENT 'Timestamp when the record was last updated' CODEC(DoubleDelta, ZSTD(1)),
    `block_number` UInt64 COMMENT 'The block number' CODEC(DoubleDelta, ZSTD(1)),
    `transaction_index` UInt64 COMMENT 'The transaction index' CODEC(DoubleDelta, ZSTD(1)),
    `transaction_hash` FixedString(66) COMMENT 'The transaction hash associated with the code diff' CODEC(ZSTD(1)),
    `internal_index` UInt32 COMMENT 'The internal index of the code diff within the transaction' CODEC(DoubleDelta, ZSTD(1)),
    `address` String COMMENT 'The address whose code changed' CODEC(ZSTD(1)),
    `from_value` String COMMENT 'The code the account held before the diff, in hex' CODEC(ZSTD(1)),
    `to_value` String COMMENT 'The code the account holds after the diff, in hex' CODEC(ZSTD(1)),
    `meta_network_name` LowCardinality(String) COMMENT 'Ethereum network name'
)
ENGINE = ReplicatedReplacingMergeTree('/clickhouse/{installation}/{cluster}/tables/{shard}/{database}/{table}', '{replica}', updated_date_time)
PARTITION BY (meta_network_name, intDiv(block_number, 5000000))
ORDER BY (meta_network_name, block_number, transaction_hash, internal_index)
COMMENT 'Contains canonical execution code diffs data. A transaction with no row changed no account code, which includes a contract created and self-destructed within that transaction';

CREATE TABLE IF NOT EXISTS canonical_execution_code_diffs ON CLUSTER '{cluster}'
AS canonical_execution_code_diffs_local
ENGINE = Distributed('{cluster}', currentDatabase(), 'canonical_execution_code_diffs_local', cityHash64(block_number, meta_network_name, transaction_hash))
COMMENT 'Contains canonical execution code diffs data. A transaction with no row changed no account code, which includes a contract created and self-destructed within that transaction';
