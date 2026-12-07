-- New columns are appended (no AFTER) so the generated pkg/proto/clickhouse
-- field numbers of existing columns stay stable.

-- canonical_execution_block: the rest of the block header. Nullable like the
-- columns migration 021 added, because the blocks already in the table were
-- derived before these were collected.
ALTER TABLE canonical_execution_block_local ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS uncles_hash Nullable(String)
        COMMENT 'The hash of each uncle block this block includes, concatenated. Empty on every post-merge block, which can include none' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS transactions_root Nullable(FixedString(66))
        COMMENT 'The root of the block''s transaction trie' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS receipts_root Nullable(FixedString(66))
        COMMENT 'The root of the block''s receipt trie' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS logs_bloom Nullable(String)
        COMMENT 'The bloom filter over the logs of the block, in hex' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS mix_hash Nullable(FixedString(66))
        COMMENT 'The header''s mixHash. After the merge it carries prevRandao, the beacon chain''s randomness for the slot, and before it the proof-of-work mix hash' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS nonce Nullable(FixedString(18))
        COMMENT 'The header nonce, the proof-of-work solution. Zero on every post-merge block' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS withdrawals_root Nullable(FixedString(66))
        COMMENT 'The root of the block''s withdrawal trie (EIP-4895). Null before Shanghai' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS size Nullable(UInt64)
        COMMENT 'The size of the block in bytes, as the node reports it' CODEC(DoubleDelta, ZSTD(1)),
    ADD COLUMN IF NOT EXISTS difficulty Nullable(UInt64)
        COMMENT 'The proof-of-work difficulty of the block. Zero on every post-merge block' CODEC(DoubleDelta, ZSTD(1));

ALTER TABLE canonical_execution_block ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS uncles_hash Nullable(String)
        COMMENT 'The hash of each uncle block this block includes, concatenated. Empty on every post-merge block, which can include none' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS transactions_root Nullable(FixedString(66))
        COMMENT 'The root of the block''s transaction trie' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS receipts_root Nullable(FixedString(66))
        COMMENT 'The root of the block''s receipt trie' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS logs_bloom Nullable(String)
        COMMENT 'The bloom filter over the logs of the block, in hex' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS mix_hash Nullable(FixedString(66))
        COMMENT 'The header''s mixHash. After the merge it carries prevRandao, the beacon chain''s randomness for the slot, and before it the proof-of-work mix hash' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS nonce Nullable(FixedString(18))
        COMMENT 'The header nonce, the proof-of-work solution. Zero on every post-merge block' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS withdrawals_root Nullable(FixedString(66))
        COMMENT 'The root of the block''s withdrawal trie (EIP-4895). Null before Shanghai' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS size Nullable(UInt64)
        COMMENT 'The size of the block in bytes, as the node reports it' CODEC(DoubleDelta, ZSTD(1)),
    ADD COLUMN IF NOT EXISTS difficulty Nullable(UInt64)
        COMMENT 'The proof-of-work difficulty of the block. Zero on every post-merge block' CODEC(DoubleDelta, ZSTD(1));
