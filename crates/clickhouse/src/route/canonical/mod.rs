mod canonical_beacon_block;
mod canonical_beacon_sync_committee;

use crate::route::Route;

pub(crate) fn routes() -> Vec<Box<dyn Route>> {
    vec![
        canonical_beacon_block::route(),
        canonical_beacon_sync_committee::route(),
    ]
}
