use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{Result, anyhow, bail};
use tonic::{
    Request,
    codec::CompressionEncoding,
    metadata::{Ascii, MetadataKey, MetadataValue},
    transport::Channel,
};
use xatu_common::output::xatu::{KeepAliveConfig, endpoint};
use xatu_proto::xatu::{
    CannonLocation, CannonType, GetCannonLocationRequest, UpsertCannonLocationRequest,
    coordinator_client::CoordinatorClient,
};

use crate::config::{COORDINATOR_TYPE_CLICKHOUSE, CoordinatorConfig};

const CREATE_CANNON_LOCATION_TABLE: &str = "CREATE TABLE IF NOT EXISTS cannon_location (
	network_id String,
	type String,
	value String,
	version UInt64
) ENGINE = ReplacingMergeTree(version) ORDER BY (network_id, type)";

/// Keeps the position of each cannon deriver: in a xatu server coordinator
/// (`grpc`) or in a `cannon_location` table in `ClickHouse` (`clickhouse`).
#[derive(Clone)]
pub(crate) enum Coordinator {
    Grpc(Grpc),
    ClickHouse(clickhouse::Client),
}

#[derive(Clone)]
pub(crate) struct Grpc {
    client: CoordinatorClient<Channel>,
    headers: Vec<(MetadataKey<Ascii>, MetadataValue<Ascii>)>,
}

impl Coordinator {
    pub(crate) async fn new(config: &CoordinatorConfig) -> Result<Self> {
        if config.r#type == COORDINATOR_TYPE_CLICKHOUSE {
            let client = xatu_clickhouse::dsn::client(&config.clickhouse.dsn)
                .map_err(|e| anyhow!("parsing clickhouse dsn: {e}"))?;
            client
                .query(CREATE_CANNON_LOCATION_TABLE)
                .execute()
                .await
                .map_err(|e| anyhow!("creating cannon_location table: {e}"))?;
            return Ok(Self::ClickHouse(client));
        }
        Ok(Self::Grpc(Grpc::new(config)?))
    }

    pub(crate) async fn get_cannon_location(
        &self,
        typ: CannonType,
        network_id: &str,
    ) -> Result<Option<CannonLocation>> {
        match self {
            Self::Grpc(g) => g.get_cannon_location(typ, network_id).await,
            Self::ClickHouse(client) => {
                let value: Option<String> = client
                    .query(
                        "SELECT value FROM cannon_location WHERE network_id = {network_id:String} AND type = {type:String} \
                         ORDER BY version DESC LIMIT 1",
                    )
                    .param("network_id", network_id)
                    .param("type", typ.as_str_name())
                    .fetch_optional()
                    .await
                    .map_err(|e| anyhow!("reading cannon location: {e}"))?;
                value
                    .map(|v| serde_json::from_str(&v).map_err(|e| anyhow!("decoding cannon location: {e}")))
                    .transpose()
            }
        }
    }

    pub(crate) async fn upsert_cannon_location(&self, location: CannonLocation) -> Result<()> {
        match self {
            Self::Grpc(g) => g.upsert_cannon_location(location).await,
            Self::ClickHouse(client) => {
                let value =
                    serde_json::to_string(&location).map_err(|e| anyhow!("encoding cannon location: {e}"))?;
                let version = SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .map_or(0, |d| d.as_nanos() as u64);
                let typ = CannonType::try_from(location.r#type)
                    .map_or_else(|_| location.r#type.to_string(), |t| t.as_str_name().to_string());
                client
                    .query(
                        "INSERT INTO cannon_location (network_id, type, value, version) VALUES (?, ?, ?, ?)",
                    )
                    .bind(&location.network_id)
                    .bind(typ)
                    .bind(value)
                    .bind(version)
                    .execute()
                    .await
                    .map_err(|e| anyhow!("writing cannon location: {e}"))
            }
        }
    }
}

impl Grpc {
    fn new(config: &CoordinatorConfig) -> Result<Self> {
        if config.address.is_empty() {
            bail!("address is required");
        }
        let keep_alive = KeepAliveConfig {
            enabled: Some(false),
            ..KeepAliveConfig::default()
        };
        let channel = endpoint(&config.address, config.tls, &keep_alive)?.connect_lazy();
        let client = CoordinatorClient::new(channel)
            .send_compressed(CompressionEncoding::Gzip)
            .accept_compressed(CompressionEncoding::Gzip);
        let mut headers = Vec::new();
        for (k, v) in &config.headers {
            headers.push((MetadataKey::from_bytes(k.to_lowercase().as_bytes())?, v.parse()?));
        }
        Ok(Self { client, headers })
    }

    fn request<T>(&self, msg: T) -> Request<T> {
        let mut req = Request::new(msg);
        for (k, v) in &self.headers {
            req.metadata_mut().insert(k.clone(), v.clone());
        }
        req
    }

    async fn get_cannon_location(&self, typ: CannonType, network_id: &str) -> Result<Option<CannonLocation>> {
        let req = self.request(GetCannonLocationRequest {
            r#type: typ as i32,
            network_id: network_id.to_string(),
        });
        let res = self.client.clone().get_cannon_location(req).await?;
        Ok(res.into_inner().location)
    }

    async fn upsert_cannon_location(&self, location: CannonLocation) -> Result<()> {
        let req = self.request(UpsertCannonLocationRequest {
            location: Some(location),
        });
        self.client.clone().upsert_cannon_location(req).await?;
        Ok(())
    }
}
