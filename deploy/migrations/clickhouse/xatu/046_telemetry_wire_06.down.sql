DROP TABLE IF EXISTS otel_pq_aggregate_receive_incomplete ON CLUSTER '{cluster}' SYNC;

DROP TABLE IF EXISTS otel_pq_aggregate_receive_incomplete_local ON CLUSTER '{cluster}' SYNC;

ALTER TABLE otel_pq_context ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS `aggregate_transports_waggle_dissemination_policy_request_delay_ms`,
    DROP COLUMN IF EXISTS `aggregate_transports_waggle_dissemination_policy_push_phase_ms`,
    DROP COLUMN IF EXISTS `aggregate_transports_waggle_dissemination_policy_request_delay_ms_missing`,
    DROP COLUMN IF EXISTS `aggregate_transports_waggle_dissemination_policy_push_phase_ms_missing`,
    DROP COLUMN IF EXISTS `aggregate_transports_waggle_piece_progress_format`,
    DROP COLUMN IF EXISTS `aggregate_transports_waggle_piece_progress_sampling_policy`,
    DROP COLUMN IF EXISTS `aggregate_transports_waggle_piece_progress_code_location`,
    DROP COLUMN IF EXISTS `aggregate_transports_waggle_piece_progress_coverage`,
    DROP COLUMN IF EXISTS `aggregate_transports_waggle_reconstruction_condition`,
    DROP COLUMN IF EXISTS `aggregate_transports_waggle_reconstruction_code_location`,
    DROP COLUMN IF EXISTS `aggregate_transports_waggle_reconstruction_coverage`,
    DROP COLUMN IF EXISTS `aggregate_transports_waggle_publish_origin_dispatch`,
    DROP COLUMN IF EXISTS `aggregate_transports_waggle_publish_acceptance`,
    DROP COLUMN IF EXISTS `aggregate_transports_waggle_publish_code_location`,
    DROP COLUMN IF EXISTS `aggregate_transports_waggle_incomplete_receive_code_location`,
    DROP COLUMN IF EXISTS `aggregate_transports_waggle_incomplete_receive_coverage`,
    DROP COLUMN IF EXISTS `aggregate_transports_waggle_receipt_deduplication`,
    DROP COLUMN IF EXISTS `aggregate_transports_waggle_receipt_decompression`,
    DROP COLUMN IF EXISTS `aggregate_transports_waggle_receipt_code_location`,
    DROP COLUMN IF EXISTS `aggregate_transports_waggle_identity_rule`,
    DROP COLUMN IF EXISTS `aggregate_transports_gossipsub_publish_origin_dispatch`,
    DROP COLUMN IF EXISTS `aggregate_transports_gossipsub_publish_acceptance`,
    DROP COLUMN IF EXISTS `aggregate_transports_gossipsub_publish_code_location`,
    DROP COLUMN IF EXISTS `aggregate_transports_gossipsub_incomplete_receive_code_location`,
    DROP COLUMN IF EXISTS `aggregate_transports_gossipsub_incomplete_receive_coverage`,
    DROP COLUMN IF EXISTS `aggregate_transports_gossipsub_receipt_deduplication`,
    DROP COLUMN IF EXISTS `aggregate_transports_gossipsub_receipt_decompression`,
    DROP COLUMN IF EXISTS `aggregate_transports_gossipsub_receipt_code_location`,
    DROP COLUMN IF EXISTS `aggregate_transports_gossipsub_identity_rule`;

