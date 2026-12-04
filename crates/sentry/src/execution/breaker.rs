use std::{future::Future, sync::Mutex, time::Duration};

use anyhow::{Result, anyhow};
use tokio::time::Instant;

use super::metrics::Metrics;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum State {
    Closed,
    HalfOpen,
    Open,
}

impl State {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Closed => "closed",
            Self::HalfOpen => "half-open",
            Self::Open => "open",
        }
    }
}

struct Inner {
    state: State,
    generation: u64,
    requests: u32,
    consecutive_successes: u32,
    consecutive_failures: u32,
    expiry: Option<Instant>,
}

/// Opens after more than `threshold` consecutive failures, rejects requests while open, and after the
/// reset timeout lets one trial request through: its success closes the breaker and its failure reopens
/// it. A request dropped before it finishes counts as neither.
pub(crate) struct Breaker {
    name: &'static str,
    threshold: u32,
    timeout: Duration,
    metrics: Metrics,
    inner: Mutex<Inner>,
}

impl Breaker {
    pub(crate) fn new(name: &'static str, threshold: i64, reset_timeout_secs: i64, metrics: Metrics) -> Self {
        let timeout = if reset_timeout_secs > 0 {
            Duration::from_secs(reset_timeout_secs as u64)
        } else {
            Duration::from_secs(60)
        };
        Self {
            name,
            threshold: threshold as u32,
            timeout,
            metrics,
            inner: Mutex::new(Inner {
                state: State::Closed,
                generation: 0,
                requests: 0,
                consecutive_successes: 0,
                consecutive_failures: 0,
                expiry: None,
            }),
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn set_state(&self, inner: &mut Inner, state: State, now: Instant) {
        if inner.state == state {
            return;
        }
        let prev = inner.state;
        inner.state = state;
        Self::new_generation(inner, self.timeout, now);
        tracing::info!(
            module = "sentry",
            from_state = prev.as_str(),
            to_state = state.as_str(),
            "Circuit breaker state changed"
        );
        self.metrics.set_breaker_state(self.name, state.as_str());
    }

    fn new_generation(inner: &mut Inner, timeout: Duration, now: Instant) {
        inner.generation += 1;
        inner.requests = 0;
        inner.consecutive_successes = 0;
        inner.consecutive_failures = 0;
        inner.expiry = match inner.state {
            State::Open => Some(now + timeout),
            State::Closed | State::HalfOpen => None,
        };
    }

    fn current(&self, inner: &mut Inner, now: Instant) -> (State, u64) {
        if inner.state == State::Open && inner.expiry.is_some_and(|e| e < now) {
            self.set_state(inner, State::HalfOpen, now);
        }
        (inner.state, inner.generation)
    }

    pub(crate) fn state(&self) -> State {
        let mut inner = self.lock();
        self.current(&mut inner, Instant::now()).0
    }

    pub(crate) async fn execute<T, F>(&self, req: F) -> Result<T>
    where
        F: Future<Output = Result<T>>,
    {
        let generation = {
            let mut inner = self.lock();
            let (state, generation) = self.current(&mut inner, Instant::now());
            if state == State::Open {
                return Err(anyhow!("circuit breaker is open"));
            }
            if state == State::HalfOpen && inner.requests >= 1 {
                return Err(anyhow!("too many requests"));
            }
            inner.requests = inner.requests.saturating_add(1);
            generation
        };
        let mut pending = PendingRequest {
            breaker: self,
            generation,
            finished: false,
        };
        let result = req.await;
        pending.finished = true;
        let mut inner = self.lock();
        let now = Instant::now();
        let (state, current) = self.current(&mut inner, now);
        if current == generation {
            if result.is_ok() {
                inner.consecutive_successes = inner.consecutive_successes.saturating_add(1);
                inner.consecutive_failures = 0;
                if state == State::HalfOpen && inner.consecutive_successes >= 1 {
                    self.set_state(&mut inner, State::Closed, now);
                }
            } else {
                match state {
                    State::Closed => {
                        inner.consecutive_failures = inner.consecutive_failures.saturating_add(1);
                        inner.consecutive_successes = 0;
                        if inner.consecutive_failures > self.threshold {
                            self.set_state(&mut inner, State::Open, now);
                        }
                    }
                    State::HalfOpen => self.set_state(&mut inner, State::Open, now),
                    State::Open => {}
                }
            }
        }
        result
    }
}

struct PendingRequest<'a> {
    breaker: &'a Breaker,
    generation: u64,
    finished: bool,
}

impl Drop for PendingRequest<'_> {
    fn drop(&mut self) {
        if self.finished {
            return;
        }
        let mut inner = self.breaker.lock();
        if inner.generation == self.generation {
            inner.requests = inner.requests.saturating_sub(1);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test(start_paused = true)]
    async fn trips_after_more_than_threshold_failures_and_recovers() {
        let b = Breaker::new("test", 2, 1, Metrics::new("test"));
        for _ in 0..3 {
            assert!(b.execute(async { Err::<(), _>(anyhow!("boom")) }).await.is_err());
        }
        assert_eq!(b.state(), State::Open);
        let err = b.execute(async { Ok(()) }).await.unwrap_err();
        assert_eq!(err.to_string(), "circuit breaker is open");
        tokio::time::sleep(Duration::from_millis(1100)).await;
        assert_eq!(b.state(), State::HalfOpen);
        b.execute(async { Ok(()) }).await.unwrap();
        assert_eq!(b.state(), State::Closed);
    }

    #[tokio::test(start_paused = true)]
    async fn a_cancelled_half_open_trial_lets_the_next_request_through() {
        let b = Breaker::new("test", 0, 1, Metrics::new("test"));
        assert!(b.execute(async { Err::<(), _>(anyhow!("boom")) }).await.is_err());
        tokio::time::sleep(Duration::from_millis(1100)).await;
        assert_eq!(b.state(), State::HalfOpen);
        let trial = tokio::time::timeout(
            Duration::from_secs(1),
            b.execute(std::future::pending::<Result<()>>()),
        )
        .await;
        assert!(trial.is_err());

        b.execute(async { Ok(()) }).await.unwrap();
        assert_eq!(b.state(), State::Closed);
    }
}
