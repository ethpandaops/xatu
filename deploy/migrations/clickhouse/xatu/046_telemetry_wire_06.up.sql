ALTER TABLE otel_pq_context_local ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS `aggregate_transports_gossipsub_identity_rule` Nullable(String) COMMENT 'gossipsub native identity rule, NULL when transport undeclared' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `aggregate_transports_gossipsub_receipt_code_location` Nullable(String) COMMENT 'gossipsub complete receipt hook, NULL when transport undeclared' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `aggregate_transports_gossipsub_receipt_decompression` Nullable(String) COMMENT 'gossipsub decompression ordering relative to receipt, NULL when transport undeclared' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `aggregate_transports_gossipsub_receipt_deduplication` Nullable(String) COMMENT 'gossipsub deduplication ordering relative to receipt, NULL when transport undeclared' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `aggregate_transports_gossipsub_incomplete_receive_coverage` Nullable(String) COMMENT 'gossipsub terminal receive coverage declaration, NULL when transport undeclared' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `aggregate_transports_gossipsub_incomplete_receive_code_location` Nullable(String) COMMENT 'gossipsub native terminal receive hook, NULL when transport undeclared' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `aggregate_transports_gossipsub_publish_code_location` Nullable(String) COMMENT 'gossipsub native publication hook declaration, NULL when transport undeclared' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `aggregate_transports_gossipsub_publish_acceptance` Nullable(String) COMMENT 'gossipsub meaning of native publication acceptance, NULL when transport undeclared' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `aggregate_transports_gossipsub_publish_origin_dispatch` Nullable(String) COMMENT 'gossipsub origin peer dispatch hook declaration, NULL when transport undeclared' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `aggregate_transports_waggle_identity_rule` Nullable(String) COMMENT 'waggle native identity rule, NULL when transport undeclared' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `aggregate_transports_waggle_receipt_code_location` Nullable(String) COMMENT 'waggle complete receipt hook, NULL when transport undeclared' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `aggregate_transports_waggle_receipt_decompression` Nullable(String) COMMENT 'waggle decompression ordering relative to receipt, NULL when transport undeclared' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `aggregate_transports_waggle_receipt_deduplication` Nullable(String) COMMENT 'waggle deduplication ordering relative to receipt, NULL when transport undeclared' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `aggregate_transports_waggle_incomplete_receive_coverage` Nullable(String) COMMENT 'waggle terminal receive coverage declaration, NULL when transport undeclared' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `aggregate_transports_waggle_incomplete_receive_code_location` Nullable(String) COMMENT 'waggle native terminal receive hook, NULL when transport undeclared' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `aggregate_transports_waggle_publish_code_location` Nullable(String) COMMENT 'waggle native publication hook declaration, NULL when transport undeclared' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `aggregate_transports_waggle_publish_acceptance` Nullable(String) COMMENT 'waggle meaning of native publication acceptance, NULL when transport undeclared' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `aggregate_transports_waggle_publish_origin_dispatch` Nullable(String) COMMENT 'waggle origin peer dispatch hook declaration, NULL when transport undeclared' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `aggregate_transports_waggle_reconstruction_coverage` Nullable(String) COMMENT 'Readiness coverage declaration' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `aggregate_transports_waggle_reconstruction_code_location` Nullable(String) COMMENT 'Native readiness hook' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `aggregate_transports_waggle_reconstruction_condition` Nullable(String) COMMENT 'Native reconstructability condition' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `aggregate_transports_waggle_piece_progress_coverage` Nullable(String) COMMENT 'Progress attachment coverage declaration' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `aggregate_transports_waggle_piece_progress_code_location` Nullable(String) COMMENT 'Indexed piece retention hook' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `aggregate_transports_waggle_piece_progress_sampling_policy` Nullable(String) COMMENT 'Progress selection policy' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `aggregate_transports_waggle_piece_progress_format` Nullable(String) COMMENT 'Declared indexed progress format, NULL when undeclared or unobserved' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `aggregate_transports_waggle_dissemination_policy_push_phase_ms_missing` Nullable(String) COMMENT 'Why effective push phase is unavailable' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `aggregate_transports_waggle_dissemination_policy_request_delay_ms_missing` Nullable(String) COMMENT 'Why effective request delay is unavailable' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `aggregate_transports_waggle_dissemination_policy_push_phase_ms` Nullable(UInt32) COMMENT 'Effective push phase in milliseconds, zero when disabled, NULL when unavailable or undeclared' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `aggregate_transports_waggle_dissemination_policy_request_delay_ms` Nullable(UInt32) COMMENT 'Effective request delay in milliseconds, zero when immediate, NULL when unavailable or undeclared' CODEC(ZSTD(1));

