-- canonical_execution_transaction_structlog_agg: what each call into a
-- precompile did, on the summary row of the frame the call opens. Every other
-- row, and every row written before the columns existed, holds NULL.
--
-- No comment in this file may contain a semicolon: the migration runner splits
-- statements on it.
ALTER TABLE canonical_execution_transaction_structlog_agg_local ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS precompile_success Nullable(Bool) COMMENT 'Whether the call into the precompile succeeded: false when the precompile failed (malformed input, out of gas) or the call failed before it ran (call depth, insufficient balance). ecrecover (0x01) and P256VERIFY (0x100) report an invalid signature as success with empty output. Set on the summary row of a precompile frame when the trace reported the call, NULL elsewhere. A processor tracing over RPC decides precompiles by address, so it also sets it for a call to a precompile address before its fork' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS precompile_input_size Nullable(UInt32) COMMENT 'Length of the input of the call into the precompile, in bytes. Set on the summary row of a precompile frame when the trace reported the call, NULL elsewhere' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS precompile_input Nullable(String) COMMENT 'Input of a call into modexp (0x05) as 0x-prefixed hex, at most its first 3168 bytes (96 bytes of lengths and 1024 each of base, exponent and modulus, the most modexp reads from Osaka). NULL for other precompiles and for rows from a processor tracing over RPC' CODEC(ZSTD(1));

ALTER TABLE canonical_execution_transaction_structlog_agg ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS precompile_success Nullable(Bool) COMMENT 'Whether the call into the precompile succeeded: false when the precompile failed (malformed input, out of gas) or the call failed before it ran (call depth, insufficient balance). ecrecover (0x01) and P256VERIFY (0x100) report an invalid signature as success with empty output. Set on the summary row of a precompile frame when the trace reported the call, NULL elsewhere. A processor tracing over RPC decides precompiles by address, so it also sets it for a call to a precompile address before its fork' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS precompile_input_size Nullable(UInt32) COMMENT 'Length of the input of the call into the precompile, in bytes. Set on the summary row of a precompile frame when the trace reported the call, NULL elsewhere' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS precompile_input Nullable(String) COMMENT 'Input of a call into modexp (0x05) as 0x-prefixed hex, at most its first 3168 bytes (96 bytes of lengths and 1024 each of base, exponent and modulus, the most modexp reads from Osaka). NULL for other precompiles and for rows from a processor tracing over RPC' CODEC(ZSTD(1));
