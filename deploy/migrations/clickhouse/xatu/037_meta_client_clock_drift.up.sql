ALTER TABLE beacon_api_eth_v1_beacon_blob_local ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS meta_client_clock_drift Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the client added to its local clock for the event timestamps (corrected = local + offset), NULL when the client did not report it' CODEC(ZSTD(1));
ALTER TABLE beacon_api_eth_v1_beacon_blob ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS meta_client_clock_drift Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the client added to its local clock for the event timestamps (corrected = local + offset), NULL when the client did not report it' CODEC(ZSTD(1));

ALTER TABLE beacon_api_eth_v1_beacon_committee_local ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS meta_client_clock_drift Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the client added to its local clock for the event timestamps (corrected = local + offset), NULL when the client did not report it' CODEC(ZSTD(1));
ALTER TABLE beacon_api_eth_v1_beacon_committee ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS meta_client_clock_drift Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the client added to its local clock for the event timestamps (corrected = local + offset), NULL when the client did not report it' CODEC(ZSTD(1));

ALTER TABLE beacon_api_eth_v1_events_attestation_local ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS meta_client_clock_drift Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the client added to its local clock for the event timestamps (corrected = local + offset), NULL when the client did not report it' CODEC(ZSTD(1));
ALTER TABLE beacon_api_eth_v1_events_attestation ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS meta_client_clock_drift Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the client added to its local clock for the event timestamps (corrected = local + offset), NULL when the client did not report it' CODEC(ZSTD(1));

ALTER TABLE beacon_api_eth_v1_events_blob_sidecar_local ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS meta_client_clock_drift Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the client added to its local clock for the event timestamps (corrected = local + offset), NULL when the client did not report it' CODEC(ZSTD(1));
ALTER TABLE beacon_api_eth_v1_events_blob_sidecar ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS meta_client_clock_drift Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the client added to its local clock for the event timestamps (corrected = local + offset), NULL when the client did not report it' CODEC(ZSTD(1));

ALTER TABLE beacon_api_eth_v1_events_block_local ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS meta_client_clock_drift Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the client added to its local clock for the event timestamps (corrected = local + offset), NULL when the client did not report it' CODEC(ZSTD(1));
ALTER TABLE beacon_api_eth_v1_events_block ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS meta_client_clock_drift Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the client added to its local clock for the event timestamps (corrected = local + offset), NULL when the client did not report it' CODEC(ZSTD(1));

ALTER TABLE beacon_api_eth_v1_events_block_gossip_local ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS meta_client_clock_drift Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the client added to its local clock for the event timestamps (corrected = local + offset), NULL when the client did not report it' CODEC(ZSTD(1));
ALTER TABLE beacon_api_eth_v1_events_block_gossip ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS meta_client_clock_drift Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the client added to its local clock for the event timestamps (corrected = local + offset), NULL when the client did not report it' CODEC(ZSTD(1));

ALTER TABLE beacon_api_eth_v1_events_chain_reorg_local ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS meta_client_clock_drift Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the client added to its local clock for the event timestamps (corrected = local + offset), NULL when the client did not report it' CODEC(ZSTD(1));
ALTER TABLE beacon_api_eth_v1_events_chain_reorg ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS meta_client_clock_drift Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the client added to its local clock for the event timestamps (corrected = local + offset), NULL when the client did not report it' CODEC(ZSTD(1));

ALTER TABLE beacon_api_eth_v1_events_contribution_and_proof_local ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS meta_client_clock_drift Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the client added to its local clock for the event timestamps (corrected = local + offset), NULL when the client did not report it' CODEC(ZSTD(1));
ALTER TABLE beacon_api_eth_v1_events_contribution_and_proof ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS meta_client_clock_drift Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the client added to its local clock for the event timestamps (corrected = local + offset), NULL when the client did not report it' CODEC(ZSTD(1));

ALTER TABLE beacon_api_eth_v1_events_data_column_sidecar_local ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS meta_client_clock_drift Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the client added to its local clock for the event timestamps (corrected = local + offset), NULL when the client did not report it' CODEC(ZSTD(1));
ALTER TABLE beacon_api_eth_v1_events_data_column_sidecar ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS meta_client_clock_drift Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the client added to its local clock for the event timestamps (corrected = local + offset), NULL when the client did not report it' CODEC(ZSTD(1));

ALTER TABLE beacon_api_eth_v1_events_execution_payload_local ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS meta_client_clock_drift Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the client added to its local clock for the event timestamps (corrected = local + offset), NULL when the client did not report it' CODEC(ZSTD(1));
ALTER TABLE beacon_api_eth_v1_events_execution_payload ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS meta_client_clock_drift Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the client added to its local clock for the event timestamps (corrected = local + offset), NULL when the client did not report it' CODEC(ZSTD(1));

ALTER TABLE beacon_api_eth_v1_events_execution_payload_available_local ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS meta_client_clock_drift Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the client added to its local clock for the event timestamps (corrected = local + offset), NULL when the client did not report it' CODEC(ZSTD(1));
ALTER TABLE beacon_api_eth_v1_events_execution_payload_available ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS meta_client_clock_drift Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the client added to its local clock for the event timestamps (corrected = local + offset), NULL when the client did not report it' CODEC(ZSTD(1));

ALTER TABLE beacon_api_eth_v1_events_execution_payload_bid_local ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS meta_client_clock_drift Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the client added to its local clock for the event timestamps (corrected = local + offset), NULL when the client did not report it' CODEC(ZSTD(1));
ALTER TABLE beacon_api_eth_v1_events_execution_payload_bid ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS meta_client_clock_drift Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the client added to its local clock for the event timestamps (corrected = local + offset), NULL when the client did not report it' CODEC(ZSTD(1));

