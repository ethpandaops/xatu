use std::{
    future::Future,
    sync::{Arc, OnceLock},
    time::{Duration, Instant},
};

use anyhow::{Result, anyhow};
use futures::{Stream, StreamExt};
use parking_lot::{Mutex, RwLock};
use prometheus::GaugeVec;
use tokio::task::{AbortHandle, JoinHandle};
use tokio_util::{
    sync::{CancellationToken, WaitForCancellationFuture},
    task::TaskTracker,
};
use xatu_proto::{
    pbjson_types::Int64Value,
    xatu::{ClientMeta, ModuleName, client_meta},
};

use super::Sentry;
use crate::beacon::NETWORK_NAME_UNKNOWN;
use xatu_common::duration;

const SUBSCRIPTION_DRAIN: Duration = Duration::from_secs(1);

pub(super) const TASK_DRAIN: Duration = Duration::from_secs(10);

pub(super) struct Lifecycle {
    id: String,
    preset_name: String,
    base_meta: RwLock<Arc<ClientMeta>>,
    execution_watcher_up: GaugeVec,
    producers: Mutex<Vec<AbortHandle>>,
    subscriptions: Mutex<Vec<JoinHandle<()>>>,
    tasks: TaskTracker,
    abandon_tasks: CancellationToken,
    stopping: CancellationToken,
    drain_deadline: OnceLock<Instant>,
}

impl Lifecycle {
    pub(super) fn new(preset_name: String) -> Self {
        Self {
            id: uuid::Uuid::new_v4().to_string(),
            preset_name,
            base_meta: RwLock::new(Arc::new(ClientMeta::default())),
            execution_watcher_up: xatu_common::metrics::gauge_vec(
                "xatu_sentry_execution_watcher_up",
                "Whether an enabled execution watcher is running (1) or still retrying its start (0)",
                &["watcher"],
            ),
            producers: Mutex::new(Vec::new()),
            subscriptions: Mutex::new(Vec::new()),
            tasks: TaskTracker::new(),
            abandon_tasks: CancellationToken::new(),
            stopping: CancellationToken::new(),
            drain_deadline: OnceLock::new(),
        }
    }

    fn spawn_producer<F>(&self, fut: F)
    where
        F: Future<Output = ()> + Send + 'static,
    {
        let handle = tokio::spawn(xatu_common::logging::in_task_context(fut)).abort_handle();
        self.producers.lock().push(handle);
    }

    fn spawn_task<F>(&self, fut: F)
    where
        F: Future<Output = ()> + Send + 'static,
    {
        let abandon = self.abandon_tasks.clone();
        self.tasks
            .spawn(xatu_common::logging::in_task_context(async move {
                tokio::select! {
                    () = abandon.cancelled() => {}
                    () = fut => {}
                }
            }));
    }

    pub(super) fn spawn_subscription<F>(&self, fut: F)
    where
        F: Future<Output = ()> + Send + 'static,
    {
        self.subscriptions
            .lock()
            .push(tokio::spawn(xatu_common::logging::in_task_context(fut)));
    }

    pub(super) fn is_stopping(&self) -> bool {
        self.stopping.is_cancelled()
    }

    pub(super) fn stopped(&self) -> WaitForCancellationFuture<'_> {
        self.stopping.cancelled()
    }

    pub(super) async fn next_until_stopping<S: Stream + Unpin>(&self, stream: &mut S) -> Option<S::Item> {
        tokio::select! {
            biased;
            () = self.stopping.cancelled() => None,
            item = stream.next() => item,
        }
    }

    pub(super) fn drain_expired(&self) -> bool {
        self.drain_deadline
            .get()
            .is_some_and(|deadline| Instant::now() >= *deadline)
    }

    pub(super) async fn pause(&self, delay: Duration) {
        tokio::select! {
            () = self.stopping.cancelled() => {}
            () = tokio::time::sleep(delay) => {}
        }
    }

    async fn stop_subscriptions(&self) {
        let _ = self.drain_deadline.set(Instant::now() + SUBSCRIPTION_DRAIN);
        self.stopping.cancel();
        let subscriptions = std::mem::take(&mut *self.subscriptions.lock());
        let aborts: Vec<_> = subscriptions.iter().map(JoinHandle::abort_handle).collect();
        if tokio::time::timeout(2 * SUBSCRIPTION_DRAIN, futures::future::join_all(subscriptions))
            .await
            .is_err()
        {
            tracing::error!(
                module = "sentry",
                "Event stream subscriptions did not stop in time"
            );
            for abort in aborts {
                abort.abort();
            }
        }
    }

    pub(super) fn abort_producers(&self) {
        for handle in self.producers.lock().drain(..) {
            handle.abort();
        }
    }

    async fn stop_tasks(&self) {
        self.tasks.close();
        if tokio::time::timeout(TASK_DRAIN, self.tasks.wait()).await.is_err() {
            tracing::warn!(
                module = "sentry",
                tasks = self.tasks.len(),
                "Background tasks did not finish in time, abandoning them"
            );
            self.abandon_tasks.cancel();
            self.tasks.wait().await;
        }
    }
}

impl Sentry {
    pub(crate) fn id(&self) -> &str {
        &self.lifecycle.id
    }

