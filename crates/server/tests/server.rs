use std::{
    collections::{HashMap, HashSet},
    sync::{
        Arc, LazyLock, Mutex, PoisonError,
        atomic::{AtomicBool, AtomicI64, AtomicU32, AtomicUsize, Ordering},
    },
    time::Duration,
};

use anyhow::{Result, bail};
use async_trait::async_trait;
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    sync::{Notify, oneshot, watch},
};
use tokio_util::sync::CancellationToken;
use tonic_health::pb::{
    HealthCheckRequest, health_check_response::ServingStatus, health_client::HealthClient,
};
use xatu_common::{
    output::{self, Event, Sink},
    processor::ShippingMethod,
};
use xatu_proto::xatu::{CreateEventsRequest, event_ingester_client::EventIngesterClient};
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
        .unwrap_or_else(PoisonError::into_inner)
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

const TWO_BLOCKS: &[u8] = br#"{"events":[{"event":{"name":"BEACON_API_ETH_V2_BEACON_BLOCK_V2"},"meta":{"client":{"name":"c","BEACON_API_ETH_V2_BEACON_BLOCK_V2":{"version":"deneb"}}},"BEACON_API_ETH_V2_BEACON_BLOCK_V2":{"DENEB":{"state_root":"0x01"}}},{"event":{"name":"BEACON_API_ETH_V2_BEACON_BLOCK_V2"},"meta":{"client":{"name":"c","BEACON_API_ETH_V2_BEACON_BLOCK_V2":{"version":"deneb"}}},"BEACON_API_ETH_V2_BEACON_BLOCK_V2":{"DENEB":{"state_root":"0x02"}}}]}"#;

#[derive(Default)]
struct FakeRedis {
    keys: Mutex<HashSet<String>>,
    delete_seen: Notify,
}

/// Serves `SET .. NX` and `DEL` on one key set, holding each `DEL` until `deletes` is true.
async fn fake_redis(redis: Arc<FakeRedis>, deletes: watch::Receiver<bool>) -> std::io::Result<u16> {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let port = listener.local_addr()?.port();
    tokio::spawn(async move {
        while let Ok((stream, _)) = listener.accept().await {
            let (redis, mut deletes) = (redis.clone(), deletes.clone());
            tokio::spawn(async move {
                let (read, mut write) = stream.into_split();
                let mut lines = BufReader::new(read).lines();
                while let Ok(Some(header)) = lines.next_line().await {
                    let Some(argc) = header.strip_prefix('*').and_then(|n| n.parse::<usize>().ok()) else {
                        return;
                    };
                    let mut args = Vec::with_capacity(argc);
                    for _ in 0..argc {
                        let (Ok(Some(_)), Ok(Some(arg))) = (lines.next_line().await, lines.next_line().await)
                        else {
                            return;
                        };
                        args.push(arg);
                    }
                    let command = args.first().map_or_else(String::new, |c| c.to_ascii_uppercase());
                    let key = args.get(1).cloned().unwrap_or_default();
                    let reply: &[u8] = match command.as_str() {
                        "SET"
                            if redis
                                .keys
                                .lock()
                                .unwrap_or_else(PoisonError::into_inner)
                                .insert(key.clone()) =>
                        {
                            b"+OK\r\n"
                        }
                        "SET" => b"$-1\r\n",
                        "DEL" => {
                            redis.delete_seen.notify_one();
                            let _ = deletes.wait_for(|open| *open).await;
                            redis
                                .keys
                                .lock()
                                .unwrap_or_else(PoisonError::into_inner)
                                .remove(&key);
                            b":1\r\n"
                        }
                        _ => b"+OK\r\n",
                    };
                    if write.write_all(reply).await.is_err() {
                        return;
                    }
                }
            });
        }
    });
    Ok(port)
}

