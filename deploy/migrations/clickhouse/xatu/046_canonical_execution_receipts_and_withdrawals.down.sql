DROP TABLE IF EXISTS canonical_execution_withdrawal ON CLUSTER '{cluster}' SYNC;
DROP TABLE IF EXISTS canonical_execution_receipt ON CLUSTER '{cluster}' SYNC;
DROP TABLE IF EXISTS canonical_execution_withdrawal_local ON CLUSTER '{cluster}' SYNC;
DROP TABLE IF EXISTS canonical_execution_receipt_local ON CLUSTER '{cluster}' SYNC;

ALTER TABLE canonical_execution_transaction ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS access_list_storage_keys,
    DROP COLUMN IF EXISTS access_list_storage_key_counts,
    DROP COLUMN IF EXISTS access_list_addresses,
    DROP COLUMN IF EXISTS n_access_list_addresses,
    DROP COLUMN IF EXISTS authorization_authorities,
    DROP COLUMN IF EXISTS authorization_nonces,
    DROP COLUMN IF EXISTS authorization_addresses,
    DROP COLUMN IF EXISTS authorization_chain_ids,
    DROP COLUMN IF EXISTS blob_versioned_hashes,
    DROP COLUMN IF EXISTS max_fee_per_blob_gas;

ALTER TABLE canonical_execution_transaction_local ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS access_list_storage_keys,
    DROP COLUMN IF EXISTS access_list_storage_key_counts,
    DROP COLUMN IF EXISTS access_list_addresses,
    DROP COLUMN IF EXISTS n_access_list_addresses,
    DROP COLUMN IF EXISTS authorization_authorities,
    DROP COLUMN IF EXISTS authorization_nonces,
    DROP COLUMN IF EXISTS authorization_addresses,
    DROP COLUMN IF EXISTS authorization_chain_ids,
    DROP COLUMN IF EXISTS blob_versioned_hashes,
    DROP COLUMN IF EXISTS max_fee_per_blob_gas;
