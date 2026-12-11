ALTER TABLE canonical_execution_transaction_structlog_agg ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS precompile_success,
    DROP COLUMN IF EXISTS precompile_input_size,
    DROP COLUMN IF EXISTS precompile_input;

ALTER TABLE canonical_execution_transaction_structlog_agg_local ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS precompile_success,
    DROP COLUMN IF EXISTS precompile_input_size,
    DROP COLUMN IF EXISTS precompile_input;
