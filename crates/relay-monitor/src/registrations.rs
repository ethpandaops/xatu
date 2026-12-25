use std::{collections::HashMap, sync::Arc, time::Duration};

use anyhow::{Context, Result, anyhow, bail};
use parking_lot::Mutex;
use tokio::{sync::mpsc, time::Instant};
use tokio_util::sync::CancellationToken;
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
const STARTUP_RETRY_MIN: Duration = Duration::from_secs(5);
const STARTUP_RETRY_MAX: Duration = Duration::from_mins(5);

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
    fn start(
        relay: &Arc<RelayClient>,
        workers: usize,
        events: &mpsc::Sender<RegistrationEvent>,
        cancel: &CancellationToken,
    ) -> Self {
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
            let cancel = cancel.clone();
            tokio::spawn(xatu_common::logging::in_task_context(async move {
                loop {
                    let next = async { rx.lock().await.recv().await };
                    let Some(Some(validator)) = cancel.run_until_cancelled(next).await else {
                        return;
                    };
                    if rate_limited(&rate_limited_till) {
                        continue;
                    }
                    let Some(registration) = cancel
                        .run_until_cancelled(relay.get_validator_registration(&validator.pubkey))
                        .await
                    else {
                        return;
                    };
                    match registration {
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
                            *rate_limited_till.lock() = Some(till);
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
            }));
        }
        Self {
            tx,
            rate_limited_till,
        }
    }

    fn add(&self, validator: Validator) {
        if rate_limited(&self.rate_limited_till) {
            return;
        }
        let _ = self.tx.try_send(validator);
    }
}

fn rate_limited(till: &Mutex<Option<Instant>>) -> bool {
    till.lock().is_some_and(|till| Instant::now() < till)
}

pub(crate) fn start(
    config: &RegistrationsConfig,
    relays: &[Arc<RelayClient>],
    beacon: Arc<BeaconNode>,
    events: mpsc::Sender<RegistrationEvent>,
    cancel: &CancellationToken,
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
    let config = config.clone();
    let relays = relays.to_vec();
    let cancel = cancel.clone();
    tokio::spawn(xatu_common::logging::in_task_context(async move {
        let loaded = cancel
            .run_until_cancelled(load_active_validators(&beacon, &walker))
            .await;
        if loaded.is_some() {
            run(&config, &relays, beacon, walker, &events, &cancel);
        }
    }));
    Ok(())
}

async fn load_active_validators(beacon: &BeaconNode, walker: &Mutex<ValidatorSetWalker>) {
    let mut retry_in = STARTUP_RETRY_MIN;
    while let Err(e) = update_active_validators(beacon, walker).await {
        tracing::warn!(
            component = MONITOR,
            error = format!("{e:#}"),
            retry_in = duration::format(retry_in),
            "Failed to get active validators on startup, will retry"
        );
        tokio::time::sleep(retry_in).await;
        retry_in = (retry_in * 2).min(STARTUP_RETRY_MAX);
    }
}

