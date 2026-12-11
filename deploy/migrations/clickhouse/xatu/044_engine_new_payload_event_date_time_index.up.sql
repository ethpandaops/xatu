-- Distributed tables hold no data and cannot take a data-skipping index, so only the local table gets one.
ALTER TABLE execution_engine_new_payload_local ON CLUSTER '{cluster}'
    ADD INDEX IF NOT EXISTS idx_event_date_time event_date_time TYPE minmax GRANULARITY 1
    SETTINGS alter_sync = 2;

ALTER TABLE execution_engine_new_payload_local ON CLUSTER '{cluster}'
    MATERIALIZE INDEX idx_event_date_time;
