pub mod http;
pub mod kafka;
pub mod s3blobstore;
pub mod stdout;
pub mod xatu;

use std::{
    collections::HashMap,
    sync::{Arc, Mutex, PoisonError},
    time::{Duration, Instant},
};

use anyhow::{Result, anyhow, bail};
use async_trait::async_trait;
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use xatu_proto::xatu::DecoratedEvent;

use crate::{
    filter::{EventFilter, EventFilterConfig},
    processor::{BatchItemProcessor, ItemExporter, Options, ShippingMethod},
};

pub type Event = Arc<DecoratedEvent>;

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Config {
    #[serde(default)]
    pub name: String,
    #[serde(rename = "type", default)]
    pub sink_type: String,
    #[serde(default)]
    pub config: Option<serde_yaml::Value>,
    #[serde(default)]
    pub filter: EventFilterConfig,
    #[serde(default)]
    pub shipping_method: Option<ShippingMethod>,
}

#[async_trait]
pub trait Sink: Send + Sync {
    async fn start(&self) -> Result<()>;
    async fn stop(&self) -> Result<()>;
    fn sink_type(&self) -> &str;
    fn name(&self) -> &str;
    async fn handle_new_decorated_events(&self, events: Vec<Event>) -> Result<()>;
    async fn handle_new_decorated_event(&self, event: Event) -> Result<()> {
        self.handle_new_decorated_events(vec![event]).await
    }

    /// Counts `items` events the caller received but dropped before handing
    /// them to this sink, such as at shutdown, in the sink's
    /// `xatu_processor_items_dropped_total`. Sinks without a batch processor
    /// have no such counter and ignore it.
    fn record_dropped(&self, _items: u64) {}
}

const SINK_ERROR_LOG_WINDOW: Duration = Duration::from_secs(10);

/// Limits an error line repeated for one sink to one every 10 seconds.
#[derive(Default)]
pub struct SinkErrorLimiter(Mutex<(Option<Instant>, u64)>);

impl SinkErrorLimiter {
    /// The number of errors suppressed since the last line when a line may be
    /// logged now; `None`, counting this error as suppressed, otherwise.
    pub fn allow(&self) -> Option<u64> {
        let mut state = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let now = Instant::now();
        if state
            .0
            .is_some_and(|last| now.duration_since(last) < SINK_ERROR_LOG_WINDOW)
        {
            state.1 += 1;
            return None;
        }
        state.0 = Some(now);
        Some(std::mem::take(&mut state.1))
    }
}

/// Hands `event` to each sink in turn, logging a failure as `Failed to send
/// event to sink` with `event_type` and the number of failures suppressed
/// since the last line, through the sink's limiter in `limiters`.
pub async fn send_to_sinks(
    sinks: &[Arc<dyn Sink>],
    limiters: &[SinkErrorLimiter],
    event: &Event,
    event_type: &str,
) {
    for (sink, limiter) in sinks.iter().zip(limiters) {
        if let Err(e) = sink.handle_new_decorated_event(event.clone()).await
            && let Some(suppressed) = limiter.allow()
        {
            tracing::error!(
                error = %e,
                sink = sink.sink_type(),
                event_type,
                suppressed,
                "Failed to send event to sink"
            );
        }
    }
}

/// A sink is an event filter in front of a batch processor in front of an exporter.
pub struct BatchSink {
    name: String,
    sink_type: &'static str,
    filter: EventFilter,
    proc: Arc<BatchItemProcessor<DecoratedEvent>>,
}

impl BatchSink {
    pub fn new(
        name: &str,
        sink_type: &'static str,
        filter: &EventFilterConfig,
        exporter: Arc<dyn ItemExporter<DecoratedEvent>>,
        opts: Options,
    ) -> Result<Self> {
        let proc = BatchItemProcessor::new(
            exporter,
            format!(
                "{}_output_{}_{}",
                crate::version::implementation_lower(),
                sink_type,
                name
            ),
            opts,
        )?;
        Ok(Self {
            name: name.to_string(),
            sink_type,
            filter: EventFilter::new(filter)?,
            proc,
        })
    }
}

#[async_trait]
impl Sink for BatchSink {
    async fn start(&self) -> Result<()> {
        self.proc.start().await;
        Ok(())
    }

    async fn stop(&self) -> Result<()> {
        self.proc.shutdown().await
    }

    fn sink_type(&self) -> &str {
        self.sink_type
    }

    fn name(&self) -> &str {
        &self.name
    }

    fn record_dropped(&self, items: u64) {
        self.proc.record_dropped(items);
    }

