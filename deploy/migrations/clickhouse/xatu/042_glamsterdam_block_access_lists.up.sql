-- New columns are appended (no AFTER) so the generated pkg/proto/clickhouse
-- field numbers of existing columns stay stable.

-- canonical_execution_block: the Glamsterdam header fields, and the two older
-- ones the table never had. Null on a block the deriver collected before the
-- column existed, and on a block before the fork that introduced the field.
ALTER TABLE canonical_execution_block_local ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS parent_beacon_block_root Nullable(FixedString(66))
        COMMENT 'The beacon block root of the parent beacon block (EIP-4788). Null before Cancun, and on rows derived before this column existed' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS requests_hash Nullable(FixedString(66))
        COMMENT 'The hash of the block''s execution requests (EIP-7685). Null before Prague, and on rows derived before this column existed' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS block_access_list_hash Nullable(FixedString(66))
        COMMENT 'The hash of the block''s access list (EIP-7928). Null before Glamsterdam' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS slot_number Nullable(UInt64)
        COMMENT 'The consensus slot the block was proposed for (EIP-7843). Null before Glamsterdam' CODEC(ZSTD(1));

ALTER TABLE canonical_execution_block ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS parent_beacon_block_root Nullable(FixedString(66))
        COMMENT 'The beacon block root of the parent beacon block (EIP-4788). Null before Cancun, and on rows derived before this column existed' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS requests_hash Nullable(FixedString(66))
        COMMENT 'The hash of the block''s execution requests (EIP-7685). Null before Prague, and on rows derived before this column existed' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS block_access_list_hash Nullable(FixedString(66))
        COMMENT 'The hash of the block''s access list (EIP-7928). Null before Glamsterdam' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS slot_number Nullable(UInt64)
        COMMENT 'The consensus slot the block was proposed for (EIP-7843). Null before Glamsterdam' CODEC(ZSTD(1));

-- The EIP-7928 block access list of a block, as the five kinds of entry it
-- carries. A block access list records the state a block touched and the value
-- each touch left behind, so these hold post-execution values and no
-- pre-values, which is what separates them from canonical_execution_*_diffs.
--
-- block_access_index is the position of the access within the block. Together
-- with the account address, and the slot where there is one, it identifies a
-- change, so the sorting keys need no surrogate index. The system phases
-- before and after a block's transactions have no transaction, so their
-- transaction_index and transaction_hash are null.
CREATE TABLE IF NOT EXISTS canonical_execution_bal_accounts_local ON CLUSTER '{cluster}'
(
    `updated_date_time` DateTime COMMENT 'Timestamp when the record was last updated' CODEC(DoubleDelta, ZSTD(1)),
    `block_number` UInt64 COMMENT 'The block number' CODEC(DoubleDelta, ZSTD(1)),
    `address` String COMMENT 'The account the block access list names' CODEC(ZSTD(1)),
    `n_storage_changes` UInt32 COMMENT 'Storage changes the block made to the account, counted per change rather than per slot' CODEC(DoubleDelta, ZSTD(1)),
    `n_storage_reads` UInt32 COMMENT 'Storage slots of the account the block read without changing' CODEC(DoubleDelta, ZSTD(1)),
    `n_balance_changes` UInt32 COMMENT 'Balance changes the block made to the account' CODEC(DoubleDelta, ZSTD(1)),
    `n_nonce_changes` UInt32 COMMENT 'Nonce changes the block made to the account' CODEC(DoubleDelta, ZSTD(1)),
    `n_code_changes` UInt32 COMMENT 'Code changes the block made to the account' CODEC(DoubleDelta, ZSTD(1)),
    `meta_network_name` LowCardinality(String) COMMENT 'Ethereum network name'
)
ENGINE = ReplicatedReplacingMergeTree('/clickhouse/{installation}/{cluster}/tables/{shard}/{database}/{table}', '{replica}', updated_date_time)
PARTITION BY (meta_network_name, intDiv(block_number, 5000000))
ORDER BY (meta_network_name, block_number, address)
COMMENT 'Contains every account a block access list names, including the ones the block only touched, whose counts are all zero.';

