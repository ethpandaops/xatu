use std::{
    collections::HashMap,
    sync::{
        Arc, LazyLock, Mutex,
        atomic::{AtomicBool, AtomicI64, AtomicUsize, Ordering},
    },
    time::Duration,
};

use anyhow::{Result, bail};
use async_trait::async_trait;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    sync::{Notify, oneshot},
};
use tokio_util::sync::CancellationToken;
use tonic_health::pb::{
    HealthCheckRequest, health_check_response::ServingStatus, health_client::HealthClient,
};
use xatu_common::{
    output::{self, Event, Sink},
    processor::ShippingMethod,
};
use xatu_server::{
    http_ingester::parse_json_body,
    ingest::{self, Origin, Pipeline},
    store,
};

#[derive(Default)]
struct SinkState {
    created: AtomicUsize,
    failures: AtomicUsize,
    received: AtomicUsize,
    stopped: AtomicBool,
    stop_fails: AtomicBool,
    hold: AtomicBool,
    held: Notify,
    release: Notify,
}

static SINKS: LazyLock<Mutex<HashMap<String, Arc<SinkState>>>> = LazyLock::new(Mutex::default);

fn sink_state(name: &str) -> Arc<SinkState> {
    SINKS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .entry(name.to_string())
        .or_default()
        .clone()
}

struct TestSink {
    name: String,
    state: Arc<SinkState>,
}

#[async_trait]
impl Sink for TestSink {
    async fn start(&self) -> Result<()> {
        Ok(())
    }

    async fn stop(&self) -> Result<()> {
        self.state.stopped.store(true, Ordering::SeqCst);
        if self.state.stop_fails.load(Ordering::SeqCst) {
            bail!("flush failed");
        }
        Ok(())
    }

    fn sink_type(&self) -> &'static str {
        "test"
    }

    fn name(&self) -> &str {
        &self.name
    }

    async fn handle_new_decorated_events(&self, events: Vec<Event>) -> Result<()> {
        if self.state.hold.load(Ordering::SeqCst) {
            self.state.held.notify_one();
            self.state.release.notified().await;
        }
        if self.state.stopped.load(Ordering::SeqCst) {
            bail!("sink is stopped");
        }
        if self
            .state
            .failures
            .try_update(Ordering::SeqCst, Ordering::SeqCst, |n| n.checked_sub(1))
            .is_ok()
        {
            bail!("write failed");
        }
        self.state.received.fetch_add(events.len(), Ordering::SeqCst);
        Ok(())
    }
}

fn register_test_sink() {
    output::register_sink("test", |config: &output::Config, _: ShippingMethod| {
        let state = sink_state(&config.name);
        state.created.fetch_add(1, Ordering::SeqCst);
        Ok(Arc::new(TestSink {
            name: config.name.clone(),
            state,
        }))
    });
}

async fn pipeline(sink: &str, store: &str) -> Result<Pipeline> {
    pipeline_with_sinks(&[sink], store).await
}

async fn pipeline_with_sinks(sinks: &[&str], store: &str) -> Result<Pipeline> {
    register_test_sink();
    let outputs = sinks
        .iter()
        .map(|sink| format!("  - name: {sink}\n    type: test\n"))
        .collect::<Vec<_>>()
        .concat();
    let config: ingest::Config = serde_yaml::from_str(&format!("outputs:\n{outputs}clientNameSalt: salt\n"))?;
    let cache = store::Cache::new(&serde_yaml::from_str(store)?)?;
    let pipeline = Pipeline::new(
        "event-ingester",
        &config,
        Arc::new(AtomicI64::new(0)),
        None,
        Arc::new(cache),
    )?;
    pipeline.start().await?;
    Ok(pipeline)
}

const BLOCK: &[u8] = br#"{"events":[{"event":{"name":"BEACON_API_ETH_V2_BEACON_BLOCK_V2"},"meta":{"client":{"name":"c","BEACON_API_ETH_V2_BEACON_BLOCK_V2":{"version":"deneb"}}},"BEACON_API_ETH_V2_BEACON_BLOCK_V2":{"DENEB":{"state_root":"0x01"}}}]}"#;

