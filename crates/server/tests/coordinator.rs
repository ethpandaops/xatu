use std::sync::Arc;

use tonic::Request;
use xatu_proto::xatu::{CreateNodeRecordsRequest, coordinator_server::Coordinator};
use xatu_server::{
    coordinator::{self, CoordinatorService},
    persistence,
};

const VALID_ENR: &str = "enr:-Iq4QCxbKw-XHdkvUcbd5-bJ8vEtyJr5jD3sg3XCwnkWXWwOEcuWWTrev8TnIcSsatTVd2LseQy1wH8u97vPGlxismiGAZerck1AgmlkgnY0gmlwhKdHDm2Jc2VjcDI1NmsxoQJJ3h8aUO3GJHv-bdvHtsQZ2OEisutelYfGjXO4lSg8BYN1ZHCCIzI";
const VALID_ENODE: &str = "enode://f7ffb507330f49100835d0bf09fa1a1361fc4b372c3ccc36000eaf6e91040475a7219f216fb2bb821468d8553e09a955a68a3aab84c41238d422c8e88558636b@1.2.3.4:30303";
const OFF_CURVE_ENODE: &str = "enode://f7ffb507330f49100835d0bf09fa1a1361fc4b372c3ccc36000eaf6e91040475a7219f216fb2bb821468d8553e09a955a68a3aab84c41238d422c8e88558636c@1.2.3.5:30303";

fn metric(name: &str) -> f64 {
    xatu_common::metrics::gather_text()
        .lines()
        .find_map(|l| l.strip_prefix(name)?.trim().parse().ok())
        .unwrap_or(0.0)
}

#[tokio::test]
async fn create_node_records_skips_an_invalid_record_and_accepts_the_rest() {
    let db = persistence::Client::new(&persistence::Config {
        enabled: true,
        connection_string: "postgres://user:password@127.0.0.1:1/xatu".into(),
        driver_name: "postgres".into(),
        ..persistence::Config::default()
    })
    .unwrap();
    let service = CoordinatorService::new(coordinator::Config::default(), Arc::new(db), None).unwrap();
    let received = r#"xatu_server_coordinator_node_records_received_total{sentry_id="unknown"}"#;
    let invalid = r#"xatu_server_coordinator_node_records_invalid_total{sentry_id="unknown"}"#;

    let res = service
        .create_node_records(Request::new(CreateNodeRecordsRequest {
            node_records: vec![VALID_ENR.into(), OFF_CURVE_ENODE.into(), VALID_ENODE.into()],
        }))
        .await;

    assert!(res.is_ok(), "{res:?}");
    assert_eq!((metric(received), metric(invalid)), (3.0, 1.0));
}
