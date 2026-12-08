mod cryo;
mod datasets;
pub(crate) mod iterator;
mod rows;

use std::{
    sync::{Arc, LazyLock, Mutex},
    time::{Duration, Instant},
};

use anyhow::{Context, Result};
use tokio_util::sync::CancellationToken;
use xatu_proto::xatu::{CannonType, DecoratedEvent};

use crate::{
    beacon::BeaconNode, config::Config, config::ExecutionDeriverConfig, coordinator::Coordinator,
    events::Ctx, iterator::Direction, output::Output, steps,
};

use datasets::Dataset;
use iterator::{BackfillingBlock, Ceiling, Position};

pub(crate) struct ExecutionDeriver {
    dataset: &'static Dataset,
    cfg: ExecutionDeriverConfig,
    iterator: BackfillingBlock,
    cryo: Arc<cryo::Runner>,
    ctx: Arc<Ctx>,
    unavailable: Unavailable,
}

pub(crate) fn build(
    config: &Config,
    ctx: &Arc<Ctx>,
    coordinator: &Coordinator,
    beacon: &Arc<BeaconNode>,
) -> Result<Vec<Arc<ExecutionDeriver>>> {
    let enabled: Vec<&'static Dataset> = datasets::ALL
        .iter()
        .filter(|dataset| (dataset.config)(&config.derivers.execution).enabled)
        .collect();
    let runner = Arc::new(cryo::Runner::new(
        config.cryo.clone(),
        config.ethereum.execution.address.clone(),
        enabled,
    )?);
    let ceiling = Arc::new(Ceiling::new(Arc::clone(beacon)));
    Ok(datasets::ALL
        .iter()
        .map(|dataset| {
            let cfg = (dataset.config)(&config.derivers.execution).clone();
            Arc::new(ExecutionDeriver {
                dataset,
                iterator: BackfillingBlock::new(
                    dataset.cannon_type,
                    coordinator.clone(),
                    Arc::clone(beacon),
                    Arc::clone(&ceiling),
                    cfg.iterator.clone(),
                ),
                cfg,
                cryo: Arc::clone(&runner),
                ctx: Arc::clone(ctx),
                unavailable: Unavailable::default(),
            })
        })
        .collect())
}

/// One per block range acted on as unavailable: a head range skipped or a backfill parked. Both
/// lose blocks, so a deriver that is quietly dropping ranges is visible rather than a line in a
/// log.
static UNAVAILABLE_RANGES: LazyLock<prometheus::CounterVec> = LazyLock::new(|| {
    xatu_common::metrics::counter_vec(
        "xatu_cannon_execution_unavailable_ranges_total",
        "Block ranges the execution node reported it cannot serve, which were skipped or parked",
        &["cannon_type", "network", "direction"],
    )
});

/// The range the node last reported it cannot serve, so a repeated report can be told from a
/// first one. See `step` for why only a repeat is acted on.
struct Unavailable {
    first: Mutex<Option<(Position, Instant)>>,
    /// How long the node has to keep saying so. A retry follows a failed step after a backoff
    /// that starts at half a second, so consecutive reports alone prove nothing: a node that is
    /// restarting is still restarting 600 ms later. The window is the longest backoff `steps`
    /// uses, so a range is only written off once the node has rejected it across the time a
    /// deriver takes to give up on an ordinary failure.
    after: Duration,
}

impl Default for Unavailable {
    fn default() -> Self {
        Self {
            first: Mutex::new(None),
            after: steps::MAX_BACKOFF,
        }
    }
}

impl Unavailable {
    fn reported_twice(&self, position: Position) -> bool {
        let mut first = self
            .first
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        match *first {
            Some((seen, at)) if seen == position && at.elapsed() >= self.after => {
                *first = None;
                true
            }
            Some((seen, _)) if seen == position => false,
            _ => {
                *first = Some((position, Instant::now()));
                false
            }
        }
    }

    fn forget(&self) {
        *self
            .first
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = None;
    }
}

impl ExecutionDeriver {
    pub(crate) fn cannon_type(&self) -> CannonType {
        self.dataset.cannon_type
    }

