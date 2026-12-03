use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use anyhow::{Context, Result, anyhow, bail};
use tokio::sync::mpsc;
use xatu_proto::xatu::mevrelay::ValidatorRegistration;

use crate::{
    config::RegistrationsConfig,
    ethereum::{BeaconNode, Validator},
    relay::{RelayClient, RelayError},
};
use xatu_common::duration;

const MONITOR: &str = "relaymonitor/validator_registration_monitor";
const SCRAPER: &str = "relaymonitor/relay_validator_registration_scraper";

pub(crate) struct RegistrationEvent {
    pub(crate) validator: Validator,
    pub(crate) relay: Arc<RelayClient>,
    pub(crate) registration: ValidatorRegistration,
}

const RATE_LIMIT_BACKOFF: Duration = Duration::from_secs(30);

pub(crate) struct ValidatorSetWalker {
    shard: usize,
    num_shards: usize,
    validators: Vec<u64>,
    validator_map: HashMap<u64, Validator>,
    marker: Option<usize>,
    min: usize,
    max: usize,
}

impl ValidatorSetWalker {
    pub(crate) fn new(shard: usize, num_shards: usize) -> Self {
        Self {
            shard,
            num_shards: num_shards.max(1),
            validators: Vec::new(),
            validator_map: HashMap::new(),
            marker: None,
            min: 0,
            max: 0,
        }
    }

    pub(crate) fn num_validators_in_shard(&self) -> usize {
        self.max - self.min
    }

    pub(crate) fn update(&mut self, validators: Vec<Validator>) -> Result<()> {
        self.validator_map = validators.into_iter().map(|v| (v.index, v)).collect();
        self.validators = self.validator_map.keys().copied().collect();
        self.validators.sort_unstable();
        let per_shard = self.validators.len() / self.num_shards;
        self.min = self.shard * per_shard;
        self.max = if self.shard == self.num_shards - 1 {
            self.validators.len()
        } else {
            (self.shard + 1) * per_shard
        };
        match self.marker {
            None => {
                if self.max <= self.min {
                    bail!("no validators in shard {}", self.shard);
                }
                self.marker = Some(rand::random_range(self.min..self.max));
            }
            Some(m) if m < self.min || m >= self.max => self.marker = Some(self.min),
            Some(_) => {}
        }
        Ok(())
    }

    pub(crate) fn next(&mut self) -> Result<Validator> {
        let marker = self
            .marker
            .ok_or_else(|| anyhow!("marker is nil -- update validator set first"))?;
        let index = *self
            .validators
            .get(marker)
            .ok_or_else(|| anyhow!("validator not found"))?;
        let next = marker + 1;
        self.marker = Some(if next >= self.max { self.min } else { next });
        self.validator_map
            .get(&index)
            .cloned()
            .ok_or_else(|| anyhow!("validator not found"))
    }
}

struct Scraper {
    tx: mpsc::Sender<Validator>,
    rate_limited_till: Arc<Mutex<Option<Instant>>>,
}

impl Scraper {
    fn start(relay: &Arc<RelayClient>, workers: usize, events: &mpsc::Sender<RegistrationEvent>) -> Self {
        tracing::info!(
            component = SCRAPER,
            relay = relay.name(),
            workers,
            "Starting validator registration scraper"
        );
        let (tx, rx) = mpsc::channel::<Validator>(10_000);
        let rx = Arc::new(tokio::sync::Mutex::new(rx));
        let rate_limited_till = Arc::new(Mutex::new(None));
        for _ in 0..workers {
            let rx = rx.clone();
            let relay = relay.clone();
            let events = events.clone();
            let rate_limited_till = rate_limited_till.clone();
            tokio::spawn(async move {
                loop {
                    let Some(validator) = rx.lock().await.recv().await else {
                        return;
                    };
                    match relay.get_validator_registration(&validator.pubkey).await {
                        Ok(registration) => {
                            let ev = RegistrationEvent {
                                validator,
                                relay: relay.clone(),
                                registration,
                            };
                            if events.send(ev).await.is_err() {
                                return;
                            }
                        }
                        Err(RelayError::ValidatorNotRegistered) => {}
                        Err(RelayError::RateLimited) => {
                            let till = Instant::now() + RATE_LIMIT_BACKOFF;
                            *rate_limited_till
                                .lock()
                                .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(till);
                            let till_wall = chrono::Local::now() + RATE_LIMIT_BACKOFF;
                            tracing::warn!(
                                component = SCRAPER,
                                relay = relay.name(),
                                rate_limited_till =
                                    till_wall.to_rfc3339_opts(chrono::SecondsFormat::AutoSi, true),
                                "Received rate limited response from relay, backing off. If this persists, adjust targetSweepDuration in the config."
                            );
                        }
                        Err(e) => {
                            tracing::error!(
                                component = SCRAPER,
                                error = format!("{e:#}"),
                                pubkey = %validator.pubkey,
                                relay = relay.name(),
                                "Failed to get validator registration"
                            );
                        }
                    }
                }
            });
        }
        Self {
            tx,
            rate_limited_till,
        }
    }

