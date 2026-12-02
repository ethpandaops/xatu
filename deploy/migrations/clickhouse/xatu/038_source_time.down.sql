-- Removes additive provenance only, existing timestamp fields are unchanged.

ALTER TABLE beacon_api_eth_v1_events_attestation_local ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS meta_source_time_capture,
    DROP COLUMN IF EXISTS meta_source_time_precision_ns,
    DROP COLUMN IF EXISTS meta_source_host_id,
    DROP COLUMN IF EXISTS meta_source_process_id,
    DROP COLUMN IF EXISTS meta_source_clock_id,
    DROP COLUMN IF EXISTS meta_source_time_basis,
    DROP COLUMN IF EXISTS meta_source_corrected_date_time,
    DROP COLUMN IF EXISTS meta_source_date_time;

ALTER TABLE beacon_api_eth_v1_events_attestation ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS meta_source_time_capture,
    DROP COLUMN IF EXISTS meta_source_time_precision_ns,
    DROP COLUMN IF EXISTS meta_source_host_id,
    DROP COLUMN IF EXISTS meta_source_process_id,
    DROP COLUMN IF EXISTS meta_source_clock_id,
    DROP COLUMN IF EXISTS meta_source_time_basis,
    DROP COLUMN IF EXISTS meta_source_corrected_date_time,
    DROP COLUMN IF EXISTS meta_source_date_time;

ALTER TABLE beacon_api_eth_v1_events_blob_sidecar_local ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS meta_source_time_capture,
    DROP COLUMN IF EXISTS meta_source_time_precision_ns,
    DROP COLUMN IF EXISTS meta_source_host_id,
    DROP COLUMN IF EXISTS meta_source_process_id,
    DROP COLUMN IF EXISTS meta_source_clock_id,
    DROP COLUMN IF EXISTS meta_source_time_basis,
    DROP COLUMN IF EXISTS meta_source_corrected_date_time,
    DROP COLUMN IF EXISTS meta_source_date_time;

ALTER TABLE beacon_api_eth_v1_events_blob_sidecar ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS meta_source_time_capture,
    DROP COLUMN IF EXISTS meta_source_time_precision_ns,
    DROP COLUMN IF EXISTS meta_source_host_id,
    DROP COLUMN IF EXISTS meta_source_process_id,
    DROP COLUMN IF EXISTS meta_source_clock_id,
    DROP COLUMN IF EXISTS meta_source_time_basis,
    DROP COLUMN IF EXISTS meta_source_corrected_date_time,
    DROP COLUMN IF EXISTS meta_source_date_time;

ALTER TABLE beacon_api_eth_v1_events_block_local ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS meta_source_time_capture,
    DROP COLUMN IF EXISTS meta_source_time_precision_ns,
    DROP COLUMN IF EXISTS meta_source_host_id,
    DROP COLUMN IF EXISTS meta_source_process_id,
    DROP COLUMN IF EXISTS meta_source_clock_id,
    DROP COLUMN IF EXISTS meta_source_time_basis,
    DROP COLUMN IF EXISTS meta_source_corrected_date_time,
    DROP COLUMN IF EXISTS meta_source_date_time;

ALTER TABLE beacon_api_eth_v1_events_block ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS meta_source_time_capture,
    DROP COLUMN IF EXISTS meta_source_time_precision_ns,
    DROP COLUMN IF EXISTS meta_source_host_id,
    DROP COLUMN IF EXISTS meta_source_process_id,
    DROP COLUMN IF EXISTS meta_source_clock_id,
    DROP COLUMN IF EXISTS meta_source_time_basis,
    DROP COLUMN IF EXISTS meta_source_corrected_date_time,
    DROP COLUMN IF EXISTS meta_source_date_time;

ALTER TABLE beacon_api_eth_v1_events_block_gossip_local ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS meta_source_time_capture,
    DROP COLUMN IF EXISTS meta_source_time_precision_ns,
    DROP COLUMN IF EXISTS meta_source_host_id,
    DROP COLUMN IF EXISTS meta_source_process_id,
    DROP COLUMN IF EXISTS meta_source_clock_id,
    DROP COLUMN IF EXISTS meta_source_time_basis,
    DROP COLUMN IF EXISTS meta_source_corrected_date_time,
    DROP COLUMN IF EXISTS meta_source_date_time;

ALTER TABLE beacon_api_eth_v1_events_block_gossip ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS meta_source_time_capture,
    DROP COLUMN IF EXISTS meta_source_time_precision_ns,
    DROP COLUMN IF EXISTS meta_source_host_id,
    DROP COLUMN IF EXISTS meta_source_process_id,
    DROP COLUMN IF EXISTS meta_source_clock_id,
    DROP COLUMN IF EXISTS meta_source_time_basis,
    DROP COLUMN IF EXISTS meta_source_corrected_date_time,
    DROP COLUMN IF EXISTS meta_source_date_time;

ALTER TABLE beacon_api_eth_v1_events_chain_reorg_local ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS meta_source_time_capture,
    DROP COLUMN IF EXISTS meta_source_time_precision_ns,
    DROP COLUMN IF EXISTS meta_source_host_id,
    DROP COLUMN IF EXISTS meta_source_process_id,
    DROP COLUMN IF EXISTS meta_source_clock_id,
    DROP COLUMN IF EXISTS meta_source_time_basis,
    DROP COLUMN IF EXISTS meta_source_corrected_date_time,
    DROP COLUMN IF EXISTS meta_source_date_time;

ALTER TABLE beacon_api_eth_v1_events_chain_reorg ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS meta_source_time_capture,
    DROP COLUMN IF EXISTS meta_source_time_precision_ns,
    DROP COLUMN IF EXISTS meta_source_host_id,
    DROP COLUMN IF EXISTS meta_source_process_id,
    DROP COLUMN IF EXISTS meta_source_clock_id,
    DROP COLUMN IF EXISTS meta_source_time_basis,
    DROP COLUMN IF EXISTS meta_source_corrected_date_time,
    DROP COLUMN IF EXISTS meta_source_date_time;

ALTER TABLE beacon_api_eth_v1_events_contribution_and_proof_local ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS meta_source_time_capture,
    DROP COLUMN IF EXISTS meta_source_time_precision_ns,
    DROP COLUMN IF EXISTS meta_source_host_id,
    DROP COLUMN IF EXISTS meta_source_process_id,
    DROP COLUMN IF EXISTS meta_source_clock_id,
    DROP COLUMN IF EXISTS meta_source_time_basis,
    DROP COLUMN IF EXISTS meta_source_corrected_date_time,
    DROP COLUMN IF EXISTS meta_source_date_time;

ALTER TABLE beacon_api_eth_v1_events_contribution_and_proof ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS meta_source_time_capture,
    DROP COLUMN IF EXISTS meta_source_time_precision_ns,
    DROP COLUMN IF EXISTS meta_source_host_id,
    DROP COLUMN IF EXISTS meta_source_process_id,
    DROP COLUMN IF EXISTS meta_source_clock_id,
    DROP COLUMN IF EXISTS meta_source_time_basis,
    DROP COLUMN IF EXISTS meta_source_corrected_date_time,
    DROP COLUMN IF EXISTS meta_source_date_time;

ALTER TABLE beacon_api_eth_v1_events_data_column_sidecar_local ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS meta_source_time_capture,
    DROP COLUMN IF EXISTS meta_source_time_precision_ns,
    DROP COLUMN IF EXISTS meta_source_host_id,
    DROP COLUMN IF EXISTS meta_source_process_id,
    DROP COLUMN IF EXISTS meta_source_clock_id,
    DROP COLUMN IF EXISTS meta_source_time_basis,
    DROP COLUMN IF EXISTS meta_source_corrected_date_time,
    DROP COLUMN IF EXISTS meta_source_date_time;

ALTER TABLE beacon_api_eth_v1_events_data_column_sidecar ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS meta_source_time_capture,
    DROP COLUMN IF EXISTS meta_source_time_precision_ns,
    DROP COLUMN IF EXISTS meta_source_host_id,
    DROP COLUMN IF EXISTS meta_source_process_id,
    DROP COLUMN IF EXISTS meta_source_clock_id,
    DROP COLUMN IF EXISTS meta_source_time_basis,
    DROP COLUMN IF EXISTS meta_source_corrected_date_time,
    DROP COLUMN IF EXISTS meta_source_date_time;

ALTER TABLE beacon_api_eth_v1_events_execution_payload_local ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS meta_source_time_capture,
    DROP COLUMN IF EXISTS meta_source_time_precision_ns,
    DROP COLUMN IF EXISTS meta_source_host_id,
    DROP COLUMN IF EXISTS meta_source_process_id,
    DROP COLUMN IF EXISTS meta_source_clock_id,
    DROP COLUMN IF EXISTS meta_source_time_basis,
    DROP COLUMN IF EXISTS meta_source_corrected_date_time,
    DROP COLUMN IF EXISTS meta_source_date_time;

