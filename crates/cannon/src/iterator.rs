use std::{
    sync::{Arc, LazyLock, Mutex},
    time::Duration,
};

use anyhow::{Context, Result, anyhow, bail};
use prometheus::{CounterVec, GaugeVec};
use tokio::sync::OnceCell;
use xatu_common::metrics;
use xatu_proto::xatu::CannonType;

use crate::{beacon::BeaconNode, config::IteratorConfig, coordinator::Coordinator, location};

struct IteratorMetrics {
    backfill_epoch: GaugeVec,
    finalized_epoch: GaugeVec,
    finalized_checkpoint_epoch: GaugeVec,
    lag: GaugeVec,
    fallbacks: CounterVec,
}

static METRICS: LazyLock<IteratorMetrics> = LazyLock::new(|| IteratorMetrics {
    backfill_epoch: metrics::gauge_vec(
        "xatu_cannon_epoch_iterator_backfill_epoch",
        "The current position of the backfill epoch",
        &["cannon_type", "network", "checkpoint"],
    ),
    finalized_epoch: metrics::gauge_vec(
        "xatu_cannon_epoch_iterator_finalized_epoch",
        "The current position of the finalized epoch",
        &["cannon_type", "network", "checkpoint"],
    ),
    finalized_checkpoint_epoch: metrics::gauge_vec(
        "xatu_cannon_epoch_iterator_finalized_checkpoint_epoch",
        "The finalized checkpoint epoch of the network",
        &["network"],
    ),
    lag: metrics::gauge_vec(
        "xatu_cannon_epoch_iterator_lag_epochs",
        "The lag of the iterator in epochs",
        &["cannon_type", "network", "direction"],
    ),
    fallbacks: metrics::counter_vec(
        "xatu_cannon_epoch_iterator_backfill_batch_fallbacks_total",
        "Backfill batches that did not commit and were retried one epoch at a time",
        &["cannon_type", "network"],
    ),
});

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Direction {
    Backfill,
    Head,
}

impl Direction {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Backfill => "backfill",
            Self::Head => "head",
        }
    }
}

#[derive(Debug, Clone)]
pub(crate) struct Position {
    pub(crate) next: u64,
    pub(crate) look_aheads: Vec<u64>,
    pub(crate) direction: Direction,
    pub(crate) epochs: Vec<u64>,
}

impl Position {
    pub(crate) fn last_epoch(&self) -> u64 {
        self.epochs.last().copied().unwrap_or(self.next)
    }
}

#[derive(Debug, Clone, Copy)]
struct Step {
    first: u64,
    lowest: u64,
}

#[derive(Default)]
struct State {
    activation_fork: String,
    end_fork: Option<String>,
    epochs_before_fork: u64,
    last_backfill: Option<Step>,
    isolate_from: Option<u64>,
    unrecorded: Option<Step>,
}

pub(crate) struct BackfillingCheckpoint {
    cannon_type: CannonType,
    chain_key: String,
    adopted: OnceCell<()>,
    network_name: String,
    coordinator: Coordinator,
    beacon: Arc<BeaconNode>,
    look_ahead_distance: u64,
    config: IteratorConfig,
    state: Mutex<State>,
}

const CHECKPOINT: &str = "finalized";
const MODULE: &str = "cannon/iterator/backfilling_checkpoint_iterator";

impl BackfillingCheckpoint {
    pub(crate) fn new(
        cannon_type: CannonType,
        coordinator: Coordinator,
        beacon: Arc<BeaconNode>,
        look_ahead_distance: u64,
        config: IteratorConfig,
    ) -> Self {
        Self {
            cannon_type,
            chain_key: beacon.network().chain.key().to_string(),
            adopted: OnceCell::new(),
            network_name: beacon.network_name().to_string(),
            coordinator,
            beacon,
            look_ahead_distance,
            config,
            state: Mutex::new(State::default()),
        }
    }

