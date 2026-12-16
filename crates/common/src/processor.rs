use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering},
    },
    time::{Duration, Instant},
};

use anyhow::{Result, anyhow, bail};
use async_trait::async_trait;

use crate::metrics;
use prometheus::{CounterVec, GaugeVec, HistogramVec, exponential_buckets};
use serde::{Deserialize, Serialize};
use tokio::sync::{Mutex, Notify, mpsc, oneshot};
use tracing::Instrument;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ShippingMethod {
    #[default]
    Async,
    Sync,
}

impl ShippingMethod {
    pub fn as_str(self) -> &'static str {
        match self {
            ShippingMethod::Async => "async",
            ShippingMethod::Sync => "sync",
        }
    }
}

/// Why [`BatchItemProcessor::write`] refused an item before it was queued.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WriteError {
    /// The queue had no room for the item.
    QueueFull,
    /// The processor is stopping and takes no new items.
    ShuttingDown,
}

impl std::fmt::Display for WriteError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::QueueFull => "queue is full",
            Self::ShuttingDown => "processor is shutting down",
        })
    }
}

impl std::error::Error for WriteError {}

#[async_trait]
pub trait ItemExporter<T>: Send + Sync + 'static {
    async fn export_items(&self, items: &[Arc<T>]) -> Result<()>;
    async fn export_traceable_items(
        &self,
        items: &[Arc<T>],
        contexts: &[opentelemetry::Context],
    ) -> Result<()>
    where
        T: Send + Sync,
    {
        let _ = contexts;
        self.export_items(items).await
    }
    async fn shutdown(&self) -> Result<()> {
        Ok(())
    }
}

#[derive(Debug, Clone)]
pub struct Options {
    pub max_queue_size: usize,
    pub batch_timeout: Duration,
    pub export_timeout: Duration,
    pub max_export_batch_size: usize,
    pub shipping_method: ShippingMethod,
    pub workers: usize,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            max_queue_size: 51200,
            batch_timeout: Duration::from_millis(5000),
            export_timeout: Duration::from_secs(30),
            max_export_batch_size: 512,
            shipping_method: ShippingMethod::Async,
            workers: 5,
        }
    }
}

impl Options {
    fn validate(&self) -> Result<()> {
        if self.max_export_batch_size > self.max_queue_size {
            bail!("max export batch size cannot be greater than max queue size");
        }
        if self.workers == 0 {
            bail!("workers must be greater than 0");
        }
        if self.max_export_batch_size < 1 {
            bail!("max export batch size must be greater than 0");
        }
        Ok(())
    }
}

struct Metrics {
    queued: GaugeVec,
    dropped: CounterVec,
    failed: CounterVec,
    exported: CounterVec,
    export_duration: HistogramVec,
    batch_size: HistogramVec,
    worker_count: GaugeVec,
    in_progress: GaugeVec,
}

const BATCH_SIZE_BUCKETS: [f64; 10] = [
    1.0,
    3.327_421_191_989_242_5,
    11.071_731_788_899_111,
    36.840_314_986_403_87,
    122.583_244_805_319_11,
    407.886_086_548_024,
    1_357.208_808_297_453_5,
    4_516.005_350_683_412,
    15_026.651_907_000_794,
    50_000.000_000_000_01,
];

static METRICS: std::sync::LazyLock<Metrics> = std::sync::LazyLock::new(|| {
    let name = |n: &str| format!("xatu_processor_{n}");
    let l = &["processor"];
    Metrics {
        queued: metrics::gauge_vec(&name("items_queued"), "Number of items queued", l),
        dropped: metrics::counter_vec(&name("items_dropped_total"), "Number of items dropped", l),
        failed: metrics::counter_vec(&name("items_failed_total"), "Number of items failed", l),
        exported: metrics::counter_vec(&name("items_exported_total"), "Number of items exported", l),
        export_duration: metrics::histogram_vec(
            &name("export_duration_seconds"),
            "Duration of export operations in seconds",
            metrics::must(exponential_buckets(0.1, 2.0, 10)),
            l,
        ),
        batch_size: metrics::histogram_vec(
            &name("batch_size"),
            "Size of processed batches",
            BATCH_SIZE_BUCKETS.to_vec(),
            l,
        ),
        worker_count: metrics::gauge_vec(&name("worker_count"), "Number of active workers", l),
        in_progress: metrics::gauge_vec(
            &name("worker_export_in_progress"),
            "Number of workers currently exporting",
            l,
        ),
    }
});

