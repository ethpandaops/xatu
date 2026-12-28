use std::time::{Duration, SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result, anyhow, bail};
use xatu_clickhouse::quote;
use xatu_common::output::xatu::CoordinatorRpc;
use xatu_proto::xatu::{CannonLocation, CannonType, GetCannonLocationRequest, UpsertCannonLocationRequest};

use crate::{
    config::{COORDINATOR_TYPE_CLICKHOUSE, CoordinatorConfig},
    location::ChainKey,
};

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
    ClickHouse(xatu_clickhouse::Client),
}

#[derive(Clone)]
pub(crate) struct Grpc(CoordinatorRpc);

struct Stored {
    location: CannonLocation,
    /// `None` when the coordinator predates `GetCannonLocationResponse.update_time`.
    written: Option<SystemTime>,
}

impl Coordinator {
    pub(crate) async fn new(config: &CoordinatorConfig) -> Result<Self> {
        if config.r#type == COORDINATOR_TYPE_CLICKHOUSE {
            let client = xatu_clickhouse::dsn::client(&config.clickhouse.dsn, &config.clickhouse.tls)
                .map_err(|e| anyhow!("parsing clickhouse dsn: {e}"))?;
            client
                .execute(CREATE_CANNON_LOCATION_TABLE)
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
        Ok(self.stored(typ, network_id).await?.map(|s| s.location))
    }

    /// Copies the position stored under the bare chain ID to the chain's own key, unless the
    /// chain already has one or that position belongs to another chain with the same ID.
    ///
    /// The position is another chain's when it was last written before this chain's genesis, or
    /// when `reachable` says this chain had not got that far by then. The original is left in
    /// place for a Cannon that still reads it.
    pub(crate) async fn adopt_shared_location(
        &self,
        typ: CannonType,
        chain: &ChainKey,
        reachable: impl FnOnce(&CannonLocation, SystemTime) -> Result<bool>,
    ) -> Result<()> {
        let Some(shared) = chain.shared() else {
            return Ok(());
        };
        if self.stored(typ, chain.key()).await?.is_some() {
            return Ok(());
        }
        let Some(Stored {
            mut location,
            written,
        }) = self.stored(typ, &shared.key).await?
        else {
            return Ok(());
        };
        let written = written.with_context(|| {
            format!(
                "the coordinator does not say when the {} location of chain ID {} was written, so it \
                 may belong to another chain with that ID: upgrade the Xatu server",
                typ.as_str_name(),
                shared.key
            )
        })?;
        let adopted = written >= shared.genesis && reachable(&location, written)?;
        tracing::info!(
            cannon_type = typ.as_str_name(),
            chain_id = %shared.key,
            chain = chain.key(),
            adopted,
            "Found a location stored under the chain ID"
        );
        if adopted {
            location.network_id = chain.key().to_string();
            self.upsert_cannon_location(location).await?;
        }
        Ok(())
    }

    async fn stored(&self, typ: CannonType, network_id: &str) -> Result<Option<Stored>> {
        match self {
            Self::Grpc(g) => g.stored(typ, network_id).await,
            Self::ClickHouse(client) => {
                let row: Option<(String, u64)> = client
                    .fetch_optional(&format!(
                        "SELECT value, version FROM cannon_location WHERE network_id = {} AND type = {} \
                         ORDER BY version DESC LIMIT 1",
                        quote(network_id),
                        quote(typ.as_str_name())
                    ))
                    .await
                    .map_err(|e| anyhow!("reading cannon location: {e}"))?;
                row.map(|(value, version)| {
                    Ok(Stored {
                        location: serde_json::from_str(&value)
                            .map_err(|e| anyhow!("decoding cannon location: {e}"))?,
                        written: Some(UNIX_EPOCH + Duration::from_nanos(version)),
                    })
                })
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
                    .execute(&format!(
                        "INSERT INTO cannon_location (network_id, type, value, version) VALUES ({}, {}, {}, {version})",
                        quote(&location.network_id),
                        quote(&typ),
                        quote(&value)
                    ))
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
        Ok(Self(CoordinatorRpc::new(
            &config.address,
            config.tls,
            &config.headers,
        )?))
    }

    async fn stored(&self, typ: CannonType, network_id: &str) -> Result<Option<Stored>> {
        let req = self.0.request(GetCannonLocationRequest {
            r#type: typ as i32,
            network_id: network_id.to_string(),
        });
        let res = self.0.client.clone().get_cannon_location(req).await?.into_inner();
        let written = res.update_time.map(SystemTime::try_from).transpose()?;
        Ok(res.location.map(|location| Stored { location, written }))
    }

    async fn upsert_cannon_location(&self, location: CannonLocation) -> Result<()> {
        let req = self.0.request(UpsertCannonLocationRequest {
            location: Some(location),
        });
        self.0.client.clone().upsert_cannon_location(req).await?;
        Ok(())
    }
}