ALTER TABLE otel_pq_context ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS `aggregate_transports_gossipsub_identity_rule` Nullable(String) COMMENT 'gossipsub native identity rule, NULL when transport undeclared' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `aggregate_transports_gossipsub_receipt_code_location` Nullable(String) COMMENT 'gossipsub complete receipt hook, NULL when transport undeclared' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `aggregate_transports_gossipsub_receipt_decompression` Nullable(String) COMMENT 'gossipsub decompression ordering relative to receipt, NULL when transport undeclared' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `aggregate_transports_gossipsub_receipt_deduplication` Nullable(String) COMMENT 'gossipsub deduplication ordering relative to receipt, NULL when transport undeclared' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `aggregate_transports_gossipsub_incomplete_receive_coverage` Nullable(String) COMMENT 'gossipsub terminal receive coverage declaration, NULL when transport undeclared' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `aggregate_transports_gossipsub_incomplete_receive_code_location` Nullable(String) COMMENT 'gossipsub native terminal receive hook, NULL when transport undeclared' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `aggregate_transports_gossipsub_publish_code_location` Nullable(String) COMMENT 'gossipsub native publication hook declaration, NULL when transport undeclared' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `aggregate_transports_gossipsub_publish_acceptance` Nullable(String) COMMENT 'gossipsub meaning of native publication acceptance, NULL when transport undeclared' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `aggregate_transports_gossipsub_publish_origin_dispatch` Nullable(String) COMMENT 'gossipsub origin peer dispatch hook declaration, NULL when transport undeclared' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `aggregate_transports_waggle_identity_rule` Nullable(String) COMMENT 'waggle native identity rule, NULL when transport undeclared' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `aggregate_transports_waggle_receipt_code_location` Nullable(String) COMMENT 'waggle complete receipt hook, NULL when transport undeclared' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `aggregate_transports_waggle_receipt_decompression` Nullable(String) COMMENT 'waggle decompression ordering relative to receipt, NULL when transport undeclared' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `aggregate_transports_waggle_receipt_deduplication` Nullable(String) COMMENT 'waggle deduplication ordering relative to receipt, NULL when transport undeclared' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `aggregate_transports_waggle_incomplete_receive_coverage` Nullable(String) COMMENT 'waggle terminal receive coverage declaration, NULL when transport undeclared' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `aggregate_transports_waggle_incomplete_receive_code_location` Nullable(String) COMMENT 'waggle native terminal receive hook, NULL when transport undeclared' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `aggregate_transports_waggle_publish_code_location` Nullable(String) COMMENT 'waggle native publication hook declaration, NULL when transport undeclared' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `aggregate_transports_waggle_publish_acceptance` Nullable(String) COMMENT 'waggle meaning of native publication acceptance, NULL when transport undeclared' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `aggregate_transports_waggle_publish_origin_dispatch` Nullable(String) COMMENT 'waggle origin peer dispatch hook declaration, NULL when transport undeclared' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `aggregate_transports_waggle_reconstruction_coverage` Nullable(String) COMMENT 'Readiness coverage declaration' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `aggregate_transports_waggle_reconstruction_code_location` Nullable(String) COMMENT 'Native readiness hook' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `aggregate_transports_waggle_reconstruction_condition` Nullable(String) COMMENT 'Native reconstructability condition' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `aggregate_transports_waggle_piece_progress_coverage` Nullable(String) COMMENT 'Progress attachment coverage declaration' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `aggregate_transports_waggle_piece_progress_code_location` Nullable(String) COMMENT 'Indexed piece retention hook' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `aggregate_transports_waggle_piece_progress_sampling_policy` Nullable(String) COMMENT 'Progress selection policy' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `aggregate_transports_waggle_piece_progress_format` Nullable(String) COMMENT 'Declared indexed progress format, NULL when undeclared or unobserved' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `aggregate_transports_waggle_dissemination_policy_push_phase_ms_missing` Nullable(String) COMMENT 'Why effective push phase is unavailable' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `aggregate_transports_waggle_dissemination_policy_request_delay_ms_missing` Nullable(String) COMMENT 'Why effective request delay is unavailable' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `aggregate_transports_waggle_dissemination_policy_push_phase_ms` Nullable(UInt32) COMMENT 'Effective push phase in milliseconds, zero when disabled, NULL when unavailable or undeclared' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `aggregate_transports_waggle_dissemination_policy_request_delay_ms` Nullable(UInt32) COMMENT 'Effective request delay in milliseconds, zero when immediate, NULL when unavailable or undeclared' CODEC(ZSTD(1));