ALTER TABLE beacon_api_eth_v1_events_execution_payload ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS meta_source_time_capture,
    DROP COLUMN IF EXISTS meta_source_time_precision_ns,
    DROP COLUMN IF EXISTS meta_source_host_id,
    DROP COLUMN IF EXISTS meta_source_process_id,
    DROP COLUMN IF EXISTS meta_source_clock_id,
    DROP COLUMN IF EXISTS meta_source_time_basis,
    DROP COLUMN IF EXISTS meta_source_corrected_date_time,
    DROP COLUMN IF EXISTS meta_source_date_time;

ALTER TABLE beacon_api_eth_v1_events_execution_payload_available_local ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS meta_source_time_capture,
    DROP COLUMN IF EXISTS meta_source_time_precision_ns,
    DROP COLUMN IF EXISTS meta_source_host_id,
    DROP COLUMN IF EXISTS meta_source_process_id,
    DROP COLUMN IF EXISTS meta_source_clock_id,
    DROP COLUMN IF EXISTS meta_source_time_basis,
    DROP COLUMN IF EXISTS meta_source_corrected_date_time,
    DROP COLUMN IF EXISTS meta_source_date_time;

ALTER TABLE beacon_api_eth_v1_events_execution_payload_available ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS meta_source_time_capture,
    DROP COLUMN IF EXISTS meta_source_time_precision_ns,
    DROP COLUMN IF EXISTS meta_source_host_id,
    DROP COLUMN IF EXISTS meta_source_process_id,
    DROP COLUMN IF EXISTS meta_source_clock_id,
    DROP COLUMN IF EXISTS meta_source_time_basis,
    DROP COLUMN IF EXISTS meta_source_corrected_date_time,
    DROP COLUMN IF EXISTS meta_source_date_time;

ALTER TABLE beacon_api_eth_v1_events_execution_payload_bid_local ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS meta_source_time_capture,
    DROP COLUMN IF EXISTS meta_source_time_precision_ns,
    DROP COLUMN IF EXISTS meta_source_host_id,
    DROP COLUMN IF EXISTS meta_source_process_id,
    DROP COLUMN IF EXISTS meta_source_clock_id,
    DROP COLUMN IF EXISTS meta_source_time_basis,
    DROP COLUMN IF EXISTS meta_source_corrected_date_time,
    DROP COLUMN IF EXISTS meta_source_date_time;

ALTER TABLE beacon_api_eth_v1_events_execution_payload_bid ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS meta_source_time_capture,
    DROP COLUMN IF EXISTS meta_source_time_precision_ns,
    DROP COLUMN IF EXISTS meta_source_host_id,
    DROP COLUMN IF EXISTS meta_source_process_id,
    DROP COLUMN IF EXISTS meta_source_clock_id,
    DROP COLUMN IF EXISTS meta_source_time_basis,
    DROP COLUMN IF EXISTS meta_source_corrected_date_time,
    DROP COLUMN IF EXISTS meta_source_date_time;

ALTER TABLE beacon_api_eth_v1_events_execution_payload_gossip_local ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS meta_source_time_capture,
    DROP COLUMN IF EXISTS meta_source_time_precision_ns,
    DROP COLUMN IF EXISTS meta_source_host_id,
    DROP COLUMN IF EXISTS meta_source_process_id,
    DROP COLUMN IF EXISTS meta_source_clock_id,
    DROP COLUMN IF EXISTS meta_source_time_basis,
    DROP COLUMN IF EXISTS meta_source_corrected_date_time,
    DROP COLUMN IF EXISTS meta_source_date_time;

ALTER TABLE beacon_api_eth_v1_events_execution_payload_gossip ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS meta_source_time_capture,
    DROP COLUMN IF EXISTS meta_source_time_precision_ns,
    DROP COLUMN IF EXISTS meta_source_host_id,
    DROP COLUMN IF EXISTS meta_source_process_id,
    DROP COLUMN IF EXISTS meta_source_clock_id,
    DROP COLUMN IF EXISTS meta_source_time_basis,
    DROP COLUMN IF EXISTS meta_source_corrected_date_time,
    DROP COLUMN IF EXISTS meta_source_date_time;

ALTER TABLE beacon_api_eth_v1_events_fast_confirmation_local ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS meta_source_time_capture,
    DROP COLUMN IF EXISTS meta_source_time_precision_ns,
    DROP COLUMN IF EXISTS meta_source_host_id,
    DROP COLUMN IF EXISTS meta_source_process_id,
    DROP COLUMN IF EXISTS meta_source_clock_id,
    DROP COLUMN IF EXISTS meta_source_time_basis,
    DROP COLUMN IF EXISTS meta_source_corrected_date_time,
    DROP COLUMN IF EXISTS meta_source_date_time;

ALTER TABLE beacon_api_eth_v1_events_fast_confirmation ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS meta_source_time_capture,
    DROP COLUMN IF EXISTS meta_source_time_precision_ns,
    DROP COLUMN IF EXISTS meta_source_host_id,
    DROP COLUMN IF EXISTS meta_source_process_id,
    DROP COLUMN IF EXISTS meta_source_clock_id,
    DROP COLUMN IF EXISTS meta_source_time_basis,
    DROP COLUMN IF EXISTS meta_source_corrected_date_time,
    DROP COLUMN IF EXISTS meta_source_date_time;

ALTER TABLE beacon_api_eth_v1_events_finalized_checkpoint_local ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS meta_source_time_capture,
    DROP COLUMN IF EXISTS meta_source_time_precision_ns,
    DROP COLUMN IF EXISTS meta_source_host_id,
    DROP COLUMN IF EXISTS meta_source_process_id,
    DROP COLUMN IF EXISTS meta_source_clock_id,
    DROP COLUMN IF EXISTS meta_source_time_basis,
    DROP COLUMN IF EXISTS meta_source_corrected_date_time,
    DROP COLUMN IF EXISTS meta_source_date_time;

ALTER TABLE beacon_api_eth_v1_events_finalized_checkpoint ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS meta_source_time_capture,
    DROP COLUMN IF EXISTS meta_source_time_precision_ns,
    DROP COLUMN IF EXISTS meta_source_host_id,
    DROP COLUMN IF EXISTS meta_source_process_id,
    DROP COLUMN IF EXISTS meta_source_clock_id,
    DROP COLUMN IF EXISTS meta_source_time_basis,
    DROP COLUMN IF EXISTS meta_source_corrected_date_time,
    DROP COLUMN IF EXISTS meta_source_date_time;

ALTER TABLE beacon_api_eth_v1_events_head_local ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS meta_source_time_capture,
    DROP COLUMN IF EXISTS meta_source_time_precision_ns,
    DROP COLUMN IF EXISTS meta_source_host_id,
    DROP COLUMN IF EXISTS meta_source_process_id,
    DROP COLUMN IF EXISTS meta_source_clock_id,
    DROP COLUMN IF EXISTS meta_source_time_basis,
    DROP COLUMN IF EXISTS meta_source_corrected_date_time,
    DROP COLUMN IF EXISTS meta_source_date_time;

ALTER TABLE beacon_api_eth_v1_events_head ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS meta_source_time_capture,
    DROP COLUMN IF EXISTS meta_source_time_precision_ns,
    DROP COLUMN IF EXISTS meta_source_host_id,
    DROP COLUMN IF EXISTS meta_source_process_id,
    DROP COLUMN IF EXISTS meta_source_clock_id,
    DROP COLUMN IF EXISTS meta_source_time_basis,
    DROP COLUMN IF EXISTS meta_source_corrected_date_time,
    DROP COLUMN IF EXISTS meta_source_date_time;

ALTER TABLE beacon_api_eth_v1_events_head_v2_local ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS meta_source_time_capture,
    DROP COLUMN IF EXISTS meta_source_time_precision_ns,
    DROP COLUMN IF EXISTS meta_source_host_id,
    DROP COLUMN IF EXISTS meta_source_process_id,
    DROP COLUMN IF EXISTS meta_source_clock_id,
    DROP COLUMN IF EXISTS meta_source_time_basis,
    DROP COLUMN IF EXISTS meta_source_corrected_date_time,
    DROP COLUMN IF EXISTS meta_source_date_time;

ALTER TABLE beacon_api_eth_v1_events_head_v2 ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS meta_source_time_capture,
    DROP COLUMN IF EXISTS meta_source_time_precision_ns,
    DROP COLUMN IF EXISTS meta_source_host_id,
    DROP COLUMN IF EXISTS meta_source_process_id,
    DROP COLUMN IF EXISTS meta_source_clock_id,
    DROP COLUMN IF EXISTS meta_source_time_basis,
    DROP COLUMN IF EXISTS meta_source_corrected_date_time,
    DROP COLUMN IF EXISTS meta_source_date_time;

ALTER TABLE beacon_api_eth_v1_events_payload_attestation_local ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS meta_source_time_capture,
    DROP COLUMN IF EXISTS meta_source_time_precision_ns,
    DROP COLUMN IF EXISTS meta_source_host_id,
    DROP COLUMN IF EXISTS meta_source_process_id,
    DROP COLUMN IF EXISTS meta_source_clock_id,
    DROP COLUMN IF EXISTS meta_source_time_basis,
    DROP COLUMN IF EXISTS meta_source_corrected_date_time,
    DROP COLUMN IF EXISTS meta_source_date_time;

