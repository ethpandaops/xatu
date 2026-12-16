ALTER TABLE otel_pq_aggregate_processed_local ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS meta_client_clock_drift Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the client added to its local clock for the event timestamps (corrected = local + offset), NULL when the client did not report it' CODEC(ZSTD(1));
ALTER TABLE otel_pq_aggregate_processed ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS meta_client_clock_drift Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the client added to its local clock for the event timestamps (corrected = local + offset), NULL when the client did not report it' CODEC(ZSTD(1));

ALTER TABLE otel_pq_aggregate_published_local ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS meta_client_clock_drift Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the client added to its local clock for the event timestamps (corrected = local + offset), NULL when the client did not report it' CODEC(ZSTD(1));
ALTER TABLE otel_pq_aggregate_published ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS meta_client_clock_drift Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the client added to its local clock for the event timestamps (corrected = local + offset), NULL when the client did not report it' CODEC(ZSTD(1));

ALTER TABLE otel_pq_aggregate_received_local ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS meta_client_clock_drift Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the client added to its local clock for the event timestamps (corrected = local + offset), NULL when the client did not report it' CODEC(ZSTD(1));
ALTER TABLE otel_pq_aggregate_received ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS meta_client_clock_drift Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the client added to its local clock for the event timestamps (corrected = local + offset), NULL when the client did not report it' CODEC(ZSTD(1));

ALTER TABLE otel_pq_aggregate_traffic_local ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS meta_client_clock_drift Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the client added to its local clock for the event timestamps (corrected = local + offset), NULL when the client did not report it' CODEC(ZSTD(1));
ALTER TABLE otel_pq_aggregate_traffic ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS meta_client_clock_drift Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the client added to its local clock for the event timestamps (corrected = local + offset), NULL when the client did not report it' CODEC(ZSTD(1));

ALTER TABLE otel_pq_context_local ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS meta_client_clock_drift Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the client added to its local clock for the event timestamps (corrected = local + offset), NULL when the client did not report it' CODEC(ZSTD(1));
ALTER TABLE otel_pq_context ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS meta_client_clock_drift Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the client added to its local clock for the event timestamps (corrected = local + offset), NULL when the client did not report it' CODEC(ZSTD(1));

ALTER TABLE otel_pq_duty_completed_local ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS meta_client_clock_drift Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the client added to its local clock for the event timestamps (corrected = local + offset), NULL when the client did not report it' CODEC(ZSTD(1));
ALTER TABLE otel_pq_duty_completed ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS meta_client_clock_drift Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the client added to its local clock for the event timestamps (corrected = local + offset), NULL when the client did not report it' CODEC(ZSTD(1));

ALTER TABLE otel_pq_duty_scheduled_local ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS meta_client_clock_drift Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the client added to its local clock for the event timestamps (corrected = local + offset), NULL when the client did not report it' CODEC(ZSTD(1));
ALTER TABLE otel_pq_duty_scheduled ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS meta_client_clock_drift Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the client added to its local clock for the event timestamps (corrected = local + offset), NULL when the client did not report it' CODEC(ZSTD(1));

ALTER TABLE otel_pq_operation_admitted_local ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS meta_client_clock_drift Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the client added to its local clock for the event timestamps (corrected = local + offset), NULL when the client did not report it' CODEC(ZSTD(1));
ALTER TABLE otel_pq_operation_admitted ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS meta_client_clock_drift Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the client added to its local clock for the event timestamps (corrected = local + offset), NULL when the client did not report it' CODEC(ZSTD(1));

ALTER TABLE otel_pq_operation_completed_local ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS meta_client_clock_drift Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the client added to its local clock for the event timestamps (corrected = local + offset), NULL when the client did not report it' CODEC(ZSTD(1));
ALTER TABLE otel_pq_operation_completed ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS meta_client_clock_drift Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the client added to its local clock for the event timestamps (corrected = local + offset), NULL when the client did not report it' CODEC(ZSTD(1));

ALTER TABLE otel_pq_validation_batch_local ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS meta_client_clock_drift Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the client added to its local clock for the event timestamps (corrected = local + offset), NULL when the client did not report it' CODEC(ZSTD(1));
ALTER TABLE otel_pq_validation_batch ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS meta_client_clock_drift Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the client added to its local clock for the event timestamps (corrected = local + offset), NULL when the client did not report it' CODEC(ZSTD(1));
