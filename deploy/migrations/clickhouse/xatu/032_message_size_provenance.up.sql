ALTER TABLE libp2p_gossipsub_beacon_block_local ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS message_size_compressed Nullable(UInt32) COMMENT 'Snappy-compressed size of the message in bytes, NULL when unknown' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS message_size_uncompressed Nullable(UInt32) COMMENT 'Decompressed size of the message in bytes, NULL when unknown' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS message_size_source Nullable(String) COMMENT 'Which size message_size holds: snappy_cache (compressed) or decompressed_fallback (decompressed), NULL when unknown' CODEC(ZSTD(1));

ALTER TABLE libp2p_gossipsub_beacon_block ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS message_size_compressed Nullable(UInt32) COMMENT 'Snappy-compressed size of the message in bytes, NULL when unknown' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS message_size_uncompressed Nullable(UInt32) COMMENT 'Decompressed size of the message in bytes, NULL when unknown' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS message_size_source Nullable(String) COMMENT 'Which size message_size holds: snappy_cache (compressed) or decompressed_fallback (decompressed), NULL when unknown' CODEC(ZSTD(1));

ALTER TABLE libp2p_gossipsub_aggregate_and_proof_local ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS message_size_compressed Nullable(UInt32) COMMENT 'Snappy-compressed size of the message in bytes, NULL when unknown' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS message_size_uncompressed Nullable(UInt32) COMMENT 'Decompressed size of the message in bytes, NULL when unknown' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS message_size_source Nullable(String) COMMENT 'Which size message_size holds: snappy_cache (compressed) or decompressed_fallback (decompressed), NULL when unknown' CODEC(ZSTD(1));

ALTER TABLE libp2p_gossipsub_aggregate_and_proof ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS message_size_compressed Nullable(UInt32) COMMENT 'Snappy-compressed size of the message in bytes, NULL when unknown' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS message_size_uncompressed Nullable(UInt32) COMMENT 'Decompressed size of the message in bytes, NULL when unknown' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS message_size_source Nullable(String) COMMENT 'Which size message_size holds: snappy_cache (compressed) or decompressed_fallback (decompressed), NULL when unknown' CODEC(ZSTD(1));

ALTER TABLE libp2p_gossipsub_execution_payload_envelope_local ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS message_size_compressed Nullable(UInt32) COMMENT 'Snappy-compressed size of the message in bytes, NULL when unknown' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS message_size_uncompressed Nullable(UInt32) COMMENT 'Decompressed size of the message in bytes, NULL when unknown' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS message_size_source Nullable(String) COMMENT 'Which size message_size holds: snappy_cache (compressed) or decompressed_fallback (decompressed), NULL when unknown' CODEC(ZSTD(1));

ALTER TABLE libp2p_gossipsub_execution_payload_envelope ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS message_size_compressed Nullable(UInt32) COMMENT 'Snappy-compressed size of the message in bytes, NULL when unknown' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS message_size_uncompressed Nullable(UInt32) COMMENT 'Decompressed size of the message in bytes, NULL when unknown' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS message_size_source Nullable(String) COMMENT 'Which size message_size holds: snappy_cache (compressed) or decompressed_fallback (decompressed), NULL when unknown' CODEC(ZSTD(1));