ALTER TABLE beacon_api_eth_v1_events_execution_payload_gossip_local ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS meta_client_clock_drift Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the client added to its local clock for the event timestamps (corrected = local + offset), NULL when the client did not report it' CODEC(ZSTD(1));
ALTER TABLE beacon_api_eth_v1_events_execution_payload_gossip ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS meta_client_clock_drift Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the client added to its local clock for the event timestamps (corrected = local + offset), NULL when the client did not report it' CODEC(ZSTD(1));

ALTER TABLE beacon_api_eth_v1_events_fast_confirmation_local ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS meta_client_clock_drift Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the client added to its local clock for the event timestamps (corrected = local + offset), NULL when the client did not report it' CODEC(ZSTD(1));
ALTER TABLE beacon_api_eth_v1_events_fast_confirmation ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS meta_client_clock_drift Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the client added to its local clock for the event timestamps (corrected = local + offset), NULL when the client did not report it' CODEC(ZSTD(1));

ALTER TABLE beacon_api_eth_v1_events_finalized_checkpoint_local ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS meta_client_clock_drift Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the client added to its local clock for the event timestamps (corrected = local + offset), NULL when the client did not report it' CODEC(ZSTD(1));
ALTER TABLE beacon_api_eth_v1_events_finalized_checkpoint ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS meta_client_clock_drift Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the client added to its local clock for the event timestamps (corrected = local + offset), NULL when the client did not report it' CODEC(ZSTD(1));

ALTER TABLE beacon_api_eth_v1_events_head_local ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS meta_client_clock_drift Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the client added to its local clock for the event timestamps (corrected = local + offset), NULL when the client did not report it' CODEC(ZSTD(1));
ALTER TABLE beacon_api_eth_v1_events_head ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS meta_client_clock_drift Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the client added to its local clock for the event timestamps (corrected = local + offset), NULL when the client did not report it' CODEC(ZSTD(1));

ALTER TABLE beacon_api_eth_v1_events_head_v2_local ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS meta_client_clock_drift Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the client added to its local clock for the event timestamps (corrected = local + offset), NULL when the client did not report it' CODEC(ZSTD(1));
ALTER TABLE beacon_api_eth_v1_events_head_v2 ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS meta_client_clock_drift Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the client added to its local clock for the event timestamps (corrected = local + offset), NULL when the client did not report it' CODEC(ZSTD(1));

ALTER TABLE beacon_api_eth_v1_events_payload_attestation_local ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS meta_client_clock_drift Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the client added to its local clock for the event timestamps (corrected = local + offset), NULL when the client did not report it' CODEC(ZSTD(1));
ALTER TABLE beacon_api_eth_v1_events_payload_attestation ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS meta_client_clock_drift Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the client added to its local clock for the event timestamps (corrected = local + offset), NULL when the client did not report it' CODEC(ZSTD(1));

ALTER TABLE beacon_api_eth_v1_events_proposer_preferences_local ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS meta_client_clock_drift Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the client added to its local clock for the event timestamps (corrected = local + offset), NULL when the client did not report it' CODEC(ZSTD(1));
ALTER TABLE beacon_api_eth_v1_events_proposer_preferences ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS meta_client_clock_drift Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the client added to its local clock for the event timestamps (corrected = local + offset), NULL when the client did not report it' CODEC(ZSTD(1));

ALTER TABLE beacon_api_eth_v1_events_voluntary_exit_local ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS meta_client_clock_drift Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the client added to its local clock for the event timestamps (corrected = local + offset), NULL when the client did not report it' CODEC(ZSTD(1));
ALTER TABLE beacon_api_eth_v1_events_voluntary_exit ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS meta_client_clock_drift Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the client added to its local clock for the event timestamps (corrected = local + offset), NULL when the client did not report it' CODEC(ZSTD(1));

ALTER TABLE beacon_api_eth_v1_proposer_duty_local ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS meta_client_clock_drift Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the client added to its local clock for the event timestamps (corrected = local + offset), NULL when the client did not report it' CODEC(ZSTD(1));
ALTER TABLE beacon_api_eth_v1_proposer_duty ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS meta_client_clock_drift Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the client added to its local clock for the event timestamps (corrected = local + offset), NULL when the client did not report it' CODEC(ZSTD(1));

ALTER TABLE beacon_api_eth_v1_validator_attestation_data_local ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS meta_client_clock_drift Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the client added to its local clock for the event timestamps (corrected = local + offset), NULL when the client did not report it' CODEC(ZSTD(1));
ALTER TABLE beacon_api_eth_v1_validator_attestation_data ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS meta_client_clock_drift Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the client added to its local clock for the event timestamps (corrected = local + offset), NULL when the client did not report it' CODEC(ZSTD(1));

ALTER TABLE beacon_api_eth_v2_beacon_block_local ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS meta_client_clock_drift Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the client added to its local clock for the event timestamps (corrected = local + offset), NULL when the client did not report it' CODEC(ZSTD(1));
ALTER TABLE beacon_api_eth_v2_beacon_block ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS meta_client_clock_drift Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the client added to its local clock for the event timestamps (corrected = local + offset), NULL when the client did not report it' CODEC(ZSTD(1));