ALTER TABLE beacon_api_eth_v1_events_payload_attestation ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS meta_source_time_capture,
    DROP COLUMN IF EXISTS meta_source_time_precision_ns,
    DROP COLUMN IF EXISTS meta_source_host_id,
    DROP COLUMN IF EXISTS meta_source_process_id,
    DROP COLUMN IF EXISTS meta_source_clock_id,
    DROP COLUMN IF EXISTS meta_source_time_basis,
    DROP COLUMN IF EXISTS meta_source_corrected_date_time,
    DROP COLUMN IF EXISTS meta_source_date_time;

ALTER TABLE beacon_api_eth_v1_events_proposer_preferences_local ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS meta_source_time_capture,
    DROP COLUMN IF EXISTS meta_source_time_precision_ns,
    DROP COLUMN IF EXISTS meta_source_host_id,
    DROP COLUMN IF EXISTS meta_source_process_id,
    DROP COLUMN IF EXISTS meta_source_clock_id,
    DROP COLUMN IF EXISTS meta_source_time_basis,
    DROP COLUMN IF EXISTS meta_source_corrected_date_time,
    DROP COLUMN IF EXISTS meta_source_date_time;

ALTER TABLE beacon_api_eth_v1_events_proposer_preferences ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS meta_source_time_capture,
    DROP COLUMN IF EXISTS meta_source_time_precision_ns,
    DROP COLUMN IF EXISTS meta_source_host_id,
    DROP COLUMN IF EXISTS meta_source_process_id,
    DROP COLUMN IF EXISTS meta_source_clock_id,
    DROP COLUMN IF EXISTS meta_source_time_basis,
    DROP COLUMN IF EXISTS meta_source_corrected_date_time,
    DROP COLUMN IF EXISTS meta_source_date_time;

ALTER TABLE beacon_api_eth_v1_events_voluntary_exit_local ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS meta_source_time_capture,
    DROP COLUMN IF EXISTS meta_source_time_precision_ns,
    DROP COLUMN IF EXISTS meta_source_host_id,
    DROP COLUMN IF EXISTS meta_source_process_id,
    DROP COLUMN IF EXISTS meta_source_clock_id,
    DROP COLUMN IF EXISTS meta_source_time_basis,
    DROP COLUMN IF EXISTS meta_source_corrected_date_time,
    DROP COLUMN IF EXISTS meta_source_date_time;

ALTER TABLE beacon_api_eth_v1_events_voluntary_exit ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS meta_source_time_capture,
    DROP COLUMN IF EXISTS meta_source_time_precision_ns,
    DROP COLUMN IF EXISTS meta_source_host_id,
    DROP COLUMN IF EXISTS meta_source_process_id,
    DROP COLUMN IF EXISTS meta_source_clock_id,
    DROP COLUMN IF EXISTS meta_source_time_basis,
    DROP COLUMN IF EXISTS meta_source_corrected_date_time,
    DROP COLUMN IF EXISTS meta_source_date_time;

ALTER TABLE beacon_api_eth_v2_beacon_block_local ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS meta_source_time_capture,
    DROP COLUMN IF EXISTS meta_source_time_precision_ns,
    DROP COLUMN IF EXISTS meta_source_host_id,
    DROP COLUMN IF EXISTS meta_source_process_id,
    DROP COLUMN IF EXISTS meta_source_clock_id,
    DROP COLUMN IF EXISTS meta_source_time_basis,
    DROP COLUMN IF EXISTS meta_source_corrected_date_time,
    DROP COLUMN IF EXISTS meta_source_date_time;

ALTER TABLE beacon_api_eth_v2_beacon_block ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS meta_source_time_capture,
    DROP COLUMN IF EXISTS meta_source_time_precision_ns,
    DROP COLUMN IF EXISTS meta_source_host_id,
    DROP COLUMN IF EXISTS meta_source_process_id,
    DROP COLUMN IF EXISTS meta_source_clock_id,
    DROP COLUMN IF EXISTS meta_source_time_basis,
    DROP COLUMN IF EXISTS meta_source_corrected_date_time,
    DROP COLUMN IF EXISTS meta_source_date_time;

ALTER TABLE beacon_synthetic_builder_pending_payment_settlement_local ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS meta_source_time_capture,
    DROP COLUMN IF EXISTS meta_source_time_precision_ns,
    DROP COLUMN IF EXISTS meta_source_host_id,
    DROP COLUMN IF EXISTS meta_source_process_id,
    DROP COLUMN IF EXISTS meta_source_clock_id,
    DROP COLUMN IF EXISTS meta_source_time_basis,
    DROP COLUMN IF EXISTS meta_source_corrected_date_time,
    DROP COLUMN IF EXISTS meta_source_date_time;

ALTER TABLE beacon_synthetic_builder_pending_payment_settlement ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS meta_source_time_capture,
    DROP COLUMN IF EXISTS meta_source_time_precision_ns,
    DROP COLUMN IF EXISTS meta_source_host_id,
    DROP COLUMN IF EXISTS meta_source_process_id,
    DROP COLUMN IF EXISTS meta_source_clock_id,
    DROP COLUMN IF EXISTS meta_source_time_basis,
    DROP COLUMN IF EXISTS meta_source_corrected_date_time,
    DROP COLUMN IF EXISTS meta_source_date_time;

ALTER TABLE beacon_synthetic_payload_attestation_processed_local ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS meta_source_time_capture,
    DROP COLUMN IF EXISTS meta_source_time_precision_ns,
    DROP COLUMN IF EXISTS meta_source_host_id,
    DROP COLUMN IF EXISTS meta_source_process_id,
    DROP COLUMN IF EXISTS meta_source_clock_id,
    DROP COLUMN IF EXISTS meta_source_time_basis,
    DROP COLUMN IF EXISTS meta_source_corrected_date_time,
    DROP COLUMN IF EXISTS meta_source_date_time;

ALTER TABLE beacon_synthetic_payload_attestation_processed ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS meta_source_time_capture,
    DROP COLUMN IF EXISTS meta_source_time_precision_ns,
    DROP COLUMN IF EXISTS meta_source_host_id,
    DROP COLUMN IF EXISTS meta_source_process_id,
    DROP COLUMN IF EXISTS meta_source_clock_id,
    DROP COLUMN IF EXISTS meta_source_time_basis,
    DROP COLUMN IF EXISTS meta_source_corrected_date_time,
    DROP COLUMN IF EXISTS meta_source_date_time;

ALTER TABLE beacon_synthetic_payload_status_resolved_local ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS meta_source_time_capture,
    DROP COLUMN IF EXISTS meta_source_time_precision_ns,
    DROP COLUMN IF EXISTS meta_source_host_id,
    DROP COLUMN IF EXISTS meta_source_process_id,
    DROP COLUMN IF EXISTS meta_source_clock_id,
    DROP COLUMN IF EXISTS meta_source_time_basis,
    DROP COLUMN IF EXISTS meta_source_corrected_date_time,
    DROP COLUMN IF EXISTS meta_source_date_time;

ALTER TABLE beacon_synthetic_payload_status_resolved ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS meta_source_time_capture,
    DROP COLUMN IF EXISTS meta_source_time_precision_ns,
    DROP COLUMN IF EXISTS meta_source_host_id,
    DROP COLUMN IF EXISTS meta_source_process_id,
    DROP COLUMN IF EXISTS meta_source_clock_id,
    DROP COLUMN IF EXISTS meta_source_time_basis,
    DROP COLUMN IF EXISTS meta_source_corrected_date_time,
    DROP COLUMN IF EXISTS meta_source_date_time;

ALTER TABLE libp2p_add_peer_local ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS meta_source_time_capture,
    DROP COLUMN IF EXISTS meta_source_time_precision_ns,
    DROP COLUMN IF EXISTS meta_source_host_id,
    DROP COLUMN IF EXISTS meta_source_process_id,
    DROP COLUMN IF EXISTS meta_source_clock_id,
    DROP COLUMN IF EXISTS meta_source_time_basis,
    DROP COLUMN IF EXISTS meta_source_corrected_date_time,
    DROP COLUMN IF EXISTS meta_source_date_time;

ALTER TABLE libp2p_add_peer ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS meta_source_time_capture,
    DROP COLUMN IF EXISTS meta_source_time_precision_ns,
    DROP COLUMN IF EXISTS meta_source_host_id,
    DROP COLUMN IF EXISTS meta_source_process_id,
    DROP COLUMN IF EXISTS meta_source_clock_id,
    DROP COLUMN IF EXISTS meta_source_time_basis,
    DROP COLUMN IF EXISTS meta_source_corrected_date_time,
    DROP COLUMN IF EXISTS meta_source_date_time;

