use std::collections::HashSet;
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use anyhow::{Result, anyhow, bail};
use axum::http::StatusCode;
use axum::response::IntoResponse;
use axum::routing::get;
use axum::{Json, Router};
use tokio::sync::watch;
use tokio::task::JoinSet;

use crate::config::Config;
use crate::metrics::Metrics;
use crate::source::dlq::RejectSink;
use crate::source::lag::{self, LagTarget, LagTargets};
use crate::source::output::{GroupRetryConfig, Output, RetryGates};
use crate::source::stream::TopicStream;
use crate::source::{discover_topics, start_offsets};
use xatu_clickhouse::Writer;
use xatu_clickhouse::route::Route;
use xatu_clickhouse::router::Engine;
use xatu_clickhouse::telemetry::{self, LogSampler};

struct Shared {
    config: Config,
    metrics: Arc<Metrics>,
    router: Arc<Engine>,
    writer: Arc<Writer>,
    reject: Option<Arc<RejectSink>>,
    retry_gates: Arc<RetryGates>,
    shutdown: watch::Receiver<bool>,
}

impl Shared {
    fn stream(&self, topic: &str, start_offset: &str, dynamic: bool) -> Result<TopicStream> {
        let kcfg = self.config.kafka.apply_topic_override(topic);
        if self.config.kafka.topic_overrides.contains_key(topic) {
            let period = nanos(kcfg.output_batch_period.get());
            if dynamic {
                tracing::info!(
                    component = COMPONENT,
                    topic,
                    outputBatchCount = kcfg.output_batch_count,
                    outputBatchPeriod = period,
                    maxInFlight = kcfg.max_in_flight,
                    "Applied per-topic batch overrides for dynamically discovered topic"
                );
            } else {
                tracing::info!(
                    component = COMPONENT,
                    topic,
                    outputBatchCount = kcfg.output_batch_count,
                    outputBatchPeriod = period,
                    maxInFlight = kcfg.max_in_flight,
                    "Applied per-topic batch overrides"
                );
            }
        }
        let writer = &self.config.clickhouse.writer;
        let output = Arc::new(Output {
            topic: topic.to_string(),
            encoding: kcfg.encoding.clone(),
            router: self.router.clone(),
            writer: self.writer.clone(),
            metrics: self.metrics.clone(),
            reject: self.reject.clone(),
            output_batch_count: usize::try_from(kcfg.output_batch_count).unwrap_or(0),
            sampler: LogSampler::new(Duration::from_secs(30)),
            group_retry: GroupRetryConfig {
                max_attempts: writer.group_retry_max_attempts,
                base_delay: writer.group_retry_base_delay.get(),
                max_delay: writer.group_retry_max_delay.get(),
            },
            retry_gates: self.retry_gates.clone(),
            shutdown: self.shutdown.clone(),
        });
        self.metrics
            .output_max_in_flight
            .with_label_values(&[topic])
            .set(kcfg.max_in_flight as f64);
        TopicStream::new(topic, kcfg, start_offset, output)
    }
}

const COMPONENT: &str = "consumoor";

fn watch_lag(targets: &LagTargets, stream: &TopicStream) {
    targets
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .push(LagTarget {
            topic: stream.topic.clone(),
            group: stream.group.clone(),
            consumer: stream.consumer.clone(),
        });
}

fn nanos(d: Duration) -> u64 {
    u64::try_from(d.as_nanos()).unwrap_or(u64::MAX)
}

fn listen_error(addr: &str, e: &std::io::Error) -> anyhow::Error {
    let text = e.to_string();
    let text = text.split(" (os error").next().unwrap_or(&text).to_lowercase();
    let text = if e.kind() == std::io::ErrorKind::AddrInUse {
        "address already in use".to_string()
    } else {
        text
    };
    anyhow!("listen tcp {addr}: bind: {text}")
}

async fn wait_for_signal() {
    let ctrl_c = tokio::signal::ctrl_c();
    #[cfg(unix)]
    {
        let Ok(mut term) = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) else {
            let _ = ctrl_c.await;
            return;
        };
        tokio::select! {
            _ = ctrl_c => {}
            _ = term.recv() => {}
        }
    }
    #[cfg(not(unix))]
    {
        let _ = ctrl_c.await;
    }
}

