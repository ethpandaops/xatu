-- New columns are appended (no AFTER) so the generated pkg/proto/clickhouse
-- field numbers of existing columns stay stable.

-- canonical_execution_block: the rest of the block header. Nullable like the
-- columns migration 021 added, because the blocks already in the table were
-- derived before these were collected.
ALTER TABLE canonical_execution_block_local ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS uncles_hash Nullable(FixedString(66))
        COMMENT 'The hash of the block''s uncle list (sha3Uncles). The empty-list hash on every post-merge block' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS transactions_root Nullable(FixedString(66))
        COMMENT 'The root of the block''s transaction trie' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS receipts_root Nullable(FixedString(66))
        COMMENT 'The root of the block''s receipt trie' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS logs_bloom Nullable(String)
        COMMENT 'The bloom filter over the logs of the block, in hex' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS mix_hash Nullable(FixedString(66))
        COMMENT 'The header''s mixHash. After the merge it carries prevRandao, the beacon chain''s randomness for the slot, and before it the proof-of-work mix hash' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS nonce Nullable(FixedString(18))
        COMMENT 'The header nonce, in hex. Zero on every post-merge block' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS withdrawals_root Nullable(FixedString(66))
        COMMENT 'The root of the block''s withdrawal trie (EIP-4895). Null before Shanghai' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS size Nullable(UInt64)
        COMMENT 'The size of the block in bytes, as the node reports it' CODEC(DoubleDelta, ZSTD(1)),
    ADD COLUMN IF NOT EXISTS difficulty Nullable(UInt64)
        COMMENT 'The block difficulty. Zero on every post-merge block' CODEC(DoubleDelta, ZSTD(1)),
    ADD COLUMN IF NOT EXISTS total_difficulty Nullable(UInt256)
        COMMENT 'The chain''s total difficulty at this block. Null when the node does not serve it, which geth stopped doing after the merge' CODEC(ZSTD(1));

ALTER TABLE canonical_execution_block ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS uncles_hash Nullable(FixedString(66))
        COMMENT 'The hash of the block''s uncle list (sha3Uncles). The empty-list hash on every post-merge block' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS transactions_root Nullable(FixedString(66))
        COMMENT 'The root of the block''s transaction trie' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS receipts_root Nullable(FixedString(66))
        COMMENT 'The root of the block''s receipt trie' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS logs_bloom Nullable(String)
        COMMENT 'The bloom filter over the logs of the block, in hex' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS mix_hash Nullable(FixedString(66))
        COMMENT 'The header''s mixHash. After the merge it carries prevRandao, the beacon chain''s randomness for the slot, and before it the proof-of-work mix hash' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS nonce Nullable(FixedString(18))
        COMMENT 'The header nonce, in hex. Zero on every post-merge block' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS withdrawals_root Nullable(FixedString(66))
        COMMENT 'The root of the block''s withdrawal trie (EIP-4895). Null before Shanghai' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS size Nullable(UInt64)
        COMMENT 'The size of the block in bytes, as the node reports it' CODEC(DoubleDelta, ZSTD(1)),
    ADD COLUMN IF NOT EXISTS difficulty Nullable(UInt64)
        COMMENT 'The block difficulty. Zero on every post-merge block' CODEC(DoubleDelta, ZSTD(1)),
    ADD COLUMN IF NOT EXISTS total_difficulty Nullable(UInt256)
        COMMENT 'The chain''s total difficulty at this block. Null when the node does not serve it, which geth stopped doing after the merge' CODEC(ZSTD(1));
