-- Drop cannon Orbit (EIP-8558) attesting set tables.

-- attesting_set_member
DROP TABLE IF EXISTS canonical_beacon_state_attesting_set_member ON CLUSTER '{cluster}' SYNC;
DROP TABLE IF EXISTS canonical_beacon_state_attesting_set_member_local ON CLUSTER '{cluster}' SYNC;

-- attesting_set
DROP TABLE IF EXISTS canonical_beacon_state_attesting_set ON CLUSTER '{cluster}' SYNC;
DROP TABLE IF EXISTS canonical_beacon_state_attesting_set_local ON CLUSTER '{cluster}' SYNC;
