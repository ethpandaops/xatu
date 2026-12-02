use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use alloy_primitives::B256;
use anyhow::Result;
use futures::future::BoxFuture;
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;

use super::client::{Client, StateSize};
use crate::config::StateSizeConfig;

const COMPONENT: &str = "execution/state_size_watcher";

pub(crate) type StateSizeCallback = Arc<dyn Fn(StateSize) -> BoxFuture<'static, Result<()>> + Send + Sync>;

pub(crate) struct StateSizeWatcher {
    client: Arc<Client>,
    config: StateSizeConfig,
    callback: StateSizeCallback,
    cancel: CancellationToken,
    subscribed: Arc<AtomicBool>,
    task: std::sync::Mutex<Option<JoinHandle<()>>>,
}

impl StateSizeWatcher {
    pub(crate) fn new(
        client: Arc<Client>,
        config: StateSizeConfig,
        callback: StateSizeCallback,
        cancel: CancellationToken,
    ) -> Arc<Self> {
        Arc::new(Self {
            client,
            config,
            callback,
            cancel,
            subscribed: Arc::new(AtomicBool::new(false)),
            task: std::sync::Mutex::new(None),
        })
    }

    pub(crate) fn healthy(&self) -> bool {
        self.config.trigger_mode != "block" || self.subscribed.load(Ordering::Relaxed)
    }

    pub(crate) fn start(self: &Arc<Self>) {
        let task = match self.config.trigger_mode.as_str() {
            "interval" => {
                tracing::info!(
                    module = "sentry",
                    component = COMPONENT,
                    interval_seconds = self.config.interval_seconds,
                    "Starting state size watcher in interval mode"
                );
                let me = self.clone();
                Some(tokio::spawn(async move { me.poll_interval().await }))
            }
            "block" => {
                tracing::info!(
                    module = "sentry",
                    component = COMPONENT,
                    "Starting state size watcher in block mode (subscribing to execution layer blocks)"
                );
                let me = self.clone();
                Some(tokio::spawn(async move {
                    me.follow_blocks().await;
                    me.subscribed.store(false, Ordering::Relaxed);
                }))
            }
            _ => {
                tracing::info!(
                    module = "sentry",
                    component = COMPONENT,
                    "State size watcher initialized in head mode (will be triggered by consensus head events)"
                );
                None
            }
        };
        *self
            .task
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = task;
    }

    pub(crate) async fn stop(&self) {
        self.cancel.cancel();
        let task = self
            .task
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take();
        if let Some(task) = task {
            let _ = task.await;
        }
        tracing::info!(
            module = "sentry",
            component = COMPONENT,
            "State size watcher stopped"
        );
    }

    pub(crate) async fn on_head_event(&self) -> Result<()> {
        if self.config.trigger_mode != "head" {
            return Ok(());
        }
        self.fetch_and_report("latest").await
    }

    async fn poll_interval(&self) {
        let every = Duration::from_secs(self.config.interval_seconds.max(1) as u64);
        let mut t = tokio::time::interval_at(tokio::time::Instant::now() + every, every);
        loop {
            tokio::select! {
                () = self.cancel.cancelled() => return,
                _ = t.tick() => {}
            }
            if let Err(e) = self.fetch_and_report("latest").await {
                tracing::error!(module = "sentry", component = COMPONENT, error = %e, "Failed to fetch and report state size");
            }
        }
    }

    async fn sleep(&self, d: Duration) -> bool {
        tokio::select! {
            () = self.cancel.cancelled() => false,
            () = tokio::time::sleep(d) => true,
        }
    }

