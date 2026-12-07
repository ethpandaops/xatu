use anyhow::{Result, anyhow, bail};
use ssz::Encode;
use types::SignedBeaconBlock;
use xatu_ethereum::beacon_block::SignedBlock;
use xatu_proto::xatu::{
    DecoratedEvent,
    client_meta::{self as cm, AdditionalData as AD},
    decorated_event::Data as D,
    event::Name,
};

use super::{Deriver, payload_parts};
use crate::{
    beacon::{Block, E, SharedEnvelope},
    convert::{event_block_v2, root},
    events::Ctx,
    util::{boolv, u64v},
};

impl Deriver {
    pub(super) async fn beacon_block_events(&self, block: &Block, slot: u64) -> Result<Vec<DecoratedEvent>> {
        let payload_present = if block.block.fork_name_unchecked().gloas_enabled() {
            let envelope: SharedEnvelope = self.envelope(slot).await?;
            Some(envelope.is_some())
        } else {
            None
        };
        Ok(vec![beacon_block(&self.ctx, block, payload_present)?])
    }
}

fn beacon_block(ctx: &Ctx, block: &Block, payload_present: Option<bool>) -> Result<DecoratedEvent> {
    let b = &block.block;
    let slot = b.slot().as_u64();
    let spe = ctx.slots_per_epoch();
    let data = event_block_v2(b)?;
    let message = message_ssz(b)?;
    let mut extra = cm::AdditionalEthV2BeaconBlockV2Data {
        slot: ctx.slot_v2(slot),
        epoch: ctx.epoch_v2(slot / spe),
        version: b.fork_name_unchecked().to_string(),
        block_root: root(&block.root),
        total_bytes: u64v(message.len() as u64),
        total_bytes_compressed: u64v(snappy_len(&message)?),
        finalized_when_requested: true,
        payload_present: payload_present.and_then(boolv),
        ..Default::default()
    };
    let fork = b.fork_name_unchecked();
    if fork.bellatrix_enabled() && !fork.gloas_enabled() {
        let txs = payload_parts(b)
            .ok_or_else(|| anyhow!("failed to get execution transactions"))?
            .transactions;
        let mut bytes = Vec::new();
        for t in txs {
            bytes.extend_from_slice(&t[..]);
        }
        extra.transactions_count = u64v(txs.len() as u64);
        extra.transactions_total_bytes = u64v(bytes.len() as u64);
        extra.transactions_total_bytes_compressed = u64v(snappy_len(&bytes)?);
    }
    Ok(ctx.event(
        Name::BeaconApiEthV2BeaconBlockV2,
        D::EthV2BeaconBlockV2(data),
        AD::EthV2BeaconBlockV2(extra),
    ))
}

fn snappy_len(data: &[u8]) -> Result<u64> {
    Ok(snap::raw::Encoder::new().compress_vec(data)?.len() as u64)
}
fn message_ssz(b: &SignedBlock<E>) -> Result<Vec<u8>> {
    let b = match b {
        SignedBlock::Lighthouse(b) => b,
        SignedBlock::Heze(b) => return Ok(b.message.as_ssz_bytes()),
    };
    Ok(match b {
        SignedBeaconBlock::Base(b) => b.message.as_ssz_bytes(),
        SignedBeaconBlock::Altair(b) => b.message.as_ssz_bytes(),
        SignedBeaconBlock::Bellatrix(b) => b.message.as_ssz_bytes(),
        SignedBeaconBlock::Capella(b) => b.message.as_ssz_bytes(),
        SignedBeaconBlock::Deneb(b) => b.message.as_ssz_bytes(),
        SignedBeaconBlock::Electra(b) => b.message.as_ssz_bytes(),
        SignedBeaconBlock::Fulu(b) => b.message.as_ssz_bytes(),
        SignedBeaconBlock::Gloas(b) => b.message.as_ssz_bytes(),
        other @ SignedBeaconBlock::Heze(_) => {
            bail!("unsupported block version: {}", other.fork_name_unchecked())
        }
    })
}
