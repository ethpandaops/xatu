-- canonical_beacon_block: from Gloas cannon fills the execution_payload_*
-- columns from the payload the chain applied, so payload_present says which.
ALTER TABLE canonical_beacon_block_local ON CLUSTER '{cluster}'
    COMMENT COLUMN payload_present 'Whether the chain applied the execution payload (Gloas+): the builder revealed it and the next canonical block built on it, so an orphaned payload is false, and the execution_payload_* columns hold that payload',
    COMMENT COLUMN execution_payload_fee_recipient 'The fee recipient of the execution payload, which from Gloas is the builder for a builder''s payload (the builder pays the proposer through a builder withdrawal)';

ALTER TABLE canonical_beacon_block ON CLUSTER '{cluster}'
    COMMENT COLUMN payload_present 'Whether the chain applied the execution payload (Gloas+): the builder revealed it and the next canonical block built on it, so an orphaned payload is false, and the execution_payload_* columns hold that payload',
    COMMENT COLUMN execution_payload_fee_recipient 'The fee recipient of the execution payload, which from Gloas is the builder for a builder''s payload (the builder pays the proposer through a builder withdrawal)';