CREATE TABLE IF NOT EXISTS canonical_execution_bal_storage_changes_local ON CLUSTER '{cluster}'
(
    `updated_date_time` DateTime COMMENT 'Timestamp when the record was last updated' CODEC(DoubleDelta, ZSTD(1)),
    `block_number` UInt64 COMMENT 'The block number' CODEC(DoubleDelta, ZSTD(1)),
    `block_access_index` UInt64 COMMENT 'The index of the access within the block access list' CODEC(DoubleDelta, ZSTD(1)),
    `transaction_index` Nullable(UInt64) COMMENT 'The transaction index of the access. Null for the system phases before and after the block''s transactions' CODEC(DoubleDelta, ZSTD(1)),
    `transaction_hash` Nullable(FixedString(66)) COMMENT 'The transaction hash of the access. Null for the system phases before and after the block''s transactions' CODEC(ZSTD(1)),
    `address` String COMMENT 'The account whose storage changed' CODEC(ZSTD(1)),
    `slot` String COMMENT 'The storage slot key' CODEC(ZSTD(1)),
    `new_value` String COMMENT 'The value the slot holds after the access' CODEC(ZSTD(1)),
    `meta_network_name` LowCardinality(String) COMMENT 'Ethereum network name'
)
ENGINE = ReplicatedReplacingMergeTree('/clickhouse/{installation}/{cluster}/tables/{shard}/{database}/{table}', '{replica}', updated_date_time)
PARTITION BY (meta_network_name, intDiv(block_number, 5000000))
ORDER BY (meta_network_name, block_number, block_access_index, address, slot)
COMMENT 'Contains canonical execution block access list storage changes data.';

CREATE TABLE IF NOT EXISTS canonical_execution_bal_storage_reads_local ON CLUSTER '{cluster}'
(
    `updated_date_time` DateTime COMMENT 'Timestamp when the record was last updated' CODEC(DoubleDelta, ZSTD(1)),
    `block_number` UInt64 COMMENT 'The block number' CODEC(DoubleDelta, ZSTD(1)),
    `address` String COMMENT 'The account whose storage was read' CODEC(ZSTD(1)),
    `slot` String COMMENT 'The storage slot key' CODEC(ZSTD(1)),
    `meta_network_name` LowCardinality(String) COMMENT 'Ethereum network name'
)
ENGINE = ReplicatedReplacingMergeTree('/clickhouse/{installation}/{cluster}/tables/{shard}/{database}/{table}', '{replica}', updated_date_time)
PARTITION BY (meta_network_name, intDiv(block_number, 5000000))
ORDER BY (meta_network_name, block_number, address, slot)
COMMENT 'Contains canonical execution block access list storage reads data. A read has no access index, so it is recorded once per block, account and slot.';

CREATE TABLE IF NOT EXISTS canonical_execution_bal_balance_changes_local ON CLUSTER '{cluster}'
(
    `updated_date_time` DateTime COMMENT 'Timestamp when the record was last updated' CODEC(DoubleDelta, ZSTD(1)),
    `block_number` UInt64 COMMENT 'The block number' CODEC(DoubleDelta, ZSTD(1)),
    `block_access_index` UInt64 COMMENT 'The index of the access within the block access list' CODEC(DoubleDelta, ZSTD(1)),
    `transaction_index` Nullable(UInt64) COMMENT 'The transaction index of the access. Null for the system phases before and after the block''s transactions' CODEC(DoubleDelta, ZSTD(1)),
    `transaction_hash` Nullable(FixedString(66)) COMMENT 'The transaction hash of the access. Null for the system phases before and after the block''s transactions' CODEC(ZSTD(1)),
    `address` String COMMENT 'The account whose balance changed' CODEC(ZSTD(1)),
    `new_balance` UInt256 COMMENT 'The balance the account holds after the access, in wei' CODEC(ZSTD(1)),
    `meta_network_name` LowCardinality(String) COMMENT 'Ethereum network name'
)
ENGINE = ReplicatedReplacingMergeTree('/clickhouse/{installation}/{cluster}/tables/{shard}/{database}/{table}', '{replica}', updated_date_time)
PARTITION BY (meta_network_name, intDiv(block_number, 5000000))
ORDER BY (meta_network_name, block_number, block_access_index, address)
COMMENT 'Contains canonical execution block access list balance changes data.';

CREATE TABLE IF NOT EXISTS canonical_execution_bal_nonce_changes_local ON CLUSTER '{cluster}'
(
    `updated_date_time` DateTime COMMENT 'Timestamp when the record was last updated' CODEC(DoubleDelta, ZSTD(1)),
    `block_number` UInt64 COMMENT 'The block number' CODEC(DoubleDelta, ZSTD(1)),
    `block_access_index` UInt64 COMMENT 'The index of the access within the block access list' CODEC(DoubleDelta, ZSTD(1)),
    `transaction_index` Nullable(UInt64) COMMENT 'The transaction index of the access. Null for the system phases before and after the block''s transactions' CODEC(DoubleDelta, ZSTD(1)),
    `transaction_hash` Nullable(FixedString(66)) COMMENT 'The transaction hash of the access. Null for the system phases before and after the block''s transactions' CODEC(ZSTD(1)),
    `address` String COMMENT 'The account whose nonce changed' CODEC(ZSTD(1)),
    `new_nonce` UInt64 COMMENT 'The nonce the account holds after the access' CODEC(DoubleDelta, ZSTD(1)),
    `meta_network_name` LowCardinality(String) COMMENT 'Ethereum network name'
)
ENGINE = ReplicatedReplacingMergeTree('/clickhouse/{installation}/{cluster}/tables/{shard}/{database}/{table}', '{replica}', updated_date_time)
PARTITION BY (meta_network_name, intDiv(block_number, 5000000))
ORDER BY (meta_network_name, block_number, block_access_index, address)
COMMENT 'Contains canonical execution block access list nonce changes data.';

