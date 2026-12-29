use std::sync::Arc;

use tonic::Request;
use xatu_common::output::{self, Event, Sink};
use xatu_proto::xatu::{
    BackfillingCheckpointMarker, CannonLocation, CannonLocationEthV2BeaconBlock, CannonType,
    CoordinateConsensusNodeRecordsRequest, CoordinateExecutionNodeRecordsRequest, CoordinatedNodeRecord,
    CreateExecutionNodeRecordStatusRequest, CreateNodeRecordsRequest, ExecutionNodeStatus,
    GetCannonLocationRequest, GetRelayMonitorLocationRequest, ListStalledConsensusNodeRecordsRequest,
    RelayMonitorLocation, RelayMonitorLocationPayloadDelivered, RelayMonitorSlotMarker, RelayMonitorType,
    UpsertCannonLocationRequest, UpsertRelayMonitorLocationRequest, cannon_location,
    coordinator_client::CoordinatorClient, coordinator_server::Coordinator, relay_monitor_location,
};
use xatu_server::{
    coordinator::{self, CoordinatorService, NodeRecordConfig},
    persistence::{self, ExecutionStatus, NodeRecord},
};

struct Database {
    admin: tokio_postgres::Client,
    connection_string: String,
    url: String,
    schema: String,
}

impl Database {
    async fn new() -> anyhow::Result<Self> {
        let url = std::env::var("XATU_POSTGRES_TEST_URL")
            .unwrap_or_else(|_| "postgres://user:password@127.0.0.1:5432/xatu?sslmode=disable".into());
        let schema = format!("xatu_test_{}", rand::random::<u32>());
        let (admin, connection) = tokio_postgres::connect(&url, tokio_postgres::NoTls).await?;
        tokio::spawn(connection);
        let mut migrations =
            std::fs::read_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/../../migrations/postgres"))?
                .map(|e| e.map(|e| e.path()))
                .collect::<std::io::Result<Vec<_>>>()?;
        migrations.retain(|p| p.to_string_lossy().ends_with(".up.sql"));
        migrations.sort();
        admin
            .batch_execute(&format!("CREATE SCHEMA {schema}; SET search_path TO {schema}"))
            .await?;
        for m in migrations {
            admin.batch_execute(&std::fs::read_to_string(m)?).await?;
        }
        let sep = if url.contains('?') { '&' } else { '?' };
        Ok(Self {
            admin,
            connection_string: format!("{url}{sep}options=-csearch_path%3D{schema}%20-clock_timeout%3D10s"),
            url,
            schema,
        })
    }

    async fn connect(&self) -> anyhow::Result<tokio_postgres::Client> {
        let (client, connection) = tokio_postgres::connect(&self.url, tokio_postgres::NoTls).await?;
        tokio::spawn(connection);
        client
            .batch_execute(&format!("SET search_path TO {}", self.schema))
            .await?;
        Ok(client)
    }

    fn client(&self) -> anyhow::Result<Arc<persistence::Client>> {
        Ok(Arc::new(persistence::Client::new(&persistence::Config {
            enabled: true,
            connection_string: self.connection_string.clone(),
            driver_name: "postgres".into(),
            ..persistence::Config::default()
        })?))
    }
}

