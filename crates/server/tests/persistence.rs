use std::sync::Arc;

use tonic::Request;
use xatu_proto::xatu::{
    BackfillingCheckpointMarker, CannonLocation, CannonLocationEthV2BeaconBlock, CannonType,
    GetCannonLocationRequest, UpsertCannonLocationRequest, cannon_location, coordinator_server::Coordinator,
};
use xatu_server::{
    coordinator::{self, CoordinatorService},
    persistence,
};

struct Database {
    admin: tokio_postgres::Client,
    connection_string: String,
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
            connection_string: format!("{url}{sep}options=-csearch_path%3D{schema}"),
        })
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
    assert_eq!(got.into_inner().location, Some(location));
}
