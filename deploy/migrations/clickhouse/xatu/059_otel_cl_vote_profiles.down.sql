DROP TABLE IF EXISTS otel_cl_attestation_subscription ON CLUSTER '{cluster}' SYNC;
DROP TABLE IF EXISTS otel_cl_attestation_subscription_local ON CLUSTER '{cluster}' SYNC;

ALTER TABLE otel_cl_context_local ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS `vote_kind`,
    DROP COLUMN IF EXISTS `vote_receipt_identity`,
    DROP COLUMN IF EXISTS `vote_receive_sources`,
    DROP COLUMN IF EXISTS `vote_publication_roles`,
    DROP COLUMN IF EXISTS `vote_receipt_after_decompression`,
    DROP COLUMN IF EXISTS `vote_receipt_after_deduplication`,
    DROP COLUMN IF EXISTS `vote_receipt_after_validation_queue`,
    DROP COLUMN IF EXISTS `vote_handoff_status`,
    DROP COLUMN IF EXISTS `vote_handoff_description`,
    DROP COLUMN IF EXISTS `vote_network_result_status`,
    DROP COLUMN IF EXISTS `vote_network_result_description`,
    DROP COLUMN IF EXISTS `vote_receipt_status`,
    DROP COLUMN IF EXISTS `vote_receipt_description`,
    DROP COLUMN IF EXISTS `vote_decode_status`,
    DROP COLUMN IF EXISTS `vote_decode_description`,
    DROP COLUMN IF EXISTS `vote_validation_status`,
    DROP COLUMN IF EXISTS `vote_validation_description`,
    DROP COLUMN IF EXISTS `vote_import_status`,
    DROP COLUMN IF EXISTS `vote_import_description`,
    DROP COLUMN IF EXISTS `vote_payload_available_status`,
    DROP COLUMN IF EXISTS `vote_payload_available_description`,
    DROP COLUMN IF EXISTS `vote_execution_validation_status`,
    DROP COLUMN IF EXISTS `vote_execution_validation_description`,
    DROP COLUMN IF EXISTS `ptc_sampling_slots_per_epoch`,
    DROP COLUMN IF EXISTS `ptc_sampling_slot_positions`,
    DROP COLUMN IF EXISTS `attestation_sampling_slots_per_epoch`,
    DROP COLUMN IF EXISTS `attestation_sampling_slot_positions`,
    DROP COLUMN IF EXISTS `attestation_rotating_sampling_slots_per_epoch`,
    DROP COLUMN IF EXISTS `attestation_rotating_sampling_slots_sampled`,
    DROP COLUMN IF EXISTS `attestation_rotating_sampling_seed`,
    DROP COLUMN IF EXISTS `attestation_subscriptions_status`,
    DROP COLUMN IF EXISTS `attestation_subscriptions_description`;

ALTER TABLE otel_cl_context ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS `vote_kind`,
    DROP COLUMN IF EXISTS `vote_receipt_identity`,
    DROP COLUMN IF EXISTS `vote_receive_sources`,
    DROP COLUMN IF EXISTS `vote_publication_roles`,
    DROP COLUMN IF EXISTS `vote_receipt_after_decompression`,
    DROP COLUMN IF EXISTS `vote_receipt_after_deduplication`,
    DROP COLUMN IF EXISTS `vote_receipt_after_validation_queue`,
    DROP COLUMN IF EXISTS `vote_handoff_status`,
    DROP COLUMN IF EXISTS `vote_handoff_description`,
    DROP COLUMN IF EXISTS `vote_network_result_status`,
    DROP COLUMN IF EXISTS `vote_network_result_description`,
    DROP COLUMN IF EXISTS `vote_receipt_status`,
    DROP COLUMN IF EXISTS `vote_receipt_description`,
    DROP COLUMN IF EXISTS `vote_decode_status`,
    DROP COLUMN IF EXISTS `vote_decode_description`,
    DROP COLUMN IF EXISTS `vote_validation_status`,
    DROP COLUMN IF EXISTS `vote_validation_description`,
    DROP COLUMN IF EXISTS `vote_import_status`,
    DROP COLUMN IF EXISTS `vote_import_description`,
    DROP COLUMN IF EXISTS `vote_payload_available_status`,
    DROP COLUMN IF EXISTS `vote_payload_available_description`,
    DROP COLUMN IF EXISTS `vote_execution_validation_status`,
    DROP COLUMN IF EXISTS `vote_execution_validation_description`,
    DROP COLUMN IF EXISTS `ptc_sampling_slots_per_epoch`,
    DROP COLUMN IF EXISTS `ptc_sampling_slot_positions`,
    DROP COLUMN IF EXISTS `attestation_sampling_slots_per_epoch`,
    DROP COLUMN IF EXISTS `attestation_sampling_slot_positions`,
    DROP COLUMN IF EXISTS `attestation_rotating_sampling_slots_per_epoch`,
    DROP COLUMN IF EXISTS `attestation_rotating_sampling_slots_sampled`,
    DROP COLUMN IF EXISTS `attestation_rotating_sampling_seed`,
    DROP COLUMN IF EXISTS `attestation_subscriptions_status`,
    DROP COLUMN IF EXISTS `attestation_subscriptions_description`;

