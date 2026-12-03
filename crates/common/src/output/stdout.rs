use std::sync::Arc;

use anyhow::Result;
use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use xatu_proto::xatu::DecoratedEvent;

use super::BatchSink;
use crate::{
    filter::EventFilterConfig,
    observability::ExportSpan,
    processor::{ItemExporter, Options, ShippingMethod},
};

pub const SINK_TYPE: &str = "stdout";

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Config {
    #[serde(rename = "logging")]
    pub logging_level: String,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            logging_level: "info".into(),
        }
    }
}

struct Exporter {
    config: Config,
}

#[async_trait]
impl ItemExporter<DecoratedEvent> for Exporter {
    async fn export_items(&self, items: &[Arc<DecoratedEvent>]) -> Result<()> {
        let _span = ExportSpan::start("StdOutItemExporter.ExportItems", items.len());
        for e in items {
            let json = serde_json::to_string(&**e)?;
            match self.config.logging_level.as_str() {
                "debug" => tracing::debug!(event = %json, "stdout sink event"),
                "warn" => tracing::warn!(event = %json, "stdout sink event"),
                "error" => tracing::error!(event = %json, "stdout sink event"),
                _ => tracing::info!(event = %json, "stdout sink event"),
            }
        }
        Ok(())
    }
}

pub fn new(
    name: &str,
    config: Config,
    filter: &EventFilterConfig,
    shipping: ShippingMethod,
) -> Result<BatchSink> {
    let opts = Options {
        shipping_method: shipping,
        ..Options::default()
    };
    BatchSink::new(name, SINK_TYPE, filter, Arc::new(Exporter { config }), opts)
}