type ResultTx = oneshot::Sender<std::result::Result<(), String>>;

struct Item<T> {
    value: Arc<T>,
    cx: Option<opentelemetry::Context>,
    result: Option<ResultTx>,
    flush: bool,
}

/// Queue-backed batcher:
/// writes never block (a full queue drops the rest of the write, counts all of
/// it in `items_dropped_total` and errors), batches flush on size or
/// when the batch timer fires, `workers` exports run concurrently, and `Sync`
/// shipping waits for the export result of every written item. The
/// timer is re-armed only when a worker picks up a batch, so batches keep
/// growing while every worker is busy. A `Sync` write's batch also flushes as
/// soon as the write has queued its last item while no export is in progress,
/// since nothing else it writes can arrive before that batch is exported.
pub struct BatchItemProcessor<T: Send + Sync + 'static> {
    name: String,
    opts: Options,
    exporter: Arc<dyn ItemExporter<T>>,
    tx: parking_lot::RwLock<Option<mpsc::Sender<Item<T>>>>,
    rx: Mutex<Option<mpsc::Receiver<Item<T>>>>,
    stopping: AtomicBool,
    pending: AtomicUsize,
    failed: AtomicU64,
    task: Mutex<Option<tokio::task::JoinHandle<()>>>,
    this: std::sync::Weak<Self>,
}

struct Abandoned<'a, T: Send + Sync + 'static> {
    processor: &'a BatchItemProcessor<T>,
    task: Option<tokio::task::JoinHandle<()>>,
}

impl<T: Send + Sync + 'static> Drop for Abandoned<'_, T> {
    fn drop(&mut self) {
        let Some(task) = self.task.take() else {
            return;
        };
        task.abort();
        let items = self.processor.pending.swap(0, Ordering::AcqRel);
        if items > 0 {
            METRICS
                .dropped
                .with_label_values(&[&self.processor.name])
                .inc_by(items as f64);
            tracing::error!(
                processor = %self.processor.name,
                items,
                "Processor shutdown abandoned items that were not exported"
            );
        }
    }
}

async fn sleep_until_some(deadline: Option<tokio::time::Instant>) {
    match deadline {
        Some(at) => tokio::time::sleep_until(at).await,
        None => std::future::pending().await,
    }
}

