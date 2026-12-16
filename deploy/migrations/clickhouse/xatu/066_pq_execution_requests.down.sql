-- Drop cannon PQ (EIP-8205, EIP-8531) execution request tables.

-- builder_preregistration
DROP TABLE IF EXISTS canonical_beacon_block_execution_request_builder_preregistration ON CLUSTER '{cluster}' SYNC;
DROP TABLE IF EXISTS canonical_beacon_block_execution_request_builder_preregistration_local ON CLUSTER '{cluster}' SYNC;

-- validator_preregistration
DROP TABLE IF EXISTS canonical_beacon_block_execution_request_validator_preregistration ON CLUSTER '{cluster}' SYNC;
DROP TABLE IF EXISTS canonical_beacon_block_execution_request_validator_preregistration_local ON CLUSTER '{cluster}' SYNC;

-- voluntary_exit
DROP TABLE IF EXISTS canonical_beacon_block_execution_request_voluntary_exit ON CLUSTER '{cluster}' SYNC;
DROP TABLE IF EXISTS canonical_beacon_block_execution_request_voluntary_exit_local ON CLUSTER '{cluster}' SYNC;