#[tokio::test]
async fn a_failed_request_cancelled_while_releasing_its_blocks_still_releases_them() {
    let redis = Arc::new(FakeRedis::default());
    let (deletes, held) = watch::channel(false);
    let port = fake_redis(redis.clone(), held).await.unwrap();
    let pipeline = pipeline(
        "cancelled-release",
        &format!("type: redis-server\nconfig:\n  address: redis://127.0.0.1:{port}/0"),
    )
    .await
    .unwrap();
    sink_state("cancelled-release")
        .failures
        .store(1, Ordering::SeqCst);
    let origin = Origin::default();
    let send = || {
        pipeline.process_and_send(
            "event-ingester",
            parse_json_body(TWO_BLOCKS).unwrap(),
            None,
            &origin,
        )
    };

    tokio::select! {
        res = send() => unreachable!("the release is held: {res:?}"),
        () = redis.delete_seen.notified() => {}
    }
    deletes.send_replace(true);
    tokio::time::timeout(Duration::from_secs(10), async {
        while !redis.keys.lock().unwrap().is_empty() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("the blocks are still claimed");

    assert_eq!(send().await.unwrap(), 2);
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

struct Server {
    shutdown: CancellationToken,
    task: tokio::task::JoinHandle<Result<()>>,
    grpc: u16,
    http: u16,
}

const PORTS_BELOW_THE_EPHEMERAL_RANGE: std::ops::Range<u32> = 20_000..32_000;

fn two_free_ports() -> std::io::Result<(u16, u16)> {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let span = PORTS_BELOW_THE_EPHEMERAL_RANGE.end - PORTS_BELOW_THE_EPHEMERAL_RANGE.start;
    let mut free = Vec::with_capacity(2);
    for _ in 0..span {
        let offset = (std::process::id().wrapping_mul(61) + NEXT.fetch_add(1, Ordering::Relaxed)) % span;
        let port = u16::try_from(PORTS_BELOW_THE_EPHEMERAL_RANGE.start + offset).unwrap_or_default();
        if std::net::TcpListener::bind(("127.0.0.1", port)).is_ok() {
            free.push(port);
            if let [grpc, http] = free[..] {
                return Ok((grpc, http));
            }
        }
    }
    Err(std::io::Error::from(std::io::ErrorKind::AddrInUse))
}

async fn server(sink: &str) -> Result<Server> {
    register_test_sink();
    let (grpc, http) = two_free_ports()?;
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
    let body = std::str::from_utf8(BLOCK).unwrap_or_default();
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
    assert_eq!(sink.received.load(Ordering::SeqCst), 1);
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

#[tokio::test(start_paused = true)]
async fn grpc_calls_that_end_after_the_drain_deadline_get_their_response() {
    for i in 0..20 {
        let name = format!("grpc-drain-{i}");
        let server = server(&name).await.unwrap();
        let sink = sink_state(&name);
        sink.hold.store(true, Ordering::SeqCst);
        let mut client = EventIngesterClient::connect(format!("http://127.0.0.1:{}", server.grpc))
            .await
            .unwrap();
        let request = tokio::spawn(async move {
            client
                .create_events(CreateEventsRequest {
                    events: parse_json_body(BLOCK).unwrap(),
                })
                .await
        });
        sink.held.notified().await;

        server.shutdown.cancel();
        tokio::time::sleep(Duration::from_secs(6)).await;
        sink.release.notify_one();
        let response = tokio::time::timeout(Duration::from_secs(60), request)
            .await
            .expect("the call did not finish")
            .unwrap();

        assert!(response.is_ok(), "iteration {i}: {response:?}");
        tokio::time::timeout(Duration::from_secs(60), server.task)
            .await
            .expect("the server did not stop")
            .unwrap()
            .unwrap();
    }
}

#[tokio::test(start_paused = true)]
async fn the_clock_drift_sync_stops_with_the_server() {
    register_test_sink();
    let ntp = tokio::net::UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let config = serde_yaml::from_str(&format!(
        "addr: 127.0.0.1:{}\nntpServer: {}\nservices:\n  eventIngester:\n    outputs:\n      - name: clock-drift\n        type: test\n",
        two_free_ports().unwrap().0,
        ntp.local_addr().unwrap()
    ))
    .unwrap();
    let shutdown = CancellationToken::new();
    let (ready_tx, ready) = oneshot::channel();
    let task = tokio::spawn(xatu_server::service("test", config, shutdown.clone(), ready_tx).unwrap());
    ready.await.unwrap();

    shutdown.cancel();
    task.await.unwrap().unwrap();
    tokio::time::sleep(Duration::from_mins(15)).await;

    let mut requests = 0;
    while ntp.try_recv_from(&mut [0; 48]).is_ok() {
        requests += 1;
    }
    assert!(requests <= 1, "{requests} SNTP requests");
}