ALTER TABLE otel_pq_aggregate_received_local ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS `message_transport` Nullable(String) COMMENT 'Wire 0.6 native aggregate transport, NULL on legacy records' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `message_gossip_message_id` Nullable(String) COMMENT 'Wire 0.6 native GossipSub message ID in lowercase whole-byte hex' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `message_slot` Nullable(UInt64) COMMENT 'Slot in the native WOOF aggregate ID' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `message_aggregator_index` Nullable(UInt64) COMMENT 'Aggregator index in the native WOOF aggregate ID' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `message_woof_header_root` Nullable(FixedString(66)) COMMENT 'SSZ tree root of the unsigned WOOF AggregateHeader' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `tracking_process_id` Nullable(String) COMMENT 'Process that owns the native receive tracker' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `tracking_id` Nullable(String) COMMENT 'Process-local native receive tracker ID' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `reconstruction_ready_date_time` Nullable(DateTime64(9)) COMMENT 'First retained reconstructable Waggle input, source UTC at nanosecond precision' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `reconstruction_ready_mono_ns` Nullable(UInt64) COMMENT 'First retained reconstructable Waggle input, source monotonic nanoseconds' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `reconstruction_ready_process_id` Nullable(String) COMMENT 'First retained reconstructable Waggle input, clock process identity' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `reconstruction_ready_missing` Nullable(String) COMMENT 'First retained reconstructable Waggle input, explicit missing marker when supplied' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `waggle_progress_format` Nullable(String) COMMENT 'Sample format, NULL when the progress attachment is omitted' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `waggle_progress_header_ready_date_time` Nullable(DateTime64(9)) COMMENT 'Validated header retained, source UTC at nanosecond precision' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `waggle_progress_header_ready_mono_ns` Nullable(UInt64) COMMENT 'Validated header retained, source monotonic nanoseconds' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `waggle_progress_header_ready_process_id` Nullable(String) COMMENT 'Validated header retained, clock process identity' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `waggle_progress_header_ready_missing` Nullable(String) COMMENT 'Validated header retained, explicit missing marker when supplied' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `waggle_progress_first_valid_piece_date_time` Nullable(DateTime64(9)) COMMENT 'First retained valid indexed piece, source UTC at nanosecond precision' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `waggle_progress_first_valid_piece_mono_ns` Nullable(UInt64) COMMENT 'First retained valid indexed piece, source monotonic nanoseconds' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `waggle_progress_first_valid_piece_process_id` Nullable(String) COMMENT 'First retained valid indexed piece, clock process identity' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `waggle_progress_first_valid_piece_missing` Nullable(String) COMMENT 'First retained valid indexed piece, explicit missing marker when supplied' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `waggle_progress_piece_offsets_us` Array(UInt32) COMMENT 'Indexed offsets from first valid piece in microseconds, UInt32 max means unretained, empty when attachment omitted' CODEC(ZSTD(1));

ALTER TABLE otel_pq_aggregate_received ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS `message_transport` Nullable(String) COMMENT 'Wire 0.6 native aggregate transport, NULL on legacy records' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `message_gossip_message_id` Nullable(String) COMMENT 'Wire 0.6 native GossipSub message ID in lowercase whole-byte hex' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `message_slot` Nullable(UInt64) COMMENT 'Slot in the native WOOF aggregate ID' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `message_aggregator_index` Nullable(UInt64) COMMENT 'Aggregator index in the native WOOF aggregate ID' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `message_woof_header_root` Nullable(FixedString(66)) COMMENT 'SSZ tree root of the unsigned WOOF AggregateHeader' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `tracking_process_id` Nullable(String) COMMENT 'Process that owns the native receive tracker' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `tracking_id` Nullable(String) COMMENT 'Process-local native receive tracker ID' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `reconstruction_ready_date_time` Nullable(DateTime64(9)) COMMENT 'First retained reconstructable Waggle input, source UTC at nanosecond precision' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `reconstruction_ready_mono_ns` Nullable(UInt64) COMMENT 'First retained reconstructable Waggle input, source monotonic nanoseconds' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `reconstruction_ready_process_id` Nullable(String) COMMENT 'First retained reconstructable Waggle input, clock process identity' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `reconstruction_ready_missing` Nullable(String) COMMENT 'First retained reconstructable Waggle input, explicit missing marker when supplied' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `waggle_progress_format` Nullable(String) COMMENT 'Sample format, NULL when the progress attachment is omitted' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `waggle_progress_header_ready_date_time` Nullable(DateTime64(9)) COMMENT 'Validated header retained, source UTC at nanosecond precision' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `waggle_progress_header_ready_mono_ns` Nullable(UInt64) COMMENT 'Validated header retained, source monotonic nanoseconds' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `waggle_progress_header_ready_process_id` Nullable(String) COMMENT 'Validated header retained, clock process identity' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `waggle_progress_header_ready_missing` Nullable(String) COMMENT 'Validated header retained, explicit missing marker when supplied' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `waggle_progress_first_valid_piece_date_time` Nullable(DateTime64(9)) COMMENT 'First retained valid indexed piece, source UTC at nanosecond precision' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `waggle_progress_first_valid_piece_mono_ns` Nullable(UInt64) COMMENT 'First retained valid indexed piece, source monotonic nanoseconds' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `waggle_progress_first_valid_piece_process_id` Nullable(String) COMMENT 'First retained valid indexed piece, clock process identity' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `waggle_progress_first_valid_piece_missing` Nullable(String) COMMENT 'First retained valid indexed piece, explicit missing marker when supplied' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `waggle_progress_piece_offsets_us` Array(UInt32) COMMENT 'Indexed offsets from first valid piece in microseconds, UInt32 max means unretained, empty when attachment omitted' CODEC(ZSTD(1));

ALTER TABLE otel_pq_aggregate_processed_local ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS `message_transport` Nullable(String) COMMENT 'Wire 0.6 native aggregate transport, NULL on legacy records' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `message_gossip_message_id` Nullable(String) COMMENT 'Wire 0.6 native GossipSub message ID in lowercase whole-byte hex' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `message_slot` Nullable(UInt64) COMMENT 'Slot in the native WOOF aggregate ID' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `message_aggregator_index` Nullable(UInt64) COMMENT 'Aggregator index in the native WOOF aggregate ID' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `message_woof_header_root` Nullable(FixedString(66)) COMMENT 'SSZ tree root of the unsigned WOOF AggregateHeader' CODEC(ZSTD(1));

