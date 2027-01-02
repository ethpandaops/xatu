DROP TABLE IF EXISTS canonical_beacon_state_pq_registration ON CLUSTER '{cluster}' SYNC;
DROP TABLE IF EXISTS canonical_beacon_state_pq_registration_local ON CLUSTER '{cluster}' SYNC;

ALTER TABLE canonical_beacon_block_execution_request_validator_pq_registration ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS sweep_threshold;

ALTER TABLE canonical_beacon_block_execution_request_validator_pq_registration_local ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS sweep_threshold;
