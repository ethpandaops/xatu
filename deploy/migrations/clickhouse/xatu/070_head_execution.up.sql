-- No semicolon may appear in this file except at the end of a statement, in a
-- comment or inside a COMMENT string: the migration runner splits statements on
-- every one.

CREATE TABLE IF NOT EXISTS head_execution_block_local ON CLUSTER '{cluster}'
(
    `updated_date_time` DateTime COMMENT 'Timestamp when the record was last updated' CODEC(DoubleDelta, ZSTD(1)),
    `block_date_time` DateTime64(3) COMMENT 'The block timestamp' CODEC(DoubleDelta, ZSTD(1)),
    `block_number` UInt64 COMMENT 'The block number' CODEC(DoubleDelta, ZSTD(1)),
    `block_hash` FixedString(66) COMMENT 'The block hash' CODEC(ZSTD(1)),
    `author` Nullable(String) COMMENT 'The block author' CODEC(ZSTD(1)),
    `gas_used` Nullable(UInt64) COMMENT 'The block gas used, which after EIP-8037 is max(sum of execution gas, sum of state gas) over the transactions rather than the total of their gas_used' CODEC(DoubleDelta, ZSTD(1)),
    `gas_limit` UInt64 COMMENT 'The block gas limit' CODEC(DoubleDelta, ZSTD(1)),
    `extra_data` Nullable(String) COMMENT 'The block extra data in hex' CODEC(ZSTD(1)),
    `extra_data_string` Nullable(String) COMMENT 'The block extra data in UTF-8 string' CODEC(ZSTD(1)),
    `base_fee_per_gas` Nullable(UInt64) COMMENT 'The block base fee per gas' CODEC(DoubleDelta, ZSTD(1)),
    `parent_hash` FixedString(66) COMMENT 'The parent block hash' CODEC(ZSTD(1)),
    `state_root` Nullable(FixedString(66)) COMMENT 'The state root after executing the block' CODEC(ZSTD(1)),
    `blob_gas_used` Nullable(UInt64) COMMENT 'The blob gas used by the block (EIP-4844). Null before Cancun' CODEC(ZSTD(1)),
    `excess_blob_gas` Nullable(UInt64) COMMENT 'The excess blob gas of the block (EIP-4844). Null before Cancun' CODEC(ZSTD(1)),
    `parent_beacon_block_root` Nullable(FixedString(66)) COMMENT 'The beacon block root of the parent beacon block (EIP-4788). Null before Cancun' CODEC(ZSTD(1)),
    `requests_hash` Nullable(FixedString(66)) COMMENT 'The hash of the block''s execution requests (EIP-7685). Null before Prague' CODEC(ZSTD(1)),
    `block_access_list_hash` Nullable(FixedString(66)) COMMENT 'The hash of the block''s access list (EIP-7928). Null before Glamsterdam' CODEC(ZSTD(1)),
    `slot_number` Nullable(UInt64) COMMENT 'The consensus slot the block was proposed for (EIP-7843). Null before Glamsterdam' CODEC(ZSTD(1)),
    `transactions_root` Nullable(FixedString(66)) COMMENT 'The root of the block''s transaction trie' CODEC(ZSTD(1)),
    `receipts_root` Nullable(FixedString(66)) COMMENT 'The root of the block''s receipt trie' CODEC(ZSTD(1)),
    `logs_bloom` Nullable(String) COMMENT 'The bloom filter over the logs of the block, in hex' CODEC(ZSTD(1)),
    `mix_hash` Nullable(FixedString(66)) COMMENT 'The header''s mixHash. After the merge it carries prevRandao, the beacon chain''s randomness for the slot' CODEC(ZSTD(1)),
    `withdrawals_root` Nullable(FixedString(66)) COMMENT 'The root of the block''s withdrawal trie (EIP-4895). Null before Shanghai' CODEC(ZSTD(1)),
    `size` Nullable(UInt64) COMMENT 'The size of the block in bytes, as the node reports it' CODEC(DoubleDelta, ZSTD(1)),
    `transaction_count` UInt32 COMMENT 'The number of transactions in the block, so a reader can tell when rows of head_execution_transaction are missing' CODEC(ZSTD(1)),
    `log_count` Nullable(UInt32) COMMENT 'The number of logs in the block. Null when the collector''s node served no receipts for the block, which happens for a block it never adopted' CODEC(ZSTD(1)),
    `meta_client_name` LowCardinality(String) COMMENT 'Name of the collector that saw the block. Each collector keeps its own row, so one whose node served no receipts cannot replace another''s log_count',
    `meta_network_name` LowCardinality(String) COMMENT 'Ethereum network name'
)
ENGINE = ReplicatedReplacingMergeTree('/clickhouse/{installation}/{cluster}/tables/{shard}/{database}/{table}', '{replica}', updated_date_time)
PARTITION BY (meta_network_name, toYYYYMM(block_date_time))
ORDER BY (meta_network_name, block_number, block_hash, meta_client_name)
COMMENT 'Contains execution blocks collected at chain head, one row per block hash and collector, including blocks later orphaned. canonical_execution_block holds the finalized chain.';