impl<T: Send + Sync + 'static> BatchItemProcessor<T> {
    pub fn new(
        exporter: Arc<dyn ItemExporter<T>>,
        name: impl Into<String>,
        opts: Options,
    ) -> Result<Arc<Self>> {
        let name = name.into();
        opts.validate()
            .map_err(|e| anyhow!("invalid batch item processor options: {e}: {name}"))?;
        let (tx, rx) = mpsc::channel(opts.max_queue_size);
        tracing::info!(
            workers = opts.workers,
            batch_timeout = opts.batch_timeout.as_nanos() as u64,
            export_timeout = opts.export_timeout.as_nanos() as u64,
            max_export_batch_size = opts.max_export_batch_size,
            max_queue_size = opts.max_queue_size,
            shipping_method = opts.shipping_method.as_str(),
            "Batch item processor initialized"
        );
        Ok(Arc::new_cyclic(|this| Self {
            name,
            opts,
            exporter,
            tx: parking_lot::RwLock::new(Some(tx)),
            rx: Mutex::new(Some(rx)),
            stopping: AtomicBool::new(false),
            pending: AtomicUsize::new(0),
            failed: AtomicU64::new(0),
            task: Mutex::new(None),
            this: this.clone(),
        }))
    }

    pub async fn start(self: &Arc<Self>) {
        let Some(mut rx) = self.rx.lock().await.take() else {
            return;
        };
        METRICS
            .worker_count
            .with_label_values(&[&self.name])
            .set(self.opts.workers as f64);
        tracing::info!("Starting {} workers for {}", self.opts.workers, self.name);
        let (batches, ready) = async_channel::bounded::<Vec<Item<T>>>(self.opts.workers);
        let idle = Arc::new(AtomicUsize::new(self.opts.workers));
        let picked_up = Arc::new(Notify::new());
        let freed = Arc::new(Notify::new());
        let mut tasks = tokio::task::JoinSet::new();
        for number in 0..self.opts.workers {
            let this = self.clone();
            let ready = ready.clone();
            let (idle, picked_up, freed) = (idle.clone(), picked_up.clone(), freed.clone());
            tasks.spawn(
                async move {
                    while let Ok(batch) = ready.recv().await {
                        idle.fetch_sub(1, Ordering::AcqRel);
                        picked_up.notify_one();
                        this.export_batch(batch).await;
                        idle.fetch_add(1, Ordering::AcqRel);
                        freed.notify_one();
                    }
                    tracing::info!("Stopping worker {number}");
                }
                .in_current_span(),
            );
        }
        let (max, timeout, workers) = (
            self.opts.max_export_batch_size,
            self.opts.batch_timeout,
            self.opts.workers,
        );
        tasks.spawn(
            async move {
                let mut batch = Vec::with_capacity(max);
                let mut flush = false;
                let mut deadline = tokio::time::Instant::now().checked_add(timeout);
                loop {
                    let full = batch.len() >= max;
                    let idle_now = batches.is_empty() && idle.load(Ordering::Acquire) == workers;
                    if full || (flush && idle_now) {
                        flush = false;
                        let ready = std::mem::replace(&mut batch, Vec::with_capacity(max));
                        if batches.send(ready).await.is_err() {
                            break;
                        }
                        continue;
                    }
                    let seen = batch.len();
                    tokio::select! {
                        received = rx.recv_many(&mut batch, max - seen) => {
                            if received == 0 {
                                tracing::info!(module = "batch_builder", "Stopping batch builder");
                                if !batch.is_empty() {
                                    let _ = batches.send(batch).await;
                                }
                                break;
                            }
                            flush |= batch[seen..].iter().any(|i| i.flush);
                        }
                        () = sleep_until_some(deadline) => {
                            if batch.is_empty() {
                                deadline = tokio::time::Instant::now().checked_add(timeout);
                            } else {
                                deadline = None;
                                flush = false;
                                let ready = std::mem::replace(&mut batch, Vec::with_capacity(max));
                                if batches.send(ready).await.is_err() {
                                    break;
                                }
                            }
                        }
                        () = picked_up.notified() => deadline = tokio::time::Instant::now().checked_add(timeout),
                        () = freed.notified(), if flush => {}
                    }
                }
                drop(batches);
                tracing::info!("Batch builder exited");
            }
            .in_current_span(),
        );
        let handle = tokio::spawn(
            async move {
                tasks.join_all().await;
            }
            .in_current_span(),
        );
        *self.task.lock().await = Some(handle);
    }

    async fn export_batch(&self, batch: Vec<Item<T>>) {
        let m = &*METRICS;
        let in_progress = m.in_progress.with_label_values(&[&self.name]);
        in_progress.inc();
        let items: Vec<Arc<T>> = batch.iter().map(|i| i.value.clone()).collect();
        let contexts: Vec<opentelemetry::Context> =
            if crate::observability::enabled() && batch.iter().any(|i| i.cx.is_some()) {
                batch.iter().map(|i| i.cx.clone().unwrap_or_default()).collect()
            } else {
                Vec::new()
            };
        let export = self.exporter.export_traceable_items(&items, &contexts);
        let start = Instant::now();
        let res = if self.opts.export_timeout.is_zero() {
            export.await
        } else {
            tokio::time::timeout(self.opts.export_timeout, export)
                .await
                .unwrap_or_else(|_| {
                    Err(anyhow!(
                        "export timed out after {}",
                        crate::duration::format(self.opts.export_timeout)
                    ))
                })
        };
        m.export_duration
            .with_label_values(&[&self.name])
            .observe(start.elapsed().as_secs_f64());
        match &res {
            Ok(()) => {
                m.exported
                    .with_label_values(&[&self.name])
                    .inc_by(items.len() as f64);
                m.batch_size
                    .with_label_values(&[&self.name])
                    .observe(items.len() as f64);
            }
            Err(e) => {
                m.failed
                    .with_label_values(&[&self.name])
                    .inc_by(items.len() as f64);
                self.failed.fetch_add(items.len() as u64, Ordering::Relaxed);
                tracing::error!(error = %e, processor = %self.name, "failed to export items");
            }
        }
        for item in batch {
            if let Some(tx) = item.result {
                let _ = tx.send(res.as_ref().copied().map_err(ToString::to_string));
            }
        }
        let _ = self.pending.try_update(Ordering::AcqRel, Ordering::Acquire, |n| {
            Some(n.saturating_sub(items.len()))
        });
        in_progress.dec();
        m.queued
            .with_label_values(&[&self.name])
            .set(self.queued() as f64);
    }

    fn queued(&self) -> usize {
        self.tx
            .read()
            .as_ref()
            .map_or(0, |tx| self.opts.max_queue_size - tx.capacity())
    }

    pub async fn write(&self, items: Vec<Arc<T>>) -> Result<()> {
        if items.is_empty() {
            return Ok(());
        }
        let Some(tx) = self.tx.read().clone() else {
            return Err(WriteError::ShuttingDown.into());
        };
        let cx = crate::observability::current_context();
        let chunk = self.opts.workers * self.opts.max_export_batch_size;
        let sync = self.opts.shipping_method == ShippingMethod::Sync;
        let mut unqueued = items.len();
        let mut iter = items.into_iter().peekable();
        while iter.peek().is_some() {
            let mut waiters = Vec::new();
            let items: Vec<Arc<T>> = iter.by_ref().take(chunk).collect();
            let last = items.len() - 1;
            for (i, item) in items.into_iter().enumerate() {
                if self.stopping.load(Ordering::Acquire) {
                    return Err(WriteError::ShuttingDown.into());
                }
                let (result, waiter) = if sync {
                    let (tx, rx) = oneshot::channel();
                    (Some(tx), Some(rx))
                } else {
                    (None, None)
                };
                self.pending.fetch_add(1, Ordering::AcqRel);
                match tx.try_send(Item {
                    value: item,
                    cx: cx.clone(),
                    result,
                    flush: sync && i == last,
                }) {
                    Ok(()) => {
                        unqueued -= 1;
                        waiters.extend(waiter);
                    }
                    Err(mpsc::error::TrySendError::Full(_)) => {
                        self.pending.fetch_sub(1, Ordering::AcqRel);
                        METRICS
                            .dropped
                            .with_label_values(&[&self.name])
                            .inc_by(unqueued as f64);
                        for w in waiters {
                            let _ = w.await;
                        }
                        return Err(WriteError::QueueFull.into());
                    }
                    Err(mpsc::error::TrySendError::Closed(_)) => {
                        self.pending.fetch_sub(1, Ordering::AcqRel);
                        return Err(WriteError::ShuttingDown.into());
                    }
                }
            }
            METRICS
                .queued
                .with_label_values(&[&self.name])
                .set((self.opts.max_queue_size - tx.capacity()) as f64);
            for w in waiters {
                match w.await {
                    Ok(Ok(())) => {}
                    Ok(Err(e)) => bail!(e),
                    Err(_) => return Err(WriteError::ShuttingDown.into()),
                }
            }
        }
        Ok(())
    }

    /// Items this processor has failed to export since it was created, the
    /// same items it counts in `xatu_processor_items_failed_total`.
    pub fn failed_items(&self) -> u64 {
        self.failed.load(Ordering::Relaxed)
    }

    /// Counts `items` that never reached this processor because the caller
    /// dropped them, in `xatu_processor_items_dropped_total`.
    pub fn record_dropped(&self, items: u64) {
        METRICS
            .dropped
            .with_label_values(&[&self.name])
            .inc_by(items as f64);
    }

    /// Rejects new writes, waits until every queued item has been exported (starting
    /// the processor first if it was never started), then
    /// shuts the exporter down. There is no deadline of
    /// its own: a caller bounds it by dropping the future (for example with
    /// `tokio::time::timeout`), which stops the workers and counts every item not
    /// yet exported in `xatu_processor_items_dropped_total`.
    pub async fn shutdown(&self) -> Result<()> {
        if self.stopping.swap(true, Ordering::AcqRel) {
            return Ok(());
        }
        tracing::info!("Stopping processor");
        if let Some(this) = self.this.upgrade() {
            this.start().await;
        }
        self.tx.write().take();
        let mut abandoned = Abandoned {
            processor: self,
            task: self.task.lock().await.take(),
        };
        if let Some(task) = abandoned.task.as_mut() {
            let _ = task.await;
        }
        abandoned.task = None;
        self.exporter.shutdown().await
    }
}
