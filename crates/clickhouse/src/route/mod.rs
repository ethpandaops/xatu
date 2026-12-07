pub mod column;
#[cfg(test)]
mod contract;
pub mod convert;
#[cfg(test)]
mod golden;
pub mod meta;
#[cfg(test)]
pub(crate) mod snapshot;
#[cfg(test)]
mod tests;
pub(crate) mod transform;

mod all;
mod blocks;
mod generated;

mod beacon;
mod canonical;
mod execution;
mod libp2p;

pub(crate) mod prelude;

use std::marker::PhantomData;

use clickhouse::native::Block;
use clickhouse::native::builder::BlockBuilder;
use xatu_proto::xatu::{DecoratedEvent, event::Name};

pub use all::all;

#[derive(Debug, Clone, thiserror::Error)]
pub enum FlattenError {
    #[error("{0}: invalid event")]
    Invalid(String),
    #[error("{0}")]
    Other(String),
}

impl FlattenError {
    pub fn is_invalid(&self) -> bool {
        matches!(self, Self::Invalid(_))
    }
}

pub fn invalid(msg: impl Into<String>) -> FlattenError {
    FlattenError::Invalid(msg.into())
}

pub trait GeneratedBatch: Default + Send + 'static {
    const TABLE: &'static str;
    const COLUMNS: &'static [&'static str];
    fn rows(&self) -> usize;
    fn input<S: column::Sink>(&self, block: S) -> anyhow::Result<S>;
    #[cfg(test)]
    fn snapshot(&self) -> Vec<snapshot::Row>;
}

pub trait Flatten {
    fn flatten_to(&mut self, event: &DecoratedEvent) -> Result<(), FlattenError>;
}

pub trait ColumnarBatch: Send {
    fn flatten_to(&mut self, event: &DecoratedEvent) -> Result<(), FlattenError>;
    fn rows(&self) -> usize;
    /// The batch as a block for the HTTP interface.
    fn input(&self) -> anyhow::Result<Block>;
    /// The batch as a block for the native protocol.
    fn native_input(&self) -> anyhow::Result<column::NativeBlock>;
    #[cfg(test)]
    fn snapshot(&self) -> Vec<snapshot::Row>;
}

impl<B: GeneratedBatch + Flatten> ColumnarBatch for B {
    fn flatten_to(&mut self, event: &DecoratedEvent) -> Result<(), FlattenError> {
        Flatten::flatten_to(self, event)
    }

    fn rows(&self) -> usize {
        GeneratedBatch::rows(self)
    }

    fn input(&self) -> anyhow::Result<Block> {
        Ok(GeneratedBatch::input(self, BlockBuilder::new())?.build()?)
    }

    fn native_input(&self) -> anyhow::Result<column::NativeBlock> {
        GeneratedBatch::input(self, column::NativeBlock::default())
    }

    #[cfg(test)]
    fn snapshot(&self) -> Vec<snapshot::Row> {
        GeneratedBatch::snapshot(self)
    }
}

pub type Predicate = fn(&DecoratedEvent) -> bool;

pub trait Route: Send + Sync {
    fn event_names(&self) -> &[Name];
    fn table_name(&self) -> &'static str;
    fn columns(&self) -> &'static [&'static str];
    fn should_process(&self, event: &DecoratedEvent) -> bool;
    fn new_batch(&self) -> Box<dyn ColumnarBatch>;
}

pub struct StaticRoute<B> {
    events: Vec<Name>,
    predicate: Option<Predicate>,
    _batch: PhantomData<fn() -> B>,
}

impl<B: GeneratedBatch + Flatten> StaticRoute<B> {
    pub fn boxed(events: &[Name]) -> Box<dyn Route> {
        Box::new(Self {
            events: events.to_vec(),
            predicate: None,
            _batch: PhantomData,
        })
    }

    pub fn boxed_with(events: &[Name], predicate: Predicate) -> Box<dyn Route> {
        Box::new(Self {
            events: events.to_vec(),
            predicate: Some(predicate),
            _batch: PhantomData,
        })
    }
}

impl<B: GeneratedBatch + Flatten> Route for StaticRoute<B> {
    fn event_names(&self) -> &[Name] {
        &self.events
    }

    fn table_name(&self) -> &'static str {
        B::TABLE
    }

    fn columns(&self) -> &'static [&'static str] {
        B::COLUMNS
    }

    fn should_process(&self, event: &DecoratedEvent) -> bool {
        self.predicate.is_none_or(|p| p(event))
    }

    fn new_batch(&self) -> Box<dyn ColumnarBatch> {
        Box::new(B::default())
    }
}

pub fn unsupported_reason(name: Name) -> Option<&'static str> {
    match name {
        Name::BeaconApiEthV1DebugForkChoice
        | Name::BeaconApiEthV1DebugForkChoiceV2
        | Name::BeaconApiEthV1DebugForkChoiceReorg
        | Name::BeaconApiEthV1DebugForkChoiceReorgV2 => Some("debug stream not modeled as table output"),
        Name::BeaconApiEthV1EventsAttestation
        | Name::BeaconApiEthV1EventsBlock
        | Name::BeaconApiEthV1EventsChainReorg
        | Name::BeaconApiEthV1EventsContributionAndProof
        | Name::BeaconApiEthV1EventsFinalizedCheckpoint
        | Name::BeaconApiEthV1EventsHead
        | Name::BeaconApiEthV1EventsVoluntaryExit
        | Name::BeaconApiEthV2BeaconBlock => Some("deprecated in favor of V2 event"),
        Name::BeaconP2pAttestation => Some("legacy event path not consumed by consumoor"),
        _ => None,
    }
}
