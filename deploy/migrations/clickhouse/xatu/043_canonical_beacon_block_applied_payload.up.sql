-- canonical_beacon_block: from Gloas cannon fills the execution_payload_*
-- columns from the payload the chain applied, so payload_present says which.
ALTER TABLE canonical_beacon_block_local ON CLUSTER '{cluster}'
    COMMENT COLUMN payload_present 'Whether the chain applied the execution payload: the builder revealed it and the next canonical block built on it, so an orphaned payload is false. The execution_payload_* columns hold that payload (Gloas+)';

ALTER TABLE canonical_beacon_block ON CLUSTER '{cluster}'
    COMMENT COLUMN payload_present 'Whether the chain applied the execution payload: the builder revealed it and the next canonical block built on it, so an orphaned payload is false. The execution_payload_* columns hold that payload (Gloas+)';