ALTER TABLE otel_pq_context_local ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS `aggregate_transports_waggle_dissemination_policy_request_delay_ms`,
    DROP COLUMN IF EXISTS `aggregate_transports_waggle_dissemination_policy_push_phase_ms`,
    DROP COLUMN IF EXISTS `aggregate_transports_waggle_dissemination_policy_request_delay_ms_missing`,
    DROP COLUMN IF EXISTS `aggregate_transports_waggle_dissemination_policy_push_phase_ms_missing`,
    DROP COLUMN IF EXISTS `aggregate_transports_waggle_piece_progress_format`,
    DROP COLUMN IF EXISTS `aggregate_transports_waggle_piece_progress_sampling_policy`,
    DROP COLUMN IF EXISTS `aggregate_transports_waggle_piece_progress_code_location`,
    DROP COLUMN IF EXISTS `aggregate_transports_waggle_piece_progress_coverage`,
    DROP COLUMN IF EXISTS `aggregate_transports_waggle_reconstruction_condition`,
    DROP COLUMN IF EXISTS `aggregate_transports_waggle_reconstruction_code_location`,
    DROP COLUMN IF EXISTS `aggregate_transports_waggle_reconstruction_coverage`,
    DROP COLUMN IF EXISTS `aggregate_transports_waggle_publish_origin_dispatch`,
    DROP COLUMN IF EXISTS `aggregate_transports_waggle_publish_acceptance`,
    DROP COLUMN IF EXISTS `aggregate_transports_waggle_publish_code_location`,
    DROP COLUMN IF EXISTS `aggregate_transports_waggle_incomplete_receive_code_location`,
    DROP COLUMN IF EXISTS `aggregate_transports_waggle_incomplete_receive_coverage`,
    DROP COLUMN IF EXISTS `aggregate_transports_waggle_receipt_deduplication`,
    DROP COLUMN IF EXISTS `aggregate_transports_waggle_receipt_decompression`,
    DROP COLUMN IF EXISTS `aggregate_transports_waggle_receipt_code_location`,
    DROP COLUMN IF EXISTS `aggregate_transports_waggle_identity_rule`,
    DROP COLUMN IF EXISTS `aggregate_transports_gossipsub_publish_origin_dispatch`,
    DROP COLUMN IF EXISTS `aggregate_transports_gossipsub_publish_acceptance`,
    DROP COLUMN IF EXISTS `aggregate_transports_gossipsub_publish_code_location`,
    DROP COLUMN IF EXISTS `aggregate_transports_gossipsub_incomplete_receive_code_location`,
    DROP COLUMN IF EXISTS `aggregate_transports_gossipsub_incomplete_receive_coverage`,
    DROP COLUMN IF EXISTS `aggregate_transports_gossipsub_receipt_deduplication`,
    DROP COLUMN IF EXISTS `aggregate_transports_gossipsub_receipt_decompression`,
    DROP COLUMN IF EXISTS `aggregate_transports_gossipsub_receipt_code_location`,
    DROP COLUMN IF EXISTS `aggregate_transports_gossipsub_identity_rule`;

ALTER TABLE otel_pq_aggregate_received ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS `waggle_progress_piece_offsets_us`,
    DROP COLUMN IF EXISTS `waggle_progress_first_valid_piece_missing`,
    DROP COLUMN IF EXISTS `waggle_progress_first_valid_piece_process_id`,
    DROP COLUMN IF EXISTS `waggle_progress_first_valid_piece_mono_ns`,
    DROP COLUMN IF EXISTS `waggle_progress_first_valid_piece_date_time`,
    DROP COLUMN IF EXISTS `waggle_progress_header_ready_missing`,
    DROP COLUMN IF EXISTS `waggle_progress_header_ready_process_id`,
    DROP COLUMN IF EXISTS `waggle_progress_header_ready_mono_ns`,
    DROP COLUMN IF EXISTS `waggle_progress_header_ready_date_time`,
    DROP COLUMN IF EXISTS `waggle_progress_format`,
    DROP COLUMN IF EXISTS `reconstruction_ready_missing`,
    DROP COLUMN IF EXISTS `reconstruction_ready_process_id`,
    DROP COLUMN IF EXISTS `reconstruction_ready_mono_ns`,
    DROP COLUMN IF EXISTS `reconstruction_ready_date_time`,
    DROP COLUMN IF EXISTS `tracking_id`,
    DROP COLUMN IF EXISTS `tracking_process_id`,
    DROP COLUMN IF EXISTS `message_woof_header_root`,
    DROP COLUMN IF EXISTS `message_aggregator_index`,
    DROP COLUMN IF EXISTS `message_slot`,
    DROP COLUMN IF EXISTS `message_gossip_message_id`,
    DROP COLUMN IF EXISTS `message_transport`;