ALTER TABLE libp2p_connected_local ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS meta_source_time_capture,
    DROP COLUMN IF EXISTS meta_source_time_precision_ns,
    DROP COLUMN IF EXISTS meta_source_host_id,
    DROP COLUMN IF EXISTS meta_source_process_id,
    DROP COLUMN IF EXISTS meta_source_clock_id,
    DROP COLUMN IF EXISTS meta_source_time_basis,
    DROP COLUMN IF EXISTS meta_source_corrected_date_time,
    DROP COLUMN IF EXISTS meta_source_date_time;

ALTER TABLE libp2p_connected ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS meta_source_time_capture,
    DROP COLUMN IF EXISTS meta_source_time_precision_ns,
    DROP COLUMN IF EXISTS meta_source_host_id,
    DROP COLUMN IF EXISTS meta_source_process_id,
    DROP COLUMN IF EXISTS meta_source_clock_id,
    DROP COLUMN IF EXISTS meta_source_time_basis,
    DROP COLUMN IF EXISTS meta_source_corrected_date_time,
    DROP COLUMN IF EXISTS meta_source_date_time;

ALTER TABLE libp2p_data_column_completed_local ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS meta_source_time_capture,
    DROP COLUMN IF EXISTS meta_source_time_precision_ns,
    DROP COLUMN IF EXISTS meta_source_host_id,
    DROP COLUMN IF EXISTS meta_source_process_id,
    DROP COLUMN IF EXISTS meta_source_clock_id,
    DROP COLUMN IF EXISTS meta_source_time_basis,
    DROP COLUMN IF EXISTS meta_source_corrected_date_time,
    DROP COLUMN IF EXISTS meta_source_date_time;

ALTER TABLE libp2p_data_column_completed ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS meta_source_time_capture,
    DROP COLUMN IF EXISTS meta_source_time_precision_ns,
    DROP COLUMN IF EXISTS meta_source_host_id,
    DROP COLUMN IF EXISTS meta_source_process_id,
    DROP COLUMN IF EXISTS meta_source_clock_id,
    DROP COLUMN IF EXISTS meta_source_time_basis,
    DROP COLUMN IF EXISTS meta_source_corrected_date_time,
    DROP COLUMN IF EXISTS meta_source_date_time;

ALTER TABLE libp2p_deliver_message_local ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS meta_source_time_capture,
    DROP COLUMN IF EXISTS meta_source_time_precision_ns,
    DROP COLUMN IF EXISTS meta_source_host_id,
    DROP COLUMN IF EXISTS meta_source_process_id,
    DROP COLUMN IF EXISTS meta_source_clock_id,
    DROP COLUMN IF EXISTS meta_source_time_basis,
    DROP COLUMN IF EXISTS meta_source_corrected_date_time,
    DROP COLUMN IF EXISTS meta_source_date_time;

ALTER TABLE libp2p_deliver_message ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS meta_source_time_capture,
    DROP COLUMN IF EXISTS meta_source_time_precision_ns,
    DROP COLUMN IF EXISTS meta_source_host_id,
    DROP COLUMN IF EXISTS meta_source_process_id,
    DROP COLUMN IF EXISTS meta_source_clock_id,
    DROP COLUMN IF EXISTS meta_source_time_basis,
    DROP COLUMN IF EXISTS meta_source_corrected_date_time,
    DROP COLUMN IF EXISTS meta_source_date_time;

ALTER TABLE libp2p_disconnected_local ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS meta_source_time_capture,
    DROP COLUMN IF EXISTS meta_source_time_precision_ns,
    DROP COLUMN IF EXISTS meta_source_host_id,
    DROP COLUMN IF EXISTS meta_source_process_id,
    DROP COLUMN IF EXISTS meta_source_clock_id,
    DROP COLUMN IF EXISTS meta_source_time_basis,
    DROP COLUMN IF EXISTS meta_source_corrected_date_time,
    DROP COLUMN IF EXISTS meta_source_date_time;

ALTER TABLE libp2p_disconnected ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS meta_source_time_capture,
    DROP COLUMN IF EXISTS meta_source_time_precision_ns,
    DROP COLUMN IF EXISTS meta_source_host_id,
    DROP COLUMN IF EXISTS meta_source_process_id,
    DROP COLUMN IF EXISTS meta_source_clock_id,
    DROP COLUMN IF EXISTS meta_source_time_basis,
    DROP COLUMN IF EXISTS meta_source_corrected_date_time,
    DROP COLUMN IF EXISTS meta_source_date_time;

ALTER TABLE libp2p_drop_rpc_local ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS meta_source_time_capture,
    DROP COLUMN IF EXISTS meta_source_time_precision_ns,
    DROP COLUMN IF EXISTS meta_source_host_id,
    DROP COLUMN IF EXISTS meta_source_process_id,
    DROP COLUMN IF EXISTS meta_source_clock_id,
    DROP COLUMN IF EXISTS meta_source_time_basis,
    DROP COLUMN IF EXISTS meta_source_corrected_date_time,
    DROP COLUMN IF EXISTS meta_source_date_time;

ALTER TABLE libp2p_drop_rpc ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS meta_source_time_capture,
    DROP COLUMN IF EXISTS meta_source_time_precision_ns,
    DROP COLUMN IF EXISTS meta_source_host_id,
    DROP COLUMN IF EXISTS meta_source_process_id,
    DROP COLUMN IF EXISTS meta_source_clock_id,
    DROP COLUMN IF EXISTS meta_source_time_basis,
    DROP COLUMN IF EXISTS meta_source_corrected_date_time,
    DROP COLUMN IF EXISTS meta_source_date_time;

ALTER TABLE libp2p_duplicate_message_local ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS meta_source_time_capture,
    DROP COLUMN IF EXISTS meta_source_time_precision_ns,
    DROP COLUMN IF EXISTS meta_source_host_id,
    DROP COLUMN IF EXISTS meta_source_process_id,
    DROP COLUMN IF EXISTS meta_source_clock_id,
    DROP COLUMN IF EXISTS meta_source_time_basis,
    DROP COLUMN IF EXISTS meta_source_corrected_date_time,
    DROP COLUMN IF EXISTS meta_source_date_time;

ALTER TABLE libp2p_duplicate_message ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS meta_source_time_capture,
    DROP COLUMN IF EXISTS meta_source_time_precision_ns,
    DROP COLUMN IF EXISTS meta_source_host_id,
    DROP COLUMN IF EXISTS meta_source_process_id,
    DROP COLUMN IF EXISTS meta_source_clock_id,
    DROP COLUMN IF EXISTS meta_source_time_basis,
    DROP COLUMN IF EXISTS meta_source_corrected_date_time,
    DROP COLUMN IF EXISTS meta_source_date_time;

ALTER TABLE libp2p_goodbye_local ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS meta_source_time_capture,
    DROP COLUMN IF EXISTS meta_source_time_precision_ns,
    DROP COLUMN IF EXISTS meta_source_host_id,
    DROP COLUMN IF EXISTS meta_source_process_id,
    DROP COLUMN IF EXISTS meta_source_clock_id,
    DROP COLUMN IF EXISTS meta_source_time_basis,
    DROP COLUMN IF EXISTS meta_source_corrected_date_time,
    DROP COLUMN IF EXISTS meta_source_date_time;

ALTER TABLE libp2p_goodbye ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS meta_source_time_capture,
    DROP COLUMN IF EXISTS meta_source_time_precision_ns,
    DROP COLUMN IF EXISTS meta_source_host_id,
    DROP COLUMN IF EXISTS meta_source_process_id,
    DROP COLUMN IF EXISTS meta_source_clock_id,
    DROP COLUMN IF EXISTS meta_source_time_basis,
    DROP COLUMN IF EXISTS meta_source_corrected_date_time,
    DROP COLUMN IF EXISTS meta_source_date_time;

ALTER TABLE libp2p_gossipsub_aggregate_and_proof_local ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS meta_source_time_capture,
    DROP COLUMN IF EXISTS meta_source_time_precision_ns,
    DROP COLUMN IF EXISTS meta_source_host_id,
    DROP COLUMN IF EXISTS meta_source_process_id,
    DROP COLUMN IF EXISTS meta_source_clock_id,
    DROP COLUMN IF EXISTS meta_source_time_basis,
    DROP COLUMN IF EXISTS meta_source_corrected_date_time,
    DROP COLUMN IF EXISTS meta_source_date_time;

ALTER TABLE libp2p_gossipsub_aggregate_and_proof ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS meta_source_time_capture,
    DROP COLUMN IF EXISTS meta_source_time_precision_ns,
    DROP COLUMN IF EXISTS meta_source_host_id,
    DROP COLUMN IF EXISTS meta_source_process_id,
    DROP COLUMN IF EXISTS meta_source_clock_id,
    DROP COLUMN IF EXISTS meta_source_time_basis,
    DROP COLUMN IF EXISTS meta_source_corrected_date_time,
    DROP COLUMN IF EXISTS meta_source_date_time;

