use std::{
    collections::HashMap,
    sync::{
        Arc, LazyLock, Mutex,
        atomic::{AtomicBool, AtomicI64, AtomicUsize, Ordering},
    },
};

use anyhow::{Result, bail};
use async_trait::async_trait;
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
    failures: AtomicUsize,
    received: AtomicUsize,
    stopped: AtomicBool,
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
        Ok(())
    }

    fn sink_type(&self) -> &'static str {
        "test"
    }

    fn name(&self) -> &str {
        &self.name
    }

    async fn handle_new_decorated_events(&self, events: Vec<Event>) -> Result<()> {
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
    output::register_sink(
        "test",
        |config: &output::Config, _: ShippingMethod| {
            Ok(Arc::new(TestSink {
                name: config.name.clone(),
                state: sink_state(&config.name),
            }))
        },
        |_| Ok(serde_json::json!({})),
    );
}

async fn pipeline(sink: &str, store: &str) -> Result<Pipeline> {
    register_test_sink();
    let config: ingest::Config = serde_yaml::from_str(&format!(
        "outputs:\n  - name: {sink}\n    type: test\nclientNameSalt: salt\n"
    ))?;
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
    let send = || pipeline.process_and_send(parse_json_body(BLOCK).unwrap(), None, &origin);

    assert!(send().await.is_err());
    assert_eq!(send().await.unwrap(), 1);
    assert_eq!(send().await.unwrap(), 0);
    assert_eq!(sink.received.load(Ordering::SeqCst), 1);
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
        .process_and_send(parse_json_body(BLOCK).unwrap(), None, &Origin::default())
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

    let sends = (0..32).map(|_| pipeline.process_and_send(parse_json_body(BLOCK).unwrap(), None, &origin));
    let ingested: u64 = futures::future::try_join_all(sends).await.unwrap().iter().sum();

    assert_eq!(ingested, 1);
    assert_eq!(sink_state("concurrent-copies").received.load(Ordering::SeqCst), 1);
}
