ALTER TABLE otel_cl_traffic_context_local ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS `stream_io_rx_status` Nullable(String) COMMENT 'Total stream RX coverage status, NULL when undeclared' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `stream_io_rx_hook` Nullable(String) COMMENT 'Total stream RX hook boundary or reason unavailable, NULL when undeclared' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `stream_io_rx_dispatch_before_hook` Nullable(String) COMMENT 'Dispatch or buffering before the total stream RX hook, NULL when undeclared' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `stream_io_tx_status` Nullable(String) COMMENT 'Total stream TX coverage status, NULL when undeclared' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `stream_io_tx_hook` Nullable(String) COMMENT 'Total stream TX hook boundary or reason unavailable, NULL when undeclared' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `stream_io_tx_dispatch_before_hook` Nullable(String) COMMENT 'Dispatch or buffering before the total stream TX hook, NULL when undeclared' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `rpc_io_rx_hook` Nullable(String) COMMENT 'Shared Req/Resp RX hook boundary, NULL when undeclared' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `rpc_io_rx_dispatch_before_hook` Nullable(String) COMMENT 'Dispatch or buffering before the Req/Resp RX hook, NULL when undeclared' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `rpc_io_tx_hook` Nullable(String) COMMENT 'Shared Req/Resp TX hook boundary, NULL when undeclared' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `rpc_io_tx_dispatch_before_hook` Nullable(String) COMMENT 'Dispatch or buffering before the Req/Resp TX hook, NULL when undeclared' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `rpc_io_method` Array(LowCardinality(String)) COMMENT 'Canonical Req/Resp methods in declared order, empty when omitted' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `rpc_io_rx_status` Array(LowCardinality(String)) COMMENT 'RX coverage status for each declared Req/Resp method in the same order' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `rpc_io_tx_status` Array(LowCardinality(String)) COMMENT 'TX coverage status for each declared Req/Resp method in the same order' CODEC(ZSTD(1));

ALTER TABLE otel_cl_traffic_context ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS `stream_io_rx_status` Nullable(String) COMMENT 'Total stream RX coverage status, NULL when undeclared' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `stream_io_rx_hook` Nullable(String) COMMENT 'Total stream RX hook boundary or reason unavailable, NULL when undeclared' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `stream_io_rx_dispatch_before_hook` Nullable(String) COMMENT 'Dispatch or buffering before the total stream RX hook, NULL when undeclared' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `stream_io_tx_status` Nullable(String) COMMENT 'Total stream TX coverage status, NULL when undeclared' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `stream_io_tx_hook` Nullable(String) COMMENT 'Total stream TX hook boundary or reason unavailable, NULL when undeclared' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `stream_io_tx_dispatch_before_hook` Nullable(String) COMMENT 'Dispatch or buffering before the total stream TX hook, NULL when undeclared' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `rpc_io_rx_hook` Nullable(String) COMMENT 'Shared Req/Resp RX hook boundary, NULL when undeclared' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `rpc_io_rx_dispatch_before_hook` Nullable(String) COMMENT 'Dispatch or buffering before the Req/Resp RX hook, NULL when undeclared' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `rpc_io_tx_hook` Nullable(String) COMMENT 'Shared Req/Resp TX hook boundary, NULL when undeclared' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `rpc_io_tx_dispatch_before_hook` Nullable(String) COMMENT 'Dispatch or buffering before the Req/Resp TX hook, NULL when undeclared' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `rpc_io_method` Array(LowCardinality(String)) COMMENT 'Canonical Req/Resp methods in declared order, empty when omitted' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `rpc_io_rx_status` Array(LowCardinality(String)) COMMENT 'RX coverage status for each declared Req/Resp method in the same order' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `rpc_io_tx_status` Array(LowCardinality(String)) COMMENT 'TX coverage status for each declared Req/Resp method in the same order' CODEC(ZSTD(1));

ALTER TABLE otel_metrics_sum_local ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS `value_int` Nullable(Int64) COMMENT 'Exact OTLP integer value, NULL for floating-point values, missing values or rows written before this column was added' CODEC(ZSTD(1)),
    COMMENT COLUMN `value` 'Float64 representation of the point value, use value_int for exact integer arithmetic';

ALTER TABLE otel_metrics_sum ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS `value_int` Nullable(Int64) COMMENT 'Exact OTLP integer value, NULL for floating-point values, missing values or rows written before this column was added' CODEC(ZSTD(1)),
    COMMENT COLUMN `value` 'Float64 representation of the point value, use value_int for exact integer arithmetic';
