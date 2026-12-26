use std::{
    collections::HashMap,
    sync::{Arc, atomic::Ordering},
    time::Duration,
};

use anyhow::{Result, anyhow, bail};
use eth2::types::{CommitteeData, StateId};
use types::Epoch;
use xatu_ethereum::{
    beacon::{ProposerDuty, is_status, proposer_duties},
    wallclock::Wallclock,
};

use super::{Backoff, BeaconNode};

const DUTIES_TTL: Duration = Duration::from_hours(1);

pub(crate) struct EpochCommittees {
    pub(crate) list: Vec<CommitteeData>,
    by_slot_index: HashMap<(u64, u64), usize>,
}

impl EpochCommittees {
    fn new(list: Vec<CommitteeData>) -> Self {
        let by_slot_index = list
            .iter()
            .enumerate()
            .map(|(i, c)| ((c.slot.as_u64(), c.index), i))
            .collect();
        Self { list, by_slot_index }
    }

    pub(crate) fn validator_index(&self, slot: u64, index: u64, position: u64) -> Option<u64> {
        let c = &self.list[*self.by_slot_index.get(&(slot, index))?];
        c.validators.get(position as usize).copied()
    }
}

pub(crate) enum DutyUpdate {
    Committees(u64, Arc<EpochCommittees>),
    Proposers(Arc<Vec<ProposerDuty>>),
}

pub(super) type Duties<V> = moka::sync::Cache<u64, Arc<V>>;

pub(super) fn duties<V: Send + Sync + 'static>() -> Duties<V> {
    moka::sync::Cache::builder().time_to_live(DUTIES_TTL).build()
}

impl BeaconNode {
    pub(crate) fn duties_ready(&self) -> Result<()> {
        if !self.committees_enabled || self.committees_unsupported.load(Ordering::Relaxed) {
            return Ok(());
        }
        let epoch = self.wallclock().map_or(0, |w| w.current_epoch());
        if self.committees.get(&epoch).is_none() {
            bail!("duties for epoch {epoch} are not ready");
        }
        Ok(())
    }

    pub(super) fn spawn_epoch_watchers(self: &Arc<Self>) {
        let Some(w) = self.wallclock().cloned() else {
            return;
        };
        let started = w.current_epoch();
        if self.committees_enabled {
            self.prefetch_next_epoch_committees(&w, started, false);
        }
        let me = self.clone();
        self.spawn(async move {
            let mut rx = w.subscribe();
            let mut last_epoch = None;
            loop {
                let slot = match rx.recv().await {
                    Ok(s) => s,
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => return,
                };
                let epoch = w.epoch_of_slot(slot);
                let new_epoch = last_epoch.map_or(
                    epoch > started || slot % w.slots_per_epoch() == 0,
                    |last| epoch > last,
                );
                if new_epoch || last_epoch.is_none() {
                    last_epoch = Some(epoch);
                }
                if !new_epoch {
                    continue;
                }
                if me.committees_enabled {
                    let m = me.clone();
                    let wc = w.clone();
                    me.spawn(async move {
                        tokio::time::sleep(Duration::from_millis(500)).await;
                        let mut backoff = Backoff::up_to(DUTY_RETRY_MAX);
                        while let Err(e) = m.fetch_required_epoch_duties(true).await {
                            tracing::warn!(module = "sentry/ethereum/duties", error = %e, "Failed to fetch required epoch duties after an epoch change");
                            if wc.current_epoch() != epoch || m.duties_ready().is_ok() {
                                break;
                            }
                            tokio::time::sleep(backoff.next()).await;
                        }
                        tokio::time::sleep(Duration::from_secs(15)).await;
                        m.fetch_nice_to_have_epoch_duties().await;
                    });
                    me.prefetch_next_epoch_committees(&w, epoch, true);
                }
                if me.proposers_enabled {
                    let m = me.clone();
                    let wc = w.clone();
                    me.spawn(async move {
                        tokio::time::sleep(Duration::from_millis(100)).await;
                        let mut backoff = Backoff::up_to(DUTY_RETRY_MAX);
                        loop {
                            if m.duties_ready().is_ok() {
                                match m.fetch_proposer_duties(epoch, true).await {
                                    Ok(()) => break,
                                    Err(e) => {
                                        tracing::warn!(module = "sentry/ethereum/duties", error = %e, "Failed to fetch proposer duties");
                                    }
                                }
                            }
                            if wc.current_epoch() != epoch {
                                break;
                            }
                            tokio::time::sleep(backoff.next()).await;
                        }
                    });
                }
            }
        });
    }