#[tokio::test]
#[ignore = "needs PostgreSQL at XATU_POSTGRES_TEST_URL (default postgres://user:password@127.0.0.1:5432/xatu?sslmode=disable)"]
async fn cannon_locations_round_trip_as_proto_json() {
    let db = Database::new().await.unwrap();
    let service =
        CoordinatorService::new(coordinator::Config::default(), db.client().unwrap(), None).unwrap();
    let location = CannonLocation {
        network_id: "1".into(),
        r#type: CannonType::BeaconApiEthV2BeaconBlock as i32,
        data: Some(cannon_location::Data::EthV2BeaconBlock(
            CannonLocationEthV2BeaconBlock {
                backfilling_checkpoint_marker: Some(BackfillingCheckpointMarker {
                    finalized_epoch: 10,
                    backfill_epoch: -1,
                }),
            },
        )),
    };

    service
        .upsert_cannon_location(Request::new(UpsertCannonLocationRequest {
            location: Some(location.clone()),
        }))
        .await
        .unwrap();
    let stored = db
        .admin
        .query_one(
            "SELECT type, value FROM cannon_location WHERE network_id = '1'",
            &[],
        )
        .await
        .unwrap();
    let got = service
        .get_cannon_location(Request::new(GetCannonLocationRequest {
            network_id: "1".into(),
            r#type: location.r#type,
        }))
        .await
        .unwrap();

    assert_eq!(stored.get::<_, String>(0), "BEACON_API_ETH_V2_BEACON_BLOCK");
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(stored.get(1)).unwrap(),
        serde_json::json!({"backfillingCheckpointMarker": {"finalizedEpoch": "10", "backfillEpoch": "-1"}})
    );
    let got = got.into_inner();
    assert_eq!(got.location, Some(location));
    let written: std::time::SystemTime = got.update_time.unwrap().try_into().unwrap();
    assert!(written.elapsed().unwrap() < std::time::Duration::from_secs(60));
}

#[tokio::test]
#[ignore = "needs PostgreSQL at XATU_POSTGRES_TEST_URL (default postgres://user:password@127.0.0.1:5432/xatu?sslmode=disable)"]
async fn stalled_node_record_checkouts_skip_records_another_checkout_holds() {
    let db = Database::new().await.unwrap();
    db.admin
        .batch_execute("INSERT INTO node_record (enr, id, eth2) VALUES ('a', 'v4', '\\x01'), ('b', 'v4', '\\x01'), ('c', 'v4', '\\x01')")
        .await
        .unwrap();
    let service =
        CoordinatorService::new(coordinator::Config::default(), db.client().unwrap(), None).unwrap();
    let checkout = async || {
        let mut records = service
            .list_stalled_consensus_node_records(Request::new(ListStalledConsensusNodeRecordsRequest {
                page_size: 10,
            }))
            .await
            .unwrap()
            .into_inner()
            .node_records;
        records.sort();
        records
    };

    let mut holder = db.connect().await.unwrap();
    let held = holder.transaction().await.unwrap();
    held.execute("SELECT enr FROM node_record WHERE enr = 'a' FOR UPDATE", &[])
        .await
        .unwrap();
    let while_held = checkout().await;
    held.commit().await.unwrap();
    let after = checkout().await;

    assert_eq!(while_held, ["b", "c"]);
    assert_eq!(after, ["a"]);
}

#[tokio::test]
#[ignore = "needs PostgreSQL at XATU_POSTGRES_TEST_URL (default postgres://user:password@127.0.0.1:5432/xatu?sslmode=disable)"]
async fn relay_monitor_locations_round_trip_as_proto_json() {
    let db = Database::new().await.unwrap();
    let service =
        CoordinatorService::new(coordinator::Config::default(), db.client().unwrap(), None).unwrap();
    let location = RelayMonitorLocation {
        meta_network_name: "mainnet".into(),
        meta_client_name: "client".into(),
        relay_name: "relay".into(),
        r#type: RelayMonitorType::RelayMonitorPayloadDelivered as i32,
        data: Some(relay_monitor_location::Data::PayloadDelivered(
            RelayMonitorLocationPayloadDelivered {
                slot_marker: Some(RelayMonitorSlotMarker { current_slot: 7 }),
            },
        )),
    };

    service
        .upsert_relay_monitor_location(Request::new(UpsertRelayMonitorLocationRequest {
            location: Some(location.clone()),
        }))
        .await
        .unwrap();
    let stored = db
        .admin
        .query_one("SELECT type, value FROM relay_monitor_location", &[])
        .await
        .unwrap();
    let got = service
        .get_relay_monitor_location(Request::new(GetRelayMonitorLocationRequest {
            meta_network_name: "mainnet".into(),
            meta_client_name: "client".into(),
            relay_name: "relay".into(),
            r#type: location.r#type,
        }))
        .await
        .unwrap();

    assert_eq!(stored.get::<_, String>(0), "RELAY_MONITOR_PAYLOAD_DELIVERED");
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(stored.get(1)).unwrap(),
        serde_json::json!({"slotMarker": {"currentSlot": "7"}})
    );
    assert_eq!(got.into_inner().location, Some(location));
}