    pub(crate) async fn run(self: Arc<Self>, output: Arc<Output>, stop: CancellationToken) -> Result<()> {
        let name = self.cannon_type().as_str_name();
        let module = self.dataset.module;
        let label = self.dataset.label;
        tracing::info!(deriver = name, "Starting cannon event deriver");
        if !self.cfg.enabled {
            tracing::info!(module, r#type = name, "Execution {label} deriver disabled");
            return Ok(());
        }
        tracing::info!(module, r#type = name, "Execution {label} deriver enabled");
        self.iterator.start();
        steps::run(
            &stop,
            module,
            name,
            || Box::pin(self.next_position()),
            |position| self.step(&output, position),
        )
        .await;
        Ok(())
    }

    async fn next_position(&self) -> Result<Position> {
        self.ctx.beacon.synced()?;
        self.iterator.next().await
    }

    /// Whether the range reaches above what the execution node reports as its head. A node that
    /// cannot say is treated as having reached it, so an unreachable node does not stop a deriver
    /// from acting on a range that really is unavailable.
    async fn above_node_head(&self, position: Position) -> bool {
        match self.cryo.head_block().await {
            Ok(head) => position.to > head,
            Err(e) => {
                tracing::debug!(
                    module = self.dataset.module,
                    r#type = self.cannon_type().as_str_name(),
                    error = format!("{e:#}"),
                    "Could not read the execution node's head block"
                );
                false
            }
        }
    }

    async fn step(&self, output: &Output, position: Position) -> Result<()> {
        let events = match self.process_range(position).await {
            Ok(events) => {
                self.unavailable.forget();
                events
            }
            // A range the node will never serve, such as one before the fork that introduced the
            // data or one it has pruned. Retrying it would hold the deriver on it forever, so it
            // is skipped and said so, loudly: the blocks in it are a gap.
            //
            // Both answers to it, skipping a range at the head and parking the backfill, lose
            // blocks, and a node restarting or reloading its history can report a range it
            // normally serves as unavailable once. So the first report is retried as an ordinary
            // failure and only the second one for the same range is acted on.
            Err(e) if e.downcast_ref::<cryo::Unavailable>().is_some() => {
                // A node that has not reached this range yet answers some datasets the same way
                // as one that will never serve it: an empty result rather than an error. The
                // cannon's ceiling is the CL-finalized block, so an execution node that is
                // re-syncing or that a load balancer has moved behind the consensus node is
                // routinely asked for blocks above its own head, and acting on that would skip
                // them for good.
                if self.above_node_head(position).await {
                    tracing::warn!(
                        module = self.dataset.module,
                        r#type = self.cannon_type().as_str_name(),
                        from = position.from,
                        to = position.to,
                        error = format!("{e:#}"),
                        "The execution node has not reached this block range yet, retrying it"
                    );
                    return Err(e);
                }
                if !self.unavailable.reported_twice(position) {
                    tracing::warn!(
                        module = self.dataset.module,
                        r#type = self.cannon_type().as_str_name(),
                        from = position.from,
                        to = position.to,
                        error = format!("{e:#}"),
                        "The node reports it cannot serve this block range, retrying it once"
                    );
                    return Err(e);
                }
                UNAVAILABLE_RANGES
                    .with_label_values(&[
                        self.cannon_type().as_str_name(),
                        self.ctx.beacon.network_name(),
                        position.direction.as_str(),
                    ])
                    .inc();
                // Backfilling into blocks the node never had or has pruned goes nowhere: every
                // block below this one is as unavailable, so the backfill stops here rather than
                // walking down to genesis a range at a time. At the head the range is skipped and
                // the deriver carries on, because the blocks above it are the ones that matter.
                if position.direction == Direction::Backfill {
                    return self.iterator.stop_backfill(position, &format!("{e:#}")).await;
                }
                tracing::warn!(
                    module = self.dataset.module,
                    r#type = self.cannon_type().as_str_name(),
                    from = position.from,
                    to = position.to,
                    error = format!("{e:#}"),
                    "Skipping a block range the node cannot serve"
                );
                return self.iterator.update_location(position).await;
            }
            Err(e) => {
                tracing::error!(
                    module = self.dataset.module,
                    r#type = self.cannon_type().as_str_name(),
                    error = format!("{e:#}"),
                    "Failed to process block range"
                );
                return Err(e);
            }
        };
        output
            .send_rows(events, self.cfg.rows_per_event())
            .await
            .context("failed to send events")?;
        self.iterator.update_location(position).await
    }

    async fn process_range(&self, position: Position) -> Result<Vec<DecoratedEvent>> {
        let dataset = self.dataset;
        let frames = self
            .cryo
            .collect(dataset, position.from, position.to)
            .await
            .with_context(|| format!("failed to collect {} via cryo", dataset.collect_label))?;
        let rows_per_event = self.cfg.rows_per_event();
        let payloads = tokio::task::spawn_blocking(xatu_common::logging::in_task_context_blocking(
            move || match frames.get(dataset.cryo_name) {
                Some(frame) => dataset
                    .read(frame)
                    .map(|rows| dataset.payloads(&rows, rows_per_event)),
                None => Ok(Vec::new()),
            },
        ))
        .await
        .context("row mapping task failed")?
        .with_context(|| format!("failed to read the cryo {} columns", dataset.label))?;
        let name = dataset.event_name;
        Ok(payloads
            .into_iter()
            .map(|data| self.ctx.decorate(name, data, None))
            .collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn position(from: u64, to: u64) -> Position {
        Position {
            from,
            to,
            direction: Direction::Backfill,
        }
    }

    // Acting on an unavailable range loses blocks, so one report is not enough: a node that is
    // restarting can report a range it normally serves as unavailable. The window is zero here,
    // so what is under test is which report counts as a repeat rather than the clock.
    #[test]
    fn a_range_has_to_be_reported_unavailable_twice_in_a_row() {
        let unavailable = Unavailable {
            after: Duration::ZERO,
            ..Unavailable::default()
        };

        assert!(!unavailable.reported_twice(position(10, 19)));
        assert!(unavailable.reported_twice(position(10, 19)));
        // Acted on, so the next report of it starts over.
        assert!(!unavailable.reported_twice(position(10, 19)));

        // Another range in between is a different range, not a repeat.
        assert!(!unavailable.reported_twice(position(20, 29)));
        assert!(!unavailable.reported_twice(position(10, 19)));
        assert!(unavailable.reported_twice(position(10, 19)));

        // A range the node did serve says nothing about the next one that fails.
        assert!(!unavailable.reported_twice(position(30, 39)));
        unavailable.forget();
        assert!(!unavailable.reported_twice(position(30, 39)));
    }

    // A node that is restarting reports the same range twice in the time one retry takes, which
    // is why consecutive reports are not enough on their own.
    #[test]
    fn a_range_reported_twice_within_the_window_is_not_acted_on() {
        let unavailable = Unavailable::default();

        assert!(!unavailable.reported_twice(position(10, 19)));
        assert!(!unavailable.reported_twice(position(10, 19)));
        assert!(!unavailable.reported_twice(position(10, 19)));
    }
}