    async fn follow_blocks(&self) {
        const INITIAL: Duration = Duration::from_millis(500);
        const MAX: Duration = Duration::from_secs(15);
        let mut backoff = INITIAL;
        loop {
            if self.cancel.is_cancelled() {
                return;
            }
            tracing::info!(
                module = "sentry",
                component = COMPONENT,
                "Subscribing to execution layer blocks"
            );
            let subscribed = tokio::select! {
                () = self.cancel.cancelled() => return,
                r = self.client.subscribe("newHeads") => r,
            };
            let (ws, id, mut sub) = match subscribed {
                Ok(s) => s,
                Err(e) => {
                    tracing::error!(
                        module = "sentry",
                        component = COMPONENT,
                        error = %anyhow::anyhow!("failed to subscribe to new heads: {e}"),
                        retry_in = backoff.as_nanos() as u64,
                        "Failed to subscribe to new heads, will retry"
                    );
                    if !self.sleep(backoff).await {
                        return;
                    }
                    backoff = (backoff * 2).min(MAX);
                    continue;
                }
            };
            backoff = INITIAL;
            self.subscribed.store(true, Ordering::Relaxed);
            tracing::info!(
                module = "sentry",
                component = COMPONENT,
                "Successfully subscribed to execution layer blocks"
            );
            loop {
                let item = tokio::select! {
                    () = self.cancel.cancelled() => {
                        if let Some(f) = ws.pubsub_frontend() {
                            let _ = f.unsubscribe(id);
                        }
                        return;
                    }
                    item = sub.recv() => item,
                };
                let raw = match item {
                    Ok(raw) => raw,
                    Err(e) => {
                        self.subscribed.store(false, Ordering::Relaxed);
                        let error = match e {
                            tokio::sync::broadcast::error::RecvError::Lagged(_) => {
                                "subscription queue overflow"
                            }
                            tokio::sync::broadcast::error::RecvError::Closed => "websocket connection closed",
                        };
                        if let Some(f) = ws.pubsub_frontend() {
                            let _ = f.unsubscribe(id);
                        }
                        tracing::warn!(
                            module = "sentry",
                            component = COMPONENT,
                            error,
                            retry_in = backoff.as_nanos() as u64,
                            "Block subscription error, reconnecting"
                        );
                        if !self.sleep(backoff).await {
                            return;
                        }
                        backoff = (backoff * 2).min(MAX);
                        break;
                    }
                };
                let header = match serde_json::from_str::<alloy_consensus::Header>(raw.get()) {
                    Ok(h) => h,
                    Err(e) => {
                        self.subscribed.store(false, Ordering::Relaxed);
                        tracing::warn!(
                            module = "sentry",
                            component = COMPONENT,
                            error = %e,
                            retry_in = backoff.as_nanos() as u64,
                            "Block subscription error, reconnecting"
                        );
                        if let Some(f) = ws.pubsub_frontend() {
                            let _ = f.unsubscribe(id);
                        }
                        if !self.sleep(backoff).await {
                            return;
                        }
                        backoff = (backoff * 2).min(MAX);
                        break;
                    }
                };
                let hash: B256 = header.hash_slow();
                tracing::debug!(
                    module = "sentry",
                    component = COMPONENT,
                    block_number = %format!("{:#x}", header.number),
                    block_hash = %hash,
                    "Received new block, fetching state size"
                );
                if let Err(e) = self.fetch_and_report(&hash.to_string()).await {
                    tracing::error!(module = "sentry", component = COMPONENT, error = %e, "Failed to fetch and report state size");
                }
            }
        }
    }

    async fn fetch_and_report(&self, block: &str) -> Result<()> {
        let result = match self.client.debug_state_size(block).await {
            Ok(r) => r,
            Err(e) => {
                tracing::warn!(module = "sentry", component = COMPONENT, error = %e, "Failed to fetch state size from execution client");
                return Err(e);
            }
        };
        tracing::debug!(
            module = "sentry",
            component = COMPONENT,
            block_number = %result.block_number,
            state_root = %result.state_root,
            "Fetched state size data"
        );
        if let Err(e) = (self.callback)(result).await {
            tracing::error!(module = "sentry", component = COMPONENT, error = %e, "Failed to process state size data");
            return Err(e);
        }
        Ok(())
    }
}
