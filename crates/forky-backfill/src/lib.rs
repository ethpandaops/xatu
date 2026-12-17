pub mod frame;

use std::{
    collections::BTreeSet,
    path::PathBuf,
    sync::atomic::{AtomicU64, Ordering},
};

use anyhow::{Result, anyhow, bail};
use chrono::{DateTime, Duration, Utc};
use futures::{StreamExt as _, TryStreamExt as _};
use object_store::{
    ObjectStoreExt as _,
    aws::{AmazonS3, AmazonS3Builder},
    list::{PaginatedListOptions, PaginatedListStore as _},
    path::Path,
};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use xatu_common::{
    output::{Event, Sink},
    processor::ShippingMethod,
    version,
};

use crate::frame::Chain;

const MODULE: &str = "forky-backfill";
const BATCH_NODES: usize = 200_000;
const UPLOAD_SLACK: Duration = Duration::minutes(10);
const MAX_EMPTY_PAGES: usize = 10;

enum ReadError {
    Fetch(anyhow::Error),
    Decode(anyhow::Error),
}

#[derive(Debug, Clone, clap::Args)]
pub struct Args {
    /// config file (default is forky-backfill.yaml)
    #[arg(long, default_value = "forky-backfill.yaml")]
    pub config: PathBuf,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Config {
    #[serde(rename = "logging")]
    pub logging_level: String,
    /// Network the frames belong to, such as mainnet.
    pub network: String,
    pub store: StoreConfig,
    /// Leading characters of the frame IDs to read, each listed as one unit of
    /// work. Defaults to the 4,096 three-character hex prefixes.
    pub prefixes: Vec<String>,
    /// Reads only frames fetched at or after this time.
    pub from: Option<DateTime<Utc>>,
    /// Reads only frames fetched before this time. Required.
    pub to: Option<DateTime<Utc>>,
    /// Prefixes read at once.
    pub prefix_concurrency: usize,
    /// Frames fetched at once per prefix.
    pub object_concurrency: usize,
    /// Most S3 requests, lists and gets together, sent per second.
    pub max_requests_per_second: u32,
    pub outputs: Vec<xatu_common::output::Config>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            logging_level: "info".into(),
            network: String::new(),
            store: StoreConfig::default(),
            prefixes: (0..0x1000u16).map(|i| format!("{i:03x}")).collect(),
            from: None,
            to: None,
            prefix_concurrency: 2,
            object_concurrency: 16,
            max_requests_per_second: 100,
            outputs: Vec::new(),
        }
    }
}

/// Forky's S3 store settings. Requests use path style.
#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", default)]
pub struct StoreConfig {
    pub endpoint: String,
    pub region: String,
    pub bucket: String,
    pub access_key_id: String,
    pub secret_access_key: String,
    /// Forky's `key_prefix`; frames are read from `<keyPrefix>/frames/`.
    pub key_prefix: String,
}

impl Config {
    pub fn validate(&self) -> Result<()> {
        if self.outputs.is_empty() {
            bail!("at least one output is required");
        }
        if self.prefixes.is_empty() {
            bail!("at least one prefix is required");
        }
        if self.prefix_concurrency == 0 || self.object_concurrency == 0 || self.max_requests_per_second == 0 {
            bail!("prefixConcurrency, objectConcurrency and maxRequestsPerSecond must be at least 1");
        }
        let Some(to) = self.to else {
            bail!(
                "to is required: rows written for frames after it would replace live rows of the same dumps"
            );
        };
        if self.from.is_some_and(|from| from >= to) {
            bail!("from must be before to");
        }
        if self.store.bucket.is_empty() {
            bail!("store.bucket is required");
        }
        Ok(())
    }

    fn in_range(&self, fetched_at: DateTime<Utc>) -> bool {
        self.from.is_none_or(|f| fetched_at >= f) && self.to.is_none_or(|t| fetched_at < t)
    }

    fn may_hold(&self, uploaded_at: DateTime<Utc>) -> bool {
        self.from.is_none_or(|f| uploaded_at >= f - UPLOAD_SLACK)
            && self.to.is_none_or(|t| uploaded_at < t + UPLOAD_SLACK)
    }
}

fn store(cfg: &StoreConfig) -> Result<AmazonS3> {
    let mut builder = AmazonS3Builder::new()
        .with_bucket_name(&cfg.bucket)
        .with_access_key_id(&cfg.access_key_id)
        .with_secret_access_key(&cfg.secret_access_key)
        .with_virtual_hosted_style_request(false);
    if !cfg.endpoint.is_empty() {
        builder = builder
            .with_endpoint(&cfg.endpoint)
            .with_allow_http(cfg.endpoint.starts_with("http://"));
    }
    if !cfg.region.is_empty() {
        builder = builder.with_region(&cfg.region);
    }
    builder.build().map_err(|e| anyhow!("creating s3 client: {e}"))
}

