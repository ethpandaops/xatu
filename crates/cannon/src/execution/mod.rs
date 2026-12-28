mod cryo;
mod datasets;
pub(crate) mod iterator;
mod rows;

use std::{
    sync::{Arc, LazyLock, Mutex},
    time::{Duration, Instant},
};

use anyhow::{Context, Result, bail};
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

/// One per block skipped because the node's answer for it is larger than the node or
/// `cryo.maxCollectionBytes` allow, which is a gap in the data.
static OVERSIZED_BLOCKS: LazyLock<prometheus::CounterVec> = LazyLock::new(|| {
    xatu_common::metrics::counter_vec(
        "xatu_cannon_execution_oversized_blocks_total",
        "Blocks skipped because the execution node's answer for them is larger than it or cryo.maxCollectionBytes allows",
        &["cannon_type", "network", "direction"],
    )
});

/// One per collection whose rows failed their dataset's check, which is a node answering with
/// rows that cannot be the blocks' own. The range is retried like any failure, and this counter is
/// what tells such an answer apart from the others `xatu_cannon_failed_steps_total` counts.
static REJECTED_RANGES: LazyLock<prometheus::CounterVec> = LazyLock::new(|| {
    xatu_common::metrics::counter_vec(
        "xatu_cannon_execution_rejected_ranges_total",
        "Block ranges whose rows from the execution node failed the dataset's check, which are retried",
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
        let chain_id = self.cryo.chain_id().await?;
        let expected = self.ctx.beacon.meta()?.deposit_chain_id;
        if expected != 0 && chain_id != expected {
            bail!(
                "the execution node is on chain {chain_id}, but the beacon node's deposit chain is {expected}"
            );
        }
        tracing::debug!(
            module = self.dataset.module,
            r#type = self.cannon_type().as_str_name(),
            from = position.from,
            to = position.to,
            direction = position.direction.as_str(),
            "Processing block range"
        );
        let (events, oversized) = match self.collect_events(position).await {
            Ok(collected) => {
                self.unavailable.forget();
                collected
            }
            // A range the node will never serve, such as one before the fork that introduced the
            // data or one it has pruned. Retrying it would hold the deriver on it forever, so it
            // is skipped and said so, loudly: the blocks in it are a gap.
            //
            // Both answers to it, skipping a range at the head and parking the backfill, lose
            // blocks, and a node restarting or reloading its history can report a range it
            // normally serves as unavailable for a while. So a report is retried as an ordinary
            // failure until the node has kept making it for the length of the longest backoff.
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
                        "The node reports it cannot serve this block range, retrying it until it keeps saying so"
                    );
                    return Err(e);
                }
                // The fork that introduced the data, or the oldest block a node keeps, can fall
                // inside a range, and the blocks above it are still served.
                let (unserved_to, oversized) = match self.served_top(position).await? {
                    Some((from, events, oversized)) => {
                        output
                            .send_rows(events, self.cfg.rows_per_event())
                            .await
                            .context("failed to send events")?;
                        if from == position.from {
                            self.unavailable.forget();
                            self.iterator.update_location(position).await?;
                            self.skip_oversized(position.direction, oversized);
                            return Ok(());
                        }
                        (from - 1, oversized)
                    }
                    None => (position.to, Vec::new()),
                };
                // Backfilling into blocks the node never had or has pruned goes nowhere: every
                // block below this one is as unavailable, so the backfill stops here rather than
                // walking down to genesis a range at a time. At the head the range is skipped and
                // the deriver carries on, because the blocks above it are the ones that matter.
                if position.direction == Direction::Backfill {
                    self.iterator.stop_backfill(position, &format!("{e:#}")).await?;
                } else {
                    tracing::warn!(
                        module = self.dataset.module,
                        r#type = self.cannon_type().as_str_name(),
                        from = position.from,
                        to = unserved_to,
                        error = format!("{e:#}"),
                        "Skipping a block range the node cannot serve"
                    );
                    self.iterator.update_location(position).await?;
                }
                self.skip_oversized(position.direction, oversized);
                UNAVAILABLE_RANGES
                    .with_label_values(&[
                        self.cannon_type().as_str_name(),
                        self.ctx.beacon.network_name(),
                        position.direction.as_str(),
                    ])
                    .inc();
                return Ok(());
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
        self.iterator.update_location(position).await?;
        self.skip_oversized(position.direction, oversized);
        Ok(())
    }

    /// The events of a range, collected in halves down to single blocks when its answers are too
    /// large, with the blocks too large on their own left out and returned beside them. The node
    /// gives the same answer every time it is asked, so retrying the range would hold the deriver
    /// on it forever, and only those blocks are lost. Any other failure of a piece, including one
    /// the node cannot serve, fails the whole range, so it is retried or handled as unavailable
    /// as a whole.
    async fn collect_events(&self, position: Position) -> Result<(Vec<DecoratedEvent>, Vec<Oversized>)> {
        let mut events = Vec::new();
        let mut oversized = Vec::new();
        let mut pieces = vec![position];
        while let Some(piece) = pieces.pop() {
            match self.process_range(piece).await {
                Ok(collected) => events.extend(collected),
                Err(e) if e.downcast_ref::<cryo::TooLarge>().is_none() => return Err(e),
                Err(e) => match halves(piece).as_slice() {
                    [] => oversized.push(Oversized {
                        block: piece.from,
                        error: format!("{e:#}"),
                    }),
                    split => {
                        if piece == position {
                            tracing::info!(
                                module = self.dataset.module,
                                r#type = self.cannon_type().as_str_name(),
                                from = position.from,
                                to = position.to,
                                error = format!("{e:#}"),
                                "Collecting a block range too large to collect whole in pieces"
                            );
                        }
                        pieces.extend_from_slice(split);
                    }
                },
            }
        }
        Ok((events, oversized))
    }

    /// Says which blocks a range that is done left out, once it is done, so a range that fails
    /// and is retried counts each of them once.
    fn skip_oversized(&self, direction: Direction, oversized: Vec<Oversized>) {
        for Oversized { block, error } in oversized {
            tracing::warn!(
                module = self.dataset.module,
                r#type = self.cannon_type().as_str_name(),
                block,
                direction = direction.as_str(),
                error,
                "Skipping a block whose answer is too large to collect"
            );
            OVERSIZED_BLOCKS
                .with_label_values(&[
                    self.cannon_type().as_str_name(),
                    self.ctx.beacon.network_name(),
                    direction.as_str(),
                ])
                .inc();
        }
    }

    /// The events of the blocks at the top of a range the node reported it cannot serve, and the
    /// first of those blocks, when the node serves its top block. The blocks a node will not serve
    /// are the ones below a fork or below the oldest block it keeps, so they are a run at the
    /// bottom of the range and the first served block is found by halving. A range that does not
    /// split that way is treated as unavailable as a whole.
    async fn served_top(
        &self,
        position: Position,
    ) -> Result<Option<(u64, Vec<DecoratedEvent>, Vec<Oversized>)>> {
        if !self.serves(position.to).await? {
            return Ok(None);
        }
        let (mut unserved, mut served) = (position.from, position.to);
        while served - unserved > 1 {
            let block = unserved + (served - unserved) / 2;
            if self.serves(block).await? {
                served = block;
            } else {
                unserved = block;
            }
        }
        match self
            .collect_events(Position {
                from: served,
                ..position
            })
            .await
        {
            Ok((events, oversized)) => Ok(Some((served, events, oversized))),
            Err(e) if e.downcast_ref::<cryo::Unavailable>().is_some() => Ok(None),
            Err(e) => Err(e),
        }
    }

    /// Whether the node serves a block. One whose answer is too large to collect is served: the
    /// node has it, and the range above the unserved run is collected in pieces.
    async fn serves(&self, block: u64) -> Result<bool> {
        match self.cryo.collect(self.dataset, block, block).await {
            Ok(_) => Ok(true),
            Err(e) if e.downcast_ref::<cryo::TooLarge>().is_some() => Ok(true),
            Err(e) if e.downcast_ref::<cryo::Unavailable>().is_some() => Ok(false),
            Err(e) => Err(e),
        }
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
        .context("row mapping task failed")?;
        if payloads
            .as_ref()
            .is_err_and(|e| e.downcast_ref::<datasets::Rejected>().is_some())
        {
            REJECTED_RANGES
                .with_label_values(&[
                    self.cannon_type().as_str_name(),
                    self.ctx.beacon.network_name(),
                    position.direction.as_str(),
                ])
                .inc();
        }
        let payloads =
            payloads.with_context(|| format!("failed to read the cryo {} columns", dataset.label))?;
        let name = dataset.event_name;
        Ok(payloads
            .into_iter()
            .map(|data| self.ctx.decorate(name, data, None))
            .collect())
    }
}

