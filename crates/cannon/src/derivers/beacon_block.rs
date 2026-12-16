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
    convert::{event_block_v2, gloas_payload_summary, root},
    events::Ctx,
    util::{boolv, u64v},
};

impl Deriver {
    pub(super) async fn beacon_block_events(&self, block: &Block, slot: u64) -> Result<Vec<DecoratedEvent>> {
        let envelope = if block.block.fork_name_unchecked().gloas_enabled() {
            Some(self.envelope(slot).await?)
        } else {
            None
        };
        Ok(vec![beacon_block(&self.ctx, block, envelope.as_ref())?])
    }
}

fn beacon_block(ctx: &Ctx, block: &Block, envelope: Option<&SharedEnvelope>) -> Result<DecoratedEvent> {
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
        payload_present: envelope.and_then(|e| boolv(e.is_some())),
        execution_payload: envelope
            .and_then(Option::as_ref)
            .map(|e| gloas_payload_summary(e.payload())),
        ..Default::default()
    };
    let transactions: Option<Vec<&[u8]>> = match envelope {
        Some(e) => e
            .as_ref()
            .map(|e| e.payload().transactions.iter().map(|t| &t[..]).collect()),
        None if b.fork_name_unchecked().bellatrix_enabled() => Some(
            payload_parts(b)
                .ok_or_else(|| anyhow!("failed to get execution transactions"))?
                .transactions
                .iter()
                .map(|t| &t[..])
                .collect(),
        ),
        None => None,
    };
    if let Some(txs) = transactions {
        let bytes = txs.concat();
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
        SignedBeaconBlock::Pq(b) => b.message.as_ssz_bytes(),
        other @ SignedBeaconBlock::Heze(_) => {
            bail!("unsupported block version: {}", other.fork_name_unchecked())
        }
    })
}