CREATE TABLE IF NOT EXISTS head_execution_block ON CLUSTER '{cluster}'
AS head_execution_block_local
ENGINE = Distributed('{cluster}', currentDatabase(), 'head_execution_block_local', cityHash64(block_number, meta_network_name, block_hash))
COMMENT 'Contains execution blocks collected at chain head, one row per block hash and collector, including blocks later orphaned. canonical_execution_block holds the finalized chain.';

CREATE TABLE IF NOT EXISTS head_execution_transaction_local ON CLUSTER '{cluster}'
(
    `updated_date_time` DateTime COMMENT 'Timestamp when the record was last updated' CODEC(DoubleDelta, ZSTD(1)),
    `block_date_time` DateTime64(3) COMMENT 'The block timestamp' CODEC(DoubleDelta, ZSTD(1)),
    `block_number` UInt64 COMMENT 'The block number' CODEC(DoubleDelta, ZSTD(1)),
    `block_hash` FixedString(66) COMMENT 'The hash of the block that holds the transaction' CODEC(ZSTD(1)),
    `transaction_index` UInt64 COMMENT 'The transaction index' CODEC(DoubleDelta, ZSTD(1)),
    `transaction_hash` FixedString(66) COMMENT 'The transaction hash' CODEC(ZSTD(1)),
    `nonce` UInt64 COMMENT 'The transaction nonce' CODEC(ZSTD(1)),
    `from_address` String COMMENT 'The transaction from address' CODEC(ZSTD(1)),
    `to_address` Nullable(String) COMMENT 'The transaction to address' CODEC(ZSTD(1)),
    `value` UInt256 COMMENT 'The transaction value in wei' CODEC(ZSTD(1)),
    `input` Nullable(String) COMMENT 'The transaction input in hex' CODEC(ZSTD(1)),
    `gas_limit` UInt64 COMMENT 'The transaction gas limit' CODEC(ZSTD(1)),
    `gas_price` UInt128 COMMENT 'The transaction gas price' CODEC(ZSTD(1)),
    `transaction_type` UInt8 COMMENT 'The transaction type' CODEC(ZSTD(1)),
    `max_priority_fee_per_gas` UInt64 COMMENT 'The transaction max priority fee per gas' CODEC(ZSTD(1)),
    `max_fee_per_gas` UInt64 COMMENT 'The transaction max fee per gas' CODEC(ZSTD(1)),
    `n_input_bytes` UInt32 COMMENT 'The transaction input bytes' CODEC(ZSTD(1)),
    `n_input_zero_bytes` UInt32 COMMENT 'The transaction input zero bytes' CODEC(ZSTD(1)),
    `n_input_nonzero_bytes` UInt32 COMMENT 'The transaction input nonzero bytes' CODEC(ZSTD(1)),
    `max_priority_fee_per_gas_value` Nullable(UInt64) COMMENT 'The transaction max priority fee per gas. Null on a transaction type that signs a gas price instead, which is types 0 and 1' CODEC(ZSTD(1)),
    `max_fee_per_gas_value` Nullable(UInt64) COMMENT 'The transaction max fee per gas. Null on a transaction type that signs a gas price instead, which is types 0 and 1' CODEC(ZSTD(1)),
    `max_fee_per_blob_gas` Nullable(UInt64) COMMENT 'The transaction max fee per blob gas (EIP-4844). Null on a transaction that carries no blobs' CODEC(ZSTD(1)),
    `blob_versioned_hashes` Array(FixedString(66)) COMMENT 'The versioned hash of each blob the transaction carries (EIP-4844)' CODEC(ZSTD(1)),
    `authorization_chain_ids` Array(UInt256) COMMENT 'The chain ID of each EIP-7702 authorization in a set code transaction' CODEC(ZSTD(1)),
    `authorization_addresses` Array(FixedString(42)) COMMENT 'The address each EIP-7702 authorization delegates its authority''s code to' CODEC(ZSTD(1)),
    `authorization_nonces` Array(UInt64) COMMENT 'The authority nonce of each EIP-7702 authorization' CODEC(ZSTD(1)),
    `authorization_authorities` Array(String) COMMENT 'The account that signed each EIP-7702 authorization, recovered from its signature. Empty when the signature does not recover' CODEC(ZSTD(1)),
    `n_access_list_addresses` Nullable(UInt32) COMMENT 'The number of addresses in the transaction''s EIP-2930 access list. Null on a transaction type that signs no access list, which is type 0' CODEC(ZSTD(1)),
    `access_list_addresses` Array(FixedString(42)) COMMENT 'The addresses of the transaction''s EIP-2930 access list, in order' CODEC(ZSTD(1)),
    `access_list_storage_key_counts` Array(UInt32) COMMENT 'How many storage keys each address of the access list claims, in the same order as access_list_addresses' CODEC(ZSTD(1)),
    `access_list_storage_keys` Array(FixedString(66)) COMMENT 'The storage keys of the transaction''s EIP-2930 access list, belonging to the addresses in order' CODEC(ZSTD(1)),
    `meta_client_name` LowCardinality(String) COMMENT 'Name of the collector that wrote the row. Not part of the key: copies from several collectors collapse into one row',
    `meta_network_name` LowCardinality(String) COMMENT 'Ethereum network name'
)
ENGINE = ReplicatedReplacingMergeTree('/clickhouse/{installation}/{cluster}/tables/{shard}/{database}/{table}', '{replica}', updated_date_time)
PARTITION BY (meta_network_name, toYYYYMM(block_date_time))
ORDER BY (meta_network_name, block_number, block_hash, transaction_hash)
COMMENT 'Contains the transactions of execution blocks collected at chain head, keyed by block hash. Success and gas used come from head_execution_receipt.';