fn coordinated(enrs: impl IntoIterator<Item = (String, bool)>) -> CoordinateConsensusNodeRecordsRequest {
    CoordinateConsensusNodeRecordsRequest {
        client_id: "client".into(),
        node_records: enrs
            .into_iter()
            .map(|(node_record, connected)| CoordinatedNodeRecord {
                node_record,
                connected,
                connection_attempts: 0,
            })
            .collect(),
        limit: 1,
        ..Default::default()
    }
}

#[tokio::test]
#[ignore = "needs PostgreSQL at XATU_POSTGRES_TEST_URL (default postgres://user:password@127.0.0.1:5432/xatu?sslmode=disable)"]
async fn coordinate_keeps_the_last_activity_of_a_repeated_record() {
    let db = Database::new().await.unwrap();
    db.admin
        .batch_execute("INSERT INTO node_record (enr, id) VALUES ('a', 'v4')")
        .await
        .unwrap();
    let service =
        CoordinatorService::new(coordinator::Config::default(), db.client().unwrap(), None).unwrap();

    service
        .coordinate_consensus_node_records(Request::new(coordinated([
            ("a".to_string(), false),
            ("a".to_string(), true),
        ])))
        .await
        .unwrap();
    let connected: bool = db
        .admin
        .query_one("SELECT connected FROM node_record_activity WHERE enr = 'a'", &[])
        .await
        .unwrap()
        .get(0);

    assert!(connected);
}

#[tokio::test]
#[ignore = "needs PostgreSQL at XATU_POSTGRES_TEST_URL (default postgres://user:password@127.0.0.1:5432/xatu?sslmode=disable)"]
async fn coordinate_records_activity_for_more_records_than_one_statement_can_bind() {
    let db = Database::new().await.unwrap();
    db.admin
        .batch_execute(
            "INSERT INTO node_record (enr, id) SELECT 'enr:' || g, 'v4' FROM generate_series(1, 14000) g",
        )
        .await
        .unwrap();
    let service =
        CoordinatorService::new(coordinator::Config::default(), db.client().unwrap(), None).unwrap();

    service
        .coordinate_consensus_node_records(Request::new(coordinated(
            (1..=14000).map(|i| (format!("enr:{i}"), true)),
        )))
        .await
        .unwrap();
    let activities: i64 = db
        .admin
        .query_one("SELECT count(*) FROM node_record_activity", &[])
        .await
        .unwrap()
        .get(0);

    assert_eq!(activities, 14000);
}

fn signed_enr(i: u32) -> anyhow::Result<String> {
    let mut secret = [1_u8; 32];
    secret[28..].copy_from_slice(&i.to_be_bytes());
    let key = enr::k256::ecdsa::SigningKey::from_slice(&secret)?;
    let record = enr::Enr::builder()
        .ip4(std::net::Ipv4Addr::new(10, 0, 0, 1))
        .udp4(30303)
        .build(&key)?;
    Ok(record.to_base64())
}

