-- Preserve original payload votes without changing the legacy committee_index column.
-- Existing rows remain NULL: their discarded value cannot be recovered.

ALTER TABLE libp2p_gossipsub_aggregate_and_proof_local ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS attestation_data_index Nullable(UInt64) COMMENT 'Original Gloas/PQ AttestationData.index before committee projection (0 or 1 for valid payload votes), NULL for pre-Gloas or unavailable data';

ALTER TABLE libp2p_gossipsub_aggregate_and_proof ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS attestation_data_index Nullable(UInt64) COMMENT 'Original Gloas/PQ AttestationData.index before committee projection (0 or 1 for valid payload votes), NULL for pre-Gloas or unavailable data';