CREATE TABLE IF NOT EXISTS head_execution_transaction ON CLUSTER '{cluster}'
AS head_execution_transaction_local
ENGINE = Distributed('{cluster}', currentDatabase(), 'head_execution_transaction_local', cityHash64(block_number, meta_network_name, block_hash))
COMMENT 'Contains the transactions of execution blocks collected at chain head, keyed by block hash. Success and gas used come from head_execution_receipt.';

CREATE TABLE IF NOT EXISTS head_execution_receipt_local ON CLUSTER '{cluster}'
(
    `updated_date_time` DateTime COMMENT 'Timestamp when the record was last updated' CODEC(DoubleDelta, ZSTD(1)),
    `block_date_time` DateTime64(3) COMMENT 'The block timestamp' CODEC(DoubleDelta, ZSTD(1)),
    `block_number` UInt64 COMMENT 'The block number' CODEC(DoubleDelta, ZSTD(1)),
    `block_hash` FixedString(66) COMMENT 'The hash of the block that holds the transaction' CODEC(ZSTD(1)),
    `transaction_index` UInt64 COMMENT 'The transaction index' CODEC(DoubleDelta, ZSTD(1)),
    `transaction_hash` FixedString(66) COMMENT 'The transaction hash' CODEC(ZSTD(1)),
    `contract_address` Nullable(FixedString(42)) COMMENT 'The address the transaction created, set even when the creation reverted, which is what the node reports. Null on a transaction that created none' CODEC(ZSTD(1)),
    `cumulative_gas_used` UInt64 COMMENT 'The gas used by this transaction and every transaction before it in the block, as the receipt charges it. After EIP-8037 the last value of a block is not the block''s gas_used, which is max(sum of execution gas, sum of state gas): it can overstate it substantially' CODEC(DoubleDelta, ZSTD(1)),
    `gas_used` UInt64 COMMENT 'The gas used by the transaction' CODEC(DoubleDelta, ZSTD(1)),
    `effective_gas_price` Nullable(UInt64) COMMENT 'The gas price the transaction actually paid. Null when the node serves no effective gas price for the receipt' CODEC(ZSTD(1)),
    `blob_gas_used` Nullable(UInt64) COMMENT 'The blob gas used by the transaction (EIP-4844). Null on a transaction that carries no blobs' CODEC(ZSTD(1)),
    `blob_gas_price` Nullable(UInt64) COMMENT 'The price the transaction paid per blob gas (EIP-4844). Null on a transaction that carries no blobs' CODEC(ZSTD(1)),
    `logs_bloom` String COMMENT 'The bloom filter over the logs of the transaction, in hex' CODEC(ZSTD(1)),
    `status` Nullable(Bool) COMMENT 'Whether the transaction succeeded. Null when the node serves no status' CODEC(ZSTD(1)),
    `transaction_type` UInt8 COMMENT 'The transaction type' CODEC(ZSTD(1)),
    `meta_client_name` LowCardinality(String) COMMENT 'Name of the collector that wrote the row. Not part of the key: copies from several collectors collapse into one row',
    `meta_network_name` LowCardinality(String) COMMENT 'Ethereum network name'
)
ENGINE = ReplicatedReplacingMergeTree('/clickhouse/{installation}/{cluster}/tables/{shard}/{database}/{table}', '{replica}', updated_date_time)
PARTITION BY (meta_network_name, toYYYYMM(block_date_time))
ORDER BY (meta_network_name, block_number, block_hash, transaction_hash)
COMMENT 'Contains the receipts of execution blocks collected at chain head, keyed by block hash. A block the collector''s node never adopted has no receipts.';

