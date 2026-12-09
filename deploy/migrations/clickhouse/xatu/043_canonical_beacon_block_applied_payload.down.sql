ALTER TABLE canonical_beacon_block ON CLUSTER '{cluster}'
    COMMENT COLUMN payload_present 'Whether the builder revealed the execution payload (Gloas+)';

ALTER TABLE canonical_beacon_block_local ON CLUSTER '{cluster}'
    COMMENT COLUMN payload_present 'Whether the builder revealed the execution payload (Gloas+)';
