use anyhow::Result;
use ssz::Encode;
use types::{BeaconBlock, BeaconBlockRef, ExecPayload, ForkName, SignedBeaconBlock};
use xatu_ethereum::beacon_block::{event_block_v2, message};
pub(crate) use xatu_ethereum::beacon_block::{gloas_payload_summary, payload_attestation_data, signed_bid};
use xatu_proto::xatu::eth::v2 as ev2;

use crate::beacon::Spec;

pub(crate) fn snappy_len(b: &[u8]) -> u64 {
    snap::raw::Encoder::new()
        .compress_vec(b)
        .map_or(0, |c| c.len() as u64)
}

pub(crate) struct BlockData {
    pub(crate) event: ev2::EventBlockV2,
    pub(crate) version: ForkName,
    pub(crate) slot: u64,
    pub(crate) message_ssz: Vec<u8>,
    pub(crate) body_ssz: Vec<u8>,
    pub(crate) transactions: Vec<Vec<u8>>,
}

fn ssz(message: &impl Encode, body: &impl Encode) -> (Vec<u8>, Vec<u8>) {
    (message.as_ssz_bytes(), body.as_ssz_bytes())
}

fn block_data(block: BeaconBlockRef<'_, Spec>, event: ev2::EventBlockV2) -> BlockData {
    let (message_ssz, body_ssz) = match block {
        BeaconBlockRef::Base(m) => ssz(m, &m.body),
        BeaconBlockRef::Altair(m) => ssz(m, &m.body),
        BeaconBlockRef::Bellatrix(m) => ssz(m, &m.body),
        BeaconBlockRef::Capella(m) => ssz(m, &m.body),
        BeaconBlockRef::Deneb(m) => ssz(m, &m.body),
        BeaconBlockRef::Electra(m) => ssz(m, &m.body),
        BeaconBlockRef::Fulu(m) => ssz(m, &m.body),
        BeaconBlockRef::Gloas(m) => ssz(m, &m.body),
        BeaconBlockRef::Heze(m) => ssz(m, &m.body),
    };
    let transactions = block
        .body()
        .execution_payload()
        .ok()
        .and_then(|p| {
            p.transactions()
                .map(|txs| txs.iter().map(|t| t.to_vec()).collect())
        })
        .unwrap_or_default();
    BlockData {
        event,
        version: block.fork_name_unchecked(),
        slot: block.slot().as_u64(),
        message_ssz,
        body_ssz,
        transactions,
    }
}

pub(crate) fn convert(block: &SignedBeaconBlock<Spec>) -> Result<BlockData> {
    Ok(block_data(block.message(), event_block_v2(block)?))
}

fn unsigned(block: BeaconBlockRef<'_, Spec>) -> Result<BlockData> {
    let (version, message) = message(block)?;
    let event = ev2::EventBlockV2 {
        signature: String::new(),
        version: version as i32,
        message: Some(message),
    };
    Ok(block_data(block, event))
}

pub(crate) fn convert_proposal(block: &BeaconBlock<Spec>) -> Result<BlockData> {
    unsigned(block.to_ref())
}

pub(crate) fn convert_gloas_proposal(block: &types::BeaconBlockGloas<Spec>) -> Result<BlockData> {
    unsigned(BeaconBlockRef::Gloas(block))
}