CREATE TABLE IF NOT EXISTS canonical_execution_bal_code_changes_local ON CLUSTER '{cluster}'
(
    `updated_date_time` DateTime COMMENT 'Timestamp when the record was last updated' CODEC(DoubleDelta, ZSTD(1)),
    `block_number` UInt64 COMMENT 'The block number' CODEC(DoubleDelta, ZSTD(1)),
    `block_access_index` UInt64 COMMENT 'The index of the access within the block access list' CODEC(DoubleDelta, ZSTD(1)),
    `transaction_index` Nullable(UInt64) COMMENT 'The transaction index of the access. Null for the system phases before and after the block''s transactions' CODEC(DoubleDelta, ZSTD(1)),
    `transaction_hash` Nullable(FixedString(66)) COMMENT 'The transaction hash of the access. Null for the system phases before and after the block''s transactions' CODEC(ZSTD(1)),
    `address` String COMMENT 'The account whose code changed' CODEC(ZSTD(1)),
    `new_code` String COMMENT 'The code the account holds after the access, in hex' CODEC(ZSTD(1)),
    `meta_network_name` LowCardinality(String) COMMENT 'Ethereum network name'
)
ENGINE = ReplicatedReplacingMergeTree('/clickhouse/{installation}/{cluster}/tables/{shard}/{database}/{table}', '{replica}', updated_date_time)
PARTITION BY (meta_network_name, intDiv(block_number, 5000000))
ORDER BY (meta_network_name, block_number, block_access_index, address)
COMMENT 'Contains canonical execution block access list code changes data.';

CREATE TABLE IF NOT EXISTS canonical_execution_bal_accounts ON CLUSTER '{cluster}'
AS canonical_execution_bal_accounts_local
ENGINE = Distributed('{cluster}', currentDatabase(), 'canonical_execution_bal_accounts_local', cityHash64(block_number, meta_network_name, address))
COMMENT 'Contains every account a block access list names, including the ones the block only touched, whose counts are all zero.';

CREATE TABLE IF NOT EXISTS canonical_execution_bal_storage_changes ON CLUSTER '{cluster}'
AS canonical_execution_bal_storage_changes_local
ENGINE = Distributed('{cluster}', currentDatabase(), 'canonical_execution_bal_storage_changes_local', cityHash64(block_number, meta_network_name, address))
COMMENT 'Contains canonical execution block access list storage changes data.';

CREATE TABLE IF NOT EXISTS canonical_execution_bal_storage_reads ON CLUSTER '{cluster}'
AS canonical_execution_bal_storage_reads_local
ENGINE = Distributed('{cluster}', currentDatabase(), 'canonical_execution_bal_storage_reads_local', cityHash64(block_number, meta_network_name, address))
COMMENT 'Contains canonical execution block access list storage reads data. A read has no access index, so it is recorded once per block, account and slot.';

CREATE TABLE IF NOT EXISTS canonical_execution_bal_balance_changes ON CLUSTER '{cluster}'
AS canonical_execution_bal_balance_changes_local
ENGINE = Distributed('{cluster}', currentDatabase(), 'canonical_execution_bal_balance_changes_local', cityHash64(block_number, meta_network_name, address))
COMMENT 'Contains canonical execution block access list balance changes data.';

CREATE TABLE IF NOT EXISTS canonical_execution_bal_nonce_changes ON CLUSTER '{cluster}'
AS canonical_execution_bal_nonce_changes_local
ENGINE = Distributed('{cluster}', currentDatabase(), 'canonical_execution_bal_nonce_changes_local', cityHash64(block_number, meta_network_name, address))
COMMENT 'Contains canonical execution block access list nonce changes data.';

CREATE TABLE IF NOT EXISTS canonical_execution_bal_code_changes ON CLUSTER '{cluster}'
AS canonical_execution_bal_code_changes_local
ENGINE = Distributed('{cluster}', currentDatabase(), 'canonical_execution_bal_code_changes_local', cityHash64(block_number, meta_network_name, address))
COMMENT 'Contains canonical execution block access list code changes data.';