    fn add(&self, validator: Validator) {
        let limited = self
            .rate_limited_till
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .is_some_and(|till| Instant::now() < till);
        if limited {
            return;
        }
        let _ = self.tx.try_send(validator);
    }
}

pub(crate) async fn start(
    config: &RegistrationsConfig,
    relays: &[Arc<RelayClient>],
    beacon: Arc<BeaconNode>,
    events: mpsc::Sender<RegistrationEvent>,
) -> Result<()> {
    if config.enabled != Some(true) {
        tracing::info!(
            component = MONITOR,
            "Validator registration monitoring is disabled"
        );
        return Ok(());
    }
    if relays.is_empty() {
        bail!("no relays found");
    }
    let walker = Arc::new(Mutex::new(ValidatorSetWalker::new(
        config.shard as usize,
        config.num_shards as usize,
    )));
    tracing::info!(
        component = MONITOR,
        interval = duration::format(config.active_validators_fetch_interval),
        "Scheduling active validators fetch job"
    );
    update_active_validators(&beacon, &walker)
        .await
        .map_err(|e| anyhow!("failed to get active validators on startup: {e:#}"))?;
    tracing::info!(
        component = MONITOR,
        workers = config.workers,
        num_relays = relays.len(),
        "Starting validator registration scrapers"
    );
    let scrapers: Vec<Scraper> = relays
        .iter()
        .map(|r| Scraper::start(r, config.workers.max(0) as usize, &events))
        .collect();
    {
        let walker = walker.clone();
        let interval = config.active_validators_fetch_interval;
        tokio::spawn(async move {
            let mut ticker = tokio::time::interval(interval);
            loop {
                ticker.tick().await;
                if let Err(e) = update_active_validators(&beacon, &walker).await {
                    tracing::error!(
                        component = MONITOR,
                        error = format!("{e:#}"),
                        "Failed to update active validators"
                    );
                }
            }
        });
    }
    let (in_shard, shard, num_shards) = {
        let w = walker.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        (w.num_validators_in_shard(), w.shard, w.num_shards)
    };
    let interval = config.target_sweep_duration / in_shard.max(1) as u32;
    tracing::info!(
        component = MONITOR,
        target_sweep_duration = duration::format(config.target_sweep_duration),
        num_validators = in_shard,
        shard,
        num_shards,
        validators_in_shard = in_shard,
        validators_per_second = (1.0 / interval.as_secs_f64() * 100.0).round() / 100.0,
        "Starting validator feeder"
    );
    tokio::spawn(async move {
        let mut ticker = tokio::time::interval(interval.max(Duration::from_nanos(1)));
        ticker.tick().await;
        loop {
            ticker.tick().await;
            let next = walker
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .next();
            match next {
                Ok(validator) => {
                    for scraper in &scrapers {
                        scraper.add(validator.clone());
                    }
                }
                Err(e) => tracing::error!(
                    component = MONITOR,
                    error = format!("{e:#}"),
                    "Failed to get next validator index"
                ),
            }
            if scrapers.iter().all(|s| s.tx.is_closed()) {
                tracing::info!(component = MONITOR, "Stopping validator feeder");
                return;
            }
        }
    });
    Ok(())
}

async fn update_active_validators(beacon: &BeaconNode, walker: &Mutex<ValidatorSetWalker>) -> Result<()> {
    let validators = beacon
        .active_validators()
        .await
        .context("failed to get active validators")?;
    walker
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .update(validators)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn validators(n: u64) -> Vec<Validator> {
        (0..n)
            .map(|index| Validator {
                index,
                pubkey: format!("0x{index:096x}"),
            })
            .collect()
    }

    #[test]
    fn walks_within_shard_and_wraps() {
        let mut w = ValidatorSetWalker::new(1, 3);
        w.update(validators(10)).unwrap();
        assert_eq!(w.num_validators_in_shard(), 3);
        let seen: Vec<u64> = (0..6).map(|_| w.next().unwrap().index).collect();
        assert!(seen.iter().all(|i| (3..6).contains(i)));
        assert_eq!(seen[0], seen[3]);
    }

    #[test]
    fn last_shard_takes_remainder() {
        let mut w = ValidatorSetWalker::new(2, 3);
        w.update(validators(10)).unwrap();
        assert_eq!(w.num_validators_in_shard(), 4);
    }

    #[test]
    fn empty_set_is_an_error() {
        let mut w = ValidatorSetWalker::new(0, 1);
        assert!(w.update(Vec::new()).is_err());
        assert!(w.next().is_err());
    }
}
