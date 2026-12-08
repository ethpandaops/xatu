-- The Glamsterdam coverage the EL cannon gains in one migration: six block
-- access list tables, code diffs, the rest of the block header, fee caps that
-- can be absent, receipts, withdrawals, the rest of a typed transaction and the
-- EIP-8037 gas split. They were written as six migrations and are applied as
-- one, because none of them has been released and every deriver they serve
-- lands together.
--
-- No comment in this file may contain a semicolon: the migration runner splits
-- statements on it, and a semicolon inside a comment hands ClickHouse an empty
-- query and fails the migration. The lint does not catch it, only a real run.
--
-- It is one migration version, so a failure part way leaves the set dirty and
-- the next run refuses to continue. Every statement here is idempotent, so the
-- recovery is `migrate force 41` with the golang-migrate CLI against the same
-- database and set, then applying it again.
--
-- The sections run in the order their dependencies need: a table before the
-- columns added to it, and the gas split last, because it comments columns the
-- sections above create.
--
-- Every address column here holds lower-case hex, as the execution tables
-- already do: the withdrawal address, a receipt's contract address, the
-- addresses of a block access list and the EIP-7702 authorisation columns. The
-- consensus tables hold the same addresses EIP-55 checksummed, so comparing
-- the two sides needs lower() on that side, and an address pasted from a block
-- explorer matches nothing here until it is lower-cased.

------------------------------------------------------------------------
-- EIP-7928 block access lists (Glamsterdam): six tables, one per kind of
-- change the list records, all answered by one eth_getBlockAccessList per
-- block.
------------------------------------------------------------------------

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
        COMMENT 'The hash of the block''s access list (EIP-7928). Null before Glamsterdam, and on rows derived before this column existed' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS slot_number Nullable(UInt64)
        COMMENT 'The consensus slot the block was proposed for (EIP-7843). Null before Glamsterdam, and on rows derived before this column existed' CODEC(ZSTD(1));

ALTER TABLE canonical_execution_block ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS parent_beacon_block_root Nullable(FixedString(66))
        COMMENT 'The beacon block root of the parent beacon block (EIP-4788). Null before Cancun, and on rows derived before this column existed' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS requests_hash Nullable(FixedString(66))
        COMMENT 'The hash of the block''s execution requests (EIP-7685). Null before Prague, and on rows derived before this column existed' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS block_access_list_hash Nullable(FixedString(66))
        COMMENT 'The hash of the block''s access list (EIP-7928). Null before Glamsterdam, and on rows derived before this column existed' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS slot_number Nullable(UInt64)
        COMMENT 'The consensus slot the block was proposed for (EIP-7843). Null before Glamsterdam, and on rows derived before this column existed' CODEC(ZSTD(1));

-- The EIP-7928 block access list of a block, as the five kinds of entry it
-- carries. A block access list records the state a block touched and the value
-- each touch left behind, so these hold post-execution values and no
-- pre-values, which is what separates them from canonical_execution_*_diffs.
--
-- block_access_index is the position of the access within the block, and it is
-- not the transaction index: 0 is the phase before the block's transactions,
-- 1 to n is the nth transaction, so it is transaction_index + 1, and n + 1 is
-- the phase after them. Joining it against transaction_index matches rows and
-- attributes every change to the wrong transaction. Together with the account
-- address, and the slot where there is one, it identifies a change, so the
-- sorting keys need no surrogate index. The system phases have no transaction,
-- so their transaction_index and transaction_hash are null.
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
    `block_access_index` UInt64 COMMENT 'The index of the access within the block access list: 0 is the phase before the block''s transactions, 1 to n is the nth transaction, so transaction_index + 1, and n + 1 is the phase after them' CODEC(DoubleDelta, ZSTD(1)),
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
    `block_access_index` UInt64 COMMENT 'The index of the access within the block access list: 0 is the phase before the block''s transactions, 1 to n is the nth transaction, so transaction_index + 1, and n + 1 is the phase after them' CODEC(DoubleDelta, ZSTD(1)),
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
    `block_access_index` UInt64 COMMENT 'The index of the access within the block access list: 0 is the phase before the block''s transactions, 1 to n is the nth transaction, so transaction_index + 1, and n + 1 is the phase after them' CODEC(DoubleDelta, ZSTD(1)),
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
    `block_access_index` UInt64 COMMENT 'The index of the access within the block access list: 0 is the phase before the block''s transactions, 1 to n is the nth transaction, so transaction_index + 1, and n + 1 is the phase after them' CODEC(DoubleDelta, ZSTD(1)),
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

------------------------------------------------------------------------
-- Code diffs: the fourth state diff, and the only execution-layer trace of an
-- EIP-7702 delegation.
------------------------------------------------------------------------