ALTER TABLE otel_cl_object_publication_local ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS `object_fork_digest`,
    DROP COLUMN IF EXISTS `object_signed_vote_root`,
    DROP COLUMN IF EXISTS `object_validator_index`,
    DROP COLUMN IF EXISTS `object_payload_present`,
    DROP COLUMN IF EXISTS `object_blob_data_available`,
    DROP COLUMN IF EXISTS `object_committee_index`,
    DROP COLUMN IF EXISTS `object_attester_index`,
    DROP COLUMN IF EXISTS `attestation_subnet`;

ALTER TABLE otel_cl_object_publication ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS `object_fork_digest`,
    DROP COLUMN IF EXISTS `object_signed_vote_root`,
    DROP COLUMN IF EXISTS `object_validator_index`,
    DROP COLUMN IF EXISTS `object_payload_present`,
    DROP COLUMN IF EXISTS `object_blob_data_available`,
    DROP COLUMN IF EXISTS `object_committee_index`,
    DROP COLUMN IF EXISTS `object_attester_index`,
    DROP COLUMN IF EXISTS `attestation_subnet`;

ALTER TABLE otel_cl_object_publication_local ON CLUSTER '{cluster}' COMMENT COLUMN `object_kind` 'Object kind: beacon_block or execution_payload_envelope';

ALTER TABLE otel_cl_object_publication_local ON CLUSTER '{cluster}' COMMENT COLUMN `object_beacon_block_root` 'Beacon block root of the decoded object (the unsigned beacon block message root), NULL when not exposed or object_missing is set';

ALTER TABLE otel_cl_object_publication ON CLUSTER '{cluster}' COMMENT COLUMN `object_kind` 'Object kind: beacon_block or execution_payload_envelope';

ALTER TABLE otel_cl_object_publication ON CLUSTER '{cluster}' COMMENT COLUMN `object_beacon_block_root` 'Beacon block root of the decoded object (the unsigned beacon block message root), NULL when not exposed or object_missing is set';

ALTER TABLE otel_cl_object_received_local ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS `object_slot`,
    DROP COLUMN IF EXISTS `object_beacon_block_root`,
    DROP COLUMN IF EXISTS `object_fork_digest`,
    DROP COLUMN IF EXISTS `object_signed_vote_root`,
    DROP COLUMN IF EXISTS `object_validator_index`,
    DROP COLUMN IF EXISTS `object_payload_present`,
    DROP COLUMN IF EXISTS `object_blob_data_available`,
    DROP COLUMN IF EXISTS `object_committee_index`,
    DROP COLUMN IF EXISTS `object_attester_index`,
    DROP COLUMN IF EXISTS `attestation_subnet`;

ALTER TABLE otel_cl_object_received ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS `object_slot`,
    DROP COLUMN IF EXISTS `object_beacon_block_root`,
    DROP COLUMN IF EXISTS `object_fork_digest`,
    DROP COLUMN IF EXISTS `object_signed_vote_root`,
    DROP COLUMN IF EXISTS `object_validator_index`,
    DROP COLUMN IF EXISTS `object_payload_present`,
    DROP COLUMN IF EXISTS `object_blob_data_available`,
    DROP COLUMN IF EXISTS `object_committee_index`,
    DROP COLUMN IF EXISTS `object_attester_index`,
    DROP COLUMN IF EXISTS `attestation_subnet`;

ALTER TABLE otel_cl_object_received_local ON CLUSTER '{cluster}' COMMENT COLUMN `object_kind` 'Object kind: beacon_block or execution_payload_envelope';

ALTER TABLE otel_cl_object_received ON CLUSTER '{cluster}' COMMENT COLUMN `object_kind` 'Object kind: beacon_block or execution_payload_envelope';