fn run(
    config: &RegistrationsConfig,
    relays: &[Arc<RelayClient>],
    beacon: Arc<BeaconNode>,
    walker: Arc<Mutex<ValidatorSetWalker>>,
    events: &mpsc::Sender<RegistrationEvent>,
    cancel: &CancellationToken,
) {
    tracing::info!(
        component = MONITOR,
        workers = config.workers,
        num_relays = relays.len(),
        "Starting validator registration scrapers"
    );
    let scrapers: Vec<Scraper> = relays
        .iter()
        .map(|r| Scraper::start(r, config.workers.max(0) as usize, events, cancel))
        .collect();
    {
        let walker = walker.clone();
        let interval = config.active_validators_fetch_interval;
        let cancel = cancel.clone();
        tokio::spawn(xatu_common::logging::in_task_context(async move {
            let mut ticker = tokio::time::interval(interval);
            loop {
                if cancel.run_until_cancelled(ticker.tick()).await.is_none() {
                    return;
                }
                if let Err(e) = update_active_validators(&beacon, &walker).await {
                    tracing::error!(
                        component = MONITOR,
                        error = format!("{e:#}"),
                        "Failed to update active validators"
                    );
                }
            }
        }));
    }
    let (in_shard, shard, num_shards) = {
        let w = walker.lock();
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
    let cancel = cancel.clone();
    tokio::spawn(xatu_common::logging::in_task_context(async move {
        let mut ticker = tokio::time::interval(interval.max(Duration::from_nanos(1)));
        ticker.tick().await;
        loop {
            if cancel.run_until_cancelled(ticker.tick()).await.is_none() {
                tracing::info!(component = MONITOR, "Stopping validator feeder");
                return;
            }
            let next = walker.lock().next();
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
        }
    }));
}

async fn update_active_validators(beacon: &BeaconNode, walker: &Mutex<ValidatorSetWalker>) -> Result<()> {
    let validators = beacon
        .active_validators()
        .await
        .context("failed to get active validators")?;
    walker.lock().update(validators)
}

#[cfg(test)]
mod tests {
    use axum::{Json, Router, http::StatusCode, response::IntoResponse, routing::get};

    use super::*;
    use crate::{
        config::EthereumConfig,
        testutil::{active_validators, relay, serve},
    };

    fn validators(n: u64) -> Vec<Validator> {
        (0..n)
            .map(|index| Validator {
                index,
                pubkey: format!("0x{index:096x}"),
            })
            .collect()
    }

    async fn beacon(count: u64) -> Arc<BeaconNode> {
        let body = Json(active_validators(count));
        let url = serve(Router::new().route(
            "/eth/v1/beacon/states/head/validators",
            get(move || async move { body }),
        ))
        .await;
        Arc::new(
            BeaconNode::new(&EthereumConfig {
                beacon_node_url: url,
                ..EthereumConfig::default()
            })
            .unwrap(),
        )
    }

    type Requests = Arc<Mutex<Vec<Instant>>>;

    async fn relay_limiting_first_request(answer_after: Duration) -> (Arc<RelayClient>, Requests) {
        let requests = Requests::default();
        let log = requests.clone();
        let url = serve(Router::new().route(
            "/relay/v1/data/validator_registration",
            get(move || {
                let log = log.clone();
                async move {
                    let first = {
                        let mut log = log.lock();
                        log.push(Instant::now());
                        log.len() == 1
                    };
                    if first {
                        tokio::time::sleep(answer_after).await;
                        return StatusCode::TOO_MANY_REQUESTS.into_response();
                    }
                    Json(serde_json::json!({
                        "message": {"fee_recipient": "0x01", "gas_limit": "1", "timestamp": "1", "pubkey": "0x02"},
                        "signature": "0x03",
                    }))
                    .into_response()
                }
            }),
        ))
        .await;
        (relay(&url), requests)
    }

    fn config() -> RegistrationsConfig {
        RegistrationsConfig {
            enabled: Some(true),
            num_shards: 1,
            shard: 0,
            active_validators_fetch_interval: Duration::from_hours(24),
            target_sweep_duration: Duration::from_secs(3),
            workers: 1,
        }
    }

    #[tokio::test(start_paused = true)]
    async fn a_rate_limited_relay_gets_no_requests_until_the_backoff_ends() {
        let answer_after = Duration::from_secs(5);
        let (relay, requests) = relay_limiting_first_request(answer_after).await;
        let (events, mut received) = mpsc::channel(100);
        tokio::spawn(async move { while received.recv().await.is_some() {} });
        start(
            &config(),
            &[relay],
            beacon(3).await,
            events,
            &CancellationToken::new(),
        )
        .unwrap();

        tokio::time::sleep(Duration::from_secs(60)).await;

        let requests = requests.lock().clone();
        assert!(requests.len() >= 2, "{requests:?}");
        let quiet = requests[1] - requests[0];
        assert!(
            quiet >= answer_after + RATE_LIMIT_BACKOFF,
            "second request {quiet:?} after the first"
        );
    }

    #[tokio::test(start_paused = true)]
    async fn cancelling_stops_the_scrapers_and_the_feeder() {
        let (relay, requests) = relay_limiting_first_request(Duration::ZERO).await;
        let (events, mut received) = mpsc::channel(100);
        let cancel = CancellationToken::new();
        start(&config(), &[relay], beacon(3).await, events, &cancel).unwrap();
        tokio::time::sleep(Duration::from_secs(60)).await;
        let before = requests.lock().len();

        cancel.cancel();
        let drained = async { while received.recv().await.is_some() {} };
        let workers_ended = tokio::time::timeout(Duration::from_secs(60), drained).await;

        assert!(before > 0);
        assert!(workers_ended.is_ok());
        assert_eq!(requests.lock().len(), before);
    }

    #[tokio::test(start_paused = true)]
    async fn a_registration_with_an_unrepresentable_timestamp_does_not_stop_later_ones() {
        use std::sync::atomic::{AtomicI64, AtomicUsize, Ordering};

        use xatu_ethereum::wallclock::Wallclock;
        use xatu_proto::xatu::event::Name;

        use crate::{config::Config, monitor::Monitor, testutil::Recorder};

        let requests = Arc::new(AtomicUsize::new(0));
        let url = serve(Router::new().route(
            "/relay/v1/data/validator_registration",
            get(move || {
                let first = requests.fetch_add(1, Ordering::Relaxed) == 0;
                let timestamp = if first { "9223372036854775808" } else { "1" };
                async move {
                    Json(serde_json::json!({
                        "message": {"fee_recipient": "0x01", "gas_limit": "1", "timestamp": timestamp, "pubkey": "0x02"},
                        "signature": "0x03",
                    }))
                }
            }),
        ))
        .await;
        let relay = relay(&url);
        let recorder = Arc::new(Recorder::default());
        let monitor = Arc::new(Monitor::new(
            Config::default(),
            "test".into(),
            Arc::new(Wallclock::new(0, Duration::from_secs(12), 32)),
            vec![relay.clone()],
            vec![recorder.clone()],
            Arc::new(AtomicI64::new(0)),
        ));
        let (events, received) = mpsc::channel(100);
        let consumer = tokio::spawn(crate::handle_registration_events(monitor, received));
        start(
            &config(),
            &[relay],
            beacon(1).await,
            events,
            &CancellationToken::new(),
        )
        .unwrap();

        tokio::time::sleep(Duration::from_secs(10)).await;

        assert!(!consumer.is_finished());
        assert!(
            recorder.names().contains(&Name::MevRelayValidatorRegistration),
            "{:?}",
            recorder.names()
        );
        assert!(
            recorder
                .registration_signatures()
                .iter()
                .all(|s| s.as_deref() == Some("0x03"))
        );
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
