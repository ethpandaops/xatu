use crate::route::{Route, beacon, canonical, execution, generated, libp2p, node};

/// All registered routes in table-name order.
pub fn all() -> Vec<Box<dyn Route>> {
    let mut routes = generated::routes();
    routes.extend(beacon::routes());
    routes.extend(canonical::routes());
    routes.extend(execution::routes());
    routes.extend(libp2p::routes());
    routes.extend(node::routes());
    routes.sort_by_key(|r| r.table_name());
    routes
}
