DROP TABLE IF EXISTS libp2p_gossipsub_attester_slashing ON CLUSTER '{cluster}' SYNC;
DROP TABLE IF EXISTS libp2p_gossipsub_attester_slashing_local ON CLUSTER '{cluster}' SYNC;

DROP TABLE IF EXISTS libp2p_gossipsub_proposer_slashing ON CLUSTER '{cluster}' SYNC;
DROP TABLE IF EXISTS libp2p_gossipsub_proposer_slashing_local ON CLUSTER '{cluster}' SYNC;

DROP TABLE IF EXISTS libp2p_gossipsub_voluntary_exit ON CLUSTER '{cluster}' SYNC;
DROP TABLE IF EXISTS libp2p_gossipsub_voluntary_exit_local ON CLUSTER '{cluster}' SYNC;

DROP TABLE IF EXISTS libp2p_gossipsub_bls_to_execution_change ON CLUSTER '{cluster}' SYNC;
DROP TABLE IF EXISTS libp2p_gossipsub_bls_to_execution_change_local ON CLUSTER '{cluster}' SYNC;
