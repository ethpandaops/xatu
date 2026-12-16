ALTER TABLE otel_pq_aggregate_processed ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS meta_client_clock_drift;
ALTER TABLE otel_pq_aggregate_processed_local ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS meta_client_clock_drift;

ALTER TABLE otel_pq_aggregate_published ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS meta_client_clock_drift;
ALTER TABLE otel_pq_aggregate_published_local ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS meta_client_clock_drift;

ALTER TABLE otel_pq_aggregate_received ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS meta_client_clock_drift;
ALTER TABLE otel_pq_aggregate_received_local ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS meta_client_clock_drift;

ALTER TABLE otel_pq_aggregate_traffic ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS meta_client_clock_drift;
ALTER TABLE otel_pq_aggregate_traffic_local ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS meta_client_clock_drift;

ALTER TABLE otel_pq_context ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS meta_client_clock_drift;
ALTER TABLE otel_pq_context_local ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS meta_client_clock_drift;

ALTER TABLE otel_pq_duty_completed ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS meta_client_clock_drift;
ALTER TABLE otel_pq_duty_completed_local ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS meta_client_clock_drift;

ALTER TABLE otel_pq_duty_scheduled ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS meta_client_clock_drift;
ALTER TABLE otel_pq_duty_scheduled_local ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS meta_client_clock_drift;

ALTER TABLE otel_pq_operation_admitted ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS meta_client_clock_drift;
ALTER TABLE otel_pq_operation_admitted_local ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS meta_client_clock_drift;

ALTER TABLE otel_pq_operation_completed ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS meta_client_clock_drift;
ALTER TABLE otel_pq_operation_completed_local ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS meta_client_clock_drift;

ALTER TABLE otel_pq_validation_batch ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS meta_client_clock_drift;
ALTER TABLE otel_pq_validation_batch_local ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS meta_client_clock_drift;
