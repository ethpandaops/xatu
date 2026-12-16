DROP TABLE IF EXISTS otel_pq_wap_service ON CLUSTER '{cluster}' SYNC;

DROP TABLE IF EXISTS otel_pq_wap_service_local ON CLUSTER '{cluster}' SYNC;

ALTER TABLE otel_pq_duty_completed ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS `wap_suppression_covering_message_woof_header_root`,
    DROP COLUMN IF EXISTS `wap_suppression_covering_message_aggregator_index`,
    DROP COLUMN IF EXISTS `wap_suppression_covering_message_slot`,
    DROP COLUMN IF EXISTS `wap_suppression_covering_message_transport`,
    DROP COLUMN IF EXISTS `wap_suppression_covering_message_topic`,
    DROP COLUMN IF EXISTS `wap_suppression_decision`,
    DROP COLUMN IF EXISTS `wap_suppression_checked_process_id`,
    DROP COLUMN IF EXISTS `wap_suppression_checked_mono_ns`,
    DROP COLUMN IF EXISTS `wap_suppression_checked_date_time`;

ALTER TABLE otel_pq_duty_completed_local ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS `wap_suppression_covering_message_woof_header_root`,
    DROP COLUMN IF EXISTS `wap_suppression_covering_message_aggregator_index`,
    DROP COLUMN IF EXISTS `wap_suppression_covering_message_slot`,
    DROP COLUMN IF EXISTS `wap_suppression_covering_message_transport`,
    DROP COLUMN IF EXISTS `wap_suppression_covering_message_topic`,
    DROP COLUMN IF EXISTS `wap_suppression_decision`,
    DROP COLUMN IF EXISTS `wap_suppression_checked_process_id`,
    DROP COLUMN IF EXISTS `wap_suppression_checked_mono_ns`,
    DROP COLUMN IF EXISTS `wap_suppression_checked_date_time`;

ALTER TABLE otel_pq_aggregate_processed ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS `wap_suppression_ready_missing`,
    DROP COLUMN IF EXISTS `wap_suppression_ready_process_id`,
    DROP COLUMN IF EXISTS `wap_suppression_ready_mono_ns`,
    DROP COLUMN IF EXISTS `wap_suppression_ready_date_time`;

ALTER TABLE otel_pq_aggregate_processed_local ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS `wap_suppression_ready_missing`,
    DROP COLUMN IF EXISTS `wap_suppression_ready_process_id`,
    DROP COLUMN IF EXISTS `wap_suppression_ready_mono_ns`,
    DROP COLUMN IF EXISTS `wap_suppression_ready_date_time`;

ALTER TABLE otel_pq_aggregate_receive_incomplete ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS `wap_requests_first_write_tags`,
    DROP COLUMN IF EXISTS `wap_requests_timeouts_missing`,
    DROP COLUMN IF EXISTS `wap_requests_timeouts`,
    DROP COLUMN IF EXISTS `wap_requests_retries_missing`,
    DROP COLUMN IF EXISTS `wap_requests_retries`,
    DROP COLUMN IF EXISTS `wap_requests_providers_at_request_missing`,
    DROP COLUMN IF EXISTS `wap_requests_providers_at_request`,
    DROP COLUMN IF EXISTS `wap_requests_first_write_us_missing`,
    DROP COLUMN IF EXISTS `wap_requests_first_write_us`,
    DROP COLUMN IF EXISTS `wap_requests_first_request_us`,
    DROP COLUMN IF EXISTS `wap_requests_first_available_us_missing`,
    DROP COLUMN IF EXISTS `wap_requests_first_available_us`,
    DROP COLUMN IF EXISTS `wap_requests_sample`,
    DROP COLUMN IF EXISTS `wap_requests_started_process_id`,
    DROP COLUMN IF EXISTS `wap_requests_started_mono_ns`,
    DROP COLUMN IF EXISTS `wap_requests_started_date_time`;

ALTER TABLE otel_pq_aggregate_receive_incomplete_local ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS `wap_requests_first_write_tags`,
    DROP COLUMN IF EXISTS `wap_requests_timeouts_missing`,
    DROP COLUMN IF EXISTS `wap_requests_timeouts`,
    DROP COLUMN IF EXISTS `wap_requests_retries_missing`,
    DROP COLUMN IF EXISTS `wap_requests_retries`,
    DROP COLUMN IF EXISTS `wap_requests_providers_at_request_missing`,
    DROP COLUMN IF EXISTS `wap_requests_providers_at_request`,
    DROP COLUMN IF EXISTS `wap_requests_first_write_us_missing`,
    DROP COLUMN IF EXISTS `wap_requests_first_write_us`,
    DROP COLUMN IF EXISTS `wap_requests_first_request_us`,
    DROP COLUMN IF EXISTS `wap_requests_first_available_us_missing`,
    DROP COLUMN IF EXISTS `wap_requests_first_available_us`,
    DROP COLUMN IF EXISTS `wap_requests_sample`,
    DROP COLUMN IF EXISTS `wap_requests_started_process_id`,
    DROP COLUMN IF EXISTS `wap_requests_started_mono_ns`,
    DROP COLUMN IF EXISTS `wap_requests_started_date_time`;

