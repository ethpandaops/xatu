ALTER TABLE execution_engine_new_payload_local ON CLUSTER '{cluster}'
    DROP INDEX IF EXISTS idx_event_date_time;