ALTER TABLE beacon_api_eth_v3_validator_block_local ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS meta_client_clock_drift Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the client added to its local clock for the event timestamps (corrected = local + offset), NULL when the client did not report it' CODEC(ZSTD(1));
ALTER TABLE beacon_api_eth_v3_validator_block ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS meta_client_clock_drift Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the client added to its local clock for the event timestamps (corrected = local + offset), NULL when the client did not report it' CODEC(ZSTD(1));

ALTER TABLE beacon_synthetic_builder_pending_payment_settlement_local ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS meta_client_clock_drift Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the client added to its local clock for the event timestamps (corrected = local + offset), NULL when the client did not report it' CODEC(ZSTD(1));
ALTER TABLE beacon_synthetic_builder_pending_payment_settlement ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS meta_client_clock_drift Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the client added to its local clock for the event timestamps (corrected = local + offset), NULL when the client did not report it' CODEC(ZSTD(1));

ALTER TABLE beacon_synthetic_payload_attestation_processed_local ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS meta_client_clock_drift Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the client added to its local clock for the event timestamps (corrected = local + offset), NULL when the client did not report it' CODEC(ZSTD(1));
ALTER TABLE beacon_synthetic_payload_attestation_processed ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS meta_client_clock_drift Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the client added to its local clock for the event timestamps (corrected = local + offset), NULL when the client did not report it' CODEC(ZSTD(1));

ALTER TABLE beacon_synthetic_payload_status_resolved_local ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS meta_client_clock_drift Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the client added to its local clock for the event timestamps (corrected = local + offset), NULL when the client did not report it' CODEC(ZSTD(1));
ALTER TABLE beacon_synthetic_payload_status_resolved ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS meta_client_clock_drift Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the client added to its local clock for the event timestamps (corrected = local + offset), NULL when the client did not report it' CODEC(ZSTD(1));

ALTER TABLE canonical_beacon_block_access_list_local ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS meta_client_clock_drift Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the client added to its local clock for the event timestamps (corrected = local + offset), NULL when the client did not report it' CODEC(ZSTD(1));
ALTER TABLE canonical_beacon_block_access_list ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS meta_client_clock_drift Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the client added to its local clock for the event timestamps (corrected = local + offset), NULL when the client did not report it' CODEC(ZSTD(1));

ALTER TABLE canonical_beacon_block_access_list_summary_local ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS meta_client_clock_drift Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the client added to its local clock for the event timestamps (corrected = local + offset), NULL when the client did not report it' CODEC(ZSTD(1));
ALTER TABLE canonical_beacon_block_access_list_summary ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS meta_client_clock_drift Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the client added to its local clock for the event timestamps (corrected = local + offset), NULL when the client did not report it' CODEC(ZSTD(1));

ALTER TABLE canonical_beacon_block_execution_payload_bid_local ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS meta_client_clock_drift Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the client added to its local clock for the event timestamps (corrected = local + offset), NULL when the client did not report it' CODEC(ZSTD(1));
ALTER TABLE canonical_beacon_block_execution_payload_bid ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS meta_client_clock_drift Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the client added to its local clock for the event timestamps (corrected = local + offset), NULL when the client did not report it' CODEC(ZSTD(1));

ALTER TABLE canonical_beacon_block_graffiti_local ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS meta_client_clock_drift Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the client added to its local clock for the event timestamps (corrected = local + offset), NULL when the client did not report it' CODEC(ZSTD(1));
ALTER TABLE canonical_beacon_block_graffiti ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS meta_client_clock_drift Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the client added to its local clock for the event timestamps (corrected = local + offset), NULL when the client did not report it' CODEC(ZSTD(1));

ALTER TABLE canonical_beacon_block_payload_attestation_local ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS meta_client_clock_drift Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the client added to its local clock for the event timestamps (corrected = local + offset), NULL when the client did not report it' CODEC(ZSTD(1));
ALTER TABLE canonical_beacon_block_payload_attestation ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS meta_client_clock_drift Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the client added to its local clock for the event timestamps (corrected = local + offset), NULL when the client did not report it' CODEC(ZSTD(1));

ALTER TABLE consensus_engine_api_get_blobs_local ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS meta_client_clock_drift Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the client added to its local clock for the event timestamps (corrected = local + offset), NULL when the client did not report it' CODEC(ZSTD(1));
ALTER TABLE consensus_engine_api_get_blobs ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS meta_client_clock_drift Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the client added to its local clock for the event timestamps (corrected = local + offset), NULL when the client did not report it' CODEC(ZSTD(1));

ALTER TABLE consensus_engine_api_new_payload_local ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS meta_client_clock_drift Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the client added to its local clock for the event timestamps (corrected = local + offset), NULL when the client did not report it' CODEC(ZSTD(1));
ALTER TABLE consensus_engine_api_new_payload ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS meta_client_clock_drift Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the client added to its local clock for the event timestamps (corrected = local + offset), NULL when the client did not report it' CODEC(ZSTD(1));

ALTER TABLE execution_block_metrics_local ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS meta_client_clock_drift Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the client added to its local clock for the event timestamps (corrected = local + offset), NULL when the client did not report it' CODEC(ZSTD(1));
ALTER TABLE execution_block_metrics ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS meta_client_clock_drift Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the client added to its local clock for the event timestamps (corrected = local + offset), NULL when the client did not report it' CODEC(ZSTD(1));

