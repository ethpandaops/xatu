pub mod http;
pub mod kafka;
pub mod s3blobstore;
pub mod stdout;
pub mod xatu;

use std::{
    collections::HashMap,
    sync::Arc,
    time::{Duration, Instant},
};

use anyhow::{Result, anyhow, bail};
use async_trait::async_trait;
use parking_lot::Mutex;
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use xatu_proto::xatu::{ClientMeta, DecoratedEvent};

use crate::{
    filter::{EventFilter, EventFilterConfig},
    processor::{BatchItemProcessor, ItemExporter, Options, ShippingMethod, WriteError},
};

pub type Event = Arc<DecoratedEvent>;

/// An event on a sink's queue. With `client` set, the event's client meta is
/// shared with other events from the same source, and the event itself carries
/// at most its own client additional data.
#[derive(Debug)]
pub struct Queued {
    pub event: Event,
    pub client: Option<Arc<ClientMeta>>,
}

impl Queued {
    /// The client meta of the event, apart from its additional data when shared.
    pub fn client(&self) -> Option<&ClientMeta> {
        self.client
            .as_deref()
            .or_else(|| self.event.meta.as_ref().and_then(|m| m.client.as_ref()))
    }

    /// The event with its full client meta.
    pub fn materialize(&self) -> Event {
        let Some(client) = &self.client else {
            return self.event.clone();
        };
        let mut event = (*self.event).clone();
        let meta = event.meta.get_or_insert_with(Default::default);
        let additional_data = meta.client.take().and_then(|c| c.additional_data);
        meta.client = Some(ClientMeta {
            additional_data,
            ..(**client).clone()
        });
        Arc::new(event)
    }
}

struct Materialized(Arc<dyn ItemExporter<DecoratedEvent>>);

#[async_trait]
impl ItemExporter<Queued> for Materialized {
    async fn export_items(&self, items: &[Arc<Queued>]) -> Result<()> {
        let events: Vec<Event> = items.iter().map(|q| q.materialize()).collect();
        self.0.export_items(&events).await
    }

    async fn export_traceable_items(
        &self,
        items: &[Arc<Queued>],
        contexts: &[opentelemetry::Context],
    ) -> Result<()> {
        let events: Vec<Event> = items.iter().map(|q| q.materialize()).collect();
        self.0.export_traceable_items(&events, contexts).await
    }

    async fn shutdown(&self) -> Result<()> {
        self.0.shutdown().await
    }
}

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

/// What a sink reports about one event handed to it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Admission {
    /// The sink may have acted on the event without reporting whether it did.
    Unknown,
    /// The sink's queue took the event.
    Admitted,
    /// The sink's filter dropped the event.
    Filtered,
    /// The sink refused the event before it could act on it.
    Rejected,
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

    /// Hands one event to the sink and reports its admission with the
    /// sink's error, if any. Only asynchronous `xatu` sinks confirm admission;
    /// other sinks handle the event as `handle_new_decorated_event` does and
    /// report `Unknown`.
    async fn admit_decorated_event(&self, event: Event) -> (Admission, Result<()>) {
        (Admission::Unknown, self.handle_new_decorated_event(event).await)
    }

    /// Like `admit_decorated_event` for an event whose client meta, apart from
    /// its additional data, is `client`.
    async fn admit_shared_meta_event(
        &self,
        event: Event,
        client: Arc<ClientMeta>,
    ) -> (Admission, Result<()>) {
        let queued = Queued {
            event,
            client: Some(client),
        };
        self.admit_decorated_event(queued.materialize()).await
    }

    /// Events this sink has failed to export since it was created, as counted
    /// in its `xatu_processor_items_failed_total`. Sinks without a batch
    /// processor report 0.
    fn failed_items(&self) -> u64 {
        0
    }
}

const SINK_ERROR_LOG_WINDOW: Duration = Duration::from_secs(10);

/// Limits an error line repeated for one sink to one every 10 seconds.
#[derive(Default)]
pub struct SinkErrorLimiter(Mutex<(Option<Instant>, u64)>);