    async fn handle_new_decorated_events(&self, events: Vec<Event>) -> Result<()> {
        let events = if self.filter.is_empty() {
            events
        } else {
            let mut kept = Vec::with_capacity(events.len());
            for e in events {
                if !self.filter.should_be_dropped(&e)? {
                    kept.push(e);
                }
            }
            kept
        };
        self.proc.write(events).await
    }
}

pub fn decode<T: DeserializeOwned>(raw: &Option<serde_yaml::Value>) -> Result<T> {
    let v = raw
        .clone()
        .unwrap_or(serde_yaml::Value::Mapping(serde_yaml::Mapping::default()));
    let mut v = if v.is_null() {
        serde_yaml::Value::Mapping(serde_yaml::Mapping::default())
    } else {
        v
    };
    crate::config::strip_nulls(&mut v);
    Ok(serde_yaml::from_value(v)?)
}

pub type Headers = HashMap<String, String>;

pub(crate) fn opts(
    max_queue_size: usize,
    batch_timeout: Duration,
    export_timeout: Duration,
    max_export_batch_size: usize,
    workers: usize,
    shipping: ShippingMethod,
) -> Options {
    Options {
        max_queue_size,
        batch_timeout,
        export_timeout,
        max_export_batch_size,
        shipping_method: shipping,
        workers,
    }
}

pub fn new_sink(cfg: &Config, default_shipping: ShippingMethod) -> Result<Arc<dyn Sink>> {
    let shipping = cfg.shipping_method.unwrap_or(default_shipping);
    let sink: Arc<dyn Sink> = match cfg.sink_type.as_str() {
        "stdout" => Arc::new(stdout::new(
            &cfg.name,
            decode(&cfg.config)?,
            &cfg.filter,
            shipping,
        )?),
        "http" => Arc::new(http::new(&cfg.name, decode(&cfg.config)?, &cfg.filter, shipping)?),
        "xatu" => Arc::new(xatu::new(&cfg.name, decode(&cfg.config)?, &cfg.filter, shipping)?),
        "kafka" => Arc::new(kafka::new(
            &cfg.name,
            decode(&cfg.config)?,
            &cfg.filter,
            shipping,
        )?),
        s3blobstore::SINK_TYPE => Arc::new(s3blobstore::new(
            &cfg.name,
            &decode(&cfg.config)?,
            &cfg.filter,
            shipping,
        )?),
        "unknown" => bail!("sink type is required"),
        other => match registered(other) {
            Some((factory, _)) => factory(cfg, shipping)?,
            None => return Err(anyhow!("sink type {other} is unknown")),
        },
    };
    Ok(sink)
}

pub type SinkFactory = fn(&Config, ShippingMethod) -> Result<Arc<dyn Sink>>;

/// Decodes a sink's raw `config` block into its typed config with defaults applied.
pub type ConfigResolver = fn(Option<&serde_yaml::Value>) -> Result<serde_json::Value>;

type Registry = HashMap<&'static str, (SinkFactory, ConfigResolver)>;

static EXTRA_SINKS: std::sync::LazyLock<std::sync::RwLock<Registry>> =
    std::sync::LazyLock::new(Default::default);

/// Registers a sink type implemented outside this crate, such as `clickhouse`.
pub fn register_sink(sink_type: &'static str, factory: SinkFactory, resolve_config: ConfigResolver) {
    EXTRA_SINKS
        .write()
        .unwrap_or_else(PoisonError::into_inner)
        .insert(sink_type, (factory, resolve_config));
}

pub(crate) fn registered(sink_type: &str) -> Option<(SinkFactory, ConfigResolver)> {
    EXTRA_SINKS
        .read()
        .unwrap_or_else(PoisonError::into_inner)
        .get(sink_type)
        .copied()
}

pub fn new_sinks(cfgs: &[Config], default_shipping: ShippingMethod) -> Result<Vec<Arc<dyn Sink>>> {
    cfgs.iter().map(|c| new_sink(c, default_shipping)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn error(yaml: &str) -> String {
        let cfg: Config = serde_yaml::from_str(yaml).unwrap();
        new_sink(&cfg, ShippingMethod::Async).err().unwrap().to_string()
    }

    #[test]
    fn unknown_and_missing_sink_types_are_rejected() {
        assert_eq!(error("name: a\n"), "sink type  is unknown");
        assert_eq!(error("{}"), "sink type  is unknown");
        assert_eq!(error("type: unknown\n"), "sink type is required");
        assert_eq!(error("type: s4\n"), "sink type s4 is unknown");
    }
}
