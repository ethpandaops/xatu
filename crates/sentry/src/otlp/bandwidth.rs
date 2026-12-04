pub(super) const STREAM_IO_METRIC: &str = "eth.cl.p2p.stream.io";
pub(super) const RPC_IO_METRIC: &str = "eth.cl.p2p.rpc.io";
pub(super) const DIRECTION_ATTRIBUTE: &str = "network.io.direction";
pub(super) const RPC_METHOD_ATTRIBUTE: &str = "eth.cl.p2p.rpc.method";

// https://github.com/ethDreamer/pq-measurement-spec/blob/d1dad191fcf5c50bc1eddf3e9942eafc94163f1f/registry/bandwidth_metrics.yaml
pub(super) const RPC_METHODS: &[&str] = &[
    "status",
    "goodbye",
    "ping",
    "metadata",
    "beacon_blocks_by_range",
    "beacon_blocks_by_root",
    "beacon_blocks_by_head",
    "blob_sidecars_by_range",
    "blob_sidecars_by_root",
    "data_column_sidecars_by_range",
    "data_column_sidecars_by_root",
    "execution_payload_envelopes_by_range",
    "execution_payload_envelopes_by_root",
    "light_client_bootstrap",
    "light_client_optimistic_update",
    "light_client_finality_update",
    "light_client_updates_by_range",
];
