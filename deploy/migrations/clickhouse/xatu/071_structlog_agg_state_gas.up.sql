-- canonical_execution_transaction_structlog_agg: the state gas in each row's gas.
--
-- No semicolon may appear in this file except at the end of a statement, in a
-- comment or inside a COMMENT string: the migration runner splits statements on
-- every one.
--
-- Apply this before any execution-processor v0.7.6 or later writes to the
-- table, since its inserts name this column, and stop those writers before
-- running the down migration.
ALTER TABLE canonical_execution_transaction_structlog_agg_local ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS state_gas Nullable(UInt64) COMMENT 'The state gas (EIP-8037) in gas, so execution gas is gas less state_gas. The root summary row''s gas, gas_cumulative and state_gas also include what a transaction pays outside its opcodes from Glamsterdam: its EIP-7702 authorizations, the account it creates, loading a delegated recipient''s code, its code deposit, and a precompile it calls directly. NULL before Glamsterdam, on rows written by an execution-processor before v0.7.6, and on rows from a processor tracing over RPC' CODEC(ZSTD(1));

ALTER TABLE canonical_execution_transaction_structlog_agg ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS state_gas Nullable(UInt64) COMMENT 'The state gas (EIP-8037) in gas, so execution gas is gas less state_gas. The root summary row''s gas, gas_cumulative and state_gas also include what a transaction pays outside its opcodes from Glamsterdam: its EIP-7702 authorizations, the account it creates, loading a delegated recipient''s code, its code deposit, and a precompile it calls directly. NULL before Glamsterdam, on rows written by an execution-processor before v0.7.6, and on rows from a processor tracing over RPC' CODEC(ZSTD(1));