ALTER TABLE libp2p_gossipsub_beacon_attestation_local ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS meta_source_time_capture,
    DROP COLUMN IF EXISTS meta_source_time_precision_ns,
    DROP COLUMN IF EXISTS meta_source_host_id,
    DROP COLUMN IF EXISTS meta_source_process_id,
    DROP COLUMN IF EXISTS meta_source_clock_id,
    DROP COLUMN IF EXISTS meta_source_time_basis,
    DROP COLUMN IF EXISTS meta_source_corrected_date_time,
    DROP COLUMN IF EXISTS meta_source_date_time;

ALTER TABLE libp2p_gossipsub_beacon_attestation ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS meta_source_time_capture,
    DROP COLUMN IF EXISTS meta_source_time_precision_ns,
    DROP COLUMN IF EXISTS meta_source_host_id,
    DROP COLUMN IF EXISTS meta_source_process_id,
    DROP COLUMN IF EXISTS meta_source_clock_id,
    DROP COLUMN IF EXISTS meta_source_time_basis,
    DROP COLUMN IF EXISTS meta_source_corrected_date_time,
    DROP COLUMN IF EXISTS meta_source_date_time;

ALTER TABLE libp2p_gossipsub_beacon_block_local ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS meta_source_time_capture,
    DROP COLUMN IF EXISTS meta_source_time_precision_ns,
    DROP COLUMN IF EXISTS meta_source_host_id,
    DROP COLUMN IF EXISTS meta_source_process_id,
    DROP COLUMN IF EXISTS meta_source_clock_id,
    DROP COLUMN IF EXISTS meta_source_time_basis,
    DROP COLUMN IF EXISTS meta_source_corrected_date_time,
    DROP COLUMN IF EXISTS meta_source_date_time;

ALTER TABLE libp2p_gossipsub_beacon_block ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS meta_source_time_capture,
    DROP COLUMN IF EXISTS meta_source_time_precision_ns,
    DROP COLUMN IF EXISTS meta_source_host_id,
    DROP COLUMN IF EXISTS meta_source_process_id,
    DROP COLUMN IF EXISTS meta_source_clock_id,
    DROP COLUMN IF EXISTS meta_source_time_basis,
    DROP COLUMN IF EXISTS meta_source_corrected_date_time,
    DROP COLUMN IF EXISTS meta_source_date_time;

ALTER TABLE libp2p_gossipsub_blob_sidecar_local ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS meta_source_time_capture,
    DROP COLUMN IF EXISTS meta_source_time_precision_ns,
    DROP COLUMN IF EXISTS meta_source_host_id,
    DROP COLUMN IF EXISTS meta_source_process_id,
    DROP COLUMN IF EXISTS meta_source_clock_id,
    DROP COLUMN IF EXISTS meta_source_time_basis,
    DROP COLUMN IF EXISTS meta_source_corrected_date_time,
    DROP COLUMN IF EXISTS meta_source_date_time;

ALTER TABLE libp2p_gossipsub_blob_sidecar ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS meta_source_time_capture,
    DROP COLUMN IF EXISTS meta_source_time_precision_ns,
    DROP COLUMN IF EXISTS meta_source_host_id,
    DROP COLUMN IF EXISTS meta_source_process_id,
    DROP COLUMN IF EXISTS meta_source_clock_id,
    DROP COLUMN IF EXISTS meta_source_time_basis,
    DROP COLUMN IF EXISTS meta_source_corrected_date_time,
    DROP COLUMN IF EXISTS meta_source_date_time;

ALTER TABLE libp2p_gossipsub_data_column_sidecar_local ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS meta_source_time_capture,
    DROP COLUMN IF EXISTS meta_source_time_precision_ns,
    DROP COLUMN IF EXISTS meta_source_host_id,
    DROP COLUMN IF EXISTS meta_source_process_id,
    DROP COLUMN IF EXISTS meta_source_clock_id,
    DROP COLUMN IF EXISTS meta_source_time_basis,
    DROP COLUMN IF EXISTS meta_source_corrected_date_time,
    DROP COLUMN IF EXISTS meta_source_date_time;

ALTER TABLE libp2p_gossipsub_data_column_sidecar ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS meta_source_time_capture,
    DROP COLUMN IF EXISTS meta_source_time_precision_ns,
    DROP COLUMN IF EXISTS meta_source_host_id,
    DROP COLUMN IF EXISTS meta_source_process_id,
    DROP COLUMN IF EXISTS meta_source_clock_id,
    DROP COLUMN IF EXISTS meta_source_time_basis,
    DROP COLUMN IF EXISTS meta_source_corrected_date_time,
    DROP COLUMN IF EXISTS meta_source_date_time;

ALTER TABLE libp2p_gossipsub_execution_payload_bid_local ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS meta_source_time_capture,
    DROP COLUMN IF EXISTS meta_source_time_precision_ns,
    DROP COLUMN IF EXISTS meta_source_host_id,
    DROP COLUMN IF EXISTS meta_source_process_id,
    DROP COLUMN IF EXISTS meta_source_clock_id,
    DROP COLUMN IF EXISTS meta_source_time_basis,
    DROP COLUMN IF EXISTS meta_source_corrected_date_time,
    DROP COLUMN IF EXISTS meta_source_date_time;

ALTER TABLE libp2p_gossipsub_execution_payload_bid ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS meta_source_time_capture,
    DROP COLUMN IF EXISTS meta_source_time_precision_ns,
    DROP COLUMN IF EXISTS meta_source_host_id,
    DROP COLUMN IF EXISTS meta_source_process_id,
    DROP COLUMN IF EXISTS meta_source_clock_id,
    DROP COLUMN IF EXISTS meta_source_time_basis,
    DROP COLUMN IF EXISTS meta_source_corrected_date_time,
    DROP COLUMN IF EXISTS meta_source_date_time;

ALTER TABLE libp2p_gossipsub_execution_payload_envelope_local ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS meta_source_time_capture,
    DROP COLUMN IF EXISTS meta_source_time_precision_ns,
    DROP COLUMN IF EXISTS meta_source_host_id,
    DROP COLUMN IF EXISTS meta_source_process_id,
    DROP COLUMN IF EXISTS meta_source_clock_id,
    DROP COLUMN IF EXISTS meta_source_time_basis,
    DROP COLUMN IF EXISTS meta_source_corrected_date_time,
    DROP COLUMN IF EXISTS meta_source_date_time;

ALTER TABLE libp2p_gossipsub_execution_payload_envelope ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS meta_source_time_capture,
    DROP COLUMN IF EXISTS meta_source_time_precision_ns,
    DROP COLUMN IF EXISTS meta_source_host_id,
    DROP COLUMN IF EXISTS meta_source_process_id,
    DROP COLUMN IF EXISTS meta_source_clock_id,
    DROP COLUMN IF EXISTS meta_source_time_basis,
    DROP COLUMN IF EXISTS meta_source_corrected_date_time,
    DROP COLUMN IF EXISTS meta_source_date_time;

ALTER TABLE libp2p_gossipsub_message_payload_local ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS meta_source_time_capture,
    DROP COLUMN IF EXISTS meta_source_time_precision_ns,
    DROP COLUMN IF EXISTS meta_source_host_id,
    DROP COLUMN IF EXISTS meta_source_process_id,
    DROP COLUMN IF EXISTS meta_source_clock_id,
    DROP COLUMN IF EXISTS meta_source_time_basis,
    DROP COLUMN IF EXISTS meta_source_corrected_date_time,
    DROP COLUMN IF EXISTS meta_source_date_time;

ALTER TABLE libp2p_gossipsub_message_payload ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS meta_source_time_capture,
    DROP COLUMN IF EXISTS meta_source_time_precision_ns,
    DROP COLUMN IF EXISTS meta_source_host_id,
    DROP COLUMN IF EXISTS meta_source_process_id,
    DROP COLUMN IF EXISTS meta_source_clock_id,
    DROP COLUMN IF EXISTS meta_source_time_basis,
    DROP COLUMN IF EXISTS meta_source_corrected_date_time,
    DROP COLUMN IF EXISTS meta_source_date_time;

ALTER TABLE libp2p_gossipsub_partial_data_column_local ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS meta_source_time_capture,
    DROP COLUMN IF EXISTS meta_source_time_precision_ns,
    DROP COLUMN IF EXISTS meta_source_host_id,
    DROP COLUMN IF EXISTS meta_source_process_id,
    DROP COLUMN IF EXISTS meta_source_clock_id,
    DROP COLUMN IF EXISTS meta_source_time_basis,
    DROP COLUMN IF EXISTS meta_source_corrected_date_time,
    DROP COLUMN IF EXISTS meta_source_date_time;

ALTER TABLE libp2p_gossipsub_partial_data_column ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS meta_source_time_capture,
    DROP COLUMN IF EXISTS meta_source_time_precision_ns,
    DROP COLUMN IF EXISTS meta_source_host_id,
    DROP COLUMN IF EXISTS meta_source_process_id,
    DROP COLUMN IF EXISTS meta_source_clock_id,
    DROP COLUMN IF EXISTS meta_source_time_basis,
    DROP COLUMN IF EXISTS meta_source_corrected_date_time,
    DROP COLUMN IF EXISTS meta_source_date_time;

