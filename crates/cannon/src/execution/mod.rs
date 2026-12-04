mod cryo;
mod datasets;
mod iterator;

use std::sync::Arc;

use anyhow::{Context, Result};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;
use xatu_proto::xatu::{CannonType, DecoratedEvent, Event, Meta};

use crate::{
    beacon::BeaconNode, config::Config, config::ExecutionDeriverConfig, coordinator::Coordinator,
    events::Ctx, output::Output, steps, util::now,
};

use datasets::Dataset;
use iterator::{BackfillingBlock, Ceiling, Position};

pub(crate) struct ExecutionDeriver {
    dataset: Dataset,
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
) -> Vec<Arc<ExecutionDeriver>> {
    let runner = Arc::new(cryo::Runner::new(
        config.cryo.clone(),
        config.ethereum.execution.address.clone(),
    ));
    let ceiling = Arc::new(Ceiling::new(Arc::clone(beacon)));
    datasets::ALL
        .iter()
        .map(|&dataset| {
            let cfg = dataset.config(&config.derivers.execution).clone();
            Arc::new(ExecutionDeriver {
                dataset,
                iterator: BackfillingBlock::new(
                    dataset.cannon_type(),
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
        .collect()
}

impl ExecutionDeriver {
    pub(crate) fn cannon_type(&self) -> CannonType {
        self.dataset.cannon_type()
    }

    pub(crate) async fn run(self: Arc<Self>, output: Arc<Output>, stop: CancellationToken) -> Result<()> {
        let name = self.cannon_type().as_str_name();
        let module = self.dataset.module();
        let label = self.dataset.label();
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
        let events = self.process_range(position).await.inspect_err(|e| {
            tracing::error!(
                module = self.dataset.module(),
                r#type = self.cannon_type().as_str_name(),
                error = format!("{e:#}"),
                "Failed to process block range"
            );
        })?;
        let rows_per_event = usize::try_from(self.cfg.chunk_size).unwrap_or(1);
        output
            .send_rows(events, rows_per_event)
            .await
            .context("failed to send events")?;
        self.iterator.update_location(position).await
    }

    async fn process_range(&self, position: Position) -> Result<Vec<DecoratedEvent>> {
        let dataset = self.dataset;
        let collection = self
            .cryo
            .collect(
                dataset.cryo_dataset(),
                position.from,
                position.to,
                dataset.columns(),
            )
            .await
            .with_context(|| format!("failed to collect {} via cryo", dataset.collect_label()))?;
        let files = collection.files.clone();
        let rows = tokio::task::spawn_blocking(move || dataset.read(&files)).await;
        if let Err(e) = collection.close() {
            tracing::warn!(
                module = dataset.module(),
                r#type = self.cannon_type().as_str_name(),
                error = %e,
                "Failed to clean up cryo output"
            );
        }
        let rows = rows
            .context("parquet reader task failed")?
            .with_context(|| format!("failed to read cryo {} parquet", dataset.label()))?;
        let name = dataset.event_name() as i32;
        Ok(dataset
            .payloads(&rows, self.cfg.chunk_size)
            .into_iter()
            .map(|data| DecoratedEvent {
                event: Some(Event {
                    name,
                    date_time: now(),
                    id: Uuid::new_v4().to_string(),
                }),
                meta: Some(Meta {
                    client: Some(self.ctx.client_meta.clone()),
                    server: None,
                }),
                data: Some(data),
            })
            .collect())
    }
}
