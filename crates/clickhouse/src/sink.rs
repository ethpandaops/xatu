use std::collections::HashMap;
use std::sync::Arc;

use anyhow::{Result, anyhow, bail};
use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use tracing::Instrument;
use xatu_common::filter::EventFilter;
use xatu_common::output::{self, Event, Sink};
use xatu_common::processor::{BatchItemProcessor, ItemExporter, Options, ShippingMethod};
use xatu_proto::xatu::DecoratedEvent;

use crate::config::ClickHouseConfig;
use crate::route::Route;
use crate::router::{Engine, Status, event_name_str};
use crate::telemetry::Metrics;
use crate::{TableEvents, Writer};

pub const SINK_TYPE: &str = "clickhouse";

/// The `clickhouse` output config: the writer settings inline, plus the
/// metrics subsystem (`xatu_<subsystem>_*`, `clickhouse` when empty) and the
/// table prefixes the route catalog is restricted to (all routes when empty).
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SinkConfig {
    #[serde(flatten)]
    pub clickhouse: ClickHouseConfig,
    #[serde(default)]
    pub metrics_subsystem: String,
    #[serde(default)]
    pub restrict_to_table_prefixes: Vec<String>,
}

/// Writes events straight to `ClickHouse`. With the sync shipping method each
/// call is one INSERT per affected table and returns only after `ClickHouse`
/// acknowledged every table. With the async shipping method events are queued
/// and flushed in batches, for producers that hand over one event at a time.
pub struct ClickHouseSink {
    name: String,
    span: tracing::Span,
    flusher: Arc<Flusher>,
    proc: Option<Arc<BatchItemProcessor<DecoratedEvent>>>,
}

struct Flusher {
    writer: Arc<Writer>,
    router: Engine,
    filter: EventFilter,
    restrict_prefixes: Vec<String>,
}

/// Registers the `clickhouse` output type with `xatu_common::output`.
pub fn register() {
    output::register_sink(SINK_TYPE, new_sink, resolve_config);
}

fn resolve_config(raw: Option<&serde_yaml::Value>) -> Result<serde_json::Value> {
    Ok(serde_json::to_value(output::decode::<SinkConfig>(
        &raw.cloned(),
    )?)?)
}

fn new_sink(cfg: &output::Config, shipping: ShippingMethod) -> Result<Arc<dyn Sink>> {
    let config: SinkConfig = output::decode(&cfg.config)?;
    Ok(Arc::new(ClickHouseSink::new(
        &cfg.name,
        &config,
        &cfg.filter,
        shipping,
    )?))
}

impl ClickHouseSink {
    pub fn new(
        name: &str,
        config: &SinkConfig,
        filter: &xatu_common::filter::EventFilterConfig,
        shipping: ShippingMethod,
    ) -> Result<Self> {
        let span = xatu_common::log_context!(output_name = name, output_type = SINK_TYPE);
        span.clone()
            .in_scope(|| Self::build(name, config, filter, shipping, span))
    }

    fn build(
        name: &str,
        config: &SinkConfig,
        filter: &xatu_common::filter::EventFilterConfig,
        shipping: ShippingMethod,
        span: tracing::Span,
    ) -> Result<Self> {
        config
            .clickhouse
            .validate()
            .map_err(|e| anyhow!("clickhouse sink: {e}"))?;
        let metrics = Metrics::try_new("xatu", &config.metrics_subsystem).map_err(|_| {
            anyhow!(
                "clickhouse sink: metricsSubsystem: {:?} does not form valid metric names",
                config.metrics_subsystem
            )
        })?;
        let mut writer = Writer::new(&config.clickhouse, metrics.clone())
            .map_err(|e| anyhow!("creating clickhouse writer: {e}"))?;
        let mut routes: Vec<Arc<dyn Route>> = crate::route::all().into_iter().map(Arc::from).collect();
        if !config.restrict_to_table_prefixes.is_empty() {
            routes.retain(|r| {
                config
                    .restrict_to_table_prefixes
                    .iter()
                    .any(|p| r.table_name().starts_with(p.as_str()))
            });
            if routes.is_empty() {
                bail!(
                    "restrictToTablePrefixes [{}] matched no routes",
                    config.restrict_to_table_prefixes.join(" ")
                );
            }
            tracing::info!(count = routes.len(), prefixes = ?config.restrict_to_table_prefixes, "Restricted clickhouse route catalog by table prefix");
        }
        let router = Engine::new(&routes, &[], Some(metrics));
        writer.register_routes(&routes);
        let flusher = Arc::new(Flusher {
            writer: Arc::new(writer),
            router,
            filter: EventFilter::new(filter)?,
            restrict_prefixes: config.restrict_to_table_prefixes.clone(),
        });
        let proc = match shipping {
            ShippingMethod::Sync => None,
            ShippingMethod::Async => Some(BatchItemProcessor::new(
                flusher.clone(),
                format!(
                    "{}_output_{SINK_TYPE}_{name}",
                    xatu_common::version::implementation_lower()
                ),
                Options {
                    shipping_method: ShippingMethod::Async,
                    ..Options::default()
                },
            )?),
        };
        Ok(Self {
            name: name.to_string(),
            span,
            flusher,
            proc,
        })
    }
}

#[async_trait]
impl ItemExporter<DecoratedEvent> for Flusher {
    async fn export_items(&self, items: &[Arc<DecoratedEvent>]) -> Result<()> {
        self.flush(items.to_vec()).await
    }
}

