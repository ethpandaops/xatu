mod enrichment;
mod libp2p_connected;
mod libp2p_disconnected;
mod libp2p_identify;
mod libp2p_peer;
mod libp2p_rpc_data_column_custody_probe;
mod libp2p_synthetic_heartbeat;

use crate::route::Route;

pub(crate) fn routes() -> Vec<Box<dyn Route>> {
    vec![
        libp2p_connected::route(),
        libp2p_disconnected::route(),
        libp2p_identify::route(),
        libp2p_peer::route(),
        libp2p_rpc_data_column_custody_probe::route(),
        libp2p_synthetic_heartbeat::route(),
    ]
}