#[tokio::test]
#[ignore = "needs PostgreSQL at XATU_POSTGRES_TEST_URL (default postgres://user:password@127.0.0.1:5432/xatu?sslmode=disable)"]
async fn node_record_batches_larger_than_one_statement_can_bind_are_stored() {
    let db = Database::new().await.unwrap();
    let config = coordinator::Config {
        node_record: NodeRecordConfig {
            max_queue_size: 3000,
            max_export_batch_size: 3000,
            ..NodeRecordConfig::default()
        },
        ..coordinator::Config::default()
    };
    let service = CoordinatorService::new(config, db.client().unwrap(), None).unwrap();
    let node_records = (1..=3000).map(signed_enr).collect::<anyhow::Result<_>>().unwrap();

    service.start().await;
    service
        .create_node_records(Request::new(CreateNodeRecordsRequest { node_records }))
        .await
        .unwrap();
    service.stop().await;
    let stored: i64 = db
        .admin
        .query_one("SELECT count(*) FROM node_record", &[])
        .await
        .unwrap()
        .get(0);

    assert_eq!(stored, 3000);
}

struct StopFailingSink;

#[async_trait::async_trait]
impl Sink for StopFailingSink {
    async fn start(&self) -> anyhow::Result<()> {
        Ok(())
    }

    async fn stop(&self) -> anyhow::Result<()> {
        anyhow::bail!("flush failed")
    }

    fn sink_type(&self) -> &'static str {
        "stop-failing"
    }

    fn name(&self) -> &'static str {
        "stop-failing"
    }

    async fn handle_new_decorated_events(&self, _events: Vec<Event>) -> anyhow::Result<()> {
        Ok(())
    }
}

#[tokio::test]
#[ignore = "needs PostgreSQL at XATU_POSTGRES_TEST_URL (default postgres://user:password@127.0.0.1:5432/xatu?sslmode=disable)"]
async fn shutdown_stores_queued_node_records_when_a_sink_fails_to_stop() {
    let db = Database::new().await.unwrap();
    output::register_sink("stop-failing", |_, _| Ok(Arc::new(StopFailingSink)));
    let port = std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let config = serde_yaml::from_str(&format!(
        "addr: 127.0.0.1:{port}\nntpServer: 127.0.0.1:1\n\
         persistence:\n  enabled: true\n  driverName: postgres\n  connectionString: '{}'\n\
         services:\n  eventIngester:\n    outputs:\n      - name: stop-failing\n        type: stop-failing\n\
         \x20 coordinator:\n    enabled: true\n    nodeRecord:\n      batchTimeout: 1h\n",
        db.connection_string
    ))
    .unwrap();
    let shutdown = tokio_util::sync::CancellationToken::new();
    let (ready_tx, ready) = tokio::sync::oneshot::channel();
    let server = tokio::spawn(xatu_server::service("test", config, shutdown.clone(), ready_tx).unwrap());
    ready.await.unwrap();
    let mut client = CoordinatorClient::connect(format!("http://127.0.0.1:{port}"))
        .await
        .unwrap();
    client
        .create_node_records(CreateNodeRecordsRequest {
            node_records: vec![signed_enr(1).unwrap()],
        })
        .await
        .unwrap();

    shutdown.cancel();
    let err = server.await.unwrap().unwrap_err();
    let stored: i64 = db
        .admin
        .query_one("SELECT count(*) FROM node_record", &[])
        .await
        .unwrap()
        .get(0);

    assert_eq!(
        err.to_string(),
        "failed to stop pipeline: failed to stop sink stop-failing: flush failed"
    );
    assert_eq!(stored, 1);
}

#[tokio::test]
async fn connections_negotiate_tls_when_the_connection_string_requires_it() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        let (mut conn, _) = listener.accept().await?;
        let mut ssl_request = [0_u8; 8];
        conn.read_exact(&mut ssl_request).await?;
        conn.write_all(b"S").await?;
        let mut record_type = [0_u8; 1];
        let read = conn.read(&mut record_type).await?;
        std::io::Result::Ok((ssl_request, record_type[..read].to_vec()))
    });
    let client = persistence::Client::new(&persistence::Config {
        enabled: true,
        connection_string: format!("postgres://user:password@{addr}/xatu?sslmode=require&connect_timeout=5"),
        driver_name: "postgres".into(),
        ..persistence::Config::default()
    })
    .unwrap();

    let query = client.get_cannon_location("1", "BEACON_API_ETH_V2_BEACON_BLOCK");
    let (_, received) = tokio::join!(query, server);
    let (ssl_request, first_record) = received.unwrap().unwrap();

    assert_eq!(ssl_request, [0, 0, 0, 8, 0x04, 0xd2, 0x16, 0x2f]);
    assert_eq!(first_record, [0x16], "the client must start a TLS handshake");
}

