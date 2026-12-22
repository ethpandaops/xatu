ALTER TABLE canonical_execution_transaction_structlog_agg ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS state_gas;

ALTER TABLE canonical_execution_transaction_structlog_agg_local ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS state_gas;