ALTER TABLE execution_engine_get_blobs_local ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS meta_client_clock_drift Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the client added to its local clock for the event timestamps (corrected = local + offset), NULL when the client did not report it' CODEC(ZSTD(1));
ALTER TABLE execution_engine_get_blobs ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS meta_client_clock_drift Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the client added to its local clock for the event timestamps (corrected = local + offset), NULL when the client did not report it' CODEC(ZSTD(1));

ALTER TABLE execution_engine_new_payload_local ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS meta_client_clock_drift Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the client added to its local clock for the event timestamps (corrected = local + offset), NULL when the client did not report it' CODEC(ZSTD(1));
ALTER TABLE execution_engine_new_payload ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS meta_client_clock_drift Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the client added to its local clock for the event timestamps (corrected = local + offset), NULL when the client did not report it' CODEC(ZSTD(1));

ALTER TABLE execution_mpt_depth_local ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS meta_client_clock_drift Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the client added to its local clock for the event timestamps (corrected = local + offset), NULL when the client did not report it' CODEC(ZSTD(1));
ALTER TABLE execution_mpt_depth ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS meta_client_clock_drift Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the client added to its local clock for the event timestamps (corrected = local + offset), NULL when the client did not report it' CODEC(ZSTD(1));

ALTER TABLE execution_state_size_local ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS meta_client_clock_drift Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the client added to its local clock for the event timestamps (corrected = local + offset), NULL when the client did not report it' CODEC(ZSTD(1));
ALTER TABLE execution_state_size ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS meta_client_clock_drift Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the client added to its local clock for the event timestamps (corrected = local + offset), NULL when the client did not report it' CODEC(ZSTD(1));

ALTER TABLE execution_state_size_delta_local ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS meta_client_clock_drift Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the client added to its local clock for the event timestamps (corrected = local + offset), NULL when the client did not report it' CODEC(ZSTD(1));
ALTER TABLE execution_state_size_delta ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS meta_client_clock_drift Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the client added to its local clock for the event timestamps (corrected = local + offset), NULL when the client did not report it' CODEC(ZSTD(1));

ALTER TABLE libp2p_add_peer_local ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS meta_client_clock_drift Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the client added to its local clock for the event timestamps (corrected = local + offset), NULL when the client did not report it' CODEC(ZSTD(1));
ALTER TABLE libp2p_add_peer ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS meta_client_clock_drift Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the client added to its local clock for the event timestamps (corrected = local + offset), NULL when the client did not report it' CODEC(ZSTD(1));

ALTER TABLE libp2p_connected_local ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS meta_client_clock_drift Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the client added to its local clock for the event timestamps (corrected = local + offset), NULL when the client did not report it' CODEC(ZSTD(1));
ALTER TABLE libp2p_connected ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS meta_client_clock_drift Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the client added to its local clock for the event timestamps (corrected = local + offset), NULL when the client did not report it' CODEC(ZSTD(1));

ALTER TABLE libp2p_data_column_completed_local ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS meta_client_clock_drift Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the client added to its local clock for the event timestamps (corrected = local + offset), NULL when the client did not report it' CODEC(ZSTD(1));
ALTER TABLE libp2p_data_column_completed ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS meta_client_clock_drift Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the client added to its local clock for the event timestamps (corrected = local + offset), NULL when the client did not report it' CODEC(ZSTD(1));

ALTER TABLE libp2p_deliver_message_local ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS meta_client_clock_drift Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the client added to its local clock for the event timestamps (corrected = local + offset), NULL when the client did not report it' CODEC(ZSTD(1));
ALTER TABLE libp2p_deliver_message ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS meta_client_clock_drift Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the client added to its local clock for the event timestamps (corrected = local + offset), NULL when the client did not report it' CODEC(ZSTD(1));

ALTER TABLE libp2p_disconnected_local ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS meta_client_clock_drift Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the client added to its local clock for the event timestamps (corrected = local + offset), NULL when the client did not report it' CODEC(ZSTD(1));
ALTER TABLE libp2p_disconnected ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS meta_client_clock_drift Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the client added to its local clock for the event timestamps (corrected = local + offset), NULL when the client did not report it' CODEC(ZSTD(1));

ALTER TABLE libp2p_drop_rpc_local ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS meta_client_clock_drift Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the client added to its local clock for the event timestamps (corrected = local + offset), NULL when the client did not report it' CODEC(ZSTD(1));
ALTER TABLE libp2p_drop_rpc ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS meta_client_clock_drift Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the client added to its local clock for the event timestamps (corrected = local + offset), NULL when the client did not report it' CODEC(ZSTD(1));

ALTER TABLE libp2p_duplicate_message_local ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS meta_client_clock_drift Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the client added to its local clock for the event timestamps (corrected = local + offset), NULL when the client did not report it' CODEC(ZSTD(1));
ALTER TABLE libp2p_duplicate_message ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS meta_client_clock_drift Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the client added to its local clock for the event timestamps (corrected = local + offset), NULL when the client did not report it' CODEC(ZSTD(1));

ALTER TABLE libp2p_goodbye_local ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS meta_client_clock_drift Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the client added to its local clock for the event timestamps (corrected = local + offset), NULL when the client did not report it' CODEC(ZSTD(1));
ALTER TABLE libp2p_goodbye ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS meta_client_clock_drift Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the client added to its local clock for the event timestamps (corrected = local + offset), NULL when the client did not report it' CODEC(ZSTD(1));

ALTER TABLE libp2p_gossipsub_aggregate_and_proof_local ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS meta_client_clock_drift Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the client added to its local clock for the event timestamps (corrected = local + offset), NULL when the client did not report it' CODEC(ZSTD(1));
ALTER TABLE libp2p_gossipsub_aggregate_and_proof ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS meta_client_clock_drift Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the client added to its local clock for the event timestamps (corrected = local + offset), NULL when the client did not report it' CODEC(ZSTD(1));