ALTER TABLE otel_pq_aggregate_received_local ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS `waggle_progress_piece_offsets_us`,
    DROP COLUMN IF EXISTS `waggle_progress_first_valid_piece_missing`,
    DROP COLUMN IF EXISTS `waggle_progress_first_valid_piece_process_id`,
    DROP COLUMN IF EXISTS `waggle_progress_first_valid_piece_mono_ns`,
    DROP COLUMN IF EXISTS `waggle_progress_first_valid_piece_date_time`,
    DROP COLUMN IF EXISTS `waggle_progress_header_ready_missing`,
    DROP COLUMN IF EXISTS `waggle_progress_header_ready_process_id`,
    DROP COLUMN IF EXISTS `waggle_progress_header_ready_mono_ns`,
    DROP COLUMN IF EXISTS `waggle_progress_header_ready_date_time`,
    DROP COLUMN IF EXISTS `waggle_progress_format`,
    DROP COLUMN IF EXISTS `reconstruction_ready_missing`,
    DROP COLUMN IF EXISTS `reconstruction_ready_process_id`,
    DROP COLUMN IF EXISTS `reconstruction_ready_mono_ns`,
    DROP COLUMN IF EXISTS `reconstruction_ready_date_time`,
    DROP COLUMN IF EXISTS `tracking_id`,
    DROP COLUMN IF EXISTS `tracking_process_id`,
    DROP COLUMN IF EXISTS `message_woof_header_root`,
    DROP COLUMN IF EXISTS `message_aggregator_index`,
    DROP COLUMN IF EXISTS `message_slot`,
    DROP COLUMN IF EXISTS `message_gossip_message_id`,
    DROP COLUMN IF EXISTS `message_transport`;

ALTER TABLE otel_pq_aggregate_processed ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS `message_woof_header_root`,
    DROP COLUMN IF EXISTS `message_aggregator_index`,
    DROP COLUMN IF EXISTS `message_slot`,
    DROP COLUMN IF EXISTS `message_gossip_message_id`,
    DROP COLUMN IF EXISTS `message_transport`;

ALTER TABLE otel_pq_aggregate_processed_local ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS `message_woof_header_root`,
    DROP COLUMN IF EXISTS `message_aggregator_index`,
    DROP COLUMN IF EXISTS `message_slot`,
    DROP COLUMN IF EXISTS `message_gossip_message_id`,
    DROP COLUMN IF EXISTS `message_transport`;

ALTER TABLE otel_pq_aggregate_publication ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS `handoff_admission_missing`,
    DROP COLUMN IF EXISTS `handoff_admission_process_id`,
    DROP COLUMN IF EXISTS `handoff_admission_mono_ns`,
    DROP COLUMN IF EXISTS `handoff_admission_date_time`,
    DROP COLUMN IF EXISTS `handoff_admission_reason`,
    DROP COLUMN IF EXISTS `handoff_admission_outcome`,
    DROP COLUMN IF EXISTS `origin_dispatch_missing`,
    DROP COLUMN IF EXISTS `origin_dispatch_process_id`,
    DROP COLUMN IF EXISTS `origin_dispatch_mono_ns`,
    DROP COLUMN IF EXISTS `origin_dispatch_date_time`,
    DROP COLUMN IF EXISTS `message_missing`,
    DROP COLUMN IF EXISTS `message_woof_header_root`,
    DROP COLUMN IF EXISTS `message_aggregator_index`,
    DROP COLUMN IF EXISTS `message_slot`,
    DROP COLUMN IF EXISTS `message_gossip_message_id`,
    DROP COLUMN IF EXISTS `message_transport`;

ALTER TABLE otel_pq_aggregate_publication_local ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS `handoff_admission_missing`,
    DROP COLUMN IF EXISTS `handoff_admission_process_id`,
    DROP COLUMN IF EXISTS `handoff_admission_mono_ns`,
    DROP COLUMN IF EXISTS `handoff_admission_date_time`,
    DROP COLUMN IF EXISTS `handoff_admission_reason`,
    DROP COLUMN IF EXISTS `handoff_admission_outcome`,
    DROP COLUMN IF EXISTS `origin_dispatch_missing`,
    DROP COLUMN IF EXISTS `origin_dispatch_process_id`,
    DROP COLUMN IF EXISTS `origin_dispatch_mono_ns`,
    DROP COLUMN IF EXISTS `origin_dispatch_date_time`,
    DROP COLUMN IF EXISTS `message_missing`,
    DROP COLUMN IF EXISTS `message_woof_header_root`,
    DROP COLUMN IF EXISTS `message_aggregator_index`,
    DROP COLUMN IF EXISTS `message_slot`,
    DROP COLUMN IF EXISTS `message_gossip_message_id`,
    DROP COLUMN IF EXISTS `message_transport`;