fn health_router(writer: Arc<Writer>) -> Router {
    Router::new()
        .route("/metrics", get(|| async { xatu_common::metrics::gather_text() }))
        .route(
            "/healthz",
            get(|| async {
                (
                    StatusCode::OK,
                    [("content-type", "application/json")],
                    "{\"status\":\"ok\"}\n",
                )
            }),
        )
        .route(
            "/readyz",
            get(move || {
                let writer = writer.clone();
                async move {
                    match writer.ping().await {
                        Ok(()) => (
                            StatusCode::OK,
                            [("content-type", "application/json")],
                            "{\"status\":\"ok\"}\n".to_string(),
                        )
                            .into_response(),
                        Err(e) => (
                            StatusCode::SERVICE_UNAVAILABLE,
                            Json(serde_json::json!({"status": "not ready", "error": e.to_string()})),
                        )
                            .into_response(),
                    }
                }
            }),
        )
}

pub(crate) async fn run(config: Config) -> Result<()> {
    config.validate().map_err(|e| anyhow!("invalid config: {e}"))?;
    let _otel =
        xatu_common::observability::setup(&config.tracing, "xatu-consumoor", &xatu_common::version::short())?;
    if let Some(addr) = &config.pprof_addr {
        tracing::info!(component = COMPONENT, addr = %addr, "Starting pprof server");
        xatu_common::pprof::serve(addr).await?;
    }
    let metrics = Metrics::new(COMPONENT);
    let writer_metrics = telemetry::Metrics::new("xatu", COMPONENT);
    let mut writer = Writer::new(&config.clickhouse, writer_metrics.clone())
        .map_err(|e| anyhow!("creating clickhouse writer: {e}"))?;
    let routes: Vec<Arc<dyn Route>> = xatu_clickhouse::route::all().into_iter().map(Arc::from).collect();
    let disabled = config.disabled_event_enums()?;
    let router = Arc::new(Engine::new(&routes, &disabled, Some(writer_metrics)));
    writer.register_routes(&routes);
    let writer = Arc::new(writer);

    let topics = discover_topics(&config.kafka)
        .await
        .map_err(|e| anyhow!("discovering kafka topics: {e}"))?;
    if topics.is_empty() {
        if config.kafka.topic_refresh_interval.get().is_zero() {
            bail!("no kafka topics matched patterns {:?}", config.kafka.topics);
        }
        tracing::warn!(
            component = COMPONENT,
            "No topics matched at startup — topic watcher will discover them dynamically"
        );
    } else {
        tracing::info!(component = COMPONENT, topics = ?topics, count = topics.len(), "Discovered Kafka topics for per-topic streams");
    }
    let offsets = start_offsets(&config.kafka, &topics, SystemTime::now())
        .await
        .map_err(|e| anyhow!("choosing start offsets: {e}"))?;

    if config.kafka.rejected_topic.trim().is_empty() {
        tracing::warn!(
            component = COMPONENT,
            "No rejectedTopic configured — decode errors and permanent write failures will block Kafka offset advancement (messages will be redelivered indefinitely). Configure kafka.rejectedTopic to enable dead letter queue"
        );
    }
    let reject = RejectSink::new(&config.kafka)
        .map_err(|e| anyhow!("creating reject sink: {e}"))?
        .map(Arc::new);

    let (shutdown_tx, shutdown_rx) = watch::channel(false);
    let shared = Arc::new(Shared {
        config: config.clone(),
        metrics: metrics.clone(),
        router,
        writer: writer.clone(),
        reject,
        retry_gates: Arc::default(),
        shutdown: shutdown_rx.clone(),
    });

    let mut streams = Vec::new();
    for topic in &topics {
        let start = offsets
            .get(topic)
            .cloned()
            .unwrap_or_else(|| config.kafka.offset_default.clone());
        if start != config.kafka.offset_default {
            tracing::info!(component = COMPONENT, topic = %topic, start_offset = %start, "Topic is newer than newTopicMaxAge, reading it from the earliest offset when its group has no committed offset");
        }
        let s = shared
            .stream(topic, &start, false)
            .map_err(|e| anyhow!("creating stream for topic {topic:?}: {e}"))?;
        streams.push(Arc::new(s));
    }
    for t in config.kafka.topic_overrides.keys() {
        if !topics.contains(t) {
            tracing::warn!(component = COMPONENT, topic = %t, "Topic override configured but no matching topic was discovered — check for typos");
        }
    }

    writer
        .start()
        .await
        .map_err(|e| anyhow!("starting clickhouse writer: {e}"))?;
    tracing::info!(
        component = COMPONENT,
        streams = streams.len(),
        "Consumoor started (per-topic streams)"
    );

    let mut tasks: JoinSet<Result<()>> = JoinSet::new();
    tracing::info!(component = COMPONENT, addr = %config.metrics_addr, "Starting metrics server");
    let addr = xatu_common::metrics::normalize_addr(&config.metrics_addr);
    let listener = tokio::net::TcpListener::bind(&addr)
        .await
        .map_err(|e| listen_error(&config.metrics_addr, &e))?;
    let app = health_router(writer.clone());
    let mut http_shutdown = shutdown_rx.clone();
    tasks.spawn(async move {
        axum::serve(listener, app)
            .with_graceful_shutdown(async move {
                let _ = http_shutdown.wait_for(|stop| *stop).await;
            })
            .await?;
        Ok(())
    });

    let lag_targets = LagTargets::default();
    for s in &streams {
        watch_lag(&lag_targets, s);
        tracing::info!(component = COMPONENT, topic = %s.topic, "Starting stream");
        let s = s.clone();
        let rx = shutdown_rx.clone();
        let topic = s.topic.clone();
        tasks.spawn(async move {
            s.run(rx)
                .await
                .map_err(|e| anyhow!("running stream for topic {topic:?}: {e}"))
        });
    }
    if !config.kafka.lag_poll_interval.get().is_zero() {
        let targets = lag_targets.clone();
        let m = metrics.clone();
        let rx = shutdown_rx.clone();
        let interval = config.kafka.lag_poll_interval.get();
        tasks.spawn(async move {
            lag::run(targets, interval, m, rx).await;
            Ok(())
        });
    }

    let (new_stream_tx, mut new_stream_rx) = tokio::sync::mpsc::unbounded_channel::<Arc<TopicStream>>();
    if !config.kafka.topic_refresh_interval.get().is_zero() {
        let shared = shared.clone();
        let known: HashSet<String> = topics.iter().cloned().collect();
        let mut rx = shutdown_rx.clone();
        let tx = new_stream_tx.clone();
        tasks.spawn(async move {
            let interval = shared.config.kafka.topic_refresh_interval.get();
            tracing::info!(component = COMPONENT, interval = nanos(interval), "Starting topic discovery watcher");
            let mut active = known.clone();
            let mut previous = known;
            let mut ticker = tokio::time::interval(interval);
            loop {
                tokio::select! {
                    _ = ticker.tick() => {}
                    _ = rx.wait_for(|stop| *stop) => {
                        tracing::info!(component = COMPONENT, "Topic discovery watcher stopped");
                        return Ok(());
                    }
                }
                let discovered = tokio::select! {
                    d = discover_topics(&shared.config.kafka) => d,
                    _ = rx.wait_for(|stop| *stop) => {
                        tracing::info!(component = COMPONENT, "Topic discovery watcher stopped");
                        return Ok(());
                    }
                };
                let current = match discovered {
                    Ok(t) => t,
                    Err(e) => {
                        tracing::warn!(component = COMPONENT, error = %e, "Topic discovery failed");
                        continue;
                    }
                };
                shared.metrics.active_topics.set(current.len() as f64);
                let new: Vec<String> = current
                    .iter()
                    .filter(|t| !previous.contains(*t))
                    .cloned()
                    .collect();
                let offsets = tokio::select! {
                    o = start_offsets(&shared.config.kafka, &new, SystemTime::now()) => o,
                    _ = rx.wait_for(|stop| *stop) => {
                        tracing::info!(component = COMPONENT, "Topic discovery watcher stopped");
                        return Ok(());
                    }
                };
                let offsets = match offsets {
                    Ok(o) => o,
                    Err(e) => {
                        tracing::warn!(component = COMPONENT, error = %e, "Choosing start offsets for new topics failed");
                        continue;
                    }
                };
                for t in &new {
                    let start = offsets.get(t).cloned().unwrap_or_else(|| shared.config.kafka.offset_default.clone());
                    tracing::info!(component = COMPONENT, topic = %t, start_offset = %start, "Discovered new topic matching pattern");
                    if !active.insert(t.clone()) {
                        continue;
                    }
                    match shared.stream(t, &start, true) {
                        Ok(s) => {
                            tracing::info!(component = COMPONENT, topic = %t, "Starting stream for dynamically discovered topic");
                            let _ = tx.send(Arc::new(s));
                        }
                        Err(e) => {
                            tracing::error!(component = COMPONENT, topic = %t, error = %e, "Failed to create stream for dynamically discovered topic");
                            active.remove(t);
                        }
                    }
                }
                let current_set: HashSet<String> = current.into_iter().collect();
                for t in previous.difference(&current_set) {
                    tracing::warn!(component = COMPONENT, topic = %t, "Previously matched topic no longer found");
                }
                previous = current_set;
            }
        });
    }
    drop(new_stream_tx);

    let mut result: Result<()> = Ok(());
    let signal = wait_for_signal();
    tokio::pin!(signal);
    loop {
        tokio::select! {
            () = &mut signal => break,
            Some(s) = new_stream_rx.recv() => {
                watch_lag(&lag_targets, &s);
                let rx = shutdown_rx.clone();
                let topic = s.topic.clone();
                tasks.spawn(async move {
                    s.run(rx).await.map_err(|e| anyhow!("running stream for topic {topic:?}: {e}"))
                });
            }
            Some(joined) = tasks.join_next() => {
                match joined {
                    Ok(Ok(())) => {}
                    Ok(Err(e)) => { result = Err(e); break; }
                    Err(e) => { result = Err(anyhow!("task failed: {e}")); break; }
                }
            }
        }
    }
    let _ = shutdown_tx.send(true);
    let drained = tokio::time::timeout(config.kafka.shutdown_timeout.get(), async {
        while let Some(joined) = tasks.join_next().await {
            if let Ok(Err(e)) = joined
                && result.is_ok()
            {
                result = Err(e);
            }
        }
    })
    .await;
    if drained.is_err() {
        tracing::warn!(
            component = COMPONENT,
            "Timed out waiting for streams to stop; abandoning them"
        );
        tasks.abort_all();
    }
    tracing::info!(component = COMPONENT, "Stopping consumoor");
    writer.stop().await;
    tracing::info!(component = COMPONENT, "Consumoor stopped");
    result
}

#[cfg(test)]
mod tests {
    use axum::body::Body;
    use axum::http::Request;
    use tower::ServiceExt as _;
    use xatu_clickhouse::config::ClickHouseConfig;

    use super::*;

    #[tokio::test]
    async fn readyz_reports_an_unreachable_clickhouse_as_json() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        drop(listener);
        let cfg: ClickHouseConfig = serde_yaml::from_str(&format!(
            "dsn: clickhouse://default@127.0.0.1:{port}/default\nwriter: {{maxRetries: 0, dialTimeout: 1s}}"
        ))
        .unwrap();
        let writer = Arc::new(Writer::new(&cfg, telemetry::Metrics::new("xatu", "readyz_test")).unwrap());
        let ping_error = writer.ping().await.unwrap_err().to_string();

        let response = health_router(writer)
            .oneshot(Request::get("/readyz").body(Body::empty()).unwrap())
            .await
            .unwrap();

        assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(response.headers()["content-type"], "application/json");
        let body = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        let body: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(
            body,
            serde_json::json!({"status": "not ready", "error": ping_error})
        );
    }
}
