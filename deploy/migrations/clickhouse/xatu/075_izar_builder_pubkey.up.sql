-- Izar builders have a 40-byte XMSS key. FixedString(98) is the length of a BLS
-- key, so queries return the shorter one with 16 NUL bytes behind it.
ALTER TABLE canonical_beacon_state_builder_local ON CLUSTER '{cluster}'
    MODIFY COLUMN `pubkey` String COMMENT 'The public key of the builder, a BLS key before Izar and an XMSS key from then on' CODEC(ZSTD(1));

ALTER TABLE canonical_beacon_state_builder ON CLUSTER '{cluster}'
    MODIFY COLUMN `pubkey` String COMMENT 'The public key of the builder, a BLS key before Izar and an XMSS key from then on' CODEC(ZSTD(1));