ALTER TABLE libp2p_gossipsub_beacon_attestation_local ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS meta_client_clock_drift Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the client added to its local clock for the event timestamps (corrected = local + offset), NULL when the client did not report it' CODEC(ZSTD(1));
ALTER TABLE libp2p_gossipsub_beacon_attestation ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS meta_client_clock_drift Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the client added to its local clock for the event timestamps (corrected = local + offset), NULL when the client did not report it' CODEC(ZSTD(1));

ALTER TABLE libp2p_gossipsub_beacon_block_local ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS meta_client_clock_drift Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the client added to its local clock for the event timestamps (corrected = local + offset), NULL when the client did not report it' CODEC(ZSTD(1));
ALTER TABLE libp2p_gossipsub_beacon_block ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS meta_client_clock_drift Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the client added to its local clock for the event timestamps (corrected = local + offset), NULL when the client did not report it' CODEC(ZSTD(1));

ALTER TABLE libp2p_gossipsub_blob_sidecar_local ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS meta_client_clock_drift Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the client added to its local clock for the event timestamps (corrected = local + offset), NULL when the client did not report it' CODEC(ZSTD(1));
ALTER TABLE libp2p_gossipsub_blob_sidecar ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS meta_client_clock_drift Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the client added to its local clock for the event timestamps (corrected = local + offset), NULL when the client did not report it' CODEC(ZSTD(1));

ALTER TABLE libp2p_gossipsub_data_column_sidecar_local ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS meta_client_clock_drift Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the client added to its local clock for the event timestamps (corrected = local + offset), NULL when the client did not report it' CODEC(ZSTD(1));
ALTER TABLE libp2p_gossipsub_data_column_sidecar ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS meta_client_clock_drift Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the client added to its local clock for the event timestamps (corrected = local + offset), NULL when the client did not report it' CODEC(ZSTD(1));

ALTER TABLE libp2p_gossipsub_execution_payload_bid_local ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS meta_client_clock_drift Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the client added to its local clock for the event timestamps (corrected = local + offset), NULL when the client did not report it' CODEC(ZSTD(1));
ALTER TABLE libp2p_gossipsub_execution_payload_bid ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS meta_client_clock_drift Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the client added to its local clock for the event timestamps (corrected = local + offset), NULL when the client did not report it' CODEC(ZSTD(1));

ALTER TABLE libp2p_gossipsub_execution_payload_envelope_local ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS meta_client_clock_drift Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the client added to its local clock for the event timestamps (corrected = local + offset), NULL when the client did not report it' CODEC(ZSTD(1));
ALTER TABLE libp2p_gossipsub_execution_payload_envelope ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS meta_client_clock_drift Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the client added to its local clock for the event timestamps (corrected = local + offset), NULL when the client did not report it' CODEC(ZSTD(1));

ALTER TABLE libp2p_gossipsub_message_payload_local ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS meta_client_clock_drift Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the client added to its local clock for the event timestamps (corrected = local + offset), NULL when the client did not report it' CODEC(ZSTD(1));
ALTER TABLE libp2p_gossipsub_message_payload ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS meta_client_clock_drift Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the client added to its local clock for the event timestamps (corrected = local + offset), NULL when the client did not report it' CODEC(ZSTD(1));

ALTER TABLE libp2p_gossipsub_partial_data_column_local ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS meta_client_clock_drift Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the client added to its local clock for the event timestamps (corrected = local + offset), NULL when the client did not report it' CODEC(ZSTD(1));
ALTER TABLE libp2p_gossipsub_partial_data_column ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS meta_client_clock_drift Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the client added to its local clock for the event timestamps (corrected = local + offset), NULL when the client did not report it' CODEC(ZSTD(1));

ALTER TABLE libp2p_gossipsub_partial_data_column_outcome_local ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS meta_client_clock_drift Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the client added to its local clock for the event timestamps (corrected = local + offset), NULL when the client did not report it' CODEC(ZSTD(1));
ALTER TABLE libp2p_gossipsub_partial_data_column_outcome ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS meta_client_clock_drift Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the client added to its local clock for the event timestamps (corrected = local + offset), NULL when the client did not report it' CODEC(ZSTD(1));

ALTER TABLE libp2p_gossipsub_payload_attestation_message_local ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS meta_client_clock_drift Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the client added to its local clock for the event timestamps (corrected = local + offset), NULL when the client did not report it' CODEC(ZSTD(1));
ALTER TABLE libp2p_gossipsub_payload_attestation_message ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS meta_client_clock_drift Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the client added to its local clock for the event timestamps (corrected = local + offset), NULL when the client did not report it' CODEC(ZSTD(1));

ALTER TABLE libp2p_gossipsub_proposer_preferences_local ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS meta_client_clock_drift Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the client added to its local clock for the event timestamps (corrected = local + offset), NULL when the client did not report it' CODEC(ZSTD(1));
ALTER TABLE libp2p_gossipsub_proposer_preferences ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS meta_client_clock_drift Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the client added to its local clock for the event timestamps (corrected = local + offset), NULL when the client did not report it' CODEC(ZSTD(1));

ALTER TABLE libp2p_graft_local ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS meta_client_clock_drift Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the client added to its local clock for the event timestamps (corrected = local + offset), NULL when the client did not report it' CODEC(ZSTD(1));
ALTER TABLE libp2p_graft ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS meta_client_clock_drift Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the client added to its local clock for the event timestamps (corrected = local + offset), NULL when the client did not report it' CODEC(ZSTD(1));