    fn prefetch_next_epoch_committees(self: &Arc<Self>, w: &Arc<Wallclock>, epoch: u64, announce: bool) {
        let m = self.clone();
        let w = w.clone();
        self.spawn(async move {
            let ends_in = w
                .epoch_start(epoch + 1)
                .duration_since(w.now())
                .unwrap_or_default();
            tokio::time::sleep(ends_in.saturating_sub(Duration::from_secs(2))).await;
            tracing::debug!(
                module = "sentry/ethereum/duties",
                current_epoch = epoch,
                next_epoch = epoch + 1,
                "Fetching beacon committees for next epoch"
            );
            let fetched = if announce {
                m.fetch_beacon_committee(epoch + 1, false).await
            } else {
                m.load_beacon_committee(epoch + 1).await
            };
            if let Err(e) = fetched {
                tracing::warn!(module = "sentry/ethereum/duties", error = %e, "Failed to fetch required epoch duties in anticipation of an epoch change");
            }
            m.fetch_nice_to_have_epoch_duties().await;
        });
    }

    pub(crate) async fn on_chain_reorg(&self) {
        if !self.committees_enabled {
            return;
        }
        tracing::info!(
            module = "sentry/ethereum/duties",
            "Chain reorg detected - refetching beacon committees"
        );
        if let Err(e) = self.fetch_required_epoch_duties(true).await {
            tracing::warn!(module = "sentry/ethereum/duties", error = %e, "Failed to fetch required epoch duties");
        }
    }

    pub(super) async fn fetch_required_epoch_duties(&self, override_cache: bool) -> Result<()> {
        if !self.committees_enabled {
            return Ok(());
        }
        let w = self
            .wallclock()
            .ok_or_else(|| anyhow!("metadata service is not ready"))?;
        let epoch = w.current_epoch();
        if self.committees.get(&epoch).is_none() || override_cache {
            self.fetch_beacon_committee(epoch, false).await?;
        }
        Ok(())
    }

    pub(super) async fn fetch_nice_to_have_epoch_duties(&self) {
        if !self.committees_enabled {
            return;
        }
        let Some(epoch) = self.wallclock().and_then(|w| w.current_epoch().checked_sub(1)) else {
            return;
        };
        if self.committees.get(&epoch).is_none()
            && let Err(e) = self.fetch_beacon_committee(epoch, false).await
        {
            tracing::debug!(module = "sentry/ethereum/duties", error = %e, "Failed to fetch beacon committee for epoch {epoch}");
        }
    }

    pub(crate) async fn fetch_beacon_committee(
        &self,
        epoch: u64,
        check_cache: bool,
    ) -> Result<Arc<EpochCommittees>> {
        if !self.committees_enabled {
            bail!("beacon committees are not enabled");
        }
        if check_cache && let Some(c) = self.committees.get(&epoch) {
            return Ok(c);
        }
        let committees = self.load_beacon_committee(epoch).await?;
        let _ = self
            .duty_tx
            .send(DutyUpdate::Committees(epoch, committees.clone()));
        Ok(committees)
    }