ALTER TABLE otel_pq_aggregate_processed ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS `message_transport` Nullable(String) COMMENT 'Wire 0.6 native aggregate transport, NULL on legacy records' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `message_gossip_message_id` Nullable(String) COMMENT 'Wire 0.6 native GossipSub message ID in lowercase whole-byte hex' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `message_slot` Nullable(UInt64) COMMENT 'Slot in the native WOOF aggregate ID' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `message_aggregator_index` Nullable(UInt64) COMMENT 'Aggregator index in the native WOOF aggregate ID' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `message_woof_header_root` Nullable(FixedString(66)) COMMENT 'SSZ tree root of the unsigned WOOF AggregateHeader' CODEC(ZSTD(1));

ALTER TABLE otel_pq_aggregate_publication_local ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS `message_transport` Nullable(String) COMMENT 'Wire 0.6 native aggregate transport, NULL on legacy records' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `message_gossip_message_id` Nullable(String) COMMENT 'Wire 0.6 native GossipSub message ID in lowercase whole-byte hex' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `message_slot` Nullable(UInt64) COMMENT 'Slot in the native WOOF aggregate ID' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `message_aggregator_index` Nullable(UInt64) COMMENT 'Aggregator index in the native WOOF aggregate ID' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `message_woof_header_root` Nullable(FixedString(66)) COMMENT 'SSZ tree root of the unsigned WOOF AggregateHeader' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `message_missing` Nullable(String) COMMENT 'Why the native publication identity is unavailable, not_created on wire 0.6' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `origin_dispatch_date_time` Nullable(DateTime64(9)) COMMENT 'First accepted origin peer-queue handoff, source UTC at nanosecond precision' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `origin_dispatch_mono_ns` Nullable(UInt64) COMMENT 'First accepted origin peer-queue handoff, source monotonic nanoseconds' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `origin_dispatch_process_id` Nullable(String) COMMENT 'First accepted origin peer-queue handoff, clock process identity' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `origin_dispatch_missing` Nullable(String) COMMENT 'First accepted origin peer-queue handoff, explicit missing marker when supplied' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `handoff_admission_outcome` Nullable(String) COMMENT 'Actual whole-object handoff queue disposition, NULL when omitted' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `handoff_admission_reason` Nullable(String) COMMENT 'Reason the whole-object handoff queue refused the object' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `handoff_admission_date_time` Nullable(DateTime64(9)) COMMENT 'Observed handoff admission disposition, source UTC at nanosecond precision' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `handoff_admission_mono_ns` Nullable(UInt64) COMMENT 'Observed handoff admission disposition, source monotonic nanoseconds' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `handoff_admission_process_id` Nullable(String) COMMENT 'Observed handoff admission disposition, clock process identity' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `handoff_admission_missing` Nullable(String) COMMENT 'Observed handoff admission disposition, explicit missing marker when supplied' CODEC(ZSTD(1));

ALTER TABLE otel_pq_aggregate_publication ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS `message_transport` Nullable(String) COMMENT 'Wire 0.6 native aggregate transport, NULL on legacy records' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `message_gossip_message_id` Nullable(String) COMMENT 'Wire 0.6 native GossipSub message ID in lowercase whole-byte hex' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `message_slot` Nullable(UInt64) COMMENT 'Slot in the native WOOF aggregate ID' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `message_aggregator_index` Nullable(UInt64) COMMENT 'Aggregator index in the native WOOF aggregate ID' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `message_woof_header_root` Nullable(FixedString(66)) COMMENT 'SSZ tree root of the unsigned WOOF AggregateHeader' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `message_missing` Nullable(String) COMMENT 'Why the native publication identity is unavailable, not_created on wire 0.6' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `origin_dispatch_date_time` Nullable(DateTime64(9)) COMMENT 'First accepted origin peer-queue handoff, source UTC at nanosecond precision' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `origin_dispatch_mono_ns` Nullable(UInt64) COMMENT 'First accepted origin peer-queue handoff, source monotonic nanoseconds' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `origin_dispatch_process_id` Nullable(String) COMMENT 'First accepted origin peer-queue handoff, clock process identity' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `origin_dispatch_missing` Nullable(String) COMMENT 'First accepted origin peer-queue handoff, explicit missing marker when supplied' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `handoff_admission_outcome` Nullable(String) COMMENT 'Actual whole-object handoff queue disposition, NULL when omitted' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `handoff_admission_reason` Nullable(String) COMMENT 'Reason the whole-object handoff queue refused the object' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `handoff_admission_date_time` Nullable(DateTime64(9)) COMMENT 'Observed handoff admission disposition, source UTC at nanosecond precision' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `handoff_admission_mono_ns` Nullable(UInt64) COMMENT 'Observed handoff admission disposition, source monotonic nanoseconds' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `handoff_admission_process_id` Nullable(String) COMMENT 'Observed handoff admission disposition, clock process identity' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `handoff_admission_missing` Nullable(String) COMMENT 'Observed handoff admission disposition, explicit missing marker when supplied' CODEC(ZSTD(1));