#[async_trait]
impl Sink for ClickHouseSink {
    async fn start(&self) -> Result<()> {
        async {
            self.flusher.writer.start().await?;
            if let Some(proc) = &self.proc {
                proc.start().await;
            }
            Ok(())
        }
        .instrument(self.span.clone())
        .await
    }

    async fn stop(&self) -> Result<()> {
        async {
            if let Some(proc) = &self.proc
                && let Err(e) = proc.shutdown().await
            {
                tracing::warn!(error = %e, "Failed to flush queued events");
            }
            self.flusher.writer.stop().await;
            Ok(())
        }
        .instrument(self.span.clone())
        .await
    }

    fn sink_type(&self) -> &str {
        SINK_TYPE
    }

    fn name(&self) -> &str {
        &self.name
    }

    fn record_dropped(&self, items: u64) {
        if let Some(proc) = &self.proc {
            proc.record_dropped(items);
        }
    }

    fn failed_items(&self) -> u64 {
        self.proc.as_ref().map_or(0, |proc| proc.failed_items())
    }

    async fn handle_new_decorated_events(&self, events: Vec<Event>) -> Result<()> {
        if events.is_empty() {
            return Ok(());
        }
        match &self.proc {
            Some(proc) => proc.write(events).await,
            None => self.flusher.flush(events).instrument(self.span.clone()).await,
        }
    }
}

impl Flusher {
    async fn flush(&self, events: Vec<Event>) -> Result<()> {
        let mut table_events: TableEvents = HashMap::new();
        for event in events {
            if self.filter.should_be_dropped(&event)? {
                continue;
            }
            let outcome = self.router.route(&event);
            match outcome.status {
                Status::Delivered => {
                    for t in outcome.tables {
                        table_events.entry(t).or_default().push(event.clone());
                    }
                }
                Status::Errored => {
                    if self.restrict_prefixes.is_empty() {
                        bail!(
                            "no route registered for event {} — refusing to advance",
                            event_name_str(&event)
                        );
                    }
                    bail!(
                        "no route registered for event {} (route catalog restricted to prefixes [{}]) — refusing to advance",
                        event_name_str(&event),
                        self.restrict_prefixes.join(" ")
                    );
                }
                Status::Rejected => {}
            }
        }
        if table_events.is_empty() {
            return Ok(());
        }
        let result = self.writer.flush_table_events(table_events).await;
        if !result.invalid_events.is_empty() {
            tracing::warn!(
                count = result.invalid_events.len(),
                "clickhouse flush produced invalid events that could not be flattened — dropping"
            );
        }
        if let Some(err) = result.error_message() {
            bail!("clickhouse flush: {err}");
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use xatu_common::filter::EventFilterConfig;

    use super::*;

    #[test]
    fn sink_config_inlines_the_writer_config_with_defaults() {
        let raw = serde_yaml::from_str(
            "dsn: clickhouse://default:@localhost:9000/default\nmetricsSubsystem: cannon\nrestrictToTablePrefixes: [canonical_]\nchgo: {adaptiveLimiter: {enabled: false}}\ndefaults: {insertSettings: {insert_quorum: 0}}\nunknownKey: 1",
        )
        .unwrap();
        let cfg: SinkConfig = output::decode(&Some(raw)).unwrap();
        assert_eq!(cfg.metrics_subsystem, "cannon");
        assert_eq!(cfg.restrict_to_table_prefixes, ["canonical_"]);
        assert!(!cfg.clickhouse.chgo.adaptive_limiter.enabled);
        assert_eq!(cfg.clickhouse.chgo.max_conns, 64);
        assert!(cfg.clickhouse.fail_on_missing_tables);
        let table = cfg.clickhouse.table_config_for("canonical_beacon_block");
        assert_eq!(
            crate::config::setting_value(&table.insert_settings["insert_quorum"]),
            "0"
        );
        assert_eq!(
            crate::config::setting_value(&table.insert_settings["distributed_foreground_insert"]),
            "1"
        );
        let empty: SinkConfig = output::decode(&None).unwrap();
        assert_eq!(empty.metrics_subsystem, "");
        assert_eq!(empty.restrict_to_table_prefixes, Vec::<String>::new());
    }

    #[test]
    fn restricting_to_unknown_prefixes_is_rejected() {
        let mut cfg: SinkConfig =
            output::decode(&Some(serde_yaml::from_str("dsn: localhost:9000").unwrap())).unwrap();
        cfg.restrict_to_table_prefixes = vec!["nope_".into()];
        let err = ClickHouseSink::new("ch", &cfg, &EventFilterConfig::default(), ShippingMethod::Sync)
            .err()
            .unwrap();
        assert_eq!(
            err.to_string(),
            "restrictToTablePrefixes [nope_] matched no routes"
        );
        cfg.clickhouse.dsn.clear();
        let err = ClickHouseSink::new("ch", &cfg, &EventFilterConfig::default(), ShippingMethod::Sync)
            .err()
            .unwrap();
        assert_eq!(err.to_string(), "clickhouse sink: clickhouse: dsn is required");
    }

    #[test]
    fn invalid_metrics_subsystems_are_config_errors() {
        let cfg: SinkConfig = output::decode(&Some(
            serde_yaml::from_str("dsn: localhost:9000\nmetricsSubsystem: bad name").unwrap(),
        ))
        .unwrap();
        let err = ClickHouseSink::new("ch", &cfg, &EventFilterConfig::default(), ShippingMethod::Sync)
            .err()
            .unwrap();
        assert_eq!(
            err.to_string(),
            "clickhouse sink: metricsSubsystem: \"bad name\" does not form valid metric names"
        );
    }
}