    async fn load_beacon_committee(&self, epoch: u64) -> Result<Arc<EpochCommittees>> {
        let _guard = self.committee_lock.lock().await;
        tracing::debug!(
            module = "sentry/ethereum/duties",
            epoch,
            "Fetching beacon committee"
        );
        let rsp = self
            .client
            .get_beacon_states_committees(StateId::Head, None, None, Some(Epoch::new(epoch)))
            .await
            .map_err(|e| {
                tracing::error!(module = "sentry/ethereum/duties", error = %e, "Failed to fetch beacon committees");
                // Lodestar answers 400 while its head state is more than an epoch from the requested one, as
                // when the chain has no recent blocks: the duties are ready without committees until it serves them.
                if is_status(&e, &[400]) {
                    self.committees_unsupported.store(true, Ordering::Relaxed);
                }
                anyhow!(e)
            })?;
        // A beacon node without the committees endpoint (ethlambda) answers 404: the duties are ready without
        // committees, and unaggregated attestations go out without their validator index.
        let Some(rsp) = rsp else {
            if !self.committees_unsupported.swap(true, Ordering::Relaxed) {
                tracing::warn!(
                    module = "sentry/ethereum/duties",
                    error = "beacon committees not found",
                    "Beacon node does not serve beacon committees, continuing without them"
                );
            }
            bail!("beacon committees not found");
        };
        self.committees_unsupported.store(false, Ordering::Relaxed);
        let committees = Arc::new(EpochCommittees::new(rsp.data));
        self.committees.insert(epoch, committees.clone());
        Ok(committees)
    }

    pub(super) async fn fetch_current_proposer_duties(&self) {
        if !self.proposers_enabled {
            return;
        }
        let Some(w) = self.wallclock() else {
            return;
        };
        if let Err(e) = self.fetch_proposer_duties(w.current_epoch(), false).await {
            tracing::warn!(module = "sentry/ethereum/duties", error = %e, "Failed to fetch proposer duties at startup, continuing without them");
        }
    }

    pub(super) async fn fetch_proposer_duties(&self, epoch: u64, announce: bool) -> Result<()> {
        if self.proposers.get(&epoch).is_some() {
            return Ok(());
        }
        let _guard = self.proposer_lock.lock().await;
        tracing::debug!(
            module = "sentry/ethereum/duties",
            epoch,
            "Fetching proposer duties"
        );
        let duties = proposer_duties(&self.client, epoch).await.map_err(|e| {
            tracing::error!(module = "sentry/ethereum/duties", error = %e, "Failed to fetch proposer duties");
            anyhow!(e)
        })?;
        let duties = Arc::new(duties);
        self.proposers.insert(epoch, duties.clone());
        if announce {
            let _ = self.duty_tx.send(DutyUpdate::Proposers(duties));
        }
        Ok(())
    }

    pub(crate) fn attestation_duties(&self, epoch: u64) -> Result<Arc<EpochCommittees>> {
        self.committees
            .get(&epoch)
            .ok_or_else(|| anyhow!("duties for epoch {epoch} are not known"))
    }

    pub(crate) fn proposer_duties(&self, epoch: u64) -> Result<Arc<Vec<ProposerDuty>>> {
        self.proposers
            .get(&epoch)
            .ok_or_else(|| anyhow!("duties for epoch {epoch} are not known"))
    }

    pub(crate) fn validator_index(&self, epoch: u64, slot: u64, index: u64, position: u64) -> Option<u64> {
        self.committees
            .get(&epoch)?
            .validator_index(slot, index, position)
    }

    pub(crate) async fn last_committee_index(&self, slot: u64) -> Result<u64> {
        let w = self
            .wallclock()
            .ok_or_else(|| anyhow!("wallclock is not available"))?;
        let epoch = w.epoch_of_slot(slot);
        let committees = self
            .fetch_beacon_committee(epoch, false)
            .await
            .map_err(|e| anyhow!("error fetching beacon committee for epoch {epoch}: {e}"))?;
        committees
            .list
            .iter()
            .filter(|c| c.slot.as_u64() == slot)
            .map(|c| c.index)
            .max()
            .ok_or_else(|| anyhow!("no committees found for slot {slot}"))
    }
}

const DUTY_RETRY_MAX: Duration = Duration::from_secs(10);