ALTER TABLE libp2p_gossipsub_partial_data_column_outcome_local ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS meta_source_time_capture,
    DROP COLUMN IF EXISTS meta_source_time_precision_ns,
    DROP COLUMN IF EXISTS meta_source_host_id,
    DROP COLUMN IF EXISTS meta_source_process_id,
    DROP COLUMN IF EXISTS meta_source_clock_id,
    DROP COLUMN IF EXISTS meta_source_time_basis,
    DROP COLUMN IF EXISTS meta_source_corrected_date_time,
    DROP COLUMN IF EXISTS meta_source_date_time;

ALTER TABLE libp2p_gossipsub_partial_data_column_outcome ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS meta_source_time_capture,
    DROP COLUMN IF EXISTS meta_source_time_precision_ns,
    DROP COLUMN IF EXISTS meta_source_host_id,
    DROP COLUMN IF EXISTS meta_source_process_id,
    DROP COLUMN IF EXISTS meta_source_clock_id,
    DROP COLUMN IF EXISTS meta_source_time_basis,
    DROP COLUMN IF EXISTS meta_source_corrected_date_time,
    DROP COLUMN IF EXISTS meta_source_date_time;

ALTER TABLE libp2p_gossipsub_payload_attestation_message_local ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS meta_source_time_capture,
    DROP COLUMN IF EXISTS meta_source_time_precision_ns,
    DROP COLUMN IF EXISTS meta_source_host_id,
    DROP COLUMN IF EXISTS meta_source_process_id,
    DROP COLUMN IF EXISTS meta_source_clock_id,
    DROP COLUMN IF EXISTS meta_source_time_basis,
    DROP COLUMN IF EXISTS meta_source_corrected_date_time,
    DROP COLUMN IF EXISTS meta_source_date_time;

ALTER TABLE libp2p_gossipsub_payload_attestation_message ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS meta_source_time_capture,
    DROP COLUMN IF EXISTS meta_source_time_precision_ns,
    DROP COLUMN IF EXISTS meta_source_host_id,
    DROP COLUMN IF EXISTS meta_source_process_id,
    DROP COLUMN IF EXISTS meta_source_clock_id,
    DROP COLUMN IF EXISTS meta_source_time_basis,
    DROP COLUMN IF EXISTS meta_source_corrected_date_time,
    DROP COLUMN IF EXISTS meta_source_date_time;

ALTER TABLE libp2p_gossipsub_proposer_preferences_local ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS meta_source_time_capture,
    DROP COLUMN IF EXISTS meta_source_time_precision_ns,
    DROP COLUMN IF EXISTS meta_source_host_id,
    DROP COLUMN IF EXISTS meta_source_process_id,
    DROP COLUMN IF EXISTS meta_source_clock_id,
    DROP COLUMN IF EXISTS meta_source_time_basis,
    DROP COLUMN IF EXISTS meta_source_corrected_date_time,
    DROP COLUMN IF EXISTS meta_source_date_time;

ALTER TABLE libp2p_gossipsub_proposer_preferences ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS meta_source_time_capture,
    DROP COLUMN IF EXISTS meta_source_time_precision_ns,
    DROP COLUMN IF EXISTS meta_source_host_id,
    DROP COLUMN IF EXISTS meta_source_process_id,
    DROP COLUMN IF EXISTS meta_source_clock_id,
    DROP COLUMN IF EXISTS meta_source_time_basis,
    DROP COLUMN IF EXISTS meta_source_corrected_date_time,
    DROP COLUMN IF EXISTS meta_source_date_time;

ALTER TABLE libp2p_graft_local ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS meta_source_time_capture,
    DROP COLUMN IF EXISTS meta_source_time_precision_ns,
    DROP COLUMN IF EXISTS meta_source_host_id,
    DROP COLUMN IF EXISTS meta_source_process_id,
    DROP COLUMN IF EXISTS meta_source_clock_id,
    DROP COLUMN IF EXISTS meta_source_time_basis,
    DROP COLUMN IF EXISTS meta_source_corrected_date_time,
    DROP COLUMN IF EXISTS meta_source_date_time;

ALTER TABLE libp2p_graft ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS meta_source_time_capture,
    DROP COLUMN IF EXISTS meta_source_time_precision_ns,
    DROP COLUMN IF EXISTS meta_source_host_id,
    DROP COLUMN IF EXISTS meta_source_process_id,
    DROP COLUMN IF EXISTS meta_source_clock_id,
    DROP COLUMN IF EXISTS meta_source_time_basis,
    DROP COLUMN IF EXISTS meta_source_corrected_date_time,
    DROP COLUMN IF EXISTS meta_source_date_time;

ALTER TABLE libp2p_handle_metadata_local ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS meta_source_time_capture,
    DROP COLUMN IF EXISTS meta_source_time_precision_ns,
    DROP COLUMN IF EXISTS meta_source_host_id,
    DROP COLUMN IF EXISTS meta_source_process_id,
    DROP COLUMN IF EXISTS meta_source_clock_id,
    DROP COLUMN IF EXISTS meta_source_time_basis,
    DROP COLUMN IF EXISTS meta_source_corrected_date_time,
    DROP COLUMN IF EXISTS meta_source_date_time;

ALTER TABLE libp2p_handle_metadata ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS meta_source_time_capture,
    DROP COLUMN IF EXISTS meta_source_time_precision_ns,
    DROP COLUMN IF EXISTS meta_source_host_id,
    DROP COLUMN IF EXISTS meta_source_process_id,
    DROP COLUMN IF EXISTS meta_source_clock_id,
    DROP COLUMN IF EXISTS meta_source_time_basis,
    DROP COLUMN IF EXISTS meta_source_corrected_date_time,
    DROP COLUMN IF EXISTS meta_source_date_time;

ALTER TABLE libp2p_handle_status_local ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS meta_source_time_capture,
    DROP COLUMN IF EXISTS meta_source_time_precision_ns,
    DROP COLUMN IF EXISTS meta_source_host_id,
    DROP COLUMN IF EXISTS meta_source_process_id,
    DROP COLUMN IF EXISTS meta_source_clock_id,
    DROP COLUMN IF EXISTS meta_source_time_basis,
    DROP COLUMN IF EXISTS meta_source_corrected_date_time,
    DROP COLUMN IF EXISTS meta_source_date_time;

ALTER TABLE libp2p_handle_status ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS meta_source_time_capture,
    DROP COLUMN IF EXISTS meta_source_time_precision_ns,
    DROP COLUMN IF EXISTS meta_source_host_id,
    DROP COLUMN IF EXISTS meta_source_process_id,
    DROP COLUMN IF EXISTS meta_source_clock_id,
    DROP COLUMN IF EXISTS meta_source_time_basis,
    DROP COLUMN IF EXISTS meta_source_corrected_date_time,
    DROP COLUMN IF EXISTS meta_source_date_time;

ALTER TABLE libp2p_identify_local ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS meta_source_time_capture,
    DROP COLUMN IF EXISTS meta_source_time_precision_ns,
    DROP COLUMN IF EXISTS meta_source_host_id,
    DROP COLUMN IF EXISTS meta_source_process_id,
    DROP COLUMN IF EXISTS meta_source_clock_id,
    DROP COLUMN IF EXISTS meta_source_time_basis,
    DROP COLUMN IF EXISTS meta_source_corrected_date_time,
    DROP COLUMN IF EXISTS meta_source_date_time;

ALTER TABLE libp2p_identify ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS meta_source_time_capture,
    DROP COLUMN IF EXISTS meta_source_time_precision_ns,
    DROP COLUMN IF EXISTS meta_source_host_id,
    DROP COLUMN IF EXISTS meta_source_process_id,
    DROP COLUMN IF EXISTS meta_source_clock_id,
    DROP COLUMN IF EXISTS meta_source_time_basis,
    DROP COLUMN IF EXISTS meta_source_corrected_date_time,
    DROP COLUMN IF EXISTS meta_source_date_time;

ALTER TABLE libp2p_join_local ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS meta_source_time_capture,
    DROP COLUMN IF EXISTS meta_source_time_precision_ns,
    DROP COLUMN IF EXISTS meta_source_host_id,
    DROP COLUMN IF EXISTS meta_source_process_id,
    DROP COLUMN IF EXISTS meta_source_clock_id,
    DROP COLUMN IF EXISTS meta_source_time_basis,
    DROP COLUMN IF EXISTS meta_source_corrected_date_time,
    DROP COLUMN IF EXISTS meta_source_date_time;

ALTER TABLE libp2p_join ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS meta_source_time_capture,
    DROP COLUMN IF EXISTS meta_source_time_precision_ns,
    DROP COLUMN IF EXISTS meta_source_host_id,
    DROP COLUMN IF EXISTS meta_source_process_id,
    DROP COLUMN IF EXISTS meta_source_clock_id,
    DROP COLUMN IF EXISTS meta_source_time_basis,
    DROP COLUMN IF EXISTS meta_source_corrected_date_time,
    DROP COLUMN IF EXISTS meta_source_date_time;