    fn type_name(&self) -> &'static str {
        self.cannon_type.as_str_name()
    }

    fn state(&self) -> std::sync::MutexGuard<'_, State> {
        self.state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    pub(crate) fn start(&self, activation_fork: &str) -> Result<()> {
        self.state().activation_fork = activation_fork.to_string();
        if self.config.backfill.enabled {
            let epoch = self.earliest_backfill_epoch()?;
            tracing::info!(
                module = MODULE,
                cannon_type = self.type_name(),
                backfill_target_epoch = %epoch,
                epochs_per_batch = self.config.epochs_per_batch(),
                "Backfilling is enabled"
            );
        } else {
            tracing::info!(
                module = MODULE,
                cannon_type = self.type_name(),
                "Backfilling is disabled"
            );
        }
        Ok(())
    }

    pub(crate) fn start_until(&self, activation_fork: &str, end_fork: &str) -> Result<()> {
        self.state().end_fork = Some(end_fork.to_string());
        self.start(activation_fork)
    }

    pub(crate) fn start_early(&self, activation_fork: &str, epochs_before_fork: u64) -> Result<()> {
        self.state().epochs_before_fork = epochs_before_fork;
        self.start(activation_fork)
    }

    fn cap_at_end_fork(&self, checkpoint: u64) -> Result<u64> {
        let Some(fork) = self.state().end_fork.clone() else {
            return Ok(checkpoint);
        };
        let fork_epoch = self
            .beacon
            .meta()?
            .fork_epoch(&fork)
            .ok_or_else(|| anyhow!("failed to get epoch for fork: {fork}"))?;
        if fork_epoch == 0 {
            bail!("no epochs before fork {fork}");
        }
        Ok(checkpoint.min(fork_epoch - 1))
    }

    fn activation_epoch(&self) -> Result<u64> {
        let fork = self.state().activation_fork.clone();
        if fork == "phase0" {
            return Ok(0);
        }
        self.beacon
            .meta()?
            .fork_epoch(&fork)
            .ok_or_else(|| anyhow!("failed to get epoch for fork: {fork}"))
    }

    fn earliest_backfill_epoch(&self) -> Result<u64> {
        let early = self.state().epochs_before_fork;
        let activation = self.activation_epoch()?;
        let activation = activation - activation.min(early);
        Ok(self.config.backfill.to_epoch.max(activation))
    }

    pub(crate) async fn update_location(&self, epoch: u64, direction: Direction) -> Result<()> {
        let res = self.write_location(epoch, direction).await;
        if direction == Direction::Backfill {
            let mut st = self.state();
            match (&res, st.last_backfill) {
                (Ok(()), _) => st.unrecorded = None,
                (Err(_), Some(last)) if epoch == last.lowest => st.unrecorded = Some(last),
                _ => {}
            }
        }
        res
    }

    async fn record_written_step(&self) -> Result<()> {
        let Some(step) = self.state().unrecorded else {
            return Ok(());
        };
        let location = self
            .coordinator
            .get_cannon_location(self.cannon_type, &self.chain_key)
            .await
            .context("failed to get cannon location")?;
        let Some(location) = location else {
            self.state().unrecorded = None;
            return Ok(());
        };
        let marker = location::marker(&location).context("failed to get marker from location")?;
        if marker.backfill_epoch != step.first as i64 + 1 {
            self.state().unrecorded = None;
            return Ok(());
        }
        tracing::warn!(
            module = MODULE,
            cannon_type = self.type_name(),
            next_epoch = %step.first,
            lowest_epoch = %step.lowest,
            "Retrying the marker update of a written backfill step"
        );
        Box::pin(self.update_location(step.lowest, Direction::Backfill))
            .await
            .context("failed to record written backfill step")
    }

    async fn write_location(&self, epoch: u64, direction: Direction) -> Result<()> {
        let location = self
            .coordinator
            .get_cannon_location(self.cannon_type, &self.chain_key)
            .await
            .context("failed to get cannon location")?;
        let location = match location {
            Some(l) => l,
            None => location::new_location(self.cannon_type, &self.chain_key, epoch, epoch as i64)
                .context("failed to create fresh location from epoch number")?,
        };
        let mut marker = location::marker(&location).context("failed to get marker from location")?;
        match direction {
            Direction::Head => marker.finalized_epoch = epoch,
            Direction::Backfill => marker.backfill_epoch = epoch as i64,
        }
        let new = location::new_location(
            self.cannon_type,
            &self.chain_key,
            marker.finalized_epoch,
            marker.backfill_epoch,
        )?;
        self.coordinator
            .upsert_cannon_location(new)
            .await
            .context("failed to update cannon location")?;
        tracing::debug!(
            module = MODULE,
            cannon_type = self.type_name(),
            direction = direction.as_str(),
            epoch = %epoch,
            "Updated cannon location"
        );
        let m = &*METRICS;
        m.backfill_epoch
            .with_label_values(&[self.type_name(), &self.network_name, CHECKPOINT])
            .set(marker.backfill_epoch as f64);
        m.finalized_epoch
            .with_label_values(&[self.type_name(), &self.network_name, CHECKPOINT])
            .set(marker.finalized_epoch as f64);
        Ok(())
    }

    async fn adopt_shared_location(&self) -> Result<()> {
        self.adopted
            .get_or_try_init(|| {
                self.coordinator.adopt_shared_location(
                    self.cannon_type,
                    &self.beacon.network().chain,
                    |location, written| {
                        Ok(location::marker(location)?.finalized_epoch <= self.beacon.epoch_at(written)?)
                    },
                )
            })
            .await
            .context("failed to carry over the location stored under the chain ID")?;
        Ok(())
    }

    pub(crate) async fn next(&self) -> Result<Position> {
        self.adopt_shared_location().await?;
        self.record_written_step().await?;
        loop {
            let checkpoint = self
                .beacon
                .finality()
                .context("failed to fetch finality")
                .context("failed to fetch latest checkpoint")?
                .finalized
                .epoch
                .as_u64();
            METRICS
                .finalized_checkpoint_epoch
                .with_label_values(&[&self.network_name])
                .set(checkpoint as f64);
            let checkpoint = self.cap_at_end_fork(checkpoint)?;

            let location = self
                .coordinator
                .get_cannon_location(self.cannon_type, &self.chain_key)
                .await
                .context("failed to get cannon location")?;

            let backfill = self.config.backfill.enabled;
            let backfill_target = if backfill {
                self.earliest_backfill_epoch()
                    .context("failed to get earliest possible backfill epoch")?
            } else {
                checkpoint
            };
            let target = self.activation_epoch()?;

            if checkpoint < target {
                let sleep = self.beacon.duration_to_next_epoch();
                tracing::info!(
                    module = MODULE,
                    cannon_type = self.type_name(),
                    current_epoch = self.beacon.current_epoch(),
                    sleep_for = ?sleep,
                    checkpoint_epoch = %checkpoint,
                    backfill_target_epoch = %backfill_target,
                    "Sleeping until next epoch as the fork for the iterator is not yet active"
                );
                tokio::time::sleep(sleep + Duration::from_secs(5)).await;
                continue;
            }

            let head = |next: u64| Position {
                next,
                look_aheads: self.finalized_look_aheads(next, checkpoint),
                direction: Direction::Head,
                epochs: vec![next],
            };

            let Some(location) = location else {
                return Ok(head(checkpoint));
            };
            let marker = location::marker(&location).context("failed to get marker from location")?;
            let m = &*METRICS;
            m.lag
                .with_label_values(&[self.type_name(), &self.network_name, "head"])
                .set(checkpoint.saturating_sub(marker.finalized_epoch) as f64);
            m.lag
                .with_label_values(&[self.type_name(), &self.network_name, "backfill"])
                .set(
                    u64::try_from(marker.backfill_epoch).map_or(0, |b| b.saturating_sub(backfill_target))
                        as f64,
                );

            if marker.finalized_epoch == 0 && marker.backfill_epoch < 0 {
                return Ok(head(checkpoint));
            }
            if marker.finalized_epoch < checkpoint {
                return Ok(head(marker.finalized_epoch + 1));
            }
            if backfill && marker.backfill_epoch > backfill_target as i64 {
                let next = (marker.backfill_epoch - 1) as u64;
                let size = self.backfill_step_size(next);
                let epochs = backfill_epochs(next, backfill_target, size);
                let lowest = epochs.last().copied().unwrap_or(next);
                self.state().last_backfill = Some(Step { first: next, lowest });
                tracing::info!(
                    module = MODULE,
                    cannon_type = self.type_name(),
                    next_epoch = %next,
                    last_epoch = %lowest,
                    target_epoch = %backfill_target,
                    "Derived next backfill epoch to process"
                );
                let count = self.look_ahead_distance.max(2 * self.config.epochs_per_batch());
                return Ok(Position {
                    next,
                    look_aheads: backfill_look_aheads(next, backfill_target, count),
                    direction: Direction::Backfill,
                    epochs,
                });
            }
            if checkpoint == marker.finalized_epoch {
                let sleep = self.beacon.duration_to_next_epoch();
                tracing::info!(
                    module = MODULE,
                    cannon_type = self.type_name(),
                    wallclock_epoch = self.beacon.current_epoch(),
                    sleep_for = ?sleep,
                    finalized_epoch = %checkpoint,
                    backfill_epoch_marker = marker.backfill_epoch,
                    head_epoch_marker = marker.finalized_epoch,
                    backfill_epoch_target = %backfill_target,
                    "Sleeping until next epoch"
                );
                tokio::time::sleep(sleep + Duration::from_secs(5)).await;
                continue;
            }
            tracing::info!(
                module = MODULE,
                cannon_type = self.type_name(),
                marker_finalized_epoch = marker.finalized_epoch,
                marker_backfill_epoch = marker.backfill_epoch,
                checkpoint_epoch = %checkpoint,
                backfill_target_epoch = %backfill_target,
                "Current state before returning unknown state"
            );
            bail!("unknown state");
        }
    }

    fn backfill_step_size(&self, next: u64) -> u64 {
        let mut st = self.state();
        if let Some(last) = st.last_backfill
            && last.first == next
            && last.lowest < last.first
        {
            st.isolate_from = Some(last.lowest);
            METRICS
                .fallbacks
                .with_label_values(&[self.type_name(), &self.network_name])
                .inc();
            tracing::warn!(
                module = MODULE,
                cannon_type = self.type_name(),
                next_epoch = %next,
                lowest_epoch = %last.lowest,
                "Backfill batch did not commit, retrying its epochs one at a time"
            );
        }
        if let Some(from) = st.isolate_from {
            if next >= from {
                return 1;
            }
            st.isolate_from = None;
        }
        self.config.epochs_per_batch()
    }

    fn finalized_look_aheads(&self, epoch: u64, finalized: u64) -> Vec<u64> {
        (0..self.look_ahead_distance)
            .map(|i| epoch + i)
            .take_while(|e| *e < finalized)
            .collect()
    }
}