ALTER TABLE otel_pq_duty_completed ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS `reused_messages_woof_header_root`,
    DROP COLUMN IF EXISTS `reused_messages_aggregator_index`,
    DROP COLUMN IF EXISTS `reused_messages_slot`,
    DROP COLUMN IF EXISTS `reused_messages_gossip_message_id`,
    DROP COLUMN IF EXISTS `reused_messages_transport`;

ALTER TABLE otel_pq_duty_completed_local ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS `reused_messages_woof_header_root`,
    DROP COLUMN IF EXISTS `reused_messages_aggregator_index`,
    DROP COLUMN IF EXISTS `reused_messages_slot`,
    DROP COLUMN IF EXISTS `reused_messages_gossip_message_id`,
    DROP COLUMN IF EXISTS `reused_messages_transport`;

ALTER TABLE otel_cl_traffic_context ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS `waggle_io_tx_dispatch_before_hook`,
    DROP COLUMN IF EXISTS `waggle_io_tx_hook`,
    DROP COLUMN IF EXISTS `waggle_io_tx_status`,
    DROP COLUMN IF EXISTS `waggle_io_rx_dispatch_before_hook`,
    DROP COLUMN IF EXISTS `waggle_io_rx_hook`,
    DROP COLUMN IF EXISTS `waggle_io_rx_status`,
    DROP COLUMN IF EXISTS `waggle_io_network_library_revision`,
    DROP COLUMN IF EXISTS `waggle_io_protocol`,
    DROP COLUMN IF EXISTS `waggle_io_category`;

ALTER TABLE otel_cl_traffic_context_local ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS `waggle_io_tx_dispatch_before_hook`,
    DROP COLUMN IF EXISTS `waggle_io_tx_hook`,
    DROP COLUMN IF EXISTS `waggle_io_tx_status`,
    DROP COLUMN IF EXISTS `waggle_io_rx_dispatch_before_hook`,
    DROP COLUMN IF EXISTS `waggle_io_rx_hook`,
    DROP COLUMN IF EXISTS `waggle_io_rx_status`,
    DROP COLUMN IF EXISTS `waggle_io_network_library_revision`,
    DROP COLUMN IF EXISTS `waggle_io_protocol`,
    DROP COLUMN IF EXISTS `waggle_io_category`;

ALTER TABLE otel_cl_context_local ON CLUSTER '{cluster}'
    MODIFY ORDER BY (meta_network_name, event_date_time, node_id, service_name, process_id, event_seq);

ALTER TABLE otel_cl_context ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS `record_digest`;

ALTER TABLE otel_cl_context_local ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS `record_digest`;

ALTER TABLE otel_cl_object_processed_local ON CLUSTER '{cluster}'
    MODIFY ORDER BY (meta_network_name, event_date_time, node_id, service_name, process_id, event_seq);

ALTER TABLE otel_cl_object_processed ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS `record_digest`;

ALTER TABLE otel_cl_object_processed_local ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS `record_digest`;

ALTER TABLE otel_cl_object_publication_local ON CLUSTER '{cluster}'
    MODIFY ORDER BY (meta_network_name, event_date_time, node_id, service_name, process_id, event_seq);

ALTER TABLE otel_cl_object_publication ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS `record_digest`;

ALTER TABLE otel_cl_object_publication_local ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS `record_digest`;

ALTER TABLE otel_cl_object_received_local ON CLUSTER '{cluster}'
    MODIFY ORDER BY (meta_network_name, event_date_time, node_id, service_name, process_id, event_seq);

ALTER TABLE otel_cl_object_received ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS `record_digest`;

ALTER TABLE otel_cl_object_received_local ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS `record_digest`;

ALTER TABLE otel_cl_object_stage_local ON CLUSTER '{cluster}'
    MODIFY ORDER BY (meta_network_name, event_date_time, node_id, service_name, process_id, event_seq);