ALTER TABLE libp2p_handle_metadata_local ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS meta_client_clock_drift Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the client added to its local clock for the event timestamps (corrected = local + offset), NULL when the client did not report it' CODEC(ZSTD(1));
ALTER TABLE libp2p_handle_metadata ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS meta_client_clock_drift Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the client added to its local clock for the event timestamps (corrected = local + offset), NULL when the client did not report it' CODEC(ZSTD(1));

ALTER TABLE libp2p_handle_status_local ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS meta_client_clock_drift Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the client added to its local clock for the event timestamps (corrected = local + offset), NULL when the client did not report it' CODEC(ZSTD(1));
ALTER TABLE libp2p_handle_status ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS meta_client_clock_drift Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the client added to its local clock for the event timestamps (corrected = local + offset), NULL when the client did not report it' CODEC(ZSTD(1));

ALTER TABLE libp2p_identify_local ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS meta_client_clock_drift Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the client added to its local clock for the event timestamps (corrected = local + offset), NULL when the client did not report it' CODEC(ZSTD(1));
ALTER TABLE libp2p_identify ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS meta_client_clock_drift Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the client added to its local clock for the event timestamps (corrected = local + offset), NULL when the client did not report it' CODEC(ZSTD(1));

ALTER TABLE libp2p_join_local ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS meta_client_clock_drift Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the client added to its local clock for the event timestamps (corrected = local + offset), NULL when the client did not report it' CODEC(ZSTD(1));
ALTER TABLE libp2p_join ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS meta_client_clock_drift Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the client added to its local clock for the event timestamps (corrected = local + offset), NULL when the client did not report it' CODEC(ZSTD(1));

ALTER TABLE libp2p_leave_local ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS meta_client_clock_drift Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the client added to its local clock for the event timestamps (corrected = local + offset), NULL when the client did not report it' CODEC(ZSTD(1));
ALTER TABLE libp2p_leave ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS meta_client_clock_drift Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the client added to its local clock for the event timestamps (corrected = local + offset), NULL when the client did not report it' CODEC(ZSTD(1));

ALTER TABLE libp2p_prune_local ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS meta_client_clock_drift Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the client added to its local clock for the event timestamps (corrected = local + offset), NULL when the client did not report it' CODEC(ZSTD(1));
ALTER TABLE libp2p_prune ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS meta_client_clock_drift Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the client added to its local clock for the event timestamps (corrected = local + offset), NULL when the client did not report it' CODEC(ZSTD(1));

ALTER TABLE libp2p_publish_message_local ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS meta_client_clock_drift Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the client added to its local clock for the event timestamps (corrected = local + offset), NULL when the client did not report it' CODEC(ZSTD(1));
ALTER TABLE libp2p_publish_message ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS meta_client_clock_drift Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the client added to its local clock for the event timestamps (corrected = local + offset), NULL when the client did not report it' CODEC(ZSTD(1));

ALTER TABLE libp2p_recv_rpc_local ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS meta_client_clock_drift Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the client added to its local clock for the event timestamps (corrected = local + offset), NULL when the client did not report it' CODEC(ZSTD(1));
ALTER TABLE libp2p_recv_rpc ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS meta_client_clock_drift Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the client added to its local clock for the event timestamps (corrected = local + offset), NULL when the client did not report it' CODEC(ZSTD(1));

ALTER TABLE libp2p_reject_message_local ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS meta_client_clock_drift Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the client added to its local clock for the event timestamps (corrected = local + offset), NULL when the client did not report it' CODEC(ZSTD(1));
ALTER TABLE libp2p_reject_message ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS meta_client_clock_drift Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the client added to its local clock for the event timestamps (corrected = local + offset), NULL when the client did not report it' CODEC(ZSTD(1));

ALTER TABLE libp2p_remove_peer_local ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS meta_client_clock_drift Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the client added to its local clock for the event timestamps (corrected = local + offset), NULL when the client did not report it' CODEC(ZSTD(1));
ALTER TABLE libp2p_remove_peer ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS meta_client_clock_drift Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the client added to its local clock for the event timestamps (corrected = local + offset), NULL when the client did not report it' CODEC(ZSTD(1));

ALTER TABLE libp2p_rpc_data_column_custody_probe_local ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS meta_client_clock_drift Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the client added to its local clock for the event timestamps (corrected = local + offset), NULL when the client did not report it' CODEC(ZSTD(1));
ALTER TABLE libp2p_rpc_data_column_custody_probe ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS meta_client_clock_drift Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the client added to its local clock for the event timestamps (corrected = local + offset), NULL when the client did not report it' CODEC(ZSTD(1));

ALTER TABLE libp2p_rpc_meta_control_graft_local ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS meta_client_clock_drift Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the client added to its local clock for the event timestamps (corrected = local + offset), NULL when the client did not report it' CODEC(ZSTD(1));
ALTER TABLE libp2p_rpc_meta_control_graft ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS meta_client_clock_drift Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the client added to its local clock for the event timestamps (corrected = local + offset), NULL when the client did not report it' CODEC(ZSTD(1));

ALTER TABLE libp2p_rpc_meta_control_idontwant_local ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS meta_client_clock_drift Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the client added to its local clock for the event timestamps (corrected = local + offset), NULL when the client did not report it' CODEC(ZSTD(1));
ALTER TABLE libp2p_rpc_meta_control_idontwant ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS meta_client_clock_drift Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the client added to its local clock for the event timestamps (corrected = local + offset), NULL when the client did not report it' CODEC(ZSTD(1));