ALTER TABLE otel_pq_aggregate_received ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS `wap_requests_first_write_tags`,
    DROP COLUMN IF EXISTS `wap_requests_timeouts_missing`,
    DROP COLUMN IF EXISTS `wap_requests_timeouts`,
    DROP COLUMN IF EXISTS `wap_requests_retries_missing`,
    DROP COLUMN IF EXISTS `wap_requests_retries`,
    DROP COLUMN IF EXISTS `wap_requests_providers_at_request_missing`,
    DROP COLUMN IF EXISTS `wap_requests_providers_at_request`,
    DROP COLUMN IF EXISTS `wap_requests_first_write_us_missing`,
    DROP COLUMN IF EXISTS `wap_requests_first_write_us`,
    DROP COLUMN IF EXISTS `wap_requests_first_request_us`,
    DROP COLUMN IF EXISTS `wap_requests_first_available_us_missing`,
    DROP COLUMN IF EXISTS `wap_requests_first_available_us`,
    DROP COLUMN IF EXISTS `wap_requests_sample`,
    DROP COLUMN IF EXISTS `wap_requests_started_process_id`,
    DROP COLUMN IF EXISTS `wap_requests_started_mono_ns`,
    DROP COLUMN IF EXISTS `wap_requests_started_date_time`;

ALTER TABLE otel_pq_aggregate_received_local ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS `wap_requests_first_write_tags`,
    DROP COLUMN IF EXISTS `wap_requests_timeouts_missing`,
    DROP COLUMN IF EXISTS `wap_requests_timeouts`,
    DROP COLUMN IF EXISTS `wap_requests_retries_missing`,
    DROP COLUMN IF EXISTS `wap_requests_retries`,
    DROP COLUMN IF EXISTS `wap_requests_providers_at_request_missing`,
    DROP COLUMN IF EXISTS `wap_requests_providers_at_request`,
    DROP COLUMN IF EXISTS `wap_requests_first_write_us_missing`,
    DROP COLUMN IF EXISTS `wap_requests_first_write_us`,
    DROP COLUMN IF EXISTS `wap_requests_first_request_us`,
    DROP COLUMN IF EXISTS `wap_requests_first_available_us_missing`,
    DROP COLUMN IF EXISTS `wap_requests_first_available_us`,
    DROP COLUMN IF EXISTS `wap_requests_sample`,
    DROP COLUMN IF EXISTS `wap_requests_started_process_id`,
    DROP COLUMN IF EXISTS `wap_requests_started_mono_ns`,
    DROP COLUMN IF EXISTS `wap_requests_started_date_time`;

ALTER TABLE otel_pq_context ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS `wap_service_description`,
    DROP COLUMN IF EXISTS `wap_service_coverage`,
    DROP COLUMN IF EXISTS `wap_suppression_description`,
    DROP COLUMN IF EXISTS `wap_suppression_coverage`,
    DROP COLUMN IF EXISTS `wap_suppression_ready_description`,
    DROP COLUMN IF EXISTS `wap_suppression_ready_coverage`,
    DROP COLUMN IF EXISTS `wap_request_writes_description`,
    DROP COLUMN IF EXISTS `wap_request_writes_coverage`,
    DROP COLUMN IF EXISTS `wap_requests_description`,
    DROP COLUMN IF EXISTS `wap_requests_coverage`;

ALTER TABLE otel_pq_context_local ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS `wap_service_description`,
    DROP COLUMN IF EXISTS `wap_service_coverage`,
    DROP COLUMN IF EXISTS `wap_suppression_description`,
    DROP COLUMN IF EXISTS `wap_suppression_coverage`,
    DROP COLUMN IF EXISTS `wap_suppression_ready_description`,
    DROP COLUMN IF EXISTS `wap_suppression_ready_coverage`,
    DROP COLUMN IF EXISTS `wap_request_writes_description`,
    DROP COLUMN IF EXISTS `wap_request_writes_coverage`,
    DROP COLUMN IF EXISTS `wap_requests_description`,
    DROP COLUMN IF EXISTS `wap_requests_coverage`;
