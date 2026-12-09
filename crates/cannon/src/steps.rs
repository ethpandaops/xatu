use std::{future::Future, sync::LazyLock, time::Duration};

use anyhow::Result;
use tokio::task::JoinSet;
use tokio_util::sync::CancellationToken;

/// Leaves time to stop the sinks within the 60 s a deployment has between
/// SIGTERM and its kill.
pub(crate) const DRAIN_TIMEOUT: Duration = Duration::from_secs(40);

const MIN_BACKOFF: Duration = Duration::from_millis(500);

pub(crate) const MAX_BACKOFF: Duration = Duration::from_secs(180);

/// One per step that failed, so a deriver looping on a node that cannot serve it is a number
/// rather than a line in a log.
static FAILED_STEPS: LazyLock<prometheus::CounterVec> = LazyLock::new(|| {
    xatu_common::metrics::counter_vec(
        "xatu_cannon_failed_steps_total",
        "Steps that failed and will be retried",
        &["module", "cannon_type"],
    )
});

/// Runs `step` on every position `next` returns until `stop` is cancelled.
/// Cancelling `stop` ends waiting for a position or backing off at once, but
/// never interrupts a step that has started.
pub(crate) async fn run<P, N, S>(
    stop: &CancellationToken,
    module: &str,
    name: &str,
    mut next: impl FnMut() -> N,
    mut step: impl FnMut(P) -> S,
) where
    N: Future<Output = Result<P>>,
    S: Future<Output = Result<()>>,
{
    let mut backoff = MIN_BACKOFF;
    loop {
        if stop
            .run_until_cancelled(tokio::time::sleep(Duration::from_millis(100)))
            .await
            .is_none()
        {
            return;
        }
        let Some(position) = stop.run_until_cancelled(next()).await else {
            return;
        };
        let stepped = match position {
            Ok(position) => step(position).await,
            Err(e) => Err(e),
        };
        match stepped {
            Ok(()) => backoff = MIN_BACKOFF,
            Err(e) => {
                FAILED_STEPS.with_label_values(&[module, name]).inc();
                tracing::warn!(
                    module,
                    r#type = name,
                    error = format!("{e:#}"),
                    next_attempt = u64::try_from(backoff.as_nanos()).unwrap_or(u64::MAX),
                    "Failed to process"
                );
                if stop
                    .run_until_cancelled(tokio::time::sleep(backoff))
                    .await
                    .is_none()
                {
                    return;
                }
                backoff = backoff.mul_f64(1.5).min(MAX_BACKOFF);
            }
        }
    }
}

/// Cancels `stop`, waits up to `deadline` for `tasks` to finish the steps in
/// flight, then aborts the tasks that are left.
pub(crate) async fn drain(tasks: &mut JoinSet<Result<()>>, stop: &CancellationToken, deadline: Duration) {
    stop.cancel();
    let finished = tokio::time::timeout(deadline, async { while tasks.join_next().await.is_some() {} }).await;
    if finished.is_err() {
        tracing::warn!(
            derivers = tasks.len(),
            "Derivers did not finish their steps before the drain deadline"
        );
        tasks.abort_all();
        while tasks.join_next().await.is_some() {}
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
    };

    use tokio::{sync::Notify, time::Instant};

    use super::*;

    struct Deriver {
        next: AtomicU64,
        started: Mutex<Vec<u64>>,
        location: Mutex<Option<u64>>,
        in_flight: Notify,
        write_takes: Duration,
    }

    impl Deriver {
        fn new(write_takes: Duration) -> Arc<Self> {
            Arc::new(Self {
                next: AtomicU64::new(1),
                started: Mutex::new(Vec::new()),
                location: Mutex::new(None),
                in_flight: Notify::new(),
                write_takes,
            })
        }

        fn next(&self) -> std::future::Ready<Result<u64>> {
            std::future::ready(Ok(self.next.fetch_add(1, Ordering::SeqCst)))
        }

        async fn step(&self, position: u64) -> Result<()> {
            self.started.lock().unwrap().push(position);
            self.in_flight.notify_one();
            tokio::time::sleep(self.write_takes).await;
            *self.location.lock().unwrap() = Some(position);
            Ok(())
        }
    }

    async fn shut_down_during_first_step(deriver: &Arc<Deriver>) -> Duration {
        let stop = CancellationToken::new();
        let mut tasks = JoinSet::new();
        {
            let deriver = Arc::clone(deriver);
            let stop = stop.clone();
            tasks.spawn(async move {
                run(&stop, "test", "TEST", || deriver.next(), |p| deriver.step(p)).await;
                Ok(())
            });
        }
        deriver.in_flight.notified().await;
        let signalled = Instant::now();
        tokio::time::timeout(Duration::from_secs(600), drain(&mut tasks, &stop, DRAIN_TIMEOUT))
            .await
            .expect("the drain ends");
        assert!(tasks.is_empty());
        signalled.elapsed()
    }

    #[tokio::test(start_paused = true)]
    async fn a_step_in_flight_at_shutdown_finishes_its_write_and_advances_the_location() {
        let deriver = Deriver::new(Duration::from_secs(25));

        let took = shut_down_during_first_step(&deriver).await;

        assert_eq!(*deriver.location.lock().unwrap(), Some(1));
        assert_eq!(*deriver.started.lock().unwrap(), [1]);
        assert_eq!(took, Duration::from_secs(25));
    }

    #[tokio::test(start_paused = true)]
    async fn a_step_still_writing_at_the_drain_deadline_is_aborted_without_advancing_the_location() {
        let deriver = Deriver::new(Duration::from_secs(300));

        let took = shut_down_during_first_step(&deriver).await;

        assert_eq!(*deriver.location.lock().unwrap(), None);
        assert_eq!(*deriver.started.lock().unwrap(), [1]);
        assert_eq!(took, DRAIN_TIMEOUT);
    }
}