ALTER TABLE libp2p_rpc_meta_control_ihave_local ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS meta_client_clock_drift Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the client added to its local clock for the event timestamps (corrected = local + offset), NULL when the client did not report it' CODEC(ZSTD(1));
ALTER TABLE libp2p_rpc_meta_control_ihave ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS meta_client_clock_drift Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the client added to its local clock for the event timestamps (corrected = local + offset), NULL when the client did not report it' CODEC(ZSTD(1));

ALTER TABLE libp2p_rpc_meta_control_iwant_local ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS meta_client_clock_drift Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the client added to its local clock for the event timestamps (corrected = local + offset), NULL when the client did not report it' CODEC(ZSTD(1));
ALTER TABLE libp2p_rpc_meta_control_iwant ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS meta_client_clock_drift Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the client added to its local clock for the event timestamps (corrected = local + offset), NULL when the client did not report it' CODEC(ZSTD(1));

ALTER TABLE libp2p_rpc_meta_control_prune_local ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS meta_client_clock_drift Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the client added to its local clock for the event timestamps (corrected = local + offset), NULL when the client did not report it' CODEC(ZSTD(1));
ALTER TABLE libp2p_rpc_meta_control_prune ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS meta_client_clock_drift Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the client added to its local clock for the event timestamps (corrected = local + offset), NULL when the client did not report it' CODEC(ZSTD(1));

ALTER TABLE libp2p_rpc_meta_message_local ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS meta_client_clock_drift Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the client added to its local clock for the event timestamps (corrected = local + offset), NULL when the client did not report it' CODEC(ZSTD(1));
ALTER TABLE libp2p_rpc_meta_message ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS meta_client_clock_drift Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the client added to its local clock for the event timestamps (corrected = local + offset), NULL when the client did not report it' CODEC(ZSTD(1));

ALTER TABLE libp2p_rpc_meta_subscription_local ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS meta_client_clock_drift Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the client added to its local clock for the event timestamps (corrected = local + offset), NULL when the client did not report it' CODEC(ZSTD(1));
ALTER TABLE libp2p_rpc_meta_subscription ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS meta_client_clock_drift Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the client added to its local clock for the event timestamps (corrected = local + offset), NULL when the client did not report it' CODEC(ZSTD(1));

ALTER TABLE libp2p_send_rpc_local ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS meta_client_clock_drift Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the client added to its local clock for the event timestamps (corrected = local + offset), NULL when the client did not report it' CODEC(ZSTD(1));
ALTER TABLE libp2p_send_rpc ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS meta_client_clock_drift Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the client added to its local clock for the event timestamps (corrected = local + offset), NULL when the client did not report it' CODEC(ZSTD(1));

ALTER TABLE libp2p_synthetic_heartbeat_local ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS meta_client_clock_drift Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the client added to its local clock for the event timestamps (corrected = local + offset), NULL when the client did not report it' CODEC(ZSTD(1));
ALTER TABLE libp2p_synthetic_heartbeat ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS meta_client_clock_drift Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the client added to its local clock for the event timestamps (corrected = local + offset), NULL when the client did not report it' CODEC(ZSTD(1));

ALTER TABLE mempool_blob_transaction_announcement_local ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS meta_client_clock_drift Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the client added to its local clock for the event timestamps (corrected = local + offset), NULL when the client did not report it' CODEC(ZSTD(1));
ALTER TABLE mempool_blob_transaction_announcement ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS meta_client_clock_drift Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the client added to its local clock for the event timestamps (corrected = local + offset), NULL when the client did not report it' CODEC(ZSTD(1));

ALTER TABLE mempool_transaction_local ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS meta_client_clock_drift Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the client added to its local clock for the event timestamps (corrected = local + offset), NULL when the client did not report it' CODEC(ZSTD(1));
ALTER TABLE mempool_transaction ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS meta_client_clock_drift Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the client added to its local clock for the event timestamps (corrected = local + offset), NULL when the client did not report it' CODEC(ZSTD(1));

ALTER TABLE mempool_transaction_removed_local ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS meta_client_clock_drift Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the client added to its local clock for the event timestamps (corrected = local + offset), NULL when the client did not report it' CODEC(ZSTD(1));
ALTER TABLE mempool_transaction_removed ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS meta_client_clock_drift Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the client added to its local clock for the event timestamps (corrected = local + offset), NULL when the client did not report it' CODEC(ZSTD(1));

ALTER TABLE mev_relay_bid_trace_local ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS meta_client_clock_drift Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the client added to its local clock for the event timestamps (corrected = local + offset), NULL when the client did not report it' CODEC(ZSTD(1));
ALTER TABLE mev_relay_bid_trace ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS meta_client_clock_drift Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the client added to its local clock for the event timestamps (corrected = local + offset), NULL when the client did not report it' CODEC(ZSTD(1));

ALTER TABLE mev_relay_proposer_payload_delivered_local ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS meta_client_clock_drift Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the client added to its local clock for the event timestamps (corrected = local + offset), NULL when the client did not report it' CODEC(ZSTD(1));
ALTER TABLE mev_relay_proposer_payload_delivered ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS meta_client_clock_drift Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the client added to its local clock for the event timestamps (corrected = local + offset), NULL when the client did not report it' CODEC(ZSTD(1));

