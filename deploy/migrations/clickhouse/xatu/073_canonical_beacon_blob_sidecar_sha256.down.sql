ALTER TABLE canonical_beacon_blob_sidecar ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS `blob_sha256`;

ALTER TABLE canonical_beacon_blob_sidecar_local ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS `blob_sha256`;
