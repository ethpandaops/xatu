use crate::route::{Route, beacon, canonical, execution, generated, libp2p};

/// All registered routes in table-name order.
pub fn all() -> Vec<Box<dyn Route>> {
    let mut routes = generated::routes();
    routes.extend([
        beacon::beacon_api_eth_v1_debug_fork_choice_summary::route(),
        beacon::beacon_api_eth_v2_beacon_block::route(),
        beacon::beacon_api_eth_v3_validator_block::route(),
        canonical::canonical_beacon_block::route(),
        execution::mempool_transaction::route(),
        libp2p::libp2p_gossipsub_message_payload::route(),
        libp2p::libp2p_peer::route(),
    ]);
    routes.sort_by_key(|r| r.table_name());
    routes
}
