-- New columns are appended (no AFTER) so the generated pkg/proto/clickhouse
-- field numbers of existing columns stay stable.

-- canonical_execution_transaction: the fields of a typed transaction the table
-- never carried. The authorization columns are the same four, with the same
-- names and types, as canonical_beacon_block_execution_transaction carries for
-- them. The addresses here are lower-case hex, as every other address column of
-- the execution tables is, while the consensus side stores them EIP-55
-- checksummed, so comparing the two needs lower() on that side.
ALTER TABLE canonical_execution_transaction_local ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS max_fee_per_blob_gas Nullable(UInt64)
        COMMENT 'The transaction max fee per blob gas (EIP-4844). Null on a transaction that carries no blobs' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS blob_versioned_hashes Array(FixedString(66))
        COMMENT 'The versioned hash of each blob the transaction carries (EIP-4844)' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS authorization_chain_ids Array(UInt256)
        COMMENT 'The chain ID of each EIP-7702 authorization in a set code transaction' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS authorization_addresses Array(FixedString(42))
        COMMENT 'The address each EIP-7702 authorization delegates its authority''s code to' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS authorization_nonces Array(UInt64)
        COMMENT 'The authority nonce of each EIP-7702 authorization' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS authorization_authorities Array(String)
        COMMENT 'The account that signed each EIP-7702 authorization, recovered from its signature. Empty when the signature does not recover, which the protocol ignores rather than rejecting the transaction for' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS n_access_list_addresses Nullable(UInt32)
        COMMENT 'The number of addresses in the transaction''s EIP-2930 access list. Null on a transaction type that signs no access list, which is type 0, and zero on a typed transaction that signs an empty one' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS access_list_addresses Array(FixedString(42))
        COMMENT 'The addresses of the transaction''s EIP-2930 access list, in order' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS access_list_storage_key_counts Array(UInt32)
        COMMENT 'How many storage keys each address of the access list claims, in the same order as access_list_addresses' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS access_list_storage_keys Array(FixedString(66))
        COMMENT 'The storage keys of the transaction''s EIP-2930 access list, belonging to the addresses in order: the first access_list_storage_key_counts[1] of them to the first address, and so on' CODEC(ZSTD(1));

ALTER TABLE canonical_execution_transaction ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS max_fee_per_blob_gas Nullable(UInt64)
        COMMENT 'The transaction max fee per blob gas (EIP-4844). Null on a transaction that carries no blobs' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS blob_versioned_hashes Array(FixedString(66))
        COMMENT 'The versioned hash of each blob the transaction carries (EIP-4844)' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS authorization_chain_ids Array(UInt256)
        COMMENT 'The chain ID of each EIP-7702 authorization in a set code transaction' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS authorization_addresses Array(FixedString(42))
        COMMENT 'The address each EIP-7702 authorization delegates its authority''s code to' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS authorization_nonces Array(UInt64)
        COMMENT 'The authority nonce of each EIP-7702 authorization' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS authorization_authorities Array(String)
        COMMENT 'The account that signed each EIP-7702 authorization, recovered from its signature. Empty when the signature does not recover, which the protocol ignores rather than rejecting the transaction for' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS n_access_list_addresses Nullable(UInt32)
        COMMENT 'The number of addresses in the transaction''s EIP-2930 access list. Null on a transaction type that signs no access list, which is type 0, and zero on a typed transaction that signs an empty one' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS access_list_addresses Array(FixedString(42))
        COMMENT 'The addresses of the transaction''s EIP-2930 access list, in order' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS access_list_storage_key_counts Array(UInt32)
        COMMENT 'How many storage keys each address of the access list claims, in the same order as access_list_addresses' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS access_list_storage_keys Array(FixedString(66))
        COMMENT 'The storage keys of the transaction''s EIP-2930 access list, belonging to the addresses in order: the first access_list_storage_key_counts[1] of them to the first address, and so on' CODEC(ZSTD(1));