ALTER TABLE otel_pq_duty_completed_local ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS `reused_messages_transport` Array(String) COMMENT 'Native transport for each reused message, parallel to reused_messages_topic' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `reused_messages_gossip_message_id` Array(String) COMMENT 'Wire 0.6 GossipSub IDs, parallel to reused_messages_topic with empty entries for Waggle' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `reused_messages_slot` Array(Nullable(UInt64)) COMMENT 'Native WOOF slots, parallel to reused_messages_topic with NULL entries for GossipSub' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `reused_messages_aggregator_index` Array(Nullable(UInt64)) COMMENT 'Native WOOF aggregator indices, parallel to reused_messages_topic with NULL entries for GossipSub' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `reused_messages_woof_header_root` Array(String) COMMENT 'Native WOOF header roots, parallel to reused_messages_topic with empty entries for GossipSub' CODEC(ZSTD(1));

ALTER TABLE otel_pq_duty_completed ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS `reused_messages_transport` Array(String) COMMENT 'Native transport for each reused message, parallel to reused_messages_topic' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `reused_messages_gossip_message_id` Array(String) COMMENT 'Wire 0.6 GossipSub IDs, parallel to reused_messages_topic with empty entries for Waggle' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `reused_messages_slot` Array(Nullable(UInt64)) COMMENT 'Native WOOF slots, parallel to reused_messages_topic with NULL entries for GossipSub' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `reused_messages_aggregator_index` Array(Nullable(UInt64)) COMMENT 'Native WOOF aggregator indices, parallel to reused_messages_topic with NULL entries for GossipSub' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `reused_messages_woof_header_root` Array(String) COMMENT 'Native WOOF header roots, parallel to reused_messages_topic with empty entries for GossipSub' CODEC(ZSTD(1));

ALTER TABLE otel_cl_traffic_context_local ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS `waggle_io_category` Nullable(String) COMMENT 'Waggle aggregate category, NULL when undeclared' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `waggle_io_protocol` Nullable(String) COMMENT 'Selected Waggle protocol, NULL when undeclared' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `waggle_io_network_library_revision` Nullable(String) COMMENT 'Waggle library revision, NULL when undeclared' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `waggle_io_rx_status` Nullable(String) COMMENT 'Waggle RX coverage status, NULL when undeclared' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `waggle_io_rx_hook` Nullable(String) COMMENT 'Waggle RX hook boundary or reason unavailable, NULL when undeclared' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `waggle_io_rx_dispatch_before_hook` Nullable(String) COMMENT 'Waggle RX dispatch or buffering before the hook, NULL when undeclared' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `waggle_io_tx_status` Nullable(String) COMMENT 'Waggle TX coverage status, NULL when undeclared' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `waggle_io_tx_hook` Nullable(String) COMMENT 'Waggle TX hook boundary or reason unavailable, NULL when undeclared' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `waggle_io_tx_dispatch_before_hook` Nullable(String) COMMENT 'Waggle TX dispatch or buffering before the hook, NULL when undeclared' CODEC(ZSTD(1));

ALTER TABLE otel_cl_traffic_context ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS `waggle_io_category` Nullable(String) COMMENT 'Waggle aggregate category, NULL when undeclared' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `waggle_io_protocol` Nullable(String) COMMENT 'Selected Waggle protocol, NULL when undeclared' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `waggle_io_network_library_revision` Nullable(String) COMMENT 'Waggle library revision, NULL when undeclared' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `waggle_io_rx_status` Nullable(String) COMMENT 'Waggle RX coverage status, NULL when undeclared' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `waggle_io_rx_hook` Nullable(String) COMMENT 'Waggle RX hook boundary or reason unavailable, NULL when undeclared' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `waggle_io_rx_dispatch_before_hook` Nullable(String) COMMENT 'Waggle RX dispatch or buffering before the hook, NULL when undeclared' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `waggle_io_tx_status` Nullable(String) COMMENT 'Waggle TX coverage status, NULL when undeclared' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `waggle_io_tx_hook` Nullable(String) COMMENT 'Waggle TX hook boundary or reason unavailable, NULL when undeclared' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `waggle_io_tx_dispatch_before_hook` Nullable(String) COMMENT 'Waggle TX dispatch or buffering before the hook, NULL when undeclared' CODEC(ZSTD(1));