/// A block left out of a range because its answer is too large to collect on its own.
struct Oversized {
    block: u64,
    error: String,
}

/// The two halves of a range, the upper one first so that popping them collects the range in
/// block order; none for a single block.
fn halves(position: Position) -> Vec<Position> {
    if position.from == position.to {
        return Vec::new();
    }
    let middle = position.from + (position.to - position.from) / 2;
    vec![
        Position {
            from: middle + 1,
            ..position
        },
        Position {
            to: middle,
            ..position
        },
    ]
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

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

    async fn deriver(
        typ: CannonType,
        node: &cryo::tests::StubNode,
        store: &iterator::tests::Store,
    ) -> ExecutionDeriver {
        use crate::config::{BlockIteratorBackfillConfig, BlockIteratorConfig, CryoConfig};
        let dataset = datasets::ALL.iter().find(|d| d.cannon_type == typ).unwrap();
        let beacon = iterator::tests::beacon(Arc::new(std::sync::atomic::AtomicU64::new(100))).await;
        ExecutionDeriver {
            dataset,
            cfg: ExecutionDeriverConfig::default(),
            iterator: BackfillingBlock::new(
                typ,
                iterator::tests::coordinator(store).await,
                Arc::clone(&beacon),
                Arc::new(Ceiling::new(Arc::clone(&beacon))),
                BlockIteratorConfig {
                    max_range_size: 10,
                    backfill: BlockIteratorBackfillConfig {
                        enabled: true,
                        to_block: 0,
                    },
                },
            ),
            cryo: Arc::new(
                cryo::Runner::new(CryoConfig::default(), node.url.clone(), vec![dataset]).unwrap(),
            ),
            ctx: Arc::new(Ctx::new(
                beacon,
                xatu_proto::xatu::ClientMeta::default(),
                Arc::new(std::sync::atomic::AtomicI64::new(0)),
            )),
            unavailable: Unavailable {
                after: Duration::ZERO,
                ..Unavailable::default()
            },
        }
    }

    // A deriver running across the fork that introduced block access lists gets a range that
    // starts before it, and the blocks after the fork in that range are still collected.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_range_across_the_fork_keeps_the_blocks_after_it() {
        let node = cryo::tests::stub_node(1_000, |block| match block {
            ..95 => serde_json::json!({"code": -32001, "message": "pre-fork"}),
            _ => serde_json::json!([]),
        })
        .await;
        let store = iterator::tests::Store::new(None);
        let deriver = deriver(CannonType::ExecutionCanonicalBalAccounts, &node, &store).await;
        let across = Position {
            from: 90,
            to: 99,
            direction: Direction::Head,
        };
        let before = Position {
            from: 80,
            to: 89,
            direction: Direction::Head,
        };

        let first_served =
            |served: Option<(u64, Vec<DecoratedEvent>, Vec<Oversized>)>| served.map(|(from, ..)| from);
        assert_eq!(first_served(deriver.served_top(across).await.unwrap()), Some(95));
        assert_eq!(first_served(deriver.served_top(before).await.unwrap()), None);
    }

    // The counter is of ranges skipped or parked, so a park the coordinator did not store is not
    // one, however often it is tried.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_park_that_did_not_happen_is_not_counted() {
        let typ = CannonType::ExecutionCanonicalBalNonceChanges;
        let node =
            cryo::tests::stub_node(1_000, |_| serde_json::json!({"code": 4444, "message": "pruned"})).await;
        let store =
            iterator::tests::Store::older(Some(iterator::new_location(typ, "7", 100, 60, false).unwrap()));
        let deriver = deriver(typ, &node, &store).await;
        let position = deriver.iterator.next().await.unwrap();
        assert_eq!(position.direction, Direction::Backfill);
        let output = Output::new(Vec::new(), "test".into());
        let counted = || {
            UNAVAILABLE_RANGES
                .with_label_values(&[typ.as_str_name(), deriver.ctx.beacon.network_name(), "backfill"])
                .get()
        };
        let before = counted();

        for _ in 0..4 {
            assert!(deriver.step(&output, position).await.is_err());
        }

        assert!(!store.backfill_complete());
        assert_eq!(counted() - before, 0.0);
    }

    // A node that reported a range unavailable and serves all of it when asked again had a blip,
    // so the range is collected rather than counted as a gap, down to block 0.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_range_the_node_serves_after_all_is_collected_not_skipped() {
        let typ = CannonType::ExecutionCanonicalBalAccounts;
        let asked = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let node = cryo::tests::stub_node(1_000, move |_| {
            if asked.fetch_add(1, std::sync::atomic::Ordering::SeqCst) < 2 {
                serde_json::json!({"code": -32001, "message": "pre-fork"})
            } else {
                serde_json::json!([])
            }
        })
        .await;
        let store = iterator::tests::Store::new(None);
        let deriver = deriver(typ, &node, &store).await;
        let position = Position {
            from: 0,
            to: 0,
            direction: Direction::Head,
        };
        let output = Output::new(Vec::new(), "test".into());
        let counted = || {
            UNAVAILABLE_RANGES
                .with_label_values(&[typ.as_str_name(), deriver.ctx.beacon.network_name(), "head"])
                .get()
        };
        let before = counted();

        assert!(deriver.step(&output, position).await.is_err());
        deriver.step(&output, position).await.unwrap();

        assert_eq!(counted() - before, 0.0);
    }

    // A node that answers with logs that cannot be the block's own fails the range, and says so on
    // a counter of its own rather than only among the deriver's other failures.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_range_whose_logs_are_not_the_blocks_own_is_counted_and_not_sent() {
        let typ = CannonType::ExecutionCanonicalLogs;
        let node = cryo::tests::stub_node(1_000, |block| {
            let log = |transaction: u64| {
                serde_json::json!({
                    "address": format!("0x{}", "11".repeat(20)),
                    "topics": [format!("0x{}", "22".repeat(32))],
                    "data": "0x",
                    "blockHash": format!("0x{block:064x}"),
                    "blockNumber": format!("{block:#x}"),
                    "transactionHash": format!("0x{transaction:064x}"),
                    "transactionIndex": format!("{transaction:#x}"),
                    "logIndex": "0x0",
                    "removed": false,
                })
            };
            serde_json::json!([log(0), log(1)])
        })
        .await;
        let store = iterator::tests::Store::new(None);
        let deriver = deriver(typ, &node, &store).await;
        let position = Position {
            from: 5,
            to: 5,
            direction: Direction::Head,
        };
        let recorder = Arc::new(Recorder::default());
        let output = Output::new(vec![recorder.clone()], "test".into());
        let rejected = || {
            REJECTED_RANGES
                .with_label_values(&[typ.as_str_name(), deriver.ctx.beacon.network_name(), "head"])
                .get()
        };
        let before = rejected();

        let err = deriver.step(&output, position).await.unwrap_err();

        assert!(
            format!("{err:#}").contains("block 5 has log index 0 where 1 belongs"),
            "{err:#}"
        );
        assert_eq!(rejected() - before, 1.0);
        assert!(recorder.0.lock().unwrap().is_empty());
    }

    #[derive(Default)]
    struct Recorder(Mutex<Vec<xatu_common::output::Event>>);

    #[async_trait::async_trait]
    impl xatu_common::output::Sink for Recorder {
        async fn start(&self) -> Result<()> {
            Ok(())
        }
        async fn stop(&self) -> Result<()> {
            Ok(())
        }
        fn sink_type(&self) -> &'static str {
            "recorder"
        }
        fn name(&self) -> &'static str {
            "recorder"
        }
        async fn handle_new_decorated_events(&self, events: Vec<xatu_common::output::Event>) -> Result<()> {
            self.0.lock().unwrap().extend(events);
            Ok(())
        }
    }

    impl Recorder {
        fn transfer_blocks(&self) -> Vec<u64> {
            use xatu_proto::xatu::decorated_event::Data as D;
            let mut blocks: Vec<u64> = self
                .0
                .lock()
                .unwrap()
                .iter()
                .flat_map(|event| match &event.data {
                    Some(D::ExecutionCanonicalNativeTransfers(payload)) => {
                        payload.native_transfers.iter().map(|t| t.block_number).collect()
                    }
                    _ => Vec::new(),
                })
                .collect();
            blocks.sort_unstable();
            blocks
        }
    }

    /// One native transfer in `block`, with 2 KB of call data so that a block's answer has a size
    /// worth budgeting.
    fn transfer(block: u64) -> serde_json::Value {
        serde_json::json!([{
            "action": {
                "callType": "call",
                "from": format!("0x{}", "11".repeat(20)),
                "gas": "0x0",
                "input": format!("0x{}", "ab".repeat(1024)),
                "to": format!("0x{}", "22".repeat(20)),
                "value": "0x1"
            },
            "blockHash": format!("0x{block:064x}"),
            "blockNumber": block,
            "result": {"gasUsed": "0x0", "output": "0x"},
            "subtraces": 0,
            "traceAddress": [],
            "transactionHash": format!("0x{:064x}", block + 1),
            "transactionPosition": 0,
            "type": "call"
        }])
    }

    fn oversized(typ: CannonType, deriver: &ExecutionDeriver, direction: &str) -> f64 {
        OVERSIZED_BLOCKS
            .with_label_values(&[typ.as_str_name(), deriver.ctx.beacon.network_name(), direction])
            .get()
    }

    // reth stops a trace whose recorded bytes outgrow its limit, and does so for that block every
    // time, so the block is skipped and the rest of its range kept rather than the range retried
    // forever.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_block_the_node_cannot_trace_within_its_limit_is_skipped_and_the_rest_kept() {
        let typ = CannonType::ExecutionCanonicalNativeTransfers;
        let node = cryo::tests::stub_node(1_000, |block| match block {
            13 => serde_json::json!({
                "code": -32603,
                "message": "internal EVM error occurred when executing transaction 0x915c: fatal error: trace recorded byte limit exceeded"
            }),
            _ => transfer(block),
        })
        .await;
        let store = iterator::tests::Store::new(None);
        let deriver = deriver(typ, &node, &store).await;
        let recorder = Arc::new(Recorder::default());
        let output = Output::new(vec![recorder.clone()], "test".into());
        let before = oversized(typ, &deriver, "backfill");
        let position = Position {
            from: 10,
            to: 19,
            direction: Direction::Backfill,
        };

        deriver.step(&output, position).await.unwrap();

        assert_eq!(recorder.transfer_blocks(), [10, 11, 12, 14, 15, 16, 17, 18, 19]);
        assert_eq!(oversized(typ, &deriver, "backfill") - before, 1.0);
        assert_eq!(store.marker().1, 10);
    }

    fn byte_limit() -> serde_json::Value {
        serde_json::json!({
            "code": -32603,
            "message": "internal EVM error occurred when executing transaction 0x915c: fatal error: trace recorded byte limit exceeded"
        })
    }

    // Any other failure of a piece is retried as a failure of the range: nothing of it is sent
    // or stored, and the block too large to collect is counted once the range is done, not on
    // every attempt.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_piece_that_fails_otherwise_fails_the_range_and_skips_nothing() {
        let typ = CannonType::ExecutionCanonicalNativeTransfers;
        let node = cryo::tests::stub_node(1_000, |block| match block {
            13 => serde_json::json!({"code": -32603, "message": "internal error"}),
            17 => byte_limit(),
            _ => transfer(block),
        })
        .await;
        let store = iterator::tests::Store::new(None);
        let deriver = deriver(typ, &node, &store).await;
        let recorder = Arc::new(Recorder::default());
        let output = Output::new(vec![recorder.clone()], "test".into());
        let before = oversized(typ, &deriver, "head");
        let position = Position {
            from: 10,
            to: 19,
            direction: Direction::Head,
        };

        for _ in 0..3 {
            assert!(deriver.step(&output, position).await.is_err());
        }

        assert_eq!(recorder.transfer_blocks(), Vec::<u64>::new());
        assert!(store.location().is_none());
        assert_eq!(oversized(typ, &deriver, "head") - before, 0.0);
    }

    // The bottom of a backfill range is history the node has pruned and its top holds a block too
    // large to collect. Whichever the node reports first, the range is handled as unavailable:
    // the served blocks above the pruned run are collected in pieces, the oversized one skipped,
    // and the backfill parks rather than retrying the range forever.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_range_both_pruned_and_too_large_keeps_its_served_blocks_and_parks() {
        let typ = CannonType::ExecutionCanonicalNativeTransfers;
        let node = cryo::tests::stub_node(1_000, |block| match block {
            ..15 => serde_json::json!({"code": 4444, "message": "pruned history unavailable"}),
            19 => byte_limit(),
            _ => transfer(block),
        })
        .await;
        let store =
            iterator::tests::Store::new(Some(iterator::new_location(typ, "7", 100, 20, false).unwrap()));
        let deriver = deriver(typ, &node, &store).await;
        let recorder = Arc::new(Recorder::default());
        let output = Output::new(vec![recorder.clone()], "test".into());
        let before = oversized(typ, &deriver, "backfill");
        let position = deriver.iterator.next().await.unwrap();
        assert_eq!(
            position,
            Position {
                from: 10,
                to: 19,
                direction: Direction::Backfill,
            }
        );

        let mut steps = 0;
        while deriver.step(&output, position).await.is_err() {
            steps += 1;
            assert!(
                steps < 3,
                "the range was retried rather than handled as unavailable"
            );
        }

        assert_eq!(recorder.transfer_blocks(), [15, 16, 17, 18]);
        assert!(store.backfill_complete());
        assert_eq!(oversized(typ, &deriver, "backfill") - before, 1.0);
    }

    // A range whose answers add up to more than one collection may hold is collected in smaller
    // pieces, and none of its blocks is lost.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_range_over_the_collection_budget_is_collected_in_pieces() {
        let typ = CannonType::ExecutionCanonicalNativeTransfers;
        let node = cryo::tests::stub_node(1_000, transfer).await;
        let store = iterator::tests::Store::new(None);
        let block_bytes = transfer(0).to_string().len() as u64;
        let deriver = ExecutionDeriver {
            cryo: Arc::new(
                cryo::Runner::new(
                    crate::config::CryoConfig {
                        max_collection_bytes: block_bytes * 3,
                        ..crate::config::CryoConfig::default()
                    },
                    node.url.clone(),
                    vec![datasets::ALL.iter().find(|d| d.cannon_type == typ).unwrap()],
                )
                .unwrap(),
            ),
            ..deriver(typ, &node, &store).await
        };
        let recorder = Arc::new(Recorder::default());
        let output = Output::new(vec![recorder.clone()], "test".into());
        let before = oversized(typ, &deriver, "head");
        let position = Position {
            from: 10,
            to: 19,
            direction: Direction::Head,
        };

        let whole = deriver.cryo.collect(deriver.dataset, 10, 19).await.err().unwrap();
        assert!(whole.downcast_ref::<cryo::TooLarge>().is_some(), "{whole:#}");
        let asked_whole = node.trace_calls.load(std::sync::atomic::Ordering::SeqCst);

        deriver.step(&output, position).await.unwrap();

        assert_eq!(recorder.transfer_blocks(), (10..=19).collect::<Vec<_>>());
        assert_eq!(oversized(typ, &deriver, "head") - before, 0.0);
        assert_eq!(store.marker().0, 19);
        // The whole range once more and then its pieces, each block more than once.
        assert!(node.trace_calls.load(std::sync::atomic::Ordering::SeqCst) - asked_whole > 20);
    }
}
