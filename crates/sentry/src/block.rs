use anyhow::Result;
use ssz::Encode;
use types::{BeaconBlock, BeaconBlockRef, SignedBeaconBlock};
use xatu_ethereum::beacon_block::{event_block_v2, message};
pub(crate) use xatu_ethereum::beacon_block::{payload_attestation_data, signed_bid};
use xatu_proto::xatu::eth::v2 as ev2;

use crate::beacon::Spec;

pub(crate) fn snappy_len(b: &[u8]) -> u64 {
    snap::raw::Encoder::new()
        .compress_vec(b)
        .map_or(0, |c| c.len() as u64)
}

pub(crate) struct BlockData {
    pub(crate) event: ev2::EventBlockV2,
    pub(crate) version: &'static str,
    pub(crate) slot: u64,
    pub(crate) message_ssz: Vec<u8>,
    pub(crate) body_ssz: Vec<u8>,
    pub(crate) transactions: Vec<Vec<u8>>,
}

macro_rules! parts {
    ($name:literal, $m:ident) => {
        ($name, $m.as_ssz_bytes(), $m.body.as_ssz_bytes(), Vec::new())
    };
    ($name:literal, $m:ident, payload) => {
        (
            $name,
            $m.as_ssz_bytes(),
            $m.body.as_ssz_bytes(),
            $m.body
                .execution_payload
                .execution_payload
                .transactions
                .iter()
                .map(|t| t.to_vec())
                .collect(),
        )
    };
}

fn block_data(block: BeaconBlockRef<'_, Spec>, event: ev2::EventBlockV2) -> BlockData {
    let (version, message_ssz, body_ssz, transactions) = match block {
        BeaconBlockRef::Base(m) => parts!("phase0", m),
        BeaconBlockRef::Altair(m) => parts!("altair", m),
        BeaconBlockRef::Bellatrix(m) => parts!("bellatrix", m, payload),
        BeaconBlockRef::Capella(m) => parts!("capella", m, payload),
        BeaconBlockRef::Deneb(m) => parts!("deneb", m, payload),
        BeaconBlockRef::Electra(m) => parts!("electra", m, payload),
        BeaconBlockRef::Fulu(m) => parts!("fulu", m, payload),
        BeaconBlockRef::Gloas(m) => parts!("gloas", m),
        BeaconBlockRef::Heze(m) => parts!("heze", m),
    };
    BlockData {
        event,
        version,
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