CREATE TABLE IF NOT EXISTS otel_pq_aggregate_receive_incomplete_local ON CLUSTER '{cluster}'
(
    `updated_date_time` DateTime COMMENT 'Timestamp when the record was last updated' CODEC(DoubleDelta, ZSTD(1)),
    `event_date_time` DateTime64(9) COMMENT 'Source event time: the OTLP LogRecord timestamp set by the emitting client, nanosecond precision' CODEC(DoubleDelta, ZSTD(1)),
    `node_id` LowCardinality(String) COMMENT 'Operator-assigned logical node identity (resource attribute eth.node.id), shared by an associated beacon node and validator client',
    `service_name` LowCardinality(String) COMMENT 'Emitting service (resource attribute service.name), for example lighthouse-bn',
    `process_id` LowCardinality(String) COMMENT 'UUID the emitting process generated at start (resource attribute service.instance.id), not an OS PID',
    `event_seq` UInt64 COMMENT 'Sequence number of the event within process_id (eth.telemetry.event_seq), (process_id, event_seq) identifies an event across export retries' CODEC(ZSTD(1)),
    `context_id` LowCardinality(String) COMMENT 'Immutable context within process_id (eth.telemetry.context_id), resolve it with otel_pq_context on (process_id, context_id)',
    `mode` LowCardinality(String) COMMENT 'production for live gossip and actual duties, experiment or replay for records from separate tooling (eth.telemetry.mode)',
    `schema_version` LowCardinality(String) COMMENT 'Telemetry schema version of the record (eth.telemetry.schema_version), for example eth.telemetry/0.6',
    `message_topic` LowCardinality(String) COMMENT 'Full gossip topic of the message',
    `message_transport` LowCardinality(String) COMMENT 'Native aggregate transport',
    `message_gossip_message_id` Nullable(String) COMMENT 'Wire 0.6 native GossipSub message ID in lowercase whole-byte hex' CODEC(ZSTD(1)),
    `message_slot` Nullable(UInt64) COMMENT 'Slot in the native WOOF aggregate ID' CODEC(ZSTD(1)),
    `message_aggregator_index` Nullable(UInt64) COMMENT 'Aggregator index in the native WOOF aggregate ID' CODEC(ZSTD(1)),
    `message_woof_header_root` Nullable(FixedString(66)) COMMENT 'SSZ tree root of the unsigned WOOF AggregateHeader' CODEC(ZSTD(1)),
    `tracking_process_id` LowCardinality(String) COMMENT 'Process that owns the native receive tracker',
    `tracking_id` String COMMENT 'Process-local native receive tracker ID' CODEC(ZSTD(1)),
    `terminal_date_time` DateTime64(9) COMMENT 'Native tracker closure UTC at nanosecond precision' CODEC(ZSTD(1)),
    `terminal_mono_ns` UInt64 COMMENT 'Native tracker closure monotonic nanoseconds' CODEC(ZSTD(1)),
    `terminal_process_id` LowCardinality(String) COMMENT 'Clock process identity for the native tracker closure',
    `outcome` LowCardinality(String) COMMENT 'Native terminal disposition, failed, expired or cancelled',
    `reason` LowCardinality(String) COMMENT 'Native terminal reason, assembly_error, invalid, evicted, timeout, cancelled or other',
    `reconstruction_ready_date_time` Nullable(DateTime64(9)) COMMENT 'First retained reconstructable Waggle input, source UTC at nanosecond precision' CODEC(ZSTD(1)),
    `reconstruction_ready_mono_ns` Nullable(UInt64) COMMENT 'First retained reconstructable Waggle input, source monotonic nanoseconds' CODEC(ZSTD(1)),
    `reconstruction_ready_process_id` Nullable(String) COMMENT 'First retained reconstructable Waggle input, clock process identity' CODEC(ZSTD(1)),
    `reconstruction_ready_missing` Nullable(String) COMMENT 'First retained reconstructable Waggle input, explicit missing marker when supplied' CODEC(ZSTD(1)),
    `waggle_progress_format` Nullable(String) COMMENT 'Sample format, NULL when the progress attachment is omitted' CODEC(ZSTD(1)),
    `waggle_progress_header_ready_date_time` Nullable(DateTime64(9)) COMMENT 'Validated header retained, source UTC at nanosecond precision' CODEC(ZSTD(1)),
    `waggle_progress_header_ready_mono_ns` Nullable(UInt64) COMMENT 'Validated header retained, source monotonic nanoseconds' CODEC(ZSTD(1)),
    `waggle_progress_header_ready_process_id` Nullable(String) COMMENT 'Validated header retained, clock process identity' CODEC(ZSTD(1)),
    `waggle_progress_header_ready_missing` Nullable(String) COMMENT 'Validated header retained, explicit missing marker when supplied' CODEC(ZSTD(1)),
    `waggle_progress_first_valid_piece_date_time` Nullable(DateTime64(9)) COMMENT 'First retained valid indexed piece, source UTC at nanosecond precision' CODEC(ZSTD(1)),
    `waggle_progress_first_valid_piece_mono_ns` Nullable(UInt64) COMMENT 'First retained valid indexed piece, source monotonic nanoseconds' CODEC(ZSTD(1)),
    `waggle_progress_first_valid_piece_process_id` Nullable(String) COMMENT 'First retained valid indexed piece, clock process identity' CODEC(ZSTD(1)),
    `waggle_progress_first_valid_piece_missing` Nullable(String) COMMENT 'First retained valid indexed piece, explicit missing marker when supplied' CODEC(ZSTD(1)),
    `waggle_progress_piece_offsets_us` Array(UInt32) COMMENT 'Indexed offsets from first valid piece in microseconds, UInt32 max means unretained, empty when attachment omitted' CODEC(ZSTD(1)),
    `meta_client_name` LowCardinality(String) COMMENT 'Name of the sentry that received the event',
    `meta_client_version` LowCardinality(String) COMMENT 'Version of the sentry that received the event',
    `meta_client_implementation` LowCardinality(String) COMMENT 'Implementation of the sentry that received the event',
    `meta_client_os` LowCardinality(String) COMMENT 'Operating system of the sentry that received the event',
    `meta_client_ip` Nullable(IPv6) COMMENT 'IP address of the sentry that received the event' CODEC(ZSTD(1)),
    `meta_client_geo_city` LowCardinality(String) COMMENT 'City of the sentry that received the event',
    `meta_client_geo_country` LowCardinality(String) COMMENT 'Country of the sentry that received the event',
    `meta_client_geo_country_code` LowCardinality(String) COMMENT 'Country code of the sentry that received the event',
    `meta_client_geo_continent_code` LowCardinality(String) COMMENT 'Continent code of the sentry that received the event',
    `meta_client_geo_longitude` Nullable(Float64) COMMENT 'Longitude of the sentry that received the event' CODEC(ZSTD(1)),
    `meta_client_geo_latitude` Nullable(Float64) COMMENT 'Latitude of the sentry that received the event' CODEC(ZSTD(1)),
    `meta_client_geo_autonomous_system_number` Nullable(UInt32) COMMENT 'Autonomous system number of the sentry that received the event' CODEC(ZSTD(1)),
    `meta_client_geo_autonomous_system_organization` Nullable(String) COMMENT 'Autonomous system organization of the sentry that received the event' CODEC(ZSTD(1)),
    `meta_network_name` LowCardinality(String) COMMENT 'Ethereum network name of the beacon node the sentry is attached to',
    `meta_consensus_version` LowCardinality(String) COMMENT 'Version of the consensus client the sentry is attached to',
    `meta_consensus_version_major` LowCardinality(String) COMMENT 'Major version of the consensus client the sentry is attached to',
    `meta_consensus_version_minor` LowCardinality(String) COMMENT 'Minor version of the consensus client the sentry is attached to',
    `meta_consensus_version_patch` LowCardinality(String) COMMENT 'Patch version of the consensus client the sentry is attached to',
    `meta_consensus_implementation` LowCardinality(String) COMMENT 'Implementation of the consensus client the sentry is attached to',
    `meta_client_clock_drift` Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the collector reported, NULL when unavailable' CODEC(ZSTD(1)),
    `record_digest` String COMMENT 'Digest of a wire 0.6 source record, empty for legacy records' CODEC(ZSTD(1))
)
ENGINE = ReplicatedReplacingMergeTree('/clickhouse/{installation}/{cluster}/tables/{shard}/{database}/{table}', '{replica}', updated_date_time)
PARTITION BY (meta_network_name, toYYYYMM(event_date_time))
PRIMARY KEY (meta_network_name, event_date_time, node_id, service_name, process_id, event_seq)
ORDER BY (meta_network_name, event_date_time, node_id, service_name, process_id, event_seq, record_digest)
COMMENT 'Each row is a pq.aggregate_receive_incomplete event at native tracker closure before complete application delivery.';

