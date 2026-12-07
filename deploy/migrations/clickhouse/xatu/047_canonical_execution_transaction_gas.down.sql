DROP TABLE IF EXISTS canonical_execution_transaction_gas ON CLUSTER '{cluster}' SYNC;
DROP TABLE IF EXISTS canonical_execution_transaction_gas_local ON CLUSTER '{cluster}' SYNC;

ALTER TABLE canonical_execution_block_local ON CLUSTER '{cluster}'
    COMMENT COLUMN `gas_used` 'The block gas used';
ALTER TABLE canonical_execution_block ON CLUSTER '{cluster}'
    COMMENT COLUMN `gas_used` 'The block gas used';

ALTER TABLE canonical_execution_transaction_local ON CLUSTER '{cluster}'
    COMMENT COLUMN `gas_used` 'The transaction gas used';
ALTER TABLE canonical_execution_transaction ON CLUSTER '{cluster}'
    COMMENT COLUMN `gas_used` 'The transaction gas used';

ALTER TABLE canonical_execution_erc20_transfers_local ON CLUSTER '{cluster}'
    MODIFY COMMENT 'Contains canonical execution ERC20 transfers data.';
ALTER TABLE canonical_execution_erc20_transfers ON CLUSTER '{cluster}'
    MODIFY COMMENT 'Contains canonical execution ERC20 transfers data.';
