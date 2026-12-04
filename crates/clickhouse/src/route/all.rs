use crate::route::{Route, beacon, canonical, execution, generated, libp2p, node};

/// All registered routes in table-name order.
pub fn all() -> Vec<Box<dyn Route>> {
    let mut routes = generated::routes();
    routes.extend([
        beacon::beacon_api_eth_v2_beacon_block::route(),
        beacon::beacon_api_eth_v3_validator_block::route(),
        canonical::canonical_beacon_block::route(),
        canonical::canonical_beacon_sync_committee::route(),
        execution::mempool_transaction::route(),
        libp2p::libp2p_connected::route(),
        libp2p::libp2p_disconnected::route(),
        libp2p::libp2p_identify::route(),
        libp2p::libp2p_peer::route(),
        libp2p::libp2p_rpc_data_column_custody_probe::route(),
        libp2p::libp2p_synthetic_heartbeat::route(),
        node::node_record_consensus::route(),
        node::node_record_execution::route(),
    ]);
    routes.sort_by_key(|r| r.table_name());
    routes
}
