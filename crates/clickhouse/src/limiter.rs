use std::sync::Mutex;
use std::time::{Duration, Instant};

use tokio::sync::Notify;

use crate::config::AdaptiveLimiterConfig;

struct State {
    limit: f64,
    inflight: usize,
    queued: usize,
    min_rtt: Option<Duration>,
    smoothed_rtt: Option<f64>,
    successes: u64,
}

/// Per-table AIMD concurrency limiter with a bounded wait queue, approximating
/// failsafe-go's adaptive limiter used by the Go implementation.
pub struct AdaptiveLimiter {
    min: f64,
    max: f64,
    initial_factor: f64,
    max_factor: f64,
    state: Mutex<State>,
    notify: Notify,
}

pub struct Permit<'a> {
    limiter: &'a AdaptiveLimiter,
    started: Instant,
    done: bool,
}

#[derive(Debug, Clone, Copy)]
pub struct Rejected;

impl AdaptiveLimiter {
    pub fn new(cfg: &AdaptiveLimiterConfig) -> Option<Self> {
        if !cfg.enabled {
            return None;
        }
        Some(Self {
            min: cfg.min_limit as f64,
            max: cfg.max_limit as f64,
            initial_factor: cfg.queue_initial_rejection_factor,
            max_factor: cfg.queue_max_rejection_factor,
            state: Mutex::new(State {
                limit: cfg.initial_limit as f64,
                inflight: 0,
                queued: 0,
                min_rtt: None,
                smoothed_rtt: None,
                successes: 0,
            }),
            notify: Notify::new(),
        })
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, State> {
        self.state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    pub fn stats(&self) -> (usize, usize, usize) {
        let s = self.lock();
        (s.limit as usize, s.inflight, s.queued)
    }

    pub async fn acquire(&self) -> Result<Permit<'_>, Rejected> {
        let mut queued = false;
        loop {
            let notified = self.notify.notified();
            {
                let mut s = self.lock();
                if (s.inflight as f64) < s.limit.floor().max(1.0) {
                    s.inflight += 1;
                    if queued {
                        s.queued -= 1;
                    }
                    return Ok(Permit {
                        limiter: self,
                        started: Instant::now(),
                        done: false,
                    });
                }
                if !queued {
                    let factor = if s.successes < 10 {
                        self.initial_factor
                    } else {
                        self.max_factor
                    };
                    if s.queued as f64 >= s.limit * factor {
                        return Err(Rejected);
                    }
                    s.queued += 1;
                    queued = true;
                }
            }
            notified.await;
        }
    }

    fn release(&self, rtt: Option<Duration>) {
        {
            let mut s = self.lock();
            s.inflight = s.inflight.saturating_sub(1);
            match rtt {
                Some(rtt) => {
                    s.successes += 1;
                    let secs = rtt.as_secs_f64();
                    let min_rtt = s.min_rtt.map_or(rtt, |m| m.min(rtt));
                    s.min_rtt = Some(min_rtt);
                    let smoothed = s.smoothed_rtt.map_or(secs, |p| p * 0.9 + secs * 0.1);
                    s.smoothed_rtt = Some(smoothed);
                    let gradient = min_rtt.as_secs_f64().max(1e-3) / smoothed.max(1e-3);
                    if gradient >= 0.5 {
                        s.limit = (s.limit + 1.0 / s.limit.max(1.0)).min(self.max);
                    } else {
                        s.limit = (s.limit * 0.95).max(self.min);
                    }
                }
                None => {
                    s.limit = (s.limit * 0.9).max(self.min);
                }
            }
        }
        self.notify.notify_one();
    }
}

impl Permit<'_> {
    pub fn record(mut self) {
        self.done = true;
        self.limiter.release(Some(self.started.elapsed()));
    }

    pub fn drop_failed(mut self) {
        self.done = true;
        self.limiter.release(None);
    }
}

impl Drop for Permit<'_> {
    fn drop(&mut self) {
        if !self.done {
            self.limiter.release(None);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn rejects_when_queue_full() {
        let cfg = AdaptiveLimiterConfig {
            enabled: true,
            min_limit: 1,
            max_limit: 1,
            initial_limit: 1,
            queue_initial_rejection_factor: 0.0,
            queue_max_rejection_factor: 0.0,
        };
        let l = AdaptiveLimiter::new(&cfg).unwrap();
        let p = l.acquire().await.unwrap();
        assert!(l.acquire().await.is_err());
        p.record();
        assert!(l.acquire().await.is_ok());
    }
}
