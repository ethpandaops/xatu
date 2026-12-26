use anyhow::{Result, anyhow, bail};
use ssz::Encode;
use types::SignedBeaconBlock;
use xatu_ethereum::{beacon::fork_name, beacon_block::SignedBlock};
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
    util::{boolv, hex0x, u64v},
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
        version: fork_name(&b.fork_name_unchecked().to_string()).to_string(),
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
    if let SignedBlock::Lighthouse(SignedBeaconBlock::Izar(pq)) = b
        && slot != GENESIS_SLOT
    {
        let body = &pq.message.body;
        let vrf_value = body
            .randao_reveal
            .first()
            .ok_or_else(|| anyhow!("pq block at slot {slot} has an empty VRF proof"))?;
        let prev_randao = body.signed_execution_payload_bid.message.prev_randao;
        extra.randao_reveal_size = u64v(body.randao_reveal.as_ssz_bytes().len() as u64);
        extra.vrf_value = hex0x(vrf_value.as_slice());
        extra.randao_mix = hex0x(&randao_mix(prev_randao.as_slice(), vrf_value.as_slice()));
    } else if let SignedBlock::Lighthouse(lighthouse) = b {
        extra.randao_reveal_size = lighthouse
            .message()
            .body()
            .randao_reveal()
            .ok()
            .and_then(|r| u64v(r.as_ssz_bytes().len() as u64));
    }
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

const DOMAIN_RANDAO: [u8; 4] = [2, 0, 0, 0];
const GENESIS_SLOT: u64 = 0;

fn randao_mix(prev_randao: &[u8], vrf_value: &[u8]) -> [u8; 32] {
    use sha2::{Digest, Sha256};
    Sha256::new()
        .chain_update(prev_randao)
        .chain_update(vrf_value)
        .chain_update(DOMAIN_RANDAO)
        .finalize()
        .into()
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
        SignedBeaconBlock::Izar(b) => b.message.as_ssz_bytes(),
        other @ SignedBeaconBlock::Heze(_) => {
            bail!("unsupported block version: {}", other.fork_name_unchecked())
        }
    })
}

#[cfg(test)]
mod tests {
    use alloy_primitives::hex;

    use super::randao_mix;

    #[test]
    fn the_randao_mix_is_the_one_the_next_block_bids_on() {
        let prev_randao = hex!("a70b6f6ab7d67a9bcabbbe4760b52a4831e91779efa59905b2c17d9004129776");
        let vrf_value =
            hex!("c53daa19fb47ddc834443ee0435629d48521864308f34ebea7e31939ac039ff21902bb923584aa04");

        assert_eq!(
            randao_mix(&prev_randao, &vrf_value),
            hex!("1ee6b66350da975639f44876d39488b8ea15a8c6fecada80bfb56185d3877679")
        );
    }
}
