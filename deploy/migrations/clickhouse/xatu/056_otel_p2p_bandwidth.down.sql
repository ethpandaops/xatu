ALTER TABLE otel_cl_traffic_context ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS `rpc_io_tx_status`,
    DROP COLUMN IF EXISTS `rpc_io_rx_status`,
    DROP COLUMN IF EXISTS `rpc_io_method`,
    DROP COLUMN IF EXISTS `rpc_io_tx_dispatch_before_hook`,
    DROP COLUMN IF EXISTS `rpc_io_tx_hook`,
    DROP COLUMN IF EXISTS `rpc_io_rx_dispatch_before_hook`,
    DROP COLUMN IF EXISTS `rpc_io_rx_hook`,
    DROP COLUMN IF EXISTS `stream_io_tx_dispatch_before_hook`,
    DROP COLUMN IF EXISTS `stream_io_tx_hook`,
    DROP COLUMN IF EXISTS `stream_io_tx_status`,
    DROP COLUMN IF EXISTS `stream_io_rx_dispatch_before_hook`,
    DROP COLUMN IF EXISTS `stream_io_rx_hook`,
    DROP COLUMN IF EXISTS `stream_io_rx_status`;

ALTER TABLE otel_cl_traffic_context_local ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS `rpc_io_tx_status`,
    DROP COLUMN IF EXISTS `rpc_io_rx_status`,
    DROP COLUMN IF EXISTS `rpc_io_method`,
    DROP COLUMN IF EXISTS `rpc_io_tx_dispatch_before_hook`,
    DROP COLUMN IF EXISTS `rpc_io_tx_hook`,
    DROP COLUMN IF EXISTS `rpc_io_rx_dispatch_before_hook`,
    DROP COLUMN IF EXISTS `rpc_io_rx_hook`,
    DROP COLUMN IF EXISTS `stream_io_tx_dispatch_before_hook`,
    DROP COLUMN IF EXISTS `stream_io_tx_hook`,
    DROP COLUMN IF EXISTS `stream_io_tx_status`,
    DROP COLUMN IF EXISTS `stream_io_rx_dispatch_before_hook`,
    DROP COLUMN IF EXISTS `stream_io_rx_hook`,
    DROP COLUMN IF EXISTS `stream_io_rx_status`;

ALTER TABLE otel_metrics_sum ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS `value_int`,
    COMMENT COLUMN `value` 'Data point value. Integer points are stored exactly, the sentry rejects integers beyond 2^53';

ALTER TABLE otel_metrics_sum_local ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS `value_int`,
    COMMENT COLUMN `value` 'Data point value. Integer points are stored exactly, the sentry rejects integers beyond 2^53';