#[derive(Default)]
struct Counts {
    frames: AtomicU64,
    written: AtomicU64,
    skipped: AtomicU64,
    failed: AtomicU64,
    undecodable: AtomicU64,
}

impl Counts {
    fn add(&self, other: &Self) {
        for (a, b) in [
            (&self.frames, &other.frames),
            (&self.written, &other.written),
            (&self.skipped, &other.skipped),
            (&self.failed, &other.failed),
            (&self.undecodable, &other.undecodable),
        ] {
            a.fetch_add(b.load(Ordering::Relaxed), Ordering::Relaxed);
        }
    }
}

struct Pacer {
    interval: std::time::Duration,
    next: tokio::sync::Mutex<tokio::time::Instant>,
}

impl Pacer {
    fn new(per_second: u32) -> Self {
        Self {
            interval: std::time::Duration::from_secs(1) / per_second,
            next: tokio::sync::Mutex::new(tokio::time::Instant::now()),
        }
    }

    async fn wait(&self) {
        let at = {
            let mut next = self.next.lock().await;
            let at = (*next).max(tokio::time::Instant::now());
            *next = at + self.interval;
            at
        };
        tokio::time::sleep_until(at).await;
    }
}

struct Backfill {
    cfg: Config,
    pacer: Pacer,
    chain: Chain,
    store: AmazonS3,
    frames_dir: Path,
    sinks: Vec<std::sync::Arc<dyn Sink>>,
    total: Counts,
    unfinished: Mutex<BTreeSet<String>>,
}

impl Backfill {
    async fn read(&self, key: &Path) -> Result<Option<Event>, ReadError> {
        self.pacer.wait().await;
        let fetched = async { anyhow::Ok(self.store.get(key).await?.bytes().await?) };
        let bytes = fetched.await.map_err(ReadError::Fetch)?;
        let converted = frame::decode(&bytes, &self.chain).map_err(ReadError::Decode)?;
        if !self.cfg.in_range(converted.fetched_at) {
            return Ok(None);
        }
        Ok(converted.event.map(std::sync::Arc::new))
    }

    async fn ship(&self, batch: Vec<Event>, counts: &Counts) -> Result<()> {
        counts.written.fetch_add(batch.len() as u64, Ordering::Relaxed);
        for sink in &self.sinks {
            sink.handle_new_decorated_events(batch.clone()).await?;
        }
        Ok(())
    }

    async fn prefix(&self, prefix: &str) -> Result<()> {
        let key_prefix = format!("{}/{prefix}", self.frames_dir);
        let counts = Counts::default();
        let mut page_token = None;
        let mut last_key: Option<Path> = None;
        let mut empty_pages = 0;
        loop {
            let opts = PaginatedListOptions {
                page_token: page_token.clone(),
                ..PaginatedListOptions::default()
            };
            self.pacer.wait().await;
            let page = self.store.list_paginated(Some(&key_prefix), opts).await?;
            if let (Some(last), Some(first)) = (&last_key, page.result.objects.first())
                && first.location <= *last
            {
                bail!(
                    "listing {key_prefix} did not advance: a page started at {} after a page that ended at {last}",
                    first.location
                );
            }
            if let Some(last) = page.result.objects.last() {
                last_key = Some(last.location.clone());
                empty_pages = 0;
            } else {
                empty_pages += 1;
            }
            if page.page_token.is_some() && (page.page_token == page_token || empty_pages >= MAX_EMPTY_PAGES)
            {
                bail!(
                    "listing {key_prefix} did not advance: its next page token repeats or its pages are empty"
                );
            }
            let mut keys = Vec::new();
            for m in page.result.objects {
                if !m.location.as_ref().ends_with(".json.gz") {
                    continue;
                }
                counts.frames.fetch_add(1, Ordering::Relaxed);
                if self.cfg.may_hold(m.last_modified) {
                    keys.push(m.location);
                } else {
                    counts.skipped.fetch_add(1, Ordering::Relaxed);
                }
            }
            let mut reads = futures::stream::iter(keys)
                .map(|key| async move {
                    let read = self.read(&key).await;
                    (key, read)
                })
                .buffer_unordered(self.cfg.object_concurrency);
            let mut batch = Vec::new();
            let mut batch_nodes = 0;
            while let Some((key, read)) = reads.next().await {
                match read {
                    Ok(Some(event)) => {
                        batch_nodes += nodes(&event);
                        batch.push(event);
                        if batch_nodes >= BATCH_NODES {
                            self.ship(std::mem::take(&mut batch), &counts).await?;
                            batch_nodes = 0;
                        }
                    }
                    Ok(None) => {
                        counts.skipped.fetch_add(1, Ordering::Relaxed);
                    }
                    Err(ReadError::Fetch(e)) => {
                        counts.failed.fetch_add(1, Ordering::Relaxed);
                        tracing::warn!(module = MODULE, key = %key, error = %format!("{e:#}"), "Failed to read frame");
                    }
                    Err(ReadError::Decode(e)) => {
                        counts.undecodable.fetch_add(1, Ordering::Relaxed);
                        tracing::warn!(module = MODULE, key = %key, error = %format!("{e:#}"), "Failed to decode frame");
                    }
                }
            }
            if !batch.is_empty() {
                self.ship(batch, &counts).await?;
            }
            page_token = page.page_token;
            if page_token.is_none() {
                break;
            }
        }
        tracing::info!(
            module = MODULE,
            prefix,
            frames = counts.frames.load(Ordering::Relaxed),
            written = counts.written.load(Ordering::Relaxed),
            skipped = counts.skipped.load(Ordering::Relaxed),
            failed = counts.failed.load(Ordering::Relaxed),
            undecodable = counts.undecodable.load(Ordering::Relaxed),
            "Finished prefix"
        );
        self.total.add(&counts);
        if counts.failed.load(Ordering::Relaxed) == 0 {
            self.unfinished.lock().remove(prefix);
        }
        Ok(())
    }
}