#[tokio::test]
#[ignore = "needs PostgreSQL at XATU_POSTGRES_TEST_URL (default postgres://user:password@127.0.0.1:5432/xatu?sslmode=disable)"]
async fn coordinate_execution_releases_failing_records_and_hands_out_the_freshest() {
    let db = Database::new().await.unwrap();
    let raw = db.connect().await.unwrap();
    let client = db.client().unwrap();
    let [connected, failing, new, fresh, stale] =
        ["connected", "failing", "new", "fresh", "stale"].map(|n| format!("enr:-coordinate-freshness-{n}"));
    let all = [&connected, &failing, &new, &fresh, &stale];
    let records: Vec<NodeRecord> = all
        .iter()
        .map(|enr| NodeRecord {
            enr: (*enr).clone(),
            id: Some("v4".into()),
            ..NodeRecord::default()
        })
        .collect();
    client.insert_node_records(&records).await.unwrap();
    for enr in [&fresh, &stale] {
        client
            .insert_node_record_execution(&ExecutionStatus {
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
    let service = CoordinatorService::new(coordinator::Config::default(), client, None).unwrap();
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

#[tokio::test]
#[ignore = "needs PostgreSQL at XATU_POSTGRES_TEST_URL (default postgres://user:password@127.0.0.1:5432/xatu?sslmode=disable)"]
async fn coordinate_execution_hands_out_records_to_a_client_whose_seed_peer_is_not_stored() {
    let db = Database::new().await.unwrap();
    let client = db.client().unwrap();
    let [held, available] = ["held", "available"].map(|n| format!("enr:-coordinate-seed-{n}"));
    let records: Vec<NodeRecord> = [&held, &available]
        .iter()
        .map(|enr| NodeRecord {
            enr: (*enr).clone(),
            id: Some("v4".into()),
            ..NodeRecord::default()
        })
        .collect();
    client.insert_node_records(&records).await.unwrap();
    client
        .insert_node_record_execution(&ExecutionStatus {
            enr: available.clone(),
            network_id: "7703".into(),
            ..ExecutionStatus::default()
        })
        .await
        .unwrap();
    let service = CoordinatorService::new(coordinator::Config::default(), client, None).unwrap();
    let reported = |enr: &str| CoordinatedNodeRecord {
        node_record: enr.into(),
        connected: true,
        connection_attempts: 1,
    };

    let res = service
        .coordinate_execution_node_records(Request::new(CoordinateExecutionNodeRecordsRequest {
            node_records: vec![reported("enode://seed@192.0.2.1:30303"), reported(&held)],
            limit: 3,
            network_ids: vec![7703],
            client_id: "coordinate-seed".into(),
            ..CoordinateExecutionNodeRecordsRequest::default()
        }))
        .await
        .unwrap();
    let active: Vec<String> = db
        .admin
        .query("SELECT enr FROM node_record_activity ORDER BY enr", &[])
        .await
        .unwrap()
        .iter()
        .map(|row| row.get(0))
        .collect();

    assert!(res.into_inner().node_records.contains(&available));
    assert_eq!(active, [available, held]);
}

#[tokio::test]
#[ignore = "needs PostgreSQL at XATU_POSTGRES_TEST_URL (default postgres://user:password@127.0.0.1:5432/xatu?sslmode=disable)"]
async fn an_execution_status_is_stored_only_for_a_known_record() {
    let db = Database::new().await.unwrap();
    let client = db.client().unwrap();
    let known = "enr:-status-known".to_string();
    client
        .insert_node_records(&[NodeRecord {
            enr: known.clone(),
            id: Some("v4".into()),
            ..NodeRecord::default()
        }])
        .await
        .unwrap();
    let service = CoordinatorService::new(coordinator::Config::default(), client, None).unwrap();

    for enr in [&known, "enode://seed@192.0.2.1:30303"] {
        service
            .create_execution_node_record_status(Request::new(CreateExecutionNodeRecordStatusRequest {
                status: Some(ExecutionNodeStatus {
                    node_record: enr.into(),
                    network_id: 7703,
                    ..ExecutionNodeStatus::default()
                }),
            }))
            .await
            .unwrap();
    }

    let stored = db
        .admin
        .query("SELECT enr, network_id FROM node_record_execution", &[])
        .await
        .unwrap();
    let stored: Vec<(String, String)> = stored.iter().map(|r| (r.get(0), r.get(1))).collect();
    assert_eq!(stored, [(known, "7703".to_string())]);
}

#[tokio::test]
#[ignore = "needs PostgreSQL at XATU_POSTGRES_TEST_URL (default postgres://user:password@127.0.0.1:5432/xatu?sslmode=disable)"]
async fn coordinate_execution_withholds_a_released_record_from_its_client_for_a_cooldown() {
    let db = Database::new().await.unwrap();
    let raw = db.connect().await.unwrap();
    let client = db.client().unwrap();
    let [released, fresh, held, expired, stale] =
        ["released", "fresh", "held", "expired", "stale"].map(|n| format!("enr:-coordinate-cooldown-{n}"));
    let records: Vec<NodeRecord> = [&released, &fresh, &held, &expired, &stale]
        .iter()
        .map(|enr| NodeRecord {
            enr: (*enr).clone(),
            id: Some("v4".into()),
            ..NodeRecord::default()
        })
        .collect();
    client.insert_node_records(&records).await.unwrap();
    for (enr, age) in [
        (&released, "0 minutes"),
        (&fresh, "1 minute"),
        (&held, "1 hour"),
        (&expired, "2 hours"),
        (&stale, "3 days"),
    ] {
        client
            .insert_node_record_execution(&ExecutionStatus {
                enr: enr.clone(),
                network_id: "7703".into(),
                ..ExecutionStatus::default()
            })
            .await
            .unwrap();
        raw.execute(
            "UPDATE node_record_execution SET create_time = now() - $2::text::interval WHERE enr = $1",
            &[enr, &age],
        )
        .await
        .unwrap();
    }
    let service = CoordinatorService::new(coordinator::Config::default(), client, None).unwrap();
    let reported = |enr: &String, connected: bool, connection_attempts: u32| CoordinatedNodeRecord {
        node_record: enr.clone(),
        connected,
        connection_attempts,
    };
    let coordinate = |client_id: &str, node_records: Vec<CoordinatedNodeRecord>, limit: u32| {
        service.coordinate_execution_node_records(Request::new(CoordinateExecutionNodeRecordsRequest {
            node_records,
            limit,
            network_ids: vec![7703],
            client_id: client_id.into(),
            ..CoordinateExecutionNodeRecordsRequest::default()
        }))
    };

    coordinate(
        "client-a",
        vec![
            reported(&held, true, 50),
            reported(&released, false, 3),
            reported(&expired, false, 3),
        ],
        1,
    )
    .await
    .unwrap();
    raw.execute(
        "UPDATE node_record_activity SET update_time = now() - interval '45 minutes' WHERE enr = $1",
        &[&expired],
    )
    .await
    .unwrap();
    let to_released_client = coordinate("client-a", vec![], 4).await.unwrap().into_inner();
    let to_other_client = coordinate("client-b", vec![], 1).await.unwrap().into_inner();

    assert_eq!(to_released_client.node_records, vec![fresh, held, expired, stale]);
    assert_eq!(to_other_client.node_records, vec![released]);
}

fn node_key() -> anyhow::Result<enr::k256::ecdsa::SigningKey> {
    Ok(enr::k256::ecdsa::SigningKey::from_slice(
        &rand::random::<[u8; 32]>(),
    )?)
}

fn signed_record(key: &enr::k256::ecdsa::SigningKey, seq: u64) -> anyhow::Result<String> {
    Ok(enr::Enr::builder()
        .seq(seq)
        .ip4(std::net::Ipv4Addr::new(203, 0, 113, 1))
        .tcp4(30303)
        .build(key)?
        .to_base64())
}

async fn record_statuses(
    db: &Database,
    client: &persistence::Client,
    records: &[(&String, i64)],
) -> anyhow::Result<()> {
    let raw = db.connect().await?;
    let rows: Vec<NodeRecord> = records
        .iter()
        .map(|(enr, _)| NodeRecord {
            enr: (*enr).clone(),
            id: Some("v4".into()),
            ..NodeRecord::default()
        })
        .collect();
    client.insert_node_records(&rows).await?;
    for (enr, seconds_ago) in records {
        client
            .insert_node_record_execution(&ExecutionStatus {
                enr: (*enr).clone(),
                network_id: "7703".into(),
                ..ExecutionStatus::default()
            })
            .await?;
        raw.execute(
            "UPDATE node_record_execution SET create_time = now() - make_interval(secs => $2) WHERE enr = $1",
            &[enr, &(*seconds_ago as f64)],
        )
        .await?;
    }
    Ok(())
}

async fn lease(
    service: &CoordinatorService,
    client_id: &str,
    held: &[String],
    limit: u32,
) -> anyhow::Result<Vec<String>> {
    Ok(service
        .coordinate_execution_node_records(Request::new(CoordinateExecutionNodeRecordsRequest {
            node_records: held
                .iter()
                .map(|record| CoordinatedNodeRecord {
                    node_record: record.clone(),
                    connected: true,
                    connection_attempts: 1,
                })
                .collect(),
            limit,
            network_ids: vec![7703],
            client_id: client_id.into(),
            ..CoordinateExecutionNodeRecordsRequest::default()
        }))
        .await?
        .into_inner()
        .node_records)
}

#[tokio::test]
#[ignore = "needs PostgreSQL at XATU_POSTGRES_TEST_URL (default postgres://user:password@127.0.0.1:5432/xatu?sslmode=disable)"]
async fn coordinate_execution_hands_out_one_record_per_node_and_none_for_nodes_the_client_holds() {
    let db = Database::new().await.unwrap();
    let client = db.client().unwrap();
    let [held_node, node_a, node_b] = std::array::from_fn(|_| node_key().unwrap());
    let held = signed_record(&held_node, 1).unwrap();
    let held_reissued = signed_record(&held_node, 2).unwrap();
    let newest = signed_record(&node_a, 2).unwrap();
    let older = signed_record(&node_a, 1).unwrap();
    let other = format!(
        "enode://{}@203.0.113.2:30303",
        hex::encode(&node_b.verifying_key().to_sec1_point(false).as_bytes()[1..])
    );
    record_statuses(
        &db,
        &client,
        &[
            (&held_reissued, 0),
            (&newest, 60),
            (&older, 120),
            (&other, 180),
            (&held, 240),
        ],
    )
    .await
    .unwrap();
    let service = CoordinatorService::new(coordinator::Config::default(), client, None).unwrap();

    let leased = lease(&service, "coordinate-per-node", std::slice::from_ref(&held), 3)
        .await
        .unwrap();

    assert_eq!(leased, vec![held, newest, other]);
}

#[tokio::test]
#[ignore = "needs PostgreSQL at XATU_POSTGRES_TEST_URL (default postgres://user:password@127.0.0.1:5432/xatu?sslmode=disable)"]
async fn coordinate_execution_fills_the_limit_past_nodes_that_re_signed_many_records() {
    let db = Database::new().await.unwrap();
    let client = db.client().unwrap();
    let [chatty, quiet] = std::array::from_fn(|_| node_key().unwrap());
    let resigned: Vec<String> = (1..=100)
        .map(|seq| signed_record(&chatty, seq).unwrap())
        .collect();
    let quiet_record = signed_record(&quiet, 1).unwrap();
    let mut statuses: Vec<(&String, i64)> = resigned.iter().rev().zip(0..).collect();
    statuses.push((&quiet_record, 1_000));
    record_statuses(&db, &client, &statuses).await.unwrap();
    let service = CoordinatorService::new(coordinator::Config::default(), client, None).unwrap();

    let leased = lease(&service, "coordinate-re-signed", &[], 2).await.unwrap();

    assert_eq!(leased, vec![resigned[99].clone(), quiet_record]);
}

#[tokio::test]
#[ignore = "needs PostgreSQL at XATU_POSTGRES_TEST_URL (default postgres://user:password@127.0.0.1:5432/xatu?sslmode=disable)"]
async fn postgres_migrations_are_reversible_and_reapply_cleanly() {
    let url = std::env::var("XATU_POSTGRES_TEST_URL")
        .unwrap_or_else(|_| "postgres://user:password@127.0.0.1:5432/xatu?sslmode=disable".into());
    let schema = format!("xatu_mig_{}", rand::random::<u32>());
    let (client, connection) = tokio_postgres::connect(&url, tokio_postgres::NoTls)
        .await
        .unwrap();
    tokio::spawn(connection);

    let dir = std::path::Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../../migrations/postgres"));
    let mut ups = Vec::new();
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.to_string_lossy().ends_with(".up.sql") {
            ups.push(path);
        }
    }
    ups.sort();
    assert!(!ups.is_empty(), "expected postgres .up.sql migrations");

    let downs: Vec<_> = ups
        .iter()
        .map(|up| {
            let up_str = up.to_string_lossy();
            let down = std::path::PathBuf::from(up_str.replace(".up.sql", ".down.sql"));
            assert!(
                down.exists(),
                "missing matching down migration for {}",
                up.display()
            );
            down
        })
        .collect();

    client
        .batch_execute(&format!("CREATE SCHEMA {schema}; SET search_path TO {schema}"))
        .await
        .unwrap();

    for up in &ups {
        client
            .batch_execute(&std::fs::read_to_string(up).unwrap())
            .await
            .unwrap_or_else(|e| panic!("first up failed on {}: {e}", up.display()));
    }
    for down in downs.iter().rev() {
        client
            .batch_execute(&std::fs::read_to_string(down).unwrap())
            .await
            .unwrap_or_else(|e| panic!("down failed on {}: {e}", down.display()));
    }

    let remaining_tables: i64 = client
        .query_one(
            "SELECT count(*) FROM information_schema.tables WHERE table_schema = $1",
            &[&schema],
        )
        .await
        .unwrap()
        .get(0);
    assert_eq!(
        remaining_tables, 0,
        "down migrations left {remaining_tables} table(s) behind"
    );

    for up in &ups {
        client
            .batch_execute(&std::fs::read_to_string(up).unwrap())
            .await
            .unwrap_or_else(|e| panic!("second up failed on {}: {e}", up.display()));
    }

    let reapplied_tables: i64 = client
        .query_one(
            "SELECT count(*) FROM information_schema.tables WHERE table_schema = $1",
            &[&schema],
        )
        .await
        .unwrap()
        .get(0);
    assert!(
        reapplied_tables >= 5,
        "expected re-applied schema tables, found {reapplied_tables}"
    );

    client
        .batch_execute(&format!("DROP SCHEMA {schema} CASCADE"))
        .await
        .unwrap();
}
