ALTER TABLE canonical_beacon_state_builder ON CLUSTER '{cluster}'
    MODIFY COLUMN `pubkey` FixedString(98) COMMENT 'The public key of the builder' CODEC(ZSTD(1));

ALTER TABLE canonical_beacon_state_builder_local ON CLUSTER '{cluster}'
    MODIFY COLUMN `pubkey` FixedString(98) COMMENT 'The public key of the builder' CODEC(ZSTD(1));