CREATE TABLE IF NOT EXISTS otel_pq_aggregate_receive_incomplete ON CLUSTER '{cluster}'
AS otel_pq_aggregate_receive_incomplete_local
ENGINE = Distributed('{cluster}', currentDatabase(), 'otel_pq_aggregate_receive_incomplete_local', cityHash64(process_id, event_seq))
COMMENT 'Each row is a pq.aggregate_receive_incomplete event at native tracker closure before complete application delivery.';

ALTER TABLE otel_cl_context_local ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS `record_digest` String COMMENT 'Digest of a wire 0.6 source record, empty for legacy records' CODEC(ZSTD(1)),
    MODIFY ORDER BY (meta_network_name, event_date_time, node_id, service_name, process_id, event_seq, record_digest);

ALTER TABLE otel_cl_context ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS `record_digest` String COMMENT 'Digest of a wire 0.6 source record, empty for legacy records' CODEC(ZSTD(1));

ALTER TABLE otel_cl_object_processed_local ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS `record_digest` String COMMENT 'Digest of a wire 0.6 source record, empty for legacy records' CODEC(ZSTD(1)),
    MODIFY ORDER BY (meta_network_name, event_date_time, node_id, service_name, process_id, event_seq, record_digest);

ALTER TABLE otel_cl_object_processed ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS `record_digest` String COMMENT 'Digest of a wire 0.6 source record, empty for legacy records' CODEC(ZSTD(1));

ALTER TABLE otel_cl_object_publication_local ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS `record_digest` String COMMENT 'Digest of a wire 0.6 source record, empty for legacy records' CODEC(ZSTD(1)),
    MODIFY ORDER BY (meta_network_name, event_date_time, node_id, service_name, process_id, event_seq, record_digest);

ALTER TABLE otel_cl_object_publication ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS `record_digest` String COMMENT 'Digest of a wire 0.6 source record, empty for legacy records' CODEC(ZSTD(1));

ALTER TABLE otel_cl_object_received_local ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS `record_digest` String COMMENT 'Digest of a wire 0.6 source record, empty for legacy records' CODEC(ZSTD(1)),
    MODIFY ORDER BY (meta_network_name, event_date_time, node_id, service_name, process_id, event_seq, record_digest);

ALTER TABLE otel_cl_object_received ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS `record_digest` String COMMENT 'Digest of a wire 0.6 source record, empty for legacy records' CODEC(ZSTD(1));

ALTER TABLE otel_cl_object_stage_local ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS `record_digest` String COMMENT 'Digest of a wire 0.6 source record, empty for legacy records' CODEC(ZSTD(1)),
    MODIFY ORDER BY (meta_network_name, event_date_time, node_id, service_name, process_id, event_seq, record_digest);

ALTER TABLE otel_cl_object_stage ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS `record_digest` String COMMENT 'Digest of a wire 0.6 source record, empty for legacy records' CODEC(ZSTD(1));

ALTER TABLE otel_cl_traffic_context_local ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS `record_digest` String COMMENT 'Digest of a wire 0.6 source record, empty for legacy records' CODEC(ZSTD(1)),
    MODIFY ORDER BY (meta_network_name, event_date_time, node_id, service_name, process_id, event_seq, record_digest);