-- Code changes, the state diff the other three diff tables have no counterpart
-- for. It is where an EIP-7702 delegation's effect lands: setting one writes
-- 0xef0100 followed by the delegate address as the account's code, replacing
-- one writes different code over it, and clearing one writes empty code. The
-- authorisation a transaction signed is in canonical_execution_transaction's
-- authorization_* columns, which this migration adds, and on the consensus
-- side in canonical_beacon_block_execution_transaction. Both are the intent
-- rather than the effect. canonical_execution_bal_code_changes, which this
-- migration also creates, records the same effect from a block access list
-- after Glamsterdam.
--
-- A transaction the deriver collected and that has no row here changed no
-- account code, which covers a contract created and self-destructed within the
-- same transaction: it starts and ends with empty code, so it is not a diff. A
-- block the deriver has not reached has no rows for a different reason.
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

------------------------------------------------------------------------
-- The rest of the block header on canonical_execution_block.
------------------------------------------------------------------------

-- New columns are appended (no AFTER) so the generated pkg/proto/clickhouse
-- field numbers of existing columns stay stable.

-- canonical_execution_block: the rest of the block header. Nullable like the
-- columns migration 021 added, because the blocks already in the table were
-- derived before these were collected.
ALTER TABLE canonical_execution_block_local ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS transactions_root Nullable(FixedString(66))
        COMMENT 'The root of the block''s transaction trie. Null and on rows derived before this column existed' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS receipts_root Nullable(FixedString(66))
        COMMENT 'The root of the block''s receipt trie. Null and on rows derived before this column existed' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS logs_bloom Nullable(String)
        COMMENT 'The bloom filter over the logs of the block, in hex. Null and on rows derived before this column existed' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS mix_hash Nullable(FixedString(66))
        COMMENT 'The header''s mixHash. After the merge it carries prevRandao, the beacon chain''s randomness for the slot, and before it the proof-of-work mix hash. Null and on rows derived before this column existed' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS withdrawals_root Nullable(FixedString(66))
        COMMENT 'The root of the block''s withdrawal trie (EIP-4895). Null before Shanghai, and on rows derived before this column existed' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS size Nullable(UInt64)
        COMMENT 'The size of the block in bytes, as the node reports it. Null and on rows derived before this column existed' CODEC(DoubleDelta, ZSTD(1));

ALTER TABLE canonical_execution_block ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS transactions_root Nullable(FixedString(66))
        COMMENT 'The root of the block''s transaction trie. Null and on rows derived before this column existed' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS receipts_root Nullable(FixedString(66))
        COMMENT 'The root of the block''s receipt trie. Null and on rows derived before this column existed' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS logs_bloom Nullable(String)
        COMMENT 'The bloom filter over the logs of the block, in hex. Null and on rows derived before this column existed' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS mix_hash Nullable(FixedString(66))
        COMMENT 'The header''s mixHash. After the merge it carries prevRandao, the beacon chain''s randomness for the slot, and before it the proof-of-work mix hash. Null and on rows derived before this column existed' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS withdrawals_root Nullable(FixedString(66))
        COMMENT 'The root of the block''s withdrawal trie (EIP-4895). Null before Shanghai, and on rows derived before this column existed' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS size Nullable(UInt64)
        COMMENT 'The size of the block in bytes, as the node reports it. Null and on rows derived before this column existed' CODEC(DoubleDelta, ZSTD(1));

------------------------------------------------------------------------
-- The two fee caps as values that can be absent, beside the UInt64 columns
-- that cannot say whether a zero is a cap or no cap.
------------------------------------------------------------------------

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
-- the confusion these columns exist to remove, moved onto the wire.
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

------------------------------------------------------------------------
-- Receipts and withdrawals as their own tables, and the rest of what a typed
-- transaction signs on canonical_execution_transaction.
------------------------------------------------------------------------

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
    `cumulative_gas_used` UInt64 COMMENT 'The gas used by this transaction and every transaction before it in the block, as the receipt charges it. After EIP-8037 the last value of a block is not the block''s gas_used, which is max(sum of execution gas, sum of state gas): it can overstate it substantially' CODEC(DoubleDelta, ZSTD(1)),
    `gas_used` UInt64 COMMENT 'The gas used by the transaction' CODEC(DoubleDelta, ZSTD(1)),
    `effective_gas_price` Nullable(UInt64) COMMENT 'The gas price the transaction actually paid. Null when the node serves no effective gas price for the receipt' CODEC(ZSTD(1)),
    `blob_gas_used` Nullable(UInt64) COMMENT 'The blob gas used by the transaction (EIP-4844). Null on a transaction that carries no blobs' CODEC(ZSTD(1)),
    `blob_gas_price` Nullable(UInt64) COMMENT 'The price the transaction paid per blob gas (EIP-4844). With blob_gas_used, what the blobs cost. Null on a transaction that carries no blobs' CODEC(ZSTD(1)),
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
    `validator_index` UInt64 COMMENT 'The index of the validator the withdrawal pays out, except on a builder payment (EIP-7732), which the consensus layer encodes as 1099511627776 + the builder index. A value at or above 1099511627776 is a builder, and subtracting it gives the builder index. Grouping by this column without that rule attributes most of a block''s withdrawn gwei to validators that do not exist' CODEC(DoubleDelta, ZSTD(1)),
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

