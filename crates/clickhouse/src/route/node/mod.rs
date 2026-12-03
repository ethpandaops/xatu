mod enrichment;
mod node_record_consensus;
mod node_record_execution;

use crate::route::Route;

pub(crate) fn routes() -> Vec<Box<dyn Route>> {
    vec![node_record_consensus::route(), node_record_execution::route()]
}