ALTER TABLE otel_cl_traffic_context ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS `record_digest` String COMMENT 'Digest of a wire 0.6 source record, empty for legacy records' CODEC(ZSTD(1));

ALTER TABLE otel_pq_aggregate_processed_local ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS `record_digest` String COMMENT 'Digest of a wire 0.6 source record, empty for legacy records' CODEC(ZSTD(1)),
    MODIFY ORDER BY (meta_network_name, event_date_time, node_id, service_name, process_id, event_seq, record_digest);

ALTER TABLE otel_pq_aggregate_processed ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS `record_digest` String COMMENT 'Digest of a wire 0.6 source record, empty for legacy records' CODEC(ZSTD(1));

ALTER TABLE otel_pq_aggregate_publication_local ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS `record_digest` String COMMENT 'Digest of a wire 0.6 source record, empty for legacy records' CODEC(ZSTD(1)),
    MODIFY ORDER BY (meta_network_name, event_date_time, node_id, service_name, process_id, event_seq, record_digest);

ALTER TABLE otel_pq_aggregate_publication ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS `record_digest` String COMMENT 'Digest of a wire 0.6 source record, empty for legacy records' CODEC(ZSTD(1));

ALTER TABLE otel_pq_aggregate_received_local ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS `record_digest` String COMMENT 'Digest of a wire 0.6 source record, empty for legacy records' CODEC(ZSTD(1)),
    MODIFY ORDER BY (meta_network_name, event_date_time, node_id, service_name, process_id, event_seq, record_digest);

ALTER TABLE otel_pq_aggregate_received ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS `record_digest` String COMMENT 'Digest of a wire 0.6 source record, empty for legacy records' CODEC(ZSTD(1));

ALTER TABLE otel_pq_aggregate_traffic_local ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS `record_digest` String COMMENT 'Digest of a wire 0.6 source record, empty for legacy records' CODEC(ZSTD(1)),
    MODIFY ORDER BY (meta_network_name, event_date_time, node_id, service_name, process_id, event_seq, record_digest);

ALTER TABLE otel_pq_aggregate_traffic ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS `record_digest` String COMMENT 'Digest of a wire 0.6 source record, empty for legacy records' CODEC(ZSTD(1));

ALTER TABLE otel_pq_context_local ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS `record_digest` String COMMENT 'Digest of a wire 0.6 source record, empty for legacy records' CODEC(ZSTD(1)),
    MODIFY ORDER BY (meta_network_name, event_date_time, node_id, service_name, process_id, event_seq, record_digest);

ALTER TABLE otel_pq_context ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS `record_digest` String COMMENT 'Digest of a wire 0.6 source record, empty for legacy records' CODEC(ZSTD(1));

ALTER TABLE otel_pq_duty_completed_local ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS `record_digest` String COMMENT 'Digest of a wire 0.6 source record, empty for legacy records' CODEC(ZSTD(1)),
    MODIFY ORDER BY (meta_network_name, event_date_time, node_id, service_name, process_id, event_seq, record_digest);

ALTER TABLE otel_pq_duty_completed ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS `record_digest` String COMMENT 'Digest of a wire 0.6 source record, empty for legacy records' CODEC(ZSTD(1));

ALTER TABLE otel_pq_duty_scheduled_local ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS `record_digest` String COMMENT 'Digest of a wire 0.6 source record, empty for legacy records' CODEC(ZSTD(1)),
    MODIFY ORDER BY (meta_network_name, event_date_time, node_id, service_name, process_id, event_seq, record_digest);

ALTER TABLE otel_pq_duty_scheduled ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS `record_digest` String COMMENT 'Digest of a wire 0.6 source record, empty for legacy records' CODEC(ZSTD(1));

ALTER TABLE otel_pq_operation_admitted_local ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS `record_digest` String COMMENT 'Digest of a wire 0.6 source record, empty for legacy records' CODEC(ZSTD(1)),
    MODIFY ORDER BY (meta_network_name, event_date_time, node_id, service_name, process_id, event_seq, record_digest);

ALTER TABLE otel_pq_operation_admitted ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS `record_digest` String COMMENT 'Digest of a wire 0.6 source record, empty for legacy records' CODEC(ZSTD(1));

ALTER TABLE otel_pq_operation_completed_local ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS `record_digest` String COMMENT 'Digest of a wire 0.6 source record, empty for legacy records' CODEC(ZSTD(1)),
    MODIFY ORDER BY (meta_network_name, event_date_time, node_id, service_name, process_id, event_seq, record_digest);

ALTER TABLE otel_pq_operation_completed ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS `record_digest` String COMMENT 'Digest of a wire 0.6 source record, empty for legacy records' CODEC(ZSTD(1));

ALTER TABLE otel_pq_validation_batch_local ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS `record_digest` String COMMENT 'Digest of a wire 0.6 source record, empty for legacy records' CODEC(ZSTD(1)),
    MODIFY ORDER BY (meta_network_name, event_date_time, node_id, service_name, process_id, event_seq, record_digest);

ALTER TABLE otel_pq_validation_batch ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS `record_digest` String COMMENT 'Digest of a wire 0.6 source record, empty for legacy records' CODEC(ZSTD(1));