ALTER TABLE mev_relay_validator_registration_local ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS meta_client_clock_drift Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the client added to its local clock for the event timestamps (corrected = local + offset), NULL when the client did not report it' CODEC(ZSTD(1));
ALTER TABLE mev_relay_validator_registration ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS meta_client_clock_drift Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the client added to its local clock for the event timestamps (corrected = local + offset), NULL when the client did not report it' CODEC(ZSTD(1));

ALTER TABLE node_record_consensus_local ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS meta_client_clock_drift Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the client added to its local clock for the event timestamps (corrected = local + offset), NULL when the client did not report it' CODEC(ZSTD(1));
ALTER TABLE node_record_consensus ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS meta_client_clock_drift Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the client added to its local clock for the event timestamps (corrected = local + offset), NULL when the client did not report it' CODEC(ZSTD(1));

ALTER TABLE node_record_execution_local ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS meta_client_clock_drift Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the client added to its local clock for the event timestamps (corrected = local + offset), NULL when the client did not report it' CODEC(ZSTD(1));
ALTER TABLE node_record_execution ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS meta_client_clock_drift Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the client added to its local clock for the event timestamps (corrected = local + offset), NULL when the client did not report it' CODEC(ZSTD(1));

ALTER TABLE otel_pq_aggregate_processed_local ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS meta_client_clock_drift Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the client added to its local clock for the event timestamps (corrected = local + offset), NULL when the client did not report it' CODEC(ZSTD(1));
ALTER TABLE otel_pq_aggregate_processed ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS meta_client_clock_drift Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the client added to its local clock for the event timestamps (corrected = local + offset), NULL when the client did not report it' CODEC(ZSTD(1));

ALTER TABLE otel_pq_aggregate_published_local ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS meta_client_clock_drift Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the client added to its local clock for the event timestamps (corrected = local + offset), NULL when the client did not report it' CODEC(ZSTD(1));
ALTER TABLE otel_pq_aggregate_published ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS meta_client_clock_drift Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the client added to its local clock for the event timestamps (corrected = local + offset), NULL when the client did not report it' CODEC(ZSTD(1));

ALTER TABLE otel_pq_aggregate_received_local ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS meta_client_clock_drift Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the client added to its local clock for the event timestamps (corrected = local + offset), NULL when the client did not report it' CODEC(ZSTD(1));
ALTER TABLE otel_pq_aggregate_received ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS meta_client_clock_drift Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the client added to its local clock for the event timestamps (corrected = local + offset), NULL when the client did not report it' CODEC(ZSTD(1));

ALTER TABLE otel_pq_aggregate_traffic_local ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS meta_client_clock_drift Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the client added to its local clock for the event timestamps (corrected = local + offset), NULL when the client did not report it' CODEC(ZSTD(1));
ALTER TABLE otel_pq_aggregate_traffic ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS meta_client_clock_drift Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the client added to its local clock for the event timestamps (corrected = local + offset), NULL when the client did not report it' CODEC(ZSTD(1));

ALTER TABLE otel_pq_context_local ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS meta_client_clock_drift Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the client added to its local clock for the event timestamps (corrected = local + offset), NULL when the client did not report it' CODEC(ZSTD(1));
ALTER TABLE otel_pq_context ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS meta_client_clock_drift Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the client added to its local clock for the event timestamps (corrected = local + offset), NULL when the client did not report it' CODEC(ZSTD(1));

ALTER TABLE otel_pq_duty_completed_local ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS meta_client_clock_drift Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the client added to its local clock for the event timestamps (corrected = local + offset), NULL when the client did not report it' CODEC(ZSTD(1));
ALTER TABLE otel_pq_duty_completed ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS meta_client_clock_drift Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the client added to its local clock for the event timestamps (corrected = local + offset), NULL when the client did not report it' CODEC(ZSTD(1));

ALTER TABLE otel_pq_duty_scheduled_local ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS meta_client_clock_drift Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the client added to its local clock for the event timestamps (corrected = local + offset), NULL when the client did not report it' CODEC(ZSTD(1));
ALTER TABLE otel_pq_duty_scheduled ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS meta_client_clock_drift Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the client added to its local clock for the event timestamps (corrected = local + offset), NULL when the client did not report it' CODEC(ZSTD(1));

ALTER TABLE otel_pq_operation_admitted_local ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS meta_client_clock_drift Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the client added to its local clock for the event timestamps (corrected = local + offset), NULL when the client did not report it' CODEC(ZSTD(1));
ALTER TABLE otel_pq_operation_admitted ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS meta_client_clock_drift Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the client added to its local clock for the event timestamps (corrected = local + offset), NULL when the client did not report it' CODEC(ZSTD(1));

ALTER TABLE otel_pq_operation_completed_local ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS meta_client_clock_drift Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the client added to its local clock for the event timestamps (corrected = local + offset), NULL when the client did not report it' CODEC(ZSTD(1));
ALTER TABLE otel_pq_operation_completed ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS meta_client_clock_drift Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the client added to its local clock for the event timestamps (corrected = local + offset), NULL when the client did not report it' CODEC(ZSTD(1));

ALTER TABLE otel_pq_validation_batch_local ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS meta_client_clock_drift Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the client added to its local clock for the event timestamps (corrected = local + offset), NULL when the client did not report it' CODEC(ZSTD(1));
ALTER TABLE otel_pq_validation_batch ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS meta_client_clock_drift Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the client added to its local clock for the event timestamps (corrected = local + offset), NULL when the client did not report it' CODEC(ZSTD(1));
