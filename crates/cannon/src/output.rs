use std::sync::Arc;

use anyhow::{Result, anyhow};
use prometheus::CounterVec;
use prost::Message;
use xatu_clickhouse::sink::{ClickHouseSink, SINK_TYPE as CLICKHOUSE, SinkConfig};
use xatu_common::{
    metrics,
    output::{self, Sink},
    processor::ShippingMethod,
};
use xatu_proto::xatu::{DecoratedEvent, event::Name};

const CLICKHOUSE_METRICS_SUBSYSTEM: &str = "cannon";
const CLICKHOUSE_TABLE_PREFIXES: &[&str] = &["canonical_"];
const ROWS_PER_SEND: usize = 200_000;
/// What one send may weigh, as encoded events. An insert has to land within the
/// output's query timeout, and rows differ in width by a factor of twenty: 200k transaction rows
/// are about 300 MB, which a slow cluster never takes in time, so the range would fail and be
/// collected again for ever.
const BYTES_PER_SEND: usize = 16 * 1024 * 1024;

pub(crate) fn create_sinks(outputs: &[output::Config]) -> Result<Vec<Arc<dyn Sink>>> {
    outputs
        .iter()
        .map(|out| {
            if out.sink_type != CLICKHOUSE {
                return output::new_sink(out, ShippingMethod::Sync);
            }
            let mut config: SinkConfig =
                output::decode(&out.config).map_err(|e| anyhow!("decoding clickhouse sink config: {e}"))?;
            if config.metrics_subsystem.is_empty() {
                config.metrics_subsystem = CLICKHOUSE_METRICS_SUBSYSTEM.into();
            }
            if config.restrict_to_table_prefixes.is_empty() {
                config.restrict_to_table_prefixes =
                    CLICKHOUSE_TABLE_PREFIXES.iter().map(|p| (*p).into()).collect();
            }
            let shipping = out.shipping_method.unwrap_or(ShippingMethod::Sync);
            let sink: Arc<dyn Sink> =
                Arc::new(ClickHouseSink::new(&out.name, &config, &out.filter, shipping)?);
            Ok(sink)
        })
        .collect()
}

pub(crate) struct Output {
    sinks: Vec<Arc<dyn Sink>>,
    network: String,
    decorated: CounterVec,
}

impl Output {
    pub(crate) fn new(sinks: Vec<Arc<dyn Sink>>, network: String) -> Self {
        Self {
            sinks,
            network,
            decorated: metrics::counter_vec(
                "xatu_cannon_decorated_event_total",
                "Total number of decorated events created by the cannon",
                &["type", "network"],
            ),
        }
    }

    pub(crate) async fn send(&self, events: Vec<DecoratedEvent>) -> Result<()> {
        self.send_rows(events, 1).await
    }

    pub(crate) async fn send_rows(&self, events: Vec<DecoratedEvent>, rows_per_event: usize) -> Result<()> {
        let per_send = (ROWS_PER_SEND / rows_per_event.max(1)).max(1);
        let mut part = Vec::new();
        let mut bytes = 0;
        for event in events {
            let size = event.encoded_len();
            if !part.is_empty() && (part.len() == per_send || bytes + size > BYTES_PER_SEND) {
                self.send_part(std::mem::take(&mut part)).await?;
                bytes = 0;
            }
            bytes += size;
            part.push(event);
        }
        if part.is_empty() {
            return Ok(());
        }
        self.send_part(part).await
    }

    async fn send_part(&self, events: Vec<DecoratedEvent>) -> Result<()> {
        let names: Vec<&str> = events
            .iter()
            .map(|e| {
                e.event
                    .as_ref()
                    .and_then(|ev| Name::try_from(ev.name).ok())
                    .map_or("", |n| n.as_str_name())
            })
            .collect();
        let events: Vec<Arc<DecoratedEvent>> = events.into_iter().map(Arc::new).collect();
        let sends: Vec<_> = self
            .sinks
            .iter()
            .map(|s| s.handle_new_decorated_events(events.clone()))
            .collect();
        drop(events);
        let results = futures::future::join_all(sends).await;
        let mut errors = Vec::new();
        for (sink, res) in self.sinks.iter().zip(results) {
            if let Err(e) = res {
                errors.push(format!(
                    "failed to handle new decorated events in sink {}: {e:#}",
                    sink.name()
                ));
            }
        }
        if !errors.is_empty() {
            return Err(anyhow!(errors.join("\n")));
        }
        for name in names {
            self.decorated.with_label_values(&[name, &self.network]).inc();
        }
        Ok(())
    }

    pub(crate) async fn stop(&self, timeout: std::time::Duration) -> Result<()> {
        let deadline = tokio::time::Instant::now() + timeout;
        let mut errors = Vec::new();
        for s in &self.sinks {
            let stopped = tokio::time::timeout_at(deadline, s.stop())
                .await
                .unwrap_or_else(|_| Err(anyhow!("context deadline exceeded")));
            if let Err(e) = stopped {
                let e = format!("sink {}: {e}", s.name());
                tracing::error!(error = %e, "Shutdown step failed");
                errors.push(e);
            }
        }
        if errors.is_empty() {
            Ok(())
        } else {
            Err(anyhow!(errors.join("\n")))
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use xatu_common::output::Event;

    use super::*;

    #[derive(Default)]
    struct Recorder(Mutex<Vec<usize>>);

    #[async_trait::async_trait]
    impl Sink for Recorder {
        async fn start(&self) -> Result<()> {
            Ok(())
        }
        async fn stop(&self) -> Result<()> {
            Ok(())
        }
        fn sink_type(&self) -> &'static str {
            "recorder"
        }
        fn name(&self) -> &'static str {
            "recorder"
        }
        async fn handle_new_decorated_events(&self, events: Vec<Event>) -> Result<()> {
            self.0.lock().unwrap().push(events.len());
            Ok(())
        }
    }

    #[tokio::test]
    async fn large_sends_reach_sinks_in_parts_of_at_most_200k_rows() {
        let recorder = Arc::new(Recorder::default());
        let output = Output::new(vec![recorder.clone()], "mocknet".into());
        output
            .send(vec![DecoratedEvent::default(); 450_001])
            .await
            .unwrap();
        output
            .send(vec![DecoratedEvent::default(); 200_000])
            .await
            .unwrap();
        output
            .send_rows(vec![DecoratedEvent::default(); 4_500], 100)
            .await
            .unwrap();
        assert_eq!(
            *recorder.0.lock().unwrap(),
            [200_000, 200_000, 50_001, 200_000, 2_000, 2_000, 500]
        );
    }

    #[tokio::test]
    async fn wide_events_reach_sinks_in_parts_of_at_most_16_mib() {
        let recorder = Arc::new(Recorder::default());
        let output = Output::new(vec![recorder.clone()], "mocknet".into());
        let wide = DecoratedEvent {
            meta: Some(xatu_proto::xatu::Meta {
                client: Some(xatu_proto::xatu::ClientMeta {
                    name: "x".repeat(1024 * 1024),
                    ..Default::default()
                }),
                ..Default::default()
            }),
            ..Default::default()
        };
        assert!(wide.encoded_len() > 1024 * 1024);

        output.send_rows(vec![wide; 40], 100).await.unwrap();

        assert_eq!(*recorder.0.lock().unwrap(), [15, 15, 10]);
    }
}
