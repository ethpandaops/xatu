-- Drop cannon PQ (EIP-8558) attesting set roles and XMSS signature counts.

-- pq_attestation_summary
DROP TABLE IF EXISTS canonical_beacon_block_pq_attestation_summary ON CLUSTER '{cluster}' SYNC;
DROP TABLE IF EXISTS canonical_beacon_block_pq_attestation_summary_local ON CLUSTER '{cluster}' SYNC;

ALTER TABLE canonical_beacon_elaborated_attestation ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS validator_roles,
    DROP COLUMN IF EXISTS attestation_signature_count,
    DROP COLUMN IF EXISTS attestation_committee_bits;

ALTER TABLE canonical_beacon_elaborated_attestation_local ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS validator_roles,
    DROP COLUMN IF EXISTS attestation_signature_count,
    DROP COLUMN IF EXISTS attestation_committee_bits;
