-- Roll back writers first. Retain nullable late to preserve absence on stored 0.4 rows.
ALTER TABLE otel_pq_duty_scheduled ON CLUSTER '{cluster}' DROP COLUMN IF EXISTS scheduled_publish_date_time;
ALTER TABLE otel_pq_duty_scheduled_local ON CLUSTER '{cluster}' DROP COLUMN IF EXISTS scheduled_publish_date_time;
ALTER TABLE otel_pq_duty_completed ON CLUSTER '{cluster}' DROP COLUMN IF EXISTS deadline_date_time;
ALTER TABLE otel_pq_duty_completed_local ON CLUSTER '{cluster}' DROP COLUMN IF EXISTS deadline_date_time;
