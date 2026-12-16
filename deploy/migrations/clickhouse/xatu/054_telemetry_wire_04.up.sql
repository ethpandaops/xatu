-- Add version-specific duty targets and abandonment cutoffs without relabeling historical rows.
ALTER TABLE otel_pq_duty_scheduled_local ON CLUSTER '{cluster}'
 ADD COLUMN IF NOT EXISTS scheduled_publish_date_time Nullable(DateTime64(9)) COMMENT 'Wire 0.4 nominal publication target. NULL for historical 0.3 records';
ALTER TABLE otel_pq_duty_scheduled ON CLUSTER '{cluster}'
 ADD COLUMN IF NOT EXISTS scheduled_publish_date_time Nullable(DateTime64(9)) COMMENT 'Wire 0.4 nominal publication target. NULL for historical 0.3 records';
ALTER TABLE otel_pq_duty_completed_local ON CLUSTER '{cluster}'
 MODIFY COLUMN late Nullable(Bool) COMMENT 'Historical wire 0.3 comparison only. NULL in wire 0.4',
 ADD COLUMN IF NOT EXISTS deadline_date_time Nullable(DateTime64(9)) COMMENT 'Actual cutoff causing wire 0.4 missed_deadline abandonment. NULL otherwise';
ALTER TABLE otel_pq_duty_completed ON CLUSTER '{cluster}'
 MODIFY COLUMN late Nullable(Bool) COMMENT 'Historical wire 0.3 comparison only. NULL in wire 0.4',
 ADD COLUMN IF NOT EXISTS deadline_date_time Nullable(DateTime64(9)) COMMENT 'Actual cutoff causing wire 0.4 missed_deadline abandonment. NULL otherwise';