-- A receipt is its own object with its own availability, so it gets its own
-- table rather than widening canonical_execution_transaction with columns most
-- of history has nothing to put in. It is keyed the same way, so the two join
-- on block number and transaction hash.
CREATE TABLE IF NOT EXISTS canonical_execution_receipt_local ON CLUSTER '{cluster}'
(
    `updated_date_time` DateTime COMMENT 'Timestamp when the record was last updated' CODEC(DoubleDelta, ZSTD(1)),
    `block_number` UInt64 COMMENT 'The block number' CODEC(DoubleDelta, ZSTD(1)),
    `transaction_index` UInt64 COMMENT 'The transaction index' CODEC(DoubleDelta, ZSTD(1)),
    `transaction_hash` FixedString(66) COMMENT 'The transaction hash' CODEC(ZSTD(1)),
    `contract_address` Nullable(FixedString(42)) COMMENT 'The address the transaction created, set even when the creation reverted, which is what the node reports. Null on a transaction that created none' CODEC(ZSTD(1)),
    `cumulative_gas_used` UInt64 COMMENT 'The gas used by this transaction and every transaction before it in the block' CODEC(DoubleDelta, ZSTD(1)),
    `gas_used` UInt64 COMMENT 'The gas used by the transaction' CODEC(DoubleDelta, ZSTD(1)),
    `effective_gas_price` Nullable(UInt64) COMMENT 'The gas price the transaction actually paid' CODEC(ZSTD(1)),
    `blob_gas_used` Nullable(UInt64) COMMENT 'The blob gas used by the transaction (EIP-4844). Null on a transaction that carries no blobs' CODEC(ZSTD(1)),
    `blob_gas_price` Nullable(UInt64) COMMENT 'The price the transaction paid per blob gas (EIP-4844). With blob_gas_used, what the blobs cost' CODEC(ZSTD(1)),
    `logs_bloom` String COMMENT 'The bloom filter over the logs of the transaction, in hex' CODEC(ZSTD(1)),
    `status` Nullable(Bool) COMMENT 'Whether the transaction succeeded. Null when the node serves no status, which is what a receipt from before EIP-658 commits a post-state root instead of. Whether a node reports a status for such a receipt anyway is up to the node, so this is not a fork boundary' CODEC(ZSTD(1)),
    `transaction_type` UInt8 COMMENT 'The transaction type' CODEC(ZSTD(1)),
    `meta_network_name` LowCardinality(String) COMMENT 'Ethereum network name'
)
ENGINE = ReplicatedReplacingMergeTree('/clickhouse/{installation}/{cluster}/tables/{shard}/{database}/{table}', '{replica}', updated_date_time)
PARTITION BY (meta_network_name, intDiv(block_number, 5000000))
ORDER BY (meta_network_name, block_number, transaction_hash)
COMMENT 'Contains canonical execution receipt data.';

-- Withdrawals are credited outside transaction execution, so they are in no
-- state diff and in no trace. canonical_beacon_block_withdrawal has them keyed
-- by slot, and this is the execution-layer view, keyed by block number.
CREATE TABLE IF NOT EXISTS canonical_execution_withdrawal_local ON CLUSTER '{cluster}'
(
    `updated_date_time` DateTime COMMENT 'Timestamp when the record was last updated' CODEC(DoubleDelta, ZSTD(1)),
    `block_number` UInt64 COMMENT 'The block number' CODEC(DoubleDelta, ZSTD(1)),
    `withdrawal_index` UInt64 COMMENT 'The index of the withdrawal, which counts across the chain rather than within the block' CODEC(DoubleDelta, ZSTD(1)),
    `validator_index` UInt64 COMMENT 'The index of the validator the withdrawal pays out' CODEC(DoubleDelta, ZSTD(1)),
    `address` FixedString(42) COMMENT 'The address credited' CODEC(ZSTD(1)),
    `amount` UInt64 COMMENT 'The credited amount in gwei' CODEC(DoubleDelta, ZSTD(1)),
    `meta_network_name` LowCardinality(String) COMMENT 'Ethereum network name'
)
ENGINE = ReplicatedReplacingMergeTree('/clickhouse/{installation}/{cluster}/tables/{shard}/{database}/{table}', '{replica}', updated_date_time)
PARTITION BY (meta_network_name, intDiv(block_number, 5000000))
ORDER BY (meta_network_name, block_number, withdrawal_index)
COMMENT 'Contains canonical execution withdrawal data.';

CREATE TABLE IF NOT EXISTS canonical_execution_receipt ON CLUSTER '{cluster}'
AS canonical_execution_receipt_local
ENGINE = Distributed('{cluster}', currentDatabase(), 'canonical_execution_receipt_local', cityHash64(block_number, meta_network_name, transaction_hash))
COMMENT 'Contains canonical execution receipt data.';

CREATE TABLE IF NOT EXISTS canonical_execution_withdrawal ON CLUSTER '{cluster}'
AS canonical_execution_withdrawal_local
ENGINE = Distributed('{cluster}', currentDatabase(), 'canonical_execution_withdrawal_local', cityHash64(block_number, meta_network_name))
COMMENT 'Contains canonical execution withdrawal data.';