ALTER TABLE libp2p_leave_local ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS meta_source_time_capture,
    DROP COLUMN IF EXISTS meta_source_time_precision_ns,
    DROP COLUMN IF EXISTS meta_source_host_id,
    DROP COLUMN IF EXISTS meta_source_process_id,
    DROP COLUMN IF EXISTS meta_source_clock_id,
    DROP COLUMN IF EXISTS meta_source_time_basis,
    DROP COLUMN IF EXISTS meta_source_corrected_date_time,
    DROP COLUMN IF EXISTS meta_source_date_time;

ALTER TABLE libp2p_leave ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS meta_source_time_capture,
    DROP COLUMN IF EXISTS meta_source_time_precision_ns,
    DROP COLUMN IF EXISTS meta_source_host_id,
    DROP COLUMN IF EXISTS meta_source_process_id,
    DROP COLUMN IF EXISTS meta_source_clock_id,
    DROP COLUMN IF EXISTS meta_source_time_basis,
    DROP COLUMN IF EXISTS meta_source_corrected_date_time,
    DROP COLUMN IF EXISTS meta_source_date_time;

ALTER TABLE libp2p_prune_local ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS meta_source_time_capture,
    DROP COLUMN IF EXISTS meta_source_time_precision_ns,
    DROP COLUMN IF EXISTS meta_source_host_id,
    DROP COLUMN IF EXISTS meta_source_process_id,
    DROP COLUMN IF EXISTS meta_source_clock_id,
    DROP COLUMN IF EXISTS meta_source_time_basis,
    DROP COLUMN IF EXISTS meta_source_corrected_date_time,
    DROP COLUMN IF EXISTS meta_source_date_time;

ALTER TABLE libp2p_prune ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS meta_source_time_capture,
    DROP COLUMN IF EXISTS meta_source_time_precision_ns,
    DROP COLUMN IF EXISTS meta_source_host_id,
    DROP COLUMN IF EXISTS meta_source_process_id,
    DROP COLUMN IF EXISTS meta_source_clock_id,
    DROP COLUMN IF EXISTS meta_source_time_basis,
    DROP COLUMN IF EXISTS meta_source_corrected_date_time,
    DROP COLUMN IF EXISTS meta_source_date_time;

ALTER TABLE libp2p_publish_message_local ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS meta_source_time_capture,
    DROP COLUMN IF EXISTS meta_source_time_precision_ns,
    DROP COLUMN IF EXISTS meta_source_host_id,
    DROP COLUMN IF EXISTS meta_source_process_id,
    DROP COLUMN IF EXISTS meta_source_clock_id,
    DROP COLUMN IF EXISTS meta_source_time_basis,
    DROP COLUMN IF EXISTS meta_source_corrected_date_time,
    DROP COLUMN IF EXISTS meta_source_date_time;

ALTER TABLE libp2p_publish_message ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS meta_source_time_capture,
    DROP COLUMN IF EXISTS meta_source_time_precision_ns,
    DROP COLUMN IF EXISTS meta_source_host_id,
    DROP COLUMN IF EXISTS meta_source_process_id,
    DROP COLUMN IF EXISTS meta_source_clock_id,
    DROP COLUMN IF EXISTS meta_source_time_basis,
    DROP COLUMN IF EXISTS meta_source_corrected_date_time,
    DROP COLUMN IF EXISTS meta_source_date_time;

ALTER TABLE libp2p_recv_rpc_local ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS meta_source_time_capture,
    DROP COLUMN IF EXISTS meta_source_time_precision_ns,
    DROP COLUMN IF EXISTS meta_source_host_id,
    DROP COLUMN IF EXISTS meta_source_process_id,
    DROP COLUMN IF EXISTS meta_source_clock_id,
    DROP COLUMN IF EXISTS meta_source_time_basis,
    DROP COLUMN IF EXISTS meta_source_corrected_date_time,
    DROP COLUMN IF EXISTS meta_source_date_time;

ALTER TABLE libp2p_recv_rpc ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS meta_source_time_capture,
    DROP COLUMN IF EXISTS meta_source_time_precision_ns,
    DROP COLUMN IF EXISTS meta_source_host_id,
    DROP COLUMN IF EXISTS meta_source_process_id,
    DROP COLUMN IF EXISTS meta_source_clock_id,
    DROP COLUMN IF EXISTS meta_source_time_basis,
    DROP COLUMN IF EXISTS meta_source_corrected_date_time,
    DROP COLUMN IF EXISTS meta_source_date_time;

ALTER TABLE libp2p_reject_message_local ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS meta_source_time_capture,
    DROP COLUMN IF EXISTS meta_source_time_precision_ns,
    DROP COLUMN IF EXISTS meta_source_host_id,
    DROP COLUMN IF EXISTS meta_source_process_id,
    DROP COLUMN IF EXISTS meta_source_clock_id,
    DROP COLUMN IF EXISTS meta_source_time_basis,
    DROP COLUMN IF EXISTS meta_source_corrected_date_time,
    DROP COLUMN IF EXISTS meta_source_date_time;

ALTER TABLE libp2p_reject_message ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS meta_source_time_capture,
    DROP COLUMN IF EXISTS meta_source_time_precision_ns,
    DROP COLUMN IF EXISTS meta_source_host_id,
    DROP COLUMN IF EXISTS meta_source_process_id,
    DROP COLUMN IF EXISTS meta_source_clock_id,
    DROP COLUMN IF EXISTS meta_source_time_basis,
    DROP COLUMN IF EXISTS meta_source_corrected_date_time,
    DROP COLUMN IF EXISTS meta_source_date_time;

ALTER TABLE libp2p_remove_peer_local ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS meta_source_time_capture,
    DROP COLUMN IF EXISTS meta_source_time_precision_ns,
    DROP COLUMN IF EXISTS meta_source_host_id,
    DROP COLUMN IF EXISTS meta_source_process_id,
    DROP COLUMN IF EXISTS meta_source_clock_id,
    DROP COLUMN IF EXISTS meta_source_time_basis,
    DROP COLUMN IF EXISTS meta_source_corrected_date_time,
    DROP COLUMN IF EXISTS meta_source_date_time;

ALTER TABLE libp2p_remove_peer ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS meta_source_time_capture,
    DROP COLUMN IF EXISTS meta_source_time_precision_ns,
    DROP COLUMN IF EXISTS meta_source_host_id,
    DROP COLUMN IF EXISTS meta_source_process_id,
    DROP COLUMN IF EXISTS meta_source_clock_id,
    DROP COLUMN IF EXISTS meta_source_time_basis,
    DROP COLUMN IF EXISTS meta_source_corrected_date_time,
    DROP COLUMN IF EXISTS meta_source_date_time;

ALTER TABLE libp2p_rpc_data_column_custody_probe_local ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS meta_source_time_capture,
    DROP COLUMN IF EXISTS meta_source_time_precision_ns,
    DROP COLUMN IF EXISTS meta_source_host_id,
    DROP COLUMN IF EXISTS meta_source_process_id,
    DROP COLUMN IF EXISTS meta_source_clock_id,
    DROP COLUMN IF EXISTS meta_source_time_basis,
    DROP COLUMN IF EXISTS meta_source_corrected_date_time,
    DROP COLUMN IF EXISTS meta_source_date_time;

ALTER TABLE libp2p_rpc_data_column_custody_probe ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS meta_source_time_capture,
    DROP COLUMN IF EXISTS meta_source_time_precision_ns,
    DROP COLUMN IF EXISTS meta_source_host_id,
    DROP COLUMN IF EXISTS meta_source_process_id,
    DROP COLUMN IF EXISTS meta_source_clock_id,
    DROP COLUMN IF EXISTS meta_source_time_basis,
    DROP COLUMN IF EXISTS meta_source_corrected_date_time,
    DROP COLUMN IF EXISTS meta_source_date_time;

ALTER TABLE libp2p_rpc_meta_control_graft_local ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS meta_source_time_capture,
    DROP COLUMN IF EXISTS meta_source_time_precision_ns,
    DROP COLUMN IF EXISTS meta_source_host_id,
    DROP COLUMN IF EXISTS meta_source_process_id,
    DROP COLUMN IF EXISTS meta_source_clock_id,
    DROP COLUMN IF EXISTS meta_source_time_basis,
    DROP COLUMN IF EXISTS meta_source_corrected_date_time,
    DROP COLUMN IF EXISTS meta_source_date_time;

ALTER TABLE libp2p_rpc_meta_control_graft ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS meta_source_time_capture,
    DROP COLUMN IF EXISTS meta_source_time_precision_ns,
    DROP COLUMN IF EXISTS meta_source_host_id,
    DROP COLUMN IF EXISTS meta_source_process_id,
    DROP COLUMN IF EXISTS meta_source_clock_id,
    DROP COLUMN IF EXISTS meta_source_time_basis,
    DROP COLUMN IF EXISTS meta_source_corrected_date_time,
    DROP COLUMN IF EXISTS meta_source_date_time;