impl SinkErrorLimiter {
    /// The number of errors suppressed since the last line when a line may be
    /// logged now; `None`, counting this error as suppressed, otherwise.
    pub fn allow(&self) -> Option<u64> {
        let mut state = self.0.lock();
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

/// Whether `e` is a write the processor refused because its queue was full or
/// it was shutting down, both transient.
pub fn is_transient_write_error(e: &anyhow::Error) -> bool {
    e.downcast_ref::<WriteError>().is_some()
}

/// A sink is an event filter in front of a batch processor in front of an exporter.
pub struct BatchSink {
    name: String,
    sink_type: &'static str,
    filter: EventFilter,
    proc: Arc<BatchItemProcessor<Queued>>,
    shipping: ShippingMethod,
    reports_admission: bool,
}

impl BatchSink {
    pub fn new(
        name: &str,
        sink_type: &'static str,
        filter: &EventFilterConfig,
        exporter: Arc<dyn ItemExporter<DecoratedEvent>>,
        opts: Options,
    ) -> Result<Self> {
        Self::queued(name, sink_type, filter, Arc::new(Materialized(exporter)), opts)
    }

    /// A sink whose exporter takes queued events, sharing their client meta.
    pub fn queued(
        name: &str,
        sink_type: &'static str,
        filter: &EventFilterConfig,
        exporter: Arc<dyn ItemExporter<Queued>>,
        opts: Options,
    ) -> Result<Self> {
        let shipping = opts.shipping_method;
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
            shipping,
            reports_admission: false,
        })
    }

    /// Makes `admit_decorated_event` report whether the queue took each event.
    #[must_use]
    pub fn reporting_admission(mut self) -> Self {
        self.reports_admission = true;
        self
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

    fn failed_items(&self) -> u64 {
        self.proc.failed_items()
    }

    async fn handle_new_decorated_events(&self, events: Vec<Event>) -> Result<()> {
        let mut kept = Vec::with_capacity(events.len());
        for event in events {
            if self.filter.is_empty() || !self.filter.should_be_dropped(&event)? {
                kept.push(Arc::new(Queued { event, client: None }));
            }
        }
        self.proc.write(kept).await
    }

    async fn admit_decorated_event(&self, event: Event) -> (Admission, Result<()>) {
        if !self.reports_admission {
            return (Admission::Unknown, self.handle_new_decorated_event(event).await);
        }
        self.admit(Queued { event, client: None }).await
    }

    async fn admit_shared_meta_event(
        &self,
        event: Event,
        client: Arc<ClientMeta>,
    ) -> (Admission, Result<()>) {
        let queued = Queued {
            event,
            client: Some(client),
        };
        if !self.reports_admission {
            return match self
                .filter
                .should_be_dropped_with_client(&queued.event, queued.client())
            {
                Err(e) => (Admission::Unknown, Err(e)),
                Ok(true) => (Admission::Unknown, Ok(())),
                Ok(false) => (Admission::Unknown, self.proc.write(vec![Arc::new(queued)]).await),
            };
        }
        self.admit(queued).await
    }
}

impl BatchSink {
    async fn admit(&self, queued: Queued) -> (Admission, Result<()>) {
        match self
            .filter
            .should_be_dropped_with_client(&queued.event, queued.client())
        {
            Err(e) => return (Admission::Rejected, Err(e)),
            Ok(true) => return (Admission::Filtered, Ok(())),
            Ok(false) => {}
        }
        let queued_async = self.shipping == ShippingMethod::Async;
        match self.proc.write(vec![Arc::new(queued)]).await {
            Err(e) if queued_async || is_transient_write_error(&e) => (Admission::Rejected, Err(e)),
            Err(e) => (Admission::Unknown, Err(e)),
            Ok(()) if queued_async => (Admission::Admitted, Ok(())),
            Ok(()) => (Admission::Unknown, Ok(())),
        }
    }
}

pub fn decode<T: DeserializeOwned>(raw: &Option<serde_yaml::Value>) -> Result<T> {
    crate::config::from_value(raw.clone().unwrap_or_default())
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
        "" => bail!("sink type is required"),
        other => match registered(other) {
            Some(factory) => factory(cfg, shipping)?,
            None => return Err(anyhow!("sink type {other} is unknown")),
        },
    };
    Ok(sink)
}

