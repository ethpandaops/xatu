use pbjson_types::UInt64Value;
use xatu_proto::xatu::eth::v1::{Eth1Data, SignedExecutionPayloadBid};
use xatu_proto::xatu::eth::v2::event_block_v2::Message;

#[derive(Clone, Copy)]
pub(crate) struct ExecPayloadView<'a> {
    pub(crate) parent_hash: &'a str,
    pub(crate) fee_recipient: &'a str,
    pub(crate) state_root: &'a str,
    pub(crate) block_number: Option<&'a UInt64Value>,
    pub(crate) gas_limit: Option<&'a UInt64Value>,
    pub(crate) gas_used: Option<&'a UInt64Value>,
    pub(crate) base_fee_per_gas: &'a str,
    pub(crate) block_hash: &'a str,
    pub(crate) has_blob_gas: bool,
    pub(crate) blob_gas_used: Option<&'a UInt64Value>,
    pub(crate) excess_blob_gas: Option<&'a UInt64Value>,
}

pub(crate) enum Exec<'a> {
    None,
    Missing,
    Inline(ExecPayloadView<'a>),
    Bid(Option<&'a SignedExecutionPayloadBid>),
}

pub(crate) struct BlockView<'a> {
    pub(crate) slot: Option<&'a UInt64Value>,
    pub(crate) proposer_index: Option<&'a UInt64Value>,
    pub(crate) parent_root: &'a str,
    pub(crate) state_root: &'a str,
    pub(crate) eth1_data: Option<&'a Eth1Data>,
    pub(crate) graffiti: &'a str,
    pub(crate) exec: Exec<'a>,
}

macro_rules! exec_view {
    ($p:expr, $blob:tt) => {{
        let p = $p;
        ExecPayloadView {
            parent_hash: &p.parent_hash,
            fee_recipient: &p.fee_recipient,
            state_root: &p.state_root,
            block_number: p.block_number.as_ref(),
            gas_limit: p.gas_limit.as_ref(),
            gas_used: p.gas_used.as_ref(),
            base_fee_per_gas: &p.base_fee_per_gas,
            block_hash: &p.block_hash,
            has_blob_gas: exec_view!(@has $blob),
            blob_gas_used: exec_view!(@blob p, blob_gas_used, $blob),
            excess_blob_gas: exec_view!(@blob p, excess_blob_gas, $blob),
        }
    }};
    (@has blob) => {
        true
    };
    (@has noblob) => {
        false
    };
    (@blob $p:ident, $f:ident, blob) => {
        $p.$f.as_ref()
    };
    (@blob $p:ident, $f:ident, noblob) => {
        None
    };
}

macro_rules! header {
    ($b:expr, $body:ident => $exec:expr) => {
        header!($b, $body => $exec, eth1: |x| x.eth1_data.as_ref())
    };
    ($b:expr, $body:ident => $exec:expr, eth1: $eth1:expr) => {{
        let b = $b;
        let $body = b.body.as_ref();
        let body = $body;
        BlockView {
            slot: b.slot.as_ref(),
            proposer_index: b.proposer_index.as_ref(),
            parent_root: &b.parent_root,
            state_root: &b.state_root,
            eth1_data: body.and_then($eth1),
            graffiti: body.map_or("", |x| x.graffiti.as_str()),
            exec: $exec,
        }
    }};
}

pub(crate) fn view(message: Option<&Message>) -> Option<BlockView<'_>> {
    Some(match message? {
        Message::Phase0Block(b) => header!(b, _body => Exec::None),
        Message::AltairBlock(b) => header!(b, _body => Exec::None),
        Message::BellatrixBlock(b) => header!(b, body => body
            .and_then(|x| x.execution_payload.as_ref())
            .map_or(Exec::Missing, |p| Exec::Inline(exec_view!(p, noblob)))),
        Message::CapellaBlock(b) => header!(b, body => body
            .and_then(|x| x.execution_payload.as_ref())
            .map_or(Exec::Missing, |p| Exec::Inline(exec_view!(p, noblob)))),
        Message::DenebBlock(b) => header!(b, body => body
            .and_then(|x| x.execution_payload.as_ref())
            .map_or(Exec::Missing, |p| Exec::Inline(exec_view!(p, blob)))),
        Message::ElectraBlock(b) => header!(b, body => body
            .and_then(|x| x.execution_payload.as_ref())
            .map_or(Exec::Missing, |p| Exec::Inline(exec_view!(p, blob)))),
        Message::FuluBlock(b) => header!(b, body => body
            .and_then(|x| x.execution_payload.as_ref())
            .map_or(Exec::Missing, |p| Exec::Inline(exec_view!(p, blob)))),
        Message::GloasBlock(b) => header!(b, body => Exec::Bid(
            body.and_then(|x| x.signed_execution_payload_bid.as_ref())
        )),
        Message::PqBlock(b) => header!(b, body => Exec::Bid(
            body.and_then(|x| x.signed_execution_payload_bid.as_ref())
        ), eth1: |_| None),
    })
}