#[tokio::test]
async fn a_block_whose_write_failed_is_accepted_when_resent() {
    let pipeline = pipeline("resent-block", "type: memory").await.unwrap();
    let sink = sink_state("resent-block");
    sink.failures.store(1, Ordering::SeqCst);
    let origin = Origin::default();
    let send = || pipeline.process_and_send("event-ingester", parse_json_body(BLOCK).unwrap(), None, &origin);

    assert!(send().await.is_err());
    assert_eq!(send().await.unwrap(), 1);
    assert_eq!(send().await.unwrap(), 0);
    assert_eq!(sink.received.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn stopping_the_pipeline_stops_every_sink_when_one_fails_to_stop() {
    let pipeline = pipeline_with_sinks(&["stop-fails", "stop-after-failure"], "type: memory")
        .await
        .unwrap();
    sink_state("stop-fails").stop_fails.store(true, Ordering::SeqCst);

    let err = pipeline.stop().await.unwrap_err();

    assert_eq!(err.to_string(), "failed to stop sink stop-fails: flush failed");
    assert!(sink_state("stop-after-failure").stopped.load(Ordering::SeqCst));
}

#[tokio::test(start_paused = true)]
async fn blocks_are_kept_when_the_block_cache_is_unreachable() {
    let pipeline = pipeline(
        "unreachable-cache",
        "type: redis-server\nconfig:\n  address: redis://127.0.0.1:1/0",
    )
    .await
    .unwrap();

    let ingested = pipeline
        .process_and_send(
            "event-ingester",
            parse_json_body(BLOCK).unwrap(),
            None,
            &Origin::default(),
        )
        .await
        .unwrap();

    assert_eq!(ingested, 1);
    assert_eq!(sink_state("unreachable-cache").received.load(Ordering::SeqCst), 1);
}

#[tokio::test]
#[ignore = "needs Redis at XATU_REDIS_TEST_URL (default redis://127.0.0.1:6379/0)"]
async fn concurrent_copies_of_a_block_are_stored_once_through_redis() {
    let url = std::env::var("XATU_REDIS_TEST_URL").unwrap_or_else(|_| "redis://127.0.0.1:6379/0".into());
    let prefix = format!("xatu-test-{}", rand::random::<u32>());
    let pipeline = pipeline(
        "concurrent-copies",
        &format!("type: redis-server\nconfig:\n  address: {url}\n  prefix: {prefix}"),
    )
    .await
    .unwrap();
    let origin = Origin::default();

    let sends = (0..32)
        .map(|_| pipeline.process_and_send("event-ingester", parse_json_body(BLOCK).unwrap(), None, &origin));
    let ingested: u64 = futures::future::try_join_all(sends).await.unwrap().iter().sum();

    assert_eq!(ingested, 1);
    assert_eq!(sink_state("concurrent-copies").received.load(Ordering::SeqCst), 1);
}

fn free_port() -> std::io::Result<u16> {
    Ok(std::net::TcpListener::bind("127.0.0.1:0")?.local_addr()?.port())
}

struct Server {
    shutdown: CancellationToken,
    task: tokio::task::JoinHandle<Result<()>>,
    grpc: u16,
    http: u16,
}

async fn server(sink: &str) -> Result<Server> {
    register_test_sink();
    let (grpc, http) = (free_port()?, free_port()?);
    let config = serde_yaml::from_str(&format!(
        "addr: 127.0.0.1:{grpc}\nntpServer: 127.0.0.1:1\nhttpIngester:\n  enabled: true\n  addr: 127.0.0.1:{http}\n\
         services:\n  eventIngester:\n    outputs:\n      - name: {sink}\n        type: test\n"
    ))?;
    let shutdown = CancellationToken::new();
    let (ready_tx, ready) = oneshot::channel();
    let task = tokio::spawn(xatu_server::service("test", config, shutdown.clone(), ready_tx)?);
    ready.await?;
    Ok(Server {
        shutdown,
        task,
        grpc,
        http,
    })
}

async fn post_events(port: u16) -> std::io::Result<String> {
    let body = r#"{"events":[]}"#;
    let mut conn = tokio::net::TcpStream::connect(("127.0.0.1", port)).await?;
    conn.write_all(
        format!(
            "POST /v1/events HTTP/1.1\r\nHost: x\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        )
        .as_bytes(),
    )
    .await?;
    let mut response = String::new();
    conn.read_to_string(&mut response).await?;
    Ok(response)
}

#[tokio::test(start_paused = true)]
async fn the_grpc_and_http_ingesters_share_their_sinks() {
    let server = server("shared").await.unwrap();

    server.shutdown.cancel();
    server.task.await.unwrap().unwrap();

    assert_eq!(sink_state("shared").created.load(Ordering::SeqCst), 1);
}

#[tokio::test(start_paused = true)]
async fn shutdown_lets_http_requests_in_flight_reach_the_sinks() {
    let server = server("http-in-flight").await.unwrap();
    let sink = sink_state("http-in-flight");
    sink.hold.store(true, Ordering::SeqCst);
    let request = tokio::spawn(post_events(server.http));
    sink.held.notified().await;

    server.shutdown.cancel();
    tokio::time::sleep(Duration::from_secs(1)).await;
    sink.release.notify_one();
    let response = tokio::time::timeout(Duration::from_secs(60), request)
        .await
        .expect("the request did not finish")
        .unwrap()
        .unwrap();

    assert!(response.starts_with("HTTP/1.1 202"), "{response}");
    tokio::time::timeout(Duration::from_secs(60), server.task)
        .await
        .expect("the server did not stop")
        .unwrap()
        .unwrap();
    assert!(sink.stopped.load(Ordering::SeqCst));
}

#[tokio::test(start_paused = true)]
async fn shutdown_ends_health_watch_streams() {
    let server = server("health-watch").await.unwrap();
    let channel = tonic::transport::Channel::from_shared(format!("http://127.0.0.1:{}", server.grpc))
        .unwrap()
        .connect()
        .await
        .unwrap();
    let mut client = HealthClient::new(channel);
    let mut watch = client
        .watch(HealthCheckRequest::default())
        .await
        .unwrap()
        .into_inner();
    let first = watch.message().await.unwrap().unwrap().status;

    server.shutdown.cancel();
    let after = tokio::time::timeout(Duration::from_secs(60), async {
        let mut after = Vec::new();
        while let Some(update) = watch.message().await? {
            after.push(update.status);
        }
        Ok::<_, tonic::Status>(after)
    })
    .await
    .expect("the Watch stream did not end")
    .unwrap();

    assert_eq!(first, ServingStatus::Serving as i32);
    assert_eq!(after, [ServingStatus::NotServing as i32]);
    tokio::time::timeout(Duration::from_secs(60), server.task)
        .await
        .expect("the server did not stop")
        .unwrap()
        .unwrap();
}