------------------------------------------------------------------------
-- The EIP-8037 execution and state gas split, which no receipt or block field
-- carries, and the comments the fork changes the meaning of.
------------------------------------------------------------------------

-- EIP-8037 meters execution and state separately and makes a block's gas_used
-- the larger of the two sums, while a receipt charges one figure that is
-- neither sum, so canonical_execution_block.gas_used and the gas_used of the transactions in it
-- stop reconciling: the block holds max(execution, state) while a receipt keeps
-- charging one number for the transaction. This table is the only place the
-- split exists, because no receipt or block field carries it. It comes from the
-- top-level frame of the call tracer, one row per transaction.
--
-- The dimensions are not shares of gas_used and do not add up to it. What holds
-- is the block identity: a block's gas_used is the larger of the two sums over
-- its transactions -- but only when every transaction of the block reported a
-- split, because sum() skips nulls and a single missing row leaves a hole the
-- identity cannot show.
--
-- It is its own table and its own deriver because the collection calls
-- debug_traceBlockByNumber, which not every node serves.
CREATE TABLE IF NOT EXISTS canonical_execution_transaction_gas_local ON CLUSTER '{cluster}'
(
    `updated_date_time` DateTime COMMENT 'Timestamp when the record was last updated' CODEC(DoubleDelta, ZSTD(1)),
    `block_number` UInt64 COMMENT 'The block number' CODEC(DoubleDelta, ZSTD(1)),
    `transaction_index` UInt64 COMMENT 'The transaction index' CODEC(DoubleDelta, ZSTD(1)),
    `transaction_hash` FixedString(66) COMMENT 'The transaction hash' CODEC(ZSTD(1)),
    `gas_used` UInt64 COMMENT 'The gas the top-level call frame reports, which an EIP-8037 node reports as the gas the receipt charges. A node without the EIP-8037 trace fields can report the frame''s own figure instead, which is the receipt''s less the refund, so prefer canonical_execution_receipt.gas_used where the two disagree' CODEC(DoubleDelta, ZSTD(1)),
    `execution_gas_used` Nullable(UInt64) COMMENT 'What the transaction contributed to the block''s execution dimension (EIP-8037), before gas_refund is taken off it. Not a share of gas_used, and not an amount that adds up to it with state_gas_used. Null when the node does not report the split, which is every block before the fork and any node without the EIP-8037 trace fields' CODEC(ZSTD(1)),
    `state_gas_used` Nullable(UInt64) COMMENT 'What the transaction contributed to the block''s state dimension (EIP-8037), with state_gas_refund already taken off it, unlike execution_gas_used. Null when the node does not report the split, which is every block before the fork and any node without the EIP-8037 trace fields' CODEC(ZSTD(1)),
    `gas_refund` Nullable(UInt64) COMMENT 'The transaction''s execution gas refund (EIP-8037), which execution_gas_used does not have taken off it. Null when the node does not report the split, which is every block before the fork and any node without the EIP-8037 trace fields' CODEC(ZSTD(1)),
    `state_gas_refund` Nullable(UInt64) COMMENT 'The transaction''s state gas refund (EIP-8037), which state_gas_used already has taken off it, so subtracting it again understates the state dimension. No client is known to report it yet, so it is null on every row so far. Null when the node does not report the split, which is every block before the fork and any node without the EIP-8037 trace fields' CODEC(ZSTD(1)),
    `meta_network_name` LowCardinality(String) COMMENT 'Ethereum network name'
)
ENGINE = ReplicatedReplacingMergeTree('/clickhouse/{installation}/{cluster}/tables/{shard}/{database}/{table}', '{replica}', updated_date_time)
PARTITION BY (meta_network_name, intDiv(block_number, 5000000))
ORDER BY (meta_network_name, block_number, transaction_hash)
COMMENT 'Contains the execution and state gas of each canonical execution transaction (EIP-8037). The only place the split exists: canonical_execution_block.gas_used is max(execution, state) and canonical_execution_transaction.gas_used is what the receipt charges, which is not their sum';

CREATE TABLE IF NOT EXISTS canonical_execution_transaction_gas ON CLUSTER '{cluster}'
AS canonical_execution_transaction_gas_local
ENGINE = Distributed('{cluster}', currentDatabase(), 'canonical_execution_transaction_gas_local', cityHash64(block_number, meta_network_name, transaction_hash))
COMMENT 'Contains the execution and state gas of each canonical execution transaction (EIP-8037). The only place the split exists: canonical_execution_block.gas_used is max(execution, state) and canonical_execution_transaction.gas_used is what the receipt charges, which is not their sum';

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