fn nodes(event: &Event) -> usize {
    use xatu_proto::xatu::decorated_event::Data;
    match &event.data {
        Some(Data::EthV1ForkChoiceV2(fc)) => fc.fork_choice_nodes.len(),
        Some(Data::EthV1ForkChoiceReorgV2(r)) => r.after.as_ref().map_or(0, |fc| fc.fork_choice_nodes.len()),
        _ => 0,
    }
}

/// Reads every Forky frame under the configured prefixes and sends each as
/// the fork choice event a sentry sends for it. Fails when a frame could not
/// be fetched or an output failed, naming the prefixes left to run again, and
/// when a frame could not be decoded, which does not leave its prefix to run
/// again.
pub async fn run(args: Args, log: xatu_common::logging::Flags) -> Result<()> {
    let cfg: Config = xatu_common::config::load(&args.config)?;
    xatu_common::logging::init(&log, &cfg.logging_level, "");
    tracing::info!(location = %args.config.display(), "Loaded config");
    cfg.validate()?;
    let chain = Chain::by_name(&cfg.network)?;
    let sinks = xatu_common::output::new_sinks(&cfg.outputs, ShippingMethod::Sync)?;
    for sink in &sinks {
        sink.start().await?;
    }
    let frames_dir = Path::from(format!("{}/frames", cfg.store.key_prefix.trim_matches('/')));
    let backfill = Backfill {
        store: store(&cfg.store)?,
        pacer: Pacer::new(cfg.max_requests_per_second),
        frames_dir,
        chain,
        sinks,
        total: Counts::default(),
        unfinished: Mutex::new(cfg.prefixes.iter().cloned().collect()),
        cfg,
    };
    tracing::info!(
        module = MODULE,
        version = %version::full(),
        prefixes = backfill.cfg.prefixes.len(),
        network = %backfill.chain.name,
        "Starting Xatu in forky backfill mode"
    );

    let work = futures::stream::iter(backfill.cfg.prefixes.iter().map(Ok))
        .try_for_each_concurrent(backfill.cfg.prefix_concurrency, |p| backfill.prefix(p));
    let result = tokio::select! {
        r = work => r,
        signal = xatu_common::signal::wait() => Err(anyhow!("stopped by {signal}")),
    };

    for sink in &backfill.sinks {
        if let Err(e) = sink.stop().await {
            tracing::error!(module = MODULE, sink = sink.name(), error = %e, "Failed to stop sink");
        }
    }
    let failed_exports: u64 = backfill.sinks.iter().map(|s| s.failed_items()).sum();
    let t = &backfill.total;
    let unfinished: Vec<String> = backfill.unfinished.lock().iter().cloned().collect();
    tracing::info!(
        module = MODULE,
        frames = t.frames.load(Ordering::Relaxed),
        written = t.written.load(Ordering::Relaxed),
        skipped = t.skipped.load(Ordering::Relaxed),
        failed = t.failed.load(Ordering::Relaxed),
        undecodable = t.undecodable.load(Ordering::Relaxed),
        failed_exports,
        unfinished = %xatu_common::logging::list(&unfinished),
        "Forky backfill stopped"
    );
    result?;
    if failed_exports > 0 {
        bail!("{failed_exports} events failed to export");
    }
    if !unfinished.is_empty() {
        bail!(
            "{} frames could not be read; prefixes to run again: {}",
            t.failed.load(Ordering::Relaxed),
            unfinished.join(",")
        );
    }
    let undecodable = t.undecodable.load(Ordering::Relaxed);
    if undecodable > 0 {
        bail!("{undecodable} frames could not be decoded; the Failed to decode frame lines name them");
    }
    if t.frames.load(Ordering::Relaxed) == 0 {
        bail!("no frames found under {}", backfill.frames_dir);
    }
    if t.written.load(Ordering::Relaxed) == 0 {
        bail!("no frames fell between from and to");
    }
    Ok(())
}