    fn refresh_meta(&self) -> Result<()> {
        let network = self.beacon.network();
        let name = if self.config.name.is_empty() {
            self.beacon.node_id_hash()?
        } else {
            self.config.name.clone()
        };
        let mut network_name = network.name;
        if !self.config.ethereum.override_network_name.is_empty() {
            network_name.clone_from(&self.config.ethereum.override_network_name);
        }
        let node_version = self.beacon.node_version();
        let meta = ClientMeta {
            clock_drift: 0,
            clock_drift_ms: None,
            ethereum: Some(client_meta::Ethereum {
                network: Some(client_meta::ethereum::Network {
                    name: network_name,
                    id: network.id,
                }),
                execution: Some(client_meta::ethereum::Execution::default()),
                consensus: Some(client_meta::ethereum::Consensus {
                    implementation: xatu_ethereum::client_version::client_from_version(&node_version),
                    version: node_version,
                }),
            }),
            labels: self.config.labels.clone(),
            preset_name: self.lifecycle.preset_name.clone(),
            additional_data: None,
            ..xatu_common::version::client_meta(name, &self.lifecycle.id, ModuleName::Sentry)
        };
        *self.lifecycle.base_meta.write() = Arc::new(meta);
        Ok(())
    }

    /// The client meta for an event whose timestamps were shifted by
    /// `drift_ms`, the NTP correction read once for that event.
    pub(crate) fn client_meta(&self, drift_ms: i64) -> ClientMeta {
        let base = self.lifecycle.base_meta.read().clone();
        if base.id.is_empty()
            && let Err(e) = self.refresh_meta()
        {
            tracing::error!(module = "sentry", error = %e, "Failed to create client meta");
        }
        let mut meta = (**self.lifecycle.base_meta.read()).clone();
        meta.clock_drift = drift_ms as u64;
        meta.clock_drift_ms = Some(Int64Value { value: drift_ms });
        meta
    }

    pub(crate) fn set_execution_watcher_up(&self, watcher: &str, up: bool) {
        self.lifecycle
            .execution_watcher_up
            .with_label_values(&[watcher])
            .set(if up { 1.0 } else { 0.0 });
    }

    pub(crate) async fn on_ready(self: &Arc<Self>) -> Result<()> {
        tracing::info!(
            module = "sentry",
            "Internal beacon node is ready, subscribing to events"
        );
        if self.beacon.network().name == NETWORK_NAME_UNKNOWN {
            return Err(anyhow!(
                "Unable to determine Ethereum network. Provide an override network name via ethereum.overrideNetworkName"
            ));
        }
        self.refresh_meta()?;
        let me = self.clone();
        self.spawn_producer(async move {
            let mut t = tokio::time::interval(Duration::from_secs(1));
            loop {
                t.tick().await;
                if let Err(e) = me.refresh_meta() {
                    tracing::debug!(module = "sentry", error = %e, "Failed to refresh client meta");
                }
            }
        });
        let epoch = self.beacon.wallclock().map_or(0, |w| w.current_epoch());
        if self.config.beacon_committees.enabled {
            match self.beacon.attestation_duties(epoch) {
                Ok(c) => self.emit_committees(epoch, &c).await,
                Err(e) => {
                    tracing::error!(module = "sentry", error = %e, "Failed to obtain beacon committees");
                }
            }
        }
        if self.config.proposer_duty.enabled {
            match self.beacon.proposer_duties(epoch) {
                Ok(d) => self.emit_proposer_duties(&d).await,
                Err(e) => tracing::error!(module = "sentry", error = %e, "Failed to obtain proposer duties"),
            }
        }
        self.spawn_subscriptions();
        if self.config.beacon_blob.enabled {
            tracing::info!(module = "sentry", "Beacon blob metadata emission enabled");
        }
        crate::schedules::start(self);
        crate::execution::start(self);
        Ok(())
    }

    pub(crate) fn print_summary(&self, interval: Duration) {
        let counts = self.dispatcher.take_stream_counts();
        let stream = counts
            .iter()
            .map(|(t, c)| format!("{t}: {c}"))
            .collect::<Vec<_>>()
            .join(", ");
        let syncing = self
            .beacon
            .syncing()
            .map_or_else(|| "unknown".to_string(), |s| s.to_string());
        tracing::info!(
            module = "sentry",
            events_exported = self.dispatcher.take_exported(),
            events_failed = self.dispatcher.failed_since_last_summary(),
            node_is_healthy = self.beacon.healthy(),
            node_is_syncing = %syncing,
            event_stream_events = %stream,
            "Summary of the last {}",
            duration::format(interval)
        );
    }

    pub(crate) fn spawn_producer<F>(&self, fut: F)
    where
        F: Future<Output = ()> + Send + 'static,
    {
        self.lifecycle.spawn_producer(fut);
    }

    /// Runs `fut` in the background until it finishes or until shutdown gives up waiting for it,
    /// whichever comes first. Shutdown waits for these tasks before it stops the sinks.
    pub(crate) fn spawn_task<F>(&self, fut: F)
    where
        F: Future<Output = ()> + Send + 'static,
    {
        self.lifecycle.spawn_task(fut);
    }

    pub(crate) fn abort_producers(&self) {
        self.lifecycle.abort_producers();
    }

    pub(crate) async fn shutdown(&self) -> Result<()> {
        self.lifecycle.stop_subscriptions().await;
        self.lifecycle.abort_producers();
        self.lifecycle.stop_tasks().await;
        self.beacon.stop().await;
        self.execution.shutdown().await;
        self.stop_otlp_receiver().await;
        tracing::info!(module = "sentry", "Flushing sinks");
        let errs = self.dispatcher.stop_sinks().await;
        for e in &errs {
            tracing::error!(module = "sentry", error = %e, "Shutdown step failed");
        }
        if errs.is_empty() {
            Ok(())
        } else {
            Err(anyhow!(errs.join("\n")))
        }
    }
}
