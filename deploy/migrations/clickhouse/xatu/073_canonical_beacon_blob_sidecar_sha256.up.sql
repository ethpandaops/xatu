-- canonical_beacon_blob_sidecar: a hash of each blob's content.
--
-- No semicolon may appear in this file except at the end of a statement, in a
-- comment or inside a COMMENT string: the migration runner splits statements on
-- every one.
ALTER TABLE canonical_beacon_blob_sidecar_local ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS `blob_sha256` String COMMENT 'SHA-256 of the blob. Empty on rows written before cannon recorded it' CODEC(ZSTD(1)) AFTER blob_empty_size;

ALTER TABLE canonical_beacon_blob_sidecar ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS `blob_sha256` String COMMENT 'SHA-256 of the blob. Empty on rows written before cannon recorded it' CODEC(ZSTD(1)) AFTER blob_empty_size;
