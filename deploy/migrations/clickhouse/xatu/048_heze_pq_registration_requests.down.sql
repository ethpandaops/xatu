-- Drop cannon Heze (EIP-8483) PQ registration execution request tables.

-- builder_pq_registration
DROP TABLE IF EXISTS canonical_beacon_block_execution_request_builder_pq_registration ON CLUSTER '{cluster}' SYNC;
DROP TABLE IF EXISTS canonical_beacon_block_execution_request_builder_pq_registration_local ON CLUSTER '{cluster}' SYNC;

-- validator_pq_registration
DROP TABLE IF EXISTS canonical_beacon_block_execution_request_validator_pq_registration ON CLUSTER '{cluster}' SYNC;
DROP TABLE IF EXISTS canonical_beacon_block_execution_request_validator_pq_registration_local ON CLUSTER '{cluster}' SYNC;
