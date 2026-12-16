-- Drop cannon PQ (EIP-8205) validator and builder preregistration table.

-- preregistration
DROP TABLE IF EXISTS canonical_beacon_state_preregistration ON CLUSTER '{cluster}' SYNC;
DROP TABLE IF EXISTS canonical_beacon_state_preregistration_local ON CLUSTER '{cluster}' SYNC;
