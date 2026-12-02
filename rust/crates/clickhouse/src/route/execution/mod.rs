mod mempool_transaction;

use crate::route::Route;

pub(crate) fn routes() -> Vec<Box<dyn Route>> {
    vec![mempool_transaction::route()]
}
