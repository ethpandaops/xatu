use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use tower::util::ServiceFn;
use tower::{Service, ServiceExt, service_fn};
use tower_resilience_adaptive::{AdaptiveError, AdaptiveService, Gradient2};

use crate::WriteError;
use crate::config::AdaptiveLimiterConfig;

pub(crate) type Insert = Pin<Box<dyn Future<Output = Result<(), WriteError>> + Send>>;

type RunInsert = ServiceFn<fn(Insert) -> Insert>;

/// Per-table Gradient2 concurrency limiter around inserts. An insert over the
/// limit waits for a slot instead of being rejected.
pub(crate) struct AdaptiveLimiter {
    service: AdaptiveService<RunInsert, Gradient2>,
    queued: AtomicUsize,
}

struct Queued<'a>(&'a AtomicUsize);

impl<'a> Queued<'a> {
    fn enter(count: &'a AtomicUsize) -> Self {
        count.fetch_add(1, Ordering::Relaxed);
        Self(count)
    }
}

impl Drop for Queued<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::Relaxed);
    }
}

impl AdaptiveLimiter {
    /// `None` when the limiter is disabled. `cfg` must have passed
    /// [`AdaptiveLimiterConfig::validate`].
    pub(crate) fn new(cfg: &AdaptiveLimiterConfig) -> Option<Self> {
        if !cfg.enabled {
            return None;
        }
        let algorithm = Gradient2::builder()
            .min_limit(cfg.min_limit as usize)
            .max_limit(cfg.max_limit as usize)
            .initial_limit(cfg.initial_limit as usize)
            .build()
            .ok()?;
        let run: fn(Insert) -> Insert = std::convert::identity;
        Some(Self {
            service: AdaptiveService::new(service_fn(run), Arc::new(algorithm)),
            queued: AtomicUsize::new(0),
        })
    }

    /// Current limit, in-flight inserts and inserts waiting for a slot.
    pub(crate) fn stats(&self) -> (usize, usize, usize) {
        (
            self.service.limit(),
            self.service.in_flight(),
            self.queued.load(Ordering::Relaxed),
        )
    }

    pub(crate) async fn run(&self, insert: Insert) -> Result<(), AdaptiveError<WriteError>> {
        let mut service = self.service.clone();
        let queued = Queued::enter(&self.queued);
        service.ready().await?;
        drop(queued);
        service.call(insert).await
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    #[tokio::test(start_paused = true)]
    async fn inserts_over_the_limit_wait_instead_of_being_rejected() {
        let cfg = AdaptiveLimiterConfig {
            enabled: true,
            min_limit: 1,
            max_limit: 1,
            initial_limit: 1,
            queue_initial_rejection_factor: 1.0,
            queue_max_rejection_factor: 1.0,
        };
        let limiter = Arc::new(AdaptiveLimiter::new(&cfg).unwrap());
        let (release, released) = tokio::sync::oneshot::channel::<()>();
        let blocking = tokio::spawn({
            let limiter = limiter.clone();
            async move {
                limiter
                    .run(Box::pin(async move {
                        released.await.ok();
                        Ok(())
                    }))
                    .await
            }
        });
        while limiter.stats().1 == 0 {
            tokio::task::yield_now().await;
        }
        let waiting: Vec<_> = (0..4)
            .map(|_| {
                let limiter = limiter.clone();
                tokio::spawn(async move { limiter.run(Box::pin(async { Ok(()) })).await })
            })
            .collect();
        while limiter.stats().2 < 4 {
            tokio::task::yield_now().await;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert_eq!(limiter.stats(), (1, 1, 4));
        assert!(waiting.iter().all(|w| !w.is_finished()));

        release.send(()).unwrap();
        blocking.await.unwrap().unwrap();
        for w in waiting {
            w.await.unwrap().unwrap();
        }
        assert_eq!(limiter.stats(), (1, 0, 0));
    }
}