ALTER TABLE otel_cl_object_stage ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS `record_digest`;

ALTER TABLE otel_cl_object_stage_local ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS `record_digest`;

ALTER TABLE otel_cl_traffic_context_local ON CLUSTER '{cluster}'
    MODIFY ORDER BY (meta_network_name, event_date_time, node_id, service_name, process_id, event_seq);

ALTER TABLE otel_cl_traffic_context ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS `record_digest`;

ALTER TABLE otel_cl_traffic_context_local ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS `record_digest`;

ALTER TABLE otel_pq_aggregate_processed_local ON CLUSTER '{cluster}'
    MODIFY ORDER BY (meta_network_name, event_date_time, node_id, service_name, process_id, event_seq);

ALTER TABLE otel_pq_aggregate_processed ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS `record_digest`;

ALTER TABLE otel_pq_aggregate_processed_local ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS `record_digest`;

ALTER TABLE otel_pq_aggregate_publication_local ON CLUSTER '{cluster}'
    MODIFY ORDER BY (meta_network_name, event_date_time, node_id, service_name, process_id, event_seq);

ALTER TABLE otel_pq_aggregate_publication ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS `record_digest`;

ALTER TABLE otel_pq_aggregate_publication_local ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS `record_digest`;

ALTER TABLE otel_pq_aggregate_received_local ON CLUSTER '{cluster}'
    MODIFY ORDER BY (meta_network_name, event_date_time, node_id, service_name, process_id, event_seq);

ALTER TABLE otel_pq_aggregate_received ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS `record_digest`;

ALTER TABLE otel_pq_aggregate_received_local ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS `record_digest`;

ALTER TABLE otel_pq_aggregate_traffic_local ON CLUSTER '{cluster}'
    MODIFY ORDER BY (meta_network_name, event_date_time, node_id, service_name, process_id, event_seq);

ALTER TABLE otel_pq_aggregate_traffic ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS `record_digest`;

ALTER TABLE otel_pq_aggregate_traffic_local ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS `record_digest`;

ALTER TABLE otel_pq_context_local ON CLUSTER '{cluster}'
    MODIFY ORDER BY (meta_network_name, event_date_time, node_id, service_name, process_id, event_seq);

ALTER TABLE otel_pq_context ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS `record_digest`;

ALTER TABLE otel_pq_context_local ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS `record_digest`;

ALTER TABLE otel_pq_duty_completed_local ON CLUSTER '{cluster}'
    MODIFY ORDER BY (meta_network_name, event_date_time, node_id, service_name, process_id, event_seq);

ALTER TABLE otel_pq_duty_completed ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS `record_digest`;

ALTER TABLE otel_pq_duty_completed_local ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS `record_digest`;

ALTER TABLE otel_pq_duty_scheduled_local ON CLUSTER '{cluster}'
    MODIFY ORDER BY (meta_network_name, event_date_time, node_id, service_name, process_id, event_seq);

ALTER TABLE otel_pq_duty_scheduled ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS `record_digest`;

ALTER TABLE otel_pq_duty_scheduled_local ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS `record_digest`;

ALTER TABLE otel_pq_operation_admitted_local ON CLUSTER '{cluster}'
    MODIFY ORDER BY (meta_network_name, event_date_time, node_id, service_name, process_id, event_seq);

ALTER TABLE otel_pq_operation_admitted ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS `record_digest`;

ALTER TABLE otel_pq_operation_admitted_local ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS `record_digest`;

ALTER TABLE otel_pq_operation_completed_local ON CLUSTER '{cluster}'
    MODIFY ORDER BY (meta_network_name, event_date_time, node_id, service_name, process_id, event_seq);

ALTER TABLE otel_pq_operation_completed ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS `record_digest`;

ALTER TABLE otel_pq_operation_completed_local ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS `record_digest`;

ALTER TABLE otel_pq_validation_batch_local ON CLUSTER '{cluster}'
    MODIFY ORDER BY (meta_network_name, event_date_time, node_id, service_name, process_id, event_seq);

ALTER TABLE otel_pq_validation_batch ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS `record_digest`;

ALTER TABLE otel_pq_validation_batch_local ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS `record_digest`;
