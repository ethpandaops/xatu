use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

use anyhow::{Result, anyhow, bail};
use tonic::{
    Code, Request, Status,
    codec::CompressionEncoding,
    metadata::{Ascii, MetadataKey, MetadataValue},
    transport::Channel,
};
use xatu_common::output::xatu::{KeepAliveConfig, endpoint};
use xatu_proto::xatu::{
    GetRelayMonitorLocationRequest, RelayMonitorLocation, RelayMonitorType,
    UpsertRelayMonitorLocationRequest, coordinator_client::CoordinatorClient,
};

use crate::config::CoordinatorConfig;

#[derive(Clone)]
pub(crate) struct Coordinator {
    client: CoordinatorClient<Channel>,
    headers: Vec<(MetadataKey<Ascii>, MetadataValue<Ascii>)>,
    closed: Arc<AtomicBool>,
}

fn status_error(status: &Status) -> anyhow::Error {
    let code = match status.code() {
        Code::Ok => "OK".to_string(),
        Code::Cancelled => "Canceled".to_string(),
        other => format!("{other:?}"),
    };
    anyhow!("rpc error: code = {code} desc = {}", status.message())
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
        Ok(Self {
            client,
            headers,
            closed: Arc::new(AtomicBool::new(false)),
        })
    }

    pub(crate) fn stop(&self) {
        self.closed.store(true, Ordering::Relaxed);
    }

    fn request<T>(&self, msg: T) -> Result<Request<T>> {
        if self.closed.load(Ordering::Relaxed) {
            return Err(status_error(&Status::cancelled(
                "grpc: the client connection is closing",
            )));
        }
        let mut req = Request::new(msg);
        for (k, v) in &self.headers {
            req.metadata_mut().insert(k.clone(), v.clone());
        }
        Ok(req)
    }

    pub(crate) async fn get_relay_monitor_location(
        &self,
        typ: RelayMonitorType,
        network: &str,
        client_name: &str,
        relay_name: &str,
    ) -> Result<Option<RelayMonitorLocation>> {
        let req = self.request(GetRelayMonitorLocationRequest {
            meta_network_name: network.to_string(),
            meta_client_name: client_name.to_string(),
            relay_name: relay_name.to_string(),
            r#type: typ as i32,
        })?;
        let res = self
            .client
            .clone()
            .get_relay_monitor_location(req)
            .await
            .map_err(|s| status_error(&s))?;
        Ok(res.into_inner().location)
    }

    pub(crate) async fn upsert_relay_monitor_location(&self, location: RelayMonitorLocation) -> Result<()> {
        let req = self.request(UpsertRelayMonitorLocationRequest {
            location: Some(location),
        })?;
        self.client
            .clone()
            .upsert_relay_monitor_location(req)
            .await
            .map_err(|s| status_error(&s))?;
        Ok(())
    }
}
