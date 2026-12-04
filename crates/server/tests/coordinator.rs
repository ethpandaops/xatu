use std::sync::Arc;

use tonic::Request;
use xatu_proto::xatu::{
    CannonLocation, CannonLocationEthV2BeaconBlockVoluntaryExit, CannonType,
    CoordinateConsensusNodeRecordsRequest, CoordinatedNodeRecord, CreateNodeRecordsRequest,
    RelayMonitorLocation, RelayMonitorLocationBidTrace, RelayMonitorType, UpsertCannonLocationRequest,
    UpsertRelayMonitorLocationRequest, cannon_location, coordinator_server::Coordinator,
    relay_monitor_location,
};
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

fn unreachable_db() -> anyhow::Result<Arc<persistence::Client>> {
    Ok(Arc::new(persistence::Client::new(&persistence::Config {
        enabled: true,
        connection_string: "postgres://user:password@127.0.0.1:1/xatu".into(),
        driver_name: "postgres".into(),
        ..persistence::Config::default()
    })?))
}

#[tokio::test]
async fn create_node_records_skips_an_invalid_record_and_accepts_the_rest() {
    let service =
        CoordinatorService::new(coordinator::Config::default(), unreachable_db().unwrap(), None).unwrap();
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
async fn coordinate_fetches_no_more_records_when_the_client_already_has_more_than_its_limit() {
    let service =
        CoordinatorService::new(coordinator::Config::default(), unreachable_db().unwrap(), None).unwrap();
    let node_records = (0..6)
        .map(|i| CoordinatedNodeRecord {
            node_record: format!("enr:{i}"),
            connected: true,
            connection_attempts: 0,
        })
        .collect();

    let res = service
        .coordinate_consensus_node_records(Request::new(CoordinateConsensusNodeRecordsRequest {
            client_id: "client".into(),
            node_records,
            limit: 5,
            ..Default::default()
        }))
        .await;

    let Err(status) = res else {
        unreachable!("the database is unreachable");
    };
    assert!(
        status
            .message()
            .starts_with("failed to upsert node record activities to db"),
        "{status:?}"
    );
}

#[tokio::test]
async fn upsert_cannon_location_rejects_data_that_does_not_match_its_type() {
    let service =
        CoordinatorService::new(coordinator::Config::default(), unreachable_db().unwrap(), None).unwrap();
    let mismatched = CannonLocation {
        network_id: "1".into(),
        r#type: CannonType::BeaconApiEthV1BeaconBlobSidecar as i32,
        data: Some(cannon_location::Data::EthV2BeaconBlockVoluntaryExit(
            CannonLocationEthV2BeaconBlockVoluntaryExit::default(),
        )),
    };
    let missing = CannonLocation {
        data: None,
        ..mismatched.clone()
    };

    for location in [mismatched, missing] {
        let res = service
            .upsert_cannon_location(Request::new(UpsertCannonLocationRequest {
                location: Some(location),
            }))
            .await;
        let Err(status) = res else {
            unreachable!("the location has no data for its type");
        };
        assert_eq!(status.code(), tonic::Code::InvalidArgument, "{status:?}");
    }
}

#[tokio::test]
async fn upsert_relay_monitor_location_rejects_data_that_does_not_match_its_type() {
    let service =
        CoordinatorService::new(coordinator::Config::default(), unreachable_db().unwrap(), None).unwrap();
    let mismatched = RelayMonitorLocation {
        meta_network_name: "mainnet".into(),
        meta_client_name: "client".into(),
        relay_name: "relay".into(),
        r#type: RelayMonitorType::RelayMonitorPayloadDelivered as i32,
        data: Some(relay_monitor_location::Data::BidTrace(
            RelayMonitorLocationBidTrace::default(),
        )),
    };
    let missing = RelayMonitorLocation {
        data: None,
        ..mismatched.clone()
    };

    for location in [mismatched, missing] {
        let res = service
            .upsert_relay_monitor_location(Request::new(UpsertRelayMonitorLocationRequest {
                location: Some(location),
            }))
            .await;
        let Err(status) = res else {
            unreachable!("the location has no data for its type");
        };
        assert_eq!(status.code(), tonic::Code::InvalidArgument, "{status:?}");
    }
}
