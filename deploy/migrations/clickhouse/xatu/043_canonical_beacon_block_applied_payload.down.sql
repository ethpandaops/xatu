ALTER TABLE canonical_beacon_block ON CLUSTER '{cluster}'
    COMMENT COLUMN payload_present 'Whether the builder revealed the execution payload (Gloas+)',
    COMMENT COLUMN execution_payload_fee_recipient 'The recipient of the fee for this execution payload';

ALTER TABLE canonical_beacon_block_local ON CLUSTER '{cluster}'
    COMMENT COLUMN payload_present 'Whether the builder revealed the execution payload (Gloas+)',
    COMMENT COLUMN execution_payload_fee_recipient 'The recipient of the fee for this execution payload';
