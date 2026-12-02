mod beacon_api_eth_v2_beacon_block;
mod beacon_api_eth_v3_validator_block;

use crate::route::Route;

pub(crate) fn routes() -> Vec<Box<dyn Route>> {
    vec![
        beacon_api_eth_v2_beacon_block::route(),
        beacon_api_eth_v3_validator_block::route(),
    ]
}