ALTER TABLE libp2p_rpc_meta_control_idontwant_local ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS meta_source_time_capture,
    DROP COLUMN IF EXISTS meta_source_time_precision_ns,
    DROP COLUMN IF EXISTS meta_source_host_id,
    DROP COLUMN IF EXISTS meta_source_process_id,
    DROP COLUMN IF EXISTS meta_source_clock_id,
    DROP COLUMN IF EXISTS meta_source_time_basis,
    DROP COLUMN IF EXISTS meta_source_corrected_date_time,
    DROP COLUMN IF EXISTS meta_source_date_time;

ALTER TABLE libp2p_rpc_meta_control_idontwant ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS meta_source_time_capture,
    DROP COLUMN IF EXISTS meta_source_time_precision_ns,
    DROP COLUMN IF EXISTS meta_source_host_id,
    DROP COLUMN IF EXISTS meta_source_process_id,
    DROP COLUMN IF EXISTS meta_source_clock_id,
    DROP COLUMN IF EXISTS meta_source_time_basis,
    DROP COLUMN IF EXISTS meta_source_corrected_date_time,
    DROP COLUMN IF EXISTS meta_source_date_time;

ALTER TABLE libp2p_rpc_meta_control_ihave_local ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS meta_source_time_capture,
    DROP COLUMN IF EXISTS meta_source_time_precision_ns,
    DROP COLUMN IF EXISTS meta_source_host_id,
    DROP COLUMN IF EXISTS meta_source_process_id,
    DROP COLUMN IF EXISTS meta_source_clock_id,
    DROP COLUMN IF EXISTS meta_source_time_basis,
    DROP COLUMN IF EXISTS meta_source_corrected_date_time,
    DROP COLUMN IF EXISTS meta_source_date_time;

ALTER TABLE libp2p_rpc_meta_control_ihave ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS meta_source_time_capture,
    DROP COLUMN IF EXISTS meta_source_time_precision_ns,
    DROP COLUMN IF EXISTS meta_source_host_id,
    DROP COLUMN IF EXISTS meta_source_process_id,
    DROP COLUMN IF EXISTS meta_source_clock_id,
    DROP COLUMN IF EXISTS meta_source_time_basis,
    DROP COLUMN IF EXISTS meta_source_corrected_date_time,
    DROP COLUMN IF EXISTS meta_source_date_time;

ALTER TABLE libp2p_rpc_meta_control_iwant_local ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS meta_source_time_capture,
    DROP COLUMN IF EXISTS meta_source_time_precision_ns,
    DROP COLUMN IF EXISTS meta_source_host_id,
    DROP COLUMN IF EXISTS meta_source_process_id,
    DROP COLUMN IF EXISTS meta_source_clock_id,
    DROP COLUMN IF EXISTS meta_source_time_basis,
    DROP COLUMN IF EXISTS meta_source_corrected_date_time,
    DROP COLUMN IF EXISTS meta_source_date_time;

ALTER TABLE libp2p_rpc_meta_control_iwant ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS meta_source_time_capture,
    DROP COLUMN IF EXISTS meta_source_time_precision_ns,
    DROP COLUMN IF EXISTS meta_source_host_id,
    DROP COLUMN IF EXISTS meta_source_process_id,
    DROP COLUMN IF EXISTS meta_source_clock_id,
    DROP COLUMN IF EXISTS meta_source_time_basis,
    DROP COLUMN IF EXISTS meta_source_corrected_date_time,
    DROP COLUMN IF EXISTS meta_source_date_time;

ALTER TABLE libp2p_rpc_meta_control_prune_local ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS meta_source_time_capture,
    DROP COLUMN IF EXISTS meta_source_time_precision_ns,
    DROP COLUMN IF EXISTS meta_source_host_id,
    DROP COLUMN IF EXISTS meta_source_process_id,
    DROP COLUMN IF EXISTS meta_source_clock_id,
    DROP COLUMN IF EXISTS meta_source_time_basis,
    DROP COLUMN IF EXISTS meta_source_corrected_date_time,
    DROP COLUMN IF EXISTS meta_source_date_time;

ALTER TABLE libp2p_rpc_meta_control_prune ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS meta_source_time_capture,
    DROP COLUMN IF EXISTS meta_source_time_precision_ns,
    DROP COLUMN IF EXISTS meta_source_host_id,
    DROP COLUMN IF EXISTS meta_source_process_id,
    DROP COLUMN IF EXISTS meta_source_clock_id,
    DROP COLUMN IF EXISTS meta_source_time_basis,
    DROP COLUMN IF EXISTS meta_source_corrected_date_time,
    DROP COLUMN IF EXISTS meta_source_date_time;

ALTER TABLE libp2p_rpc_meta_message_local ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS meta_source_time_capture,
    DROP COLUMN IF EXISTS meta_source_time_precision_ns,
    DROP COLUMN IF EXISTS meta_source_host_id,
    DROP COLUMN IF EXISTS meta_source_process_id,
    DROP COLUMN IF EXISTS meta_source_clock_id,
    DROP COLUMN IF EXISTS meta_source_time_basis,
    DROP COLUMN IF EXISTS meta_source_corrected_date_time,
    DROP COLUMN IF EXISTS meta_source_date_time;

ALTER TABLE libp2p_rpc_meta_message ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS meta_source_time_capture,
    DROP COLUMN IF EXISTS meta_source_time_precision_ns,
    DROP COLUMN IF EXISTS meta_source_host_id,
    DROP COLUMN IF EXISTS meta_source_process_id,
    DROP COLUMN IF EXISTS meta_source_clock_id,
    DROP COLUMN IF EXISTS meta_source_time_basis,
    DROP COLUMN IF EXISTS meta_source_corrected_date_time,
    DROP COLUMN IF EXISTS meta_source_date_time;

ALTER TABLE libp2p_rpc_meta_subscription_local ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS meta_source_time_capture,
    DROP COLUMN IF EXISTS meta_source_time_precision_ns,
    DROP COLUMN IF EXISTS meta_source_host_id,
    DROP COLUMN IF EXISTS meta_source_process_id,
    DROP COLUMN IF EXISTS meta_source_clock_id,
    DROP COLUMN IF EXISTS meta_source_time_basis,
    DROP COLUMN IF EXISTS meta_source_corrected_date_time,
    DROP COLUMN IF EXISTS meta_source_date_time;

ALTER TABLE libp2p_rpc_meta_subscription ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS meta_source_time_capture,
    DROP COLUMN IF EXISTS meta_source_time_precision_ns,
    DROP COLUMN IF EXISTS meta_source_host_id,
    DROP COLUMN IF EXISTS meta_source_process_id,
    DROP COLUMN IF EXISTS meta_source_clock_id,
    DROP COLUMN IF EXISTS meta_source_time_basis,
    DROP COLUMN IF EXISTS meta_source_corrected_date_time,
    DROP COLUMN IF EXISTS meta_source_date_time;

ALTER TABLE libp2p_send_rpc_local ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS meta_source_time_capture,
    DROP COLUMN IF EXISTS meta_source_time_precision_ns,
    DROP COLUMN IF EXISTS meta_source_host_id,
    DROP COLUMN IF EXISTS meta_source_process_id,
    DROP COLUMN IF EXISTS meta_source_clock_id,
    DROP COLUMN IF EXISTS meta_source_time_basis,
    DROP COLUMN IF EXISTS meta_source_corrected_date_time,
    DROP COLUMN IF EXISTS meta_source_date_time;

ALTER TABLE libp2p_send_rpc ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS meta_source_time_capture,
    DROP COLUMN IF EXISTS meta_source_time_precision_ns,
    DROP COLUMN IF EXISTS meta_source_host_id,
    DROP COLUMN IF EXISTS meta_source_process_id,
    DROP COLUMN IF EXISTS meta_source_clock_id,
    DROP COLUMN IF EXISTS meta_source_time_basis,
    DROP COLUMN IF EXISTS meta_source_corrected_date_time,
    DROP COLUMN IF EXISTS meta_source_date_time;

ALTER TABLE libp2p_synthetic_heartbeat_local ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS meta_source_time_capture,
    DROP COLUMN IF EXISTS meta_source_time_precision_ns,
    DROP COLUMN IF EXISTS meta_source_host_id,
    DROP COLUMN IF EXISTS meta_source_process_id,
    DROP COLUMN IF EXISTS meta_source_clock_id,
    DROP COLUMN IF EXISTS meta_source_time_basis,
    DROP COLUMN IF EXISTS meta_source_corrected_date_time,
    DROP COLUMN IF EXISTS meta_source_date_time;

ALTER TABLE libp2p_synthetic_heartbeat ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS meta_source_time_capture,
    DROP COLUMN IF EXISTS meta_source_time_precision_ns,
    DROP COLUMN IF EXISTS meta_source_host_id,
    DROP COLUMN IF EXISTS meta_source_process_id,
    DROP COLUMN IF EXISTS meta_source_clock_id,
    DROP COLUMN IF EXISTS meta_source_time_basis,
    DROP COLUMN IF EXISTS meta_source_corrected_date_time,
    DROP COLUMN IF EXISTS meta_source_date_time;
