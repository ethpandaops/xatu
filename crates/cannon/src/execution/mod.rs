mod cryo;
mod datasets;
pub(crate) mod iterator;
mod rows;

use std::sync::Arc;

use anyhow::{Context, Result};
use tokio_util::sync::CancellationToken;
use xatu_proto::xatu::{CannonType, DecoratedEvent};

use crate::{
    beacon::BeaconNode, config::Config, config::ExecutionDeriverConfig, coordinator::Coordinator,
    events::Ctx, output::Output, steps,
};

use datasets::Dataset;
use iterator::{BackfillingBlock, Ceiling, Position};

pub(crate) struct ExecutionDeriver {
    dataset: &'static Dataset,
    cfg: ExecutionDeriverConfig,
    iterator: BackfillingBlock,
    cryo: Arc<cryo::Runner>,
    ctx: Arc<Ctx>,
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
            })
        })
        .collect())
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

    async fn step(&self, output: &Output, position: Position) -> Result<()> {
        let events = match self.process_range(position).await {
            Ok(events) => events,
            // A range the node will never serve, such as one before the fork that introduced the
            // data or one it has pruned. Retrying it would hold the deriver on it forever, so it
            // is skipped and said so, loudly: the blocks in it are a gap.
            Err(e) if e.downcast_ref::<cryo::Unavailable>().is_some() => {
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
