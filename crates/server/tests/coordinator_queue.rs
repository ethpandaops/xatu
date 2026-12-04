use std::sync::Arc;

use tonic::{Code, Request};
use xatu_proto::xatu::{CreateNodeRecordsRequest, coordinator_server::Coordinator};
use xatu_server::{
    coordinator::{self, CoordinatorService, NodeRecordConfig},
    persistence,
};

const VALID_ENR: &str = "enr:-Iq4QCxbKw-XHdkvUcbd5-bJ8vEtyJr5jD3sg3XCwnkWXWwOEcuWWTrev8TnIcSsatTVd2LseQy1wH8u97vPGlxismiGAZerck1AgmlkgnY0gmlwhKdHDm2Jc2VjcDI1NmsxoQJJ3h8aUO3GJHv-bdvHtsQZ2OEisutelYfGjXO4lSg8BYN1ZHCCIzI";
const VALID_ENODE: &str = "enode://f7ffb507330f49100835d0bf09fa1a1361fc4b372c3ccc36000eaf6e91040475a7219f216fb2bb821468d8553e09a955a68a3aab84c41238d422c8e88558636b@1.2.3.4:30303";

#[tokio::test]
async fn create_node_records_fails_when_the_queue_is_full() {
    let db = persistence::Client::new(&persistence::Config {
        enabled: true,
        connection_string: "postgres://user:password@127.0.0.1:1/xatu".into(),
        driver_name: "postgres".into(),
        ..persistence::Config::default()
    })
    .unwrap();
    let config = coordinator::Config {
        node_record: NodeRecordConfig {
            max_queue_size: 1,
            max_export_batch_size: 1,
            ..NodeRecordConfig::default()
        },
        ..coordinator::Config::default()
    };
    let service = CoordinatorService::new(config, Arc::new(db), None).unwrap();

    let res = service
        .create_node_records(Request::new(CreateNodeRecordsRequest {
            node_records: vec![VALID_ENR.into(), VALID_ENODE.into()],
        }))
        .await;

    let Err(status) = res else {
        unreachable!("the second record does not fit in the queue");
    };
    assert_eq!(status.code(), Code::Unavailable, "{status:?}");
}