CREATE TABLE IF NOT EXISTS head_execution_receipt ON CLUSTER '{cluster}'
AS head_execution_receipt_local
ENGINE = Distributed('{cluster}', currentDatabase(), 'head_execution_receipt_local', cityHash64(block_number, meta_network_name, block_hash))
COMMENT 'Contains the receipts of execution blocks collected at chain head, keyed by block hash. A block the collector''s node never adopted has no receipts.';

CREATE TABLE IF NOT EXISTS head_execution_logs_local ON CLUSTER '{cluster}'
(
    `updated_date_time` DateTime COMMENT 'Timestamp when the record was last updated' CODEC(DoubleDelta, ZSTD(1)),
    `block_date_time` DateTime64(3) COMMENT 'The block timestamp' CODEC(DoubleDelta, ZSTD(1)),
    `block_number` UInt64 COMMENT 'The block number' CODEC(DoubleDelta, ZSTD(1)),
    `block_hash` FixedString(66) COMMENT 'The hash of the block that holds the log' CODEC(ZSTD(1)),
    `transaction_index` UInt64 COMMENT 'The transaction index' CODEC(DoubleDelta, ZSTD(1)),
    `transaction_hash` FixedString(66) COMMENT 'The transaction hash associated with the log' CODEC(ZSTD(1)),
    `internal_index` UInt32 COMMENT 'The internal index of the log within the transaction' CODEC(DoubleDelta, ZSTD(1)),
    `log_index` UInt32 COMMENT 'The log index within the block' CODEC(DoubleDelta, ZSTD(1)),
    `address` String COMMENT 'The address associated with the log' CODEC(ZSTD(1)),
    `topic0` String COMMENT 'The first topic of the log' CODEC(ZSTD(1)),
    `topic1` Nullable(String) COMMENT 'The second topic of the log' CODEC(ZSTD(1)),
    `topic2` Nullable(String) COMMENT 'The third topic of the log' CODEC(ZSTD(1)),
    `topic3` Nullable(String) COMMENT 'The fourth topic of the log' CODEC(ZSTD(1)),
    `data` Nullable(String) COMMENT 'The data associated with the log' CODEC(ZSTD(1)),
    `meta_client_name` LowCardinality(String) COMMENT 'Name of the collector that wrote the row. Not part of the key: copies from several collectors collapse into one row',
    `meta_network_name` LowCardinality(String) COMMENT 'Ethereum network name'
)
ENGINE = ReplicatedReplacingMergeTree('/clickhouse/{installation}/{cluster}/tables/{shard}/{database}/{table}', '{replica}', updated_date_time)
PARTITION BY (meta_network_name, toYYYYMM(block_date_time))
ORDER BY (meta_network_name, block_number, block_hash, log_index)
COMMENT 'Contains the logs of execution blocks collected at chain head, keyed by block hash. A block the collector''s node never adopted has no logs.';

CREATE TABLE IF NOT EXISTS head_execution_logs ON CLUSTER '{cluster}'
AS head_execution_logs_local
ENGINE = Distributed('{cluster}', currentDatabase(), 'head_execution_logs_local', cityHash64(block_number, meta_network_name, block_hash))
COMMENT 'Contains the logs of execution blocks collected at chain head, keyed by block hash. A block the collector''s node never adopted has no logs.';
