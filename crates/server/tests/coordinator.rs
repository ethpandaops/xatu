use std::sync::Arc;

use tonic::Request;
use xatu_proto::xatu::{
    CoordinateExecutionNodeRecordsRequest, CoordinatedNodeRecord, CreateNodeRecordsRequest,
    coordinator_server::Coordinator,
};
use xatu_server::{
    coordinator::{self, CoordinatorService},
    persistence::{self, ExecutionStatus, NodeRecord},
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

#[tokio::test]
#[ignore = "needs PostgreSQL with migrations/postgres applied at XATU_POSTGRES_TEST_DSN (default postgres://user:password@127.0.0.1:5432/xatu)"]
async fn coordinate_execution_releases_failing_records_and_hands_out_the_freshest() {
    let dsn = std::env::var("XATU_POSTGRES_TEST_DSN")
        .unwrap_or_else(|_| "postgres://user:password@127.0.0.1:5432/xatu".into());
    let (raw, conn) = tokio_postgres::connect(&dsn, tokio_postgres::NoTls)
        .await
        .unwrap();
    tokio::spawn(conn);
    let db = Arc::new(
        persistence::Client::new(&persistence::Config {
            enabled: true,
            connection_string: dsn,
            driver_name: "postgres".into(),
            ..persistence::Config::default()
        })
        .unwrap(),
    );
    let [connected, failing, new, fresh, stale] =
        ["connected", "failing", "new", "fresh", "stale"].map(|n| format!("enr:-coordinate-freshness-{n}"));
    let all = [&connected, &failing, &new, &fresh, &stale];
    for table in ["node_record_activity", "node_record_execution", "node_record"] {
        for enr in all {
            raw.execute(&format!("DELETE FROM {table} WHERE enr = $1"), &[enr])
                .await
                .unwrap();
        }
    }
    let records: Vec<NodeRecord> = all
        .iter()
        .map(|enr| NodeRecord {
            enr: (*enr).clone(),
            id: Some("v4".into()),
            ..NodeRecord::default()
        })
        .collect();
    db.insert_node_records(&records).await.unwrap();
    for enr in [&fresh, &stale] {
        db.insert_node_record_execution(&ExecutionStatus {
            enr: enr.clone(),
            network_id: "7703".into(),
            ..ExecutionStatus::default()
        })
        .await
        .unwrap();
    }
    raw.execute(
        "UPDATE node_record_execution SET create_time = now() - interval '3 days' WHERE enr = $1",
        &[&stale],
    )
    .await
    .unwrap();
    let service = CoordinatorService::new(coordinator::Config::default(), db, None).unwrap();
    let reported = |enr: &String, connected: bool, connection_attempts: u32| CoordinatedNodeRecord {
        node_record: enr.clone(),
        connected,
        connection_attempts,
    };

    let res = service
        .coordinate_execution_node_records(Request::new(CoordinateExecutionNodeRecordsRequest {
            node_records: vec![
                reported(&connected, true, 50),
                reported(&failing, false, 3),
                reported(&new, false, 1),
            ],
            limit: 3,
            network_ids: vec![7703],
            client_id: "coordinate-freshness".into(),
            ..CoordinateExecutionNodeRecordsRequest::default()
        }))
        .await
        .unwrap();

    assert_eq!(res.into_inner().node_records, vec![connected, new, fresh]);
}