fn backfill_epochs(next: u64, target: u64, size: u64) -> Vec<u64> {
    let size = size.max(1);
    let lo = if next - target >= size - 1 {
        next - (size - 1)
    } else {
        target
    };
    (lo..=next).rev().collect()
}

fn backfill_look_aheads(next: u64, target: u64, count: u64) -> Vec<u64> {
    let above = next - target;
    let span = if above < count { above + 1 } else { count };
    (0..span).map(|i| next - i).collect()
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicU64, Ordering};

    use std::time::SystemTime;

    use types::Hash256;
    use xatu_proto::xatu::CannonLocation;

    use super::*;
    use crate::execution::iterator::tests::{Store, beacon_at, beacon_since, coordinator, unix};

    const TYPE: CannonType = CannonType::BeaconApiEthV1BeaconStateFinalityCheckpoint;
    const HOUR: Duration = Duration::from_secs(3600);
    const CHAIN_ID: &str = "7";

    struct Chain {
        genesis: SystemTime,
        validators_root: Hash256,
    }

    impl Chain {
        fn key(&self) -> String {
            format!("{CHAIN_ID}-{}-{:?}", unix(self.genesis), self.validators_root)
        }

        async fn cannon(&self, store: &Store, finalized_epoch: u64) -> BackfillingCheckpoint {
            let beacon = beacon_since(
                unix(self.genesis),
                self.validators_root,
                Arc::new(AtomicU64::new(finalized_epoch)),
                Arc::new(AtomicU64::new(0)),
            )
            .await;
            let iterator = BackfillingCheckpoint::new(
                TYPE,
                coordinator(store).await,
                beacon,
                0,
                IteratorConfig::default(),
            );
            iterator.start("phase0").unwrap();
            iterator
        }
    }

    fn at_epoch(key: &str, epoch: u64) -> CannonLocation {
        location::new_location(TYPE, key, epoch, epoch as i64).unwrap()
    }

    #[tokio::test]
    async fn a_chain_that_reuses_a_chain_id_starts_at_its_own_genesis() {
        let now = SystemTime::now();
        let validators_root = Hash256::repeat_byte(0x22);
        let chain = Chain {
            genesis: now - HOUR / 6,
            validators_root,
        };
        let earlier_launch = Chain {
            genesis: now - 5 * HOUR,
            validators_root,
        };
        for (case, key, epoch, written) in [
            ("a chain that stopped", CHAIN_ID, 8, now - 2 * HOUR),
            ("an older chain that still runs", CHAIN_ID, 40, now),
            (
                "an earlier launch with the same keys",
                &earlier_launch.key(),
                8,
                now,
            ),
        ] {
            let other = at_epoch(key, epoch);
            let store = Store::written_at(Some(other.clone()), written);
            let cannon = chain.cannon(&store, 0).await;

            let position = cannon.next().await.unwrap();
            cannon
                .update_location(position.next, position.direction)
                .await
                .unwrap();

            assert_eq!(position.epochs, [0], "after {case}");
            assert_eq!(
                store.get(&chain.key()),
                Some(at_epoch(&chain.key(), 0)),
                "after {case}"
            );
            assert_eq!(store.get(key), Some(other), "changed the position of {case}");
        }
    }

    #[tokio::test]
    async fn a_position_stored_under_the_chain_id_is_resumed_once() {
        let chain = Chain {
            genesis: SystemTime::now() - 24 * HOUR,
            validators_root: Hash256::repeat_byte(0x22),
        };
        let store = Store::new(Some(at_epoch(CHAIN_ID, 100)));

        let upgraded = chain.cannon(&store, 110).await;
        assert_eq!(upgraded.next().await.unwrap().next, 101);
        upgraded.update_location(101, Direction::Head).await.unwrap();

        // A Cannon from before the upgrade still runs and moves the shared position on.
        store.put(at_epoch(CHAIN_ID, 105), SystemTime::now());
        assert_eq!(upgraded.next().await.unwrap().next, 102);
        let restarted = chain.cannon(&store, 110).await;
        assert_eq!(restarted.next().await.unwrap().next, 102);
        assert_eq!(store.get(CHAIN_ID), Some(at_epoch(CHAIN_ID, 105)));
    }

    #[tokio::test]
    async fn a_position_of_unknown_age_waits_for_a_coordinator_that_dates_it() {
        let chain = Chain {
            genesis: SystemTime::now() - 24 * HOUR,
            validators_root: Hash256::repeat_byte(0x22),
        };
        let store = Store::new(Some(at_epoch(CHAIN_ID, 100))).without_update_time();
        let error = chain.cannon(&store, 110).await.next().await.unwrap_err();
        assert!(
            format!("{error:#}").contains("upgrade the Xatu server"),
            "{error:#}"
        );
        assert_eq!(store.get(&chain.key()), None);

        let empty = Store::new(None).without_update_time();
        assert_eq!(chain.cannon(&empty, 110).await.next().await.unwrap().next, 110);
    }

    #[tokio::test(start_paused = true)]
    async fn a_genesis_start_collects_every_epoch_before_the_first_finality() {
        let finalized_epoch = Arc::new(AtomicU64::new(0));
        let beacon = beacon_at(Arc::clone(&finalized_epoch), Arc::new(AtomicU64::new(0))).await;
        let store = Store::new(None);
        let iterator = BackfillingCheckpoint::new(
            CannonType::BeaconApiEthV2BeaconBlock,
            coordinator(&store).await,
            beacon,
            0,
            IteratorConfig::default(),
        );
        iterator.start("phase0").unwrap();

        let mut collected = Vec::new();
        let genesis = iterator.next().await.unwrap();
        collected.extend(genesis.epochs);
        iterator
            .update_location(genesis.next, genesis.direction)
            .await
            .unwrap();

        finalized_epoch.store(2, Ordering::SeqCst);
        tokio::time::sleep(Duration::from_secs(400)).await;
        for _ in 0..2 {
            let Ok(position) = tokio::time::timeout(Duration::from_secs(600), iterator.next()).await else {
                break;
            };
            let position = position.unwrap();
            collected.extend(&position.epochs);
            iterator
                .update_location(position.next, position.direction)
                .await
                .unwrap();
        }

        assert_eq!(collected, [0, 1, 2]);
    }

    #[test]
    fn backfill_ranges_walk_down_to_target() {
        assert_eq!(backfill_epochs(10, 0, 1), vec![10]);
        assert_eq!(backfill_epochs(10, 0, 3), vec![10, 9, 8]);
        assert_eq!(backfill_epochs(10, 9, 5), vec![10, 9]);
        assert_eq!(backfill_look_aheads(10, 0, 3), vec![10, 9, 8]);
        assert_eq!(backfill_look_aheads(10, 9, 3), vec![10, 9]);
    }
}
