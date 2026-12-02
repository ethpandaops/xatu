use anyhow::{Result, bail};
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

use crate::config::CoordinatorConfig;

#[derive(Clone)]
pub(crate) struct Coordinator {
    client: CoordinatorClient<Channel>,
    headers: Vec<(MetadataKey<Ascii>, MetadataValue<Ascii>)>,
}

impl Coordinator {
    pub(crate) fn new(config: &CoordinatorConfig) -> Result<Self> {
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

    pub(crate) async fn get_cannon_location(
        &self,
        typ: CannonType,
        network_id: &str,
    ) -> Result<Option<CannonLocation>> {
        let req = self.request(GetCannonLocationRequest {
            r#type: typ as i32,
            network_id: network_id.to_string(),
        });
        let res = self.client.clone().get_cannon_location(req).await?;
        Ok(res.into_inner().location)
    }

    pub(crate) async fn upsert_cannon_location(&self, location: CannonLocation) -> Result<()> {
        let req = self.request(UpsertCannonLocationRequest {
            location: Some(location),
        });
        self.client.clone().upsert_cannon_location(req).await?;
        Ok(())
    }
}