pub type SinkFactory = fn(&Config, ShippingMethod) -> Result<Arc<dyn Sink>>;

type Registry = HashMap<&'static str, SinkFactory>;

static EXTRA_SINKS: std::sync::LazyLock<parking_lot::RwLock<Registry>> =
    std::sync::LazyLock::new(Default::default);

/// Registers a sink type implemented outside this crate, such as `clickhouse`.
pub fn register_sink(sink_type: &'static str, factory: SinkFactory) {
    EXTRA_SINKS.write().insert(sink_type, factory);
}

fn registered(sink_type: &str) -> Option<SinkFactory> {
    EXTRA_SINKS.read().get(sink_type).copied()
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

    fn event(name: xatu_proto::xatu::event::Name) -> Event {
        Arc::new(DecoratedEvent {
            event: Some(xatu_proto::xatu::Event {
                name: name as i32,
                ..Default::default()
            }),
            ..Default::default()
        })
    }

    fn xatu_sink(shipping: ShippingMethod, filter: &EventFilterConfig) -> BatchSink {
        let config = xatu::Config {
            address: "127.0.0.1:1".into(),
            max_queue_size: 1,
            max_export_batch_size: 1,
            ..Default::default()
        };
        xatu::new("x", config, filter, shipping).unwrap()
    }

    #[tokio::test]
    async fn xatu_sinks_report_queue_admission() {
        use xatu_proto::xatu::event::Name;
        let filter = EventFilterConfig {
            event_names: vec!["OTEL_PQ_CONTEXT".into()],
            ..Default::default()
        };
        let sink = xatu_sink(ShippingMethod::Async, &filter);
        let (admission, result) = sink.admit_decorated_event(event(Name::OtelClContext)).await;
        assert_eq!(admission, Admission::Filtered);
        assert!(result.is_ok());

        let (admission, result) = sink.admit_decorated_event(event(Name::OtelPqContext)).await;
        assert_eq!(admission, Admission::Admitted);
        assert!(result.is_ok());

        let (admission, result) = sink.admit_decorated_event(event(Name::OtelPqContext)).await;
        assert_eq!(admission, Admission::Rejected);
        let err = result.unwrap_err();
        assert_eq!(err.to_string(), "queue is full");
        assert!(is_transient_write_error(&err));

        sink.stop().await.unwrap();
        let (admission, result) = sink.admit_decorated_event(event(Name::OtelPqContext)).await;
        assert_eq!(admission, Admission::Rejected);
        assert_eq!(result.unwrap_err().to_string(), "processor is shutting down");
    }

    #[tokio::test]
    async fn sync_and_non_xatu_sinks_leave_admission_unknown() {
        use xatu_proto::xatu::event::Name;
        let sink = xatu_sink(ShippingMethod::Sync, &EventFilterConfig::default());
        sink.stop().await.unwrap();
        let (admission, result) = sink.admit_decorated_event(event(Name::OtelPqContext)).await;
        assert_eq!(admission, Admission::Rejected);
        assert!(is_transient_write_error(&result.unwrap_err()));

        let stdout = stdout::new(
            "s",
            decode(&None).unwrap(),
            &EventFilterConfig::default(),
            ShippingMethod::Async,
        )
        .unwrap();
        let (admission, result) = stdout.admit_decorated_event(event(Name::OtelPqContext)).await;
        assert_eq!(admission, Admission::Unknown);
        assert!(result.is_ok());
    }

    #[test]
    fn unknown_and_missing_sink_types_are_rejected() {
        assert_eq!(error("name: a\n"), "sink type is required");
        assert_eq!(error("{}"), "sink type is required");
        assert_eq!(error("type: unknown\n"), "sink type unknown is unknown");
        assert_eq!(error("type: s4\n"), "sink type s4 is unknown");
    }
}
