ALTER TABLE libp2p_gossipsub_aggregate_and_proof ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS attestation_data_index;

ALTER TABLE libp2p_gossipsub_aggregate_and_proof_local ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS attestation_data_index;
