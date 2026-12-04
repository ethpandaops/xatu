use anyhow::{Result, bail};
use ssz::Encode;
use types::{
    Address, BeaconBlock, BeaconBlockBodyAltair, BeaconBlockBodyBase, BeaconBlockBodyBellatrix,
    BeaconBlockBodyCapella, BeaconBlockBodyDeneb, BeaconBlockBodyElectra, BeaconBlockBodyFulu,
    BeaconBlockBodyGloas, BeaconBlockRef, Deposit, Eth1Data, ExecutionRequestsElectra,
    ExecutionRequestsGloas, KzgCommitment, PayloadAttestationData, SignedBeaconBlock,
    SignedBlsToExecutionChange, SignedExecutionPayloadBidGloas, SignedVoluntaryExit, SyncAggregate,
    Withdrawal,
};
use xatu_proto::{
    pbjson_types::{StringValue, UInt64Value},
    xatu::eth::{
        v1 as ev1,
        v2::{self as ev2, BlockVersion, event_block_v2::Message},
    },
};

use xatu_common::daisugi;

use crate::{beacon::Spec, events::root, hexfmt::prefixed};

#[expect(clippy::unnecessary_wraps, reason = "builds optional proto message fields")]
fn u64v(value: u64) -> Option<UInt64Value> {
    Some(UInt64Value { value })
}

#[expect(clippy::unnecessary_wraps, reason = "builds optional proto message fields")]
fn sv(value: String) -> Option<StringValue> {
    Some(StringValue { value })
}

fn checksum(a: &Address) -> String {
    a.to_checksum(None)
}

#[expect(clippy::unnecessary_wraps, reason = "builds optional proto message fields")]
fn eth1(d: &Eth1Data) -> Option<ev1::Eth1Data> {
    Some(ev1::Eth1Data {
        deposit_root: root(&d.deposit_root),
        deposit_count: d.deposit_count,
        block_hash: root(&d.block_hash),
    })
}

#[expect(clippy::unnecessary_wraps, reason = "builds optional proto message fields")]
fn att_data(d: &types::AttestationData) -> Option<ev1::AttestationData> {
    Some(ev1::AttestationData {
        slot: d.slot.as_u64(),
        index: d.index,
        beacon_block_root: root(&d.beacon_block_root),
        source: Some(ev1::Checkpoint {
            epoch: d.source.epoch.as_u64(),
            root: root(&d.source.root),
        }),
        target: Some(ev1::Checkpoint {
            epoch: d.target.epoch.as_u64(),
            root: root(&d.target.root),
        }),
    })
}

macro_rules! indexed {
    ($a:expr) => {
        Some(ev1::IndexedAttestation {
            attesting_indices: $a.attesting_indices.iter().copied().collect(),
            data: att_data(&$a.data),
            signature: prefixed(&$a.signature.serialize()),
        })
    };
}

macro_rules! attester_slashings {
    ($list:expr) => {
        $list
            .iter()
            .map(|s| ev1::AttesterSlashing {
                attestation_1: indexed!(s.attestation_1),
                attestation_2: indexed!(s.attestation_2),
            })
            .collect()
    };
}

macro_rules! attestations {
    ($list:expr) => {
        $list
            .iter()
            .map(|a| ev1::Attestation {
                aggregation_bits: prefixed(&a.aggregation_bits.as_ssz_bytes()),
                signature: prefixed(&a.signature.serialize()),
                data: att_data(&a.data),
            })
            .collect()
    };
}

fn deposits<'a>(d: impl IntoIterator<Item = &'a Deposit>) -> Vec<ev1::Deposit> {
    d.into_iter()
        .map(|d| ev1::Deposit {
            proof: d.proof.iter().map(root).collect(),
            data: Some(ev1::deposit::Data {
                pubkey: prefixed(&d.data.pubkey.serialize()),
                withdrawal_credentials: root(&d.data.withdrawal_credentials),
                amount: d.data.amount,
                signature: prefixed(&d.data.signature.serialize()),
            }),
        })
        .collect()
}

fn exits<'a>(e: impl IntoIterator<Item = &'a SignedVoluntaryExit>) -> Vec<ev1::SignedVoluntaryExit> {
    e.into_iter()
        .map(|e| ev1::SignedVoluntaryExit {
            message: Some(ev1::VoluntaryExit {
                epoch: e.message.epoch.as_u64(),
                validator_index: e.message.validator_index,
            }),
            signature: prefixed(&e.signature.serialize()),
        })
        .collect()
}

#[expect(clippy::unnecessary_wraps, reason = "builds optional proto message fields")]
fn sync_aggregate(s: &SyncAggregate<Spec>) -> Option<ev1::SyncAggregate> {
    Some(ev1::SyncAggregate {
        sync_committee_bits: prefixed(&s.sync_committee_bits.as_ssz_bytes()),
        sync_committee_signature: prefixed(&s.sync_committee_signature.serialize()),
    })
}

fn bls_changes<'a>(
    c: impl IntoIterator<Item = &'a SignedBlsToExecutionChange>,
) -> Vec<ev2::SignedBlsToExecutionChange> {
    c.into_iter()
        .map(|c| ev2::SignedBlsToExecutionChange {
            message: Some(ev2::BlsToExecutionChange {
                validator_index: c.message.validator_index,
                from_bls_pubkey: prefixed(&c.message.from_bls_pubkey.serialize()),
                to_execution_address: checksum(&c.message.to_execution_address),
            }),
            signature: prefixed(&c.signature.serialize()),
        })
        .collect()
}

fn withdrawals<'a>(w: impl IntoIterator<Item = &'a Withdrawal>) -> Vec<ev1::WithdrawalV2> {
    w.into_iter()
        .map(|w| ev1::WithdrawalV2 {
            index: u64v(w.index),
            validator_index: u64v(w.validator_index),
            address: checksum(&w.address),
            amount: u64v(w.amount),
            withdrawal_type: String::new(),
        })
        .collect()
}

fn commitments<'a>(c: impl IntoIterator<Item = &'a KzgCommitment>) -> Vec<String> {
    c.into_iter().map(|c| prefixed(&c.0)).collect()
}

macro_rules! execution_requests {
    ($r:ident, { $($extra:tt)* }) => {
        Some(ev1::ElectraExecutionRequests {
            consolidations: $r
                .consolidations
                .iter()
                .map(|c| ev1::ElectraExecutionRequestConsolidation {
                    source_address: sv(checksum(&c.source_address)),
                    source_pubkey: sv(prefixed(&c.source_pubkey.serialize())),
                    target_pubkey: sv(prefixed(&c.target_pubkey.serialize())),
                })
                .collect(),
            deposits: $r
                .deposits
                .iter()
                .map(|d| ev1::ElectraExecutionRequestDeposit {
                    pubkey: sv(prefixed(&d.pubkey.serialize())),
                    withdrawal_credentials: sv(root(&d.withdrawal_credentials)),
                    amount: u64v(d.amount),
                    signature: sv(prefixed(&d.signature.serialize())),
                    index: u64v(d.index),
                })
                .collect(),
            withdrawals: $r
                .withdrawals
                .iter()
                .map(|w| ev1::ElectraExecutionRequestWithdrawal {
                    source_address: sv(checksum(&w.source_address)),
                    validator_pubkey: sv(prefixed(&w.validator_pubkey.serialize())),
                    amount: u64v(w.amount),
                })
                .collect(),
            $($extra)*
        })
    };
}

fn requests(r: &ExecutionRequestsElectra<Spec>) -> Option<ev1::ElectraExecutionRequests> {
    execution_requests!(r, {
        builder_deposits: Vec::new(),
        builder_exits: Vec::new(),
    })
}

fn gloas_requests(r: &ExecutionRequestsGloas<Spec>) -> Option<ev1::ElectraExecutionRequests> {
    execution_requests!(r, {
        builder_deposits: r
            .builder_deposits
            .iter()
            .map(|d| ev1::GloasBuilderDepositRequest {
                pubkey: sv(prefixed(&d.pubkey.serialize())),
                withdrawal_credentials: sv(root(&d.withdrawal_credentials)),
                amount: u64v(d.amount),
                signature: sv(prefixed(&d.signature.serialize())),
            })
            .collect(),
        builder_exits: r
            .builder_exits
            .iter()
            .map(|e| ev1::GloasBuilderExitRequest {
                source_address: sv(checksum(&e.source_address)),
                pubkey: sv(prefixed(&e.pubkey.serialize())),
            })
            .collect(),
    })
}

pub(crate) fn signed_bid(b: &SignedExecutionPayloadBidGloas<Spec>) -> ev1::SignedExecutionPayloadBid {
    let m = &b.message;
    ev1::SignedExecutionPayloadBid {
        message: Some(ev1::ExecutionPayloadBid {
            parent_block_hash: prefixed(m.parent_block_hash.into_root().as_slice()),
            parent_block_root: root(&m.parent_block_root),
            block_hash: prefixed(m.block_hash.into_root().as_slice()),
            prev_randao: root(&m.prev_randao),
            fee_recipient: checksum(&m.fee_recipient),
            gas_limit: u64v(m.gas_limit),
            builder_index: u64v(m.builder_index),
            slot: u64v(m.slot.as_u64()),
            value: u64v(m.value),
            execution_payment: u64v(m.execution_payment),
            blob_kzg_commitments: commitments(m.blob_kzg_commitments.iter()),
            execution_requests_root: root(&m.execution_requests_root),
        }),
        signature: prefixed(&b.signature.serialize()),
    }
}

#[expect(clippy::unnecessary_wraps, reason = "builds optional proto message fields")]
pub(crate) fn payload_attestation_data(d: &PayloadAttestationData) -> Option<ev1::PayloadAttestationData> {
    Some(ev1::PayloadAttestationData {
        beacon_block_root: root(&d.beacon_block_root),
        slot: u64v(d.slot.as_u64()),
        payload_present: d.payload_present,
        blob_data_available: d.blob_data_available,
    })
}

macro_rules! execution_payload {
    ($ty:ident, $p:ident = $e:expr, { $($extra:tt)* }) => {{
        let $p = $e;
        Some(ev1::$ty {
            parent_hash: prefixed($p.parent_hash.into_root().as_slice()),
            fee_recipient: checksum(&$p.fee_recipient),
            state_root: root(&$p.state_root),
            receipts_root: root(&$p.receipts_root),
            logs_bloom: prefixed(&$p.logs_bloom[..]),
            prev_randao: root(&$p.prev_randao),
            block_number: u64v($p.block_number),
            gas_limit: u64v($p.gas_limit),
            gas_used: u64v($p.gas_used),
            timestamp: u64v($p.timestamp),
            extra_data: prefixed(&$p.extra_data[..]),
            base_fee_per_gas: $p.base_fee_per_gas.to_string(),
            block_hash: prefixed($p.block_hash.into_root().as_slice()),
            transactions: $p.transactions.iter().map(|t| prefixed(&t[..])).collect(),
            $($extra)*
        })
    }};
}

macro_rules! body {
    ($module:ident::$ty:ident, $b:ident, { $($extra:tt)* }) => {
        $module::$ty {
            randao_reveal: prefixed(&$b.randao_reveal.serialize()),
            eth1_data: eth1(&$b.eth1_data),
            graffiti: prefixed(&$b.graffiti.0),
            proposer_slashings: Vec::new(),
            attester_slashings: attester_slashings!($b.attester_slashings),
            attestations: attestations!($b.attestations),
            deposits: deposits($b.deposits.iter()),
            voluntary_exits: exits($b.voluntary_exits.iter()),
            $($extra)*
        }
    };
}

fn phase0_body(b: &BeaconBlockBodyBase<Spec>) -> ev1::BeaconBlockBody {
    body!(ev1::BeaconBlockBody, b, {})
}

fn altair_body(b: &BeaconBlockBodyAltair<Spec>) -> ev2::BeaconBlockBodyAltairV2 {
    body!(ev2::BeaconBlockBodyAltairV2, b, {
        sync_aggregate: sync_aggregate(&b.sync_aggregate),
    })
}

fn bellatrix_body(b: &BeaconBlockBodyBellatrix<Spec>) -> ev2::BeaconBlockBodyBellatrixV2 {
    body!(ev2::BeaconBlockBodyBellatrixV2, b, {
        sync_aggregate: sync_aggregate(&b.sync_aggregate),
        execution_payload: execution_payload!(
            ExecutionPayloadV2,
            p = &b.execution_payload.execution_payload,
            {}
        ),
    })
}

fn capella_body(b: &BeaconBlockBodyCapella<Spec>) -> ev2::BeaconBlockBodyCapellaV2 {
    body!(ev2::BeaconBlockBodyCapellaV2, b, {
        sync_aggregate: sync_aggregate(&b.sync_aggregate),
        execution_payload: execution_payload!(
            ExecutionPayloadCapellaV2,
            p = &b.execution_payload.execution_payload,
            { withdrawals: withdrawals(p.withdrawals.iter()) }
        ),
        bls_to_execution_changes: bls_changes(b.bls_to_execution_changes.iter()),
    })
}

fn deneb_body(b: &BeaconBlockBodyDeneb<Spec>) -> ev2::BeaconBlockBodyDeneb {
    body!(ev2::BeaconBlockBodyDeneb, b, {
        sync_aggregate: sync_aggregate(&b.sync_aggregate),
        execution_payload: execution_payload!(
            ExecutionPayloadDeneb,
            p = &b.execution_payload.execution_payload,
            {
                withdrawals: withdrawals(p.withdrawals.iter()),
                blob_gas_used: u64v(p.blob_gas_used),
                excess_blob_gas: u64v(p.excess_blob_gas),
            }
        ),
        bls_to_execution_changes: bls_changes(b.bls_to_execution_changes.iter()),
        blob_kzg_commitments: commitments(b.blob_kzg_commitments.iter()),
    })
}

fn electra_body(b: &BeaconBlockBodyElectra<Spec>) -> ev2::BeaconBlockBodyElectra {
    body!(ev2::BeaconBlockBodyElectra, b, {
        sync_aggregate: sync_aggregate(&b.sync_aggregate),
        execution_payload: execution_payload!(
            ExecutionPayloadElectra,
            p = &b.execution_payload.execution_payload,
            {
                withdrawals: withdrawals(p.withdrawals.iter()),
                blob_gas_used: u64v(p.blob_gas_used),
                excess_blob_gas: u64v(p.excess_blob_gas),
            }
        ),
        bls_to_execution_changes: bls_changes(b.bls_to_execution_changes.iter()),
        blob_kzg_commitments: commitments(b.blob_kzg_commitments.iter()),
        execution_requests: requests(&b.execution_requests),
    })
}

fn fulu_body(b: &BeaconBlockBodyFulu<Spec>) -> ev2::BeaconBlockBodyFulu {
    body!(ev2::BeaconBlockBodyFulu, b, {
        sync_aggregate: sync_aggregate(&b.sync_aggregate),
        execution_payload: execution_payload!(
            ExecutionPayloadElectra,
            p = &b.execution_payload.execution_payload,
            {
                withdrawals: withdrawals(p.withdrawals.iter()),
                blob_gas_used: u64v(p.blob_gas_used),
                excess_blob_gas: u64v(p.excess_blob_gas),
            }
        ),
        bls_to_execution_changes: bls_changes(b.bls_to_execution_changes.iter()),
        blob_kzg_commitments: commitments(b.blob_kzg_commitments.iter()),
        execution_requests: requests(&b.execution_requests),
    })
}

fn gloas_body(b: &BeaconBlockBodyGloas<Spec>) -> ev2::BeaconBlockBodyGloas {
    body!(ev2::BeaconBlockBodyGloas, b, {
        sync_aggregate: sync_aggregate(&b.sync_aggregate),
        bls_to_execution_changes: bls_changes(b.bls_to_execution_changes.iter()),
        signed_execution_payload_bid: Some(signed_bid(&b.signed_execution_payload_bid)),
        payload_attestations: b
            .payload_attestations
            .iter()
            .map(|a| ev1::PayloadAttestation {
                aggregation_bits: prefixed(&a.aggregation_bits.as_ssz_bytes()),
                data: payload_attestation_data(&a.data),
                signature: prefixed(&a.signature.serialize()),
            })
            .collect(),
        parent_execution_requests: gloas_requests(&b.parent_execution_requests),
    })
}

pub(crate) struct BlockData {
    pub(crate) event: ev2::EventBlockV2,
    pub(crate) version: &'static str,
    pub(crate) slot: u64,
    pub(crate) message_ssz: Vec<u8>,
    pub(crate) body_ssz: Vec<u8>,
    pub(crate) transactions: Vec<Vec<u8>>,
}

macro_rules! payload_transactions {
    ($m:ident) => {
        $m.body
            .execution_payload
            .execution_payload
            .transactions
            .iter()
            .map(|t| t.to_vec())
            .collect()
    };
}

macro_rules! fork {
    ($m:ident, $version:ident, $name:literal, $variant:ident, $module:ident::$ty:ident, $body:ident, $signature:expr, $transactions:expr) => {
        BlockData {
            event: ev2::EventBlockV2 {
                signature: $signature,
                version: BlockVersion::$version as i32,
                message: Some(Message::$variant($module::$ty {
                    slot: u64v($m.slot.as_u64()),
                    proposer_index: u64v($m.proposer_index),
                    parent_root: root(&$m.parent_root),
                    state_root: root(&$m.state_root),
                    body: Some($body(&$m.body)),
                })),
            },
            version: $name,
            slot: $m.slot.as_u64(),
            message_ssz: $m.as_ssz_bytes(),
            body_ssz: $m.body.as_ssz_bytes(),
            transactions: $transactions,
        }
    };
}

fn convert_ref(block: BeaconBlockRef<'_, Spec>, signature: String) -> Result<BlockData> {
    Ok(match block {
        BeaconBlockRef::Base(m) => fork!(
            m,
            Phase0,
            "phase0",
            Phase0Block,
            ev1::BeaconBlockV2,
            phase0_body,
            signature,
            Vec::new()
        ),
        BeaconBlockRef::Altair(m) => fork!(
            m,
            Altair,
            "altair",
            AltairBlock,
            ev2::BeaconBlockAltairV2,
            altair_body,
            signature,
            Vec::new()
        ),
        BeaconBlockRef::Bellatrix(m) => fork!(
            m,
            Bellatrix,
            "bellatrix",
            BellatrixBlock,
            ev2::BeaconBlockBellatrixV2,
            bellatrix_body,
            signature,
            payload_transactions!(m)
        ),
        BeaconBlockRef::Capella(m) => fork!(
            m,
            Capella,
            "capella",
            CapellaBlock,
            ev2::BeaconBlockCapellaV2,
            capella_body,
            signature,
            payload_transactions!(m)
        ),
        BeaconBlockRef::Deneb(m) => fork!(
            m,
            Deneb,
            "deneb",
            DenebBlock,
            ev2::BeaconBlockDeneb,
            deneb_body,
            signature,
            payload_transactions!(m)
        ),
        BeaconBlockRef::Electra(m) => fork!(
            m,
            Electra,
            "electra",
            ElectraBlock,
            ev2::BeaconBlockElectra,
            electra_body,
            signature,
            payload_transactions!(m)
        ),
        BeaconBlockRef::Fulu(m) => fork!(
            m,
            Fulu,
            "fulu",
            FuluBlock,
            ev2::BeaconBlockFulu,
            fulu_body,
            signature,
            payload_transactions!(m)
        ),
        BeaconBlockRef::Gloas(m) => fork!(
            m,
            Gloas,
            "gloas",
            GloasBlock,
            ev2::BeaconBlockGloas,
            gloas_body,
            signature,
            Vec::new()
        ),
        other @ BeaconBlockRef::Heze(_) => {
            bail!("unsupported block version: {}", other.fork_name_unchecked())
        }
    })
}

pub(crate) fn convert(block: &SignedBeaconBlock<Spec>) -> Result<BlockData> {
    let signature = {
        let s = block.signature().serialize();
        if s.iter().all(|b| *b == 0) {
            String::new()
        } else {
            prefixed(&s)
        }
    };
    convert_ref(block.message(), signature)
}

pub(crate) fn convert_proposal(block: &BeaconBlock<Spec>) -> Result<BlockData> {
    convert_ref(block.to_ref(), String::new())
}

pub(crate) fn convert_daisugi(block: daisugi::SignedBeaconBlockDaisugi<Spec>) -> Result<BlockData> {
    let message_ssz = block.message.as_ssz_bytes();
    let body_ssz = block.message.body.as_ssz_bytes();
    let data = convert(&block.into_electra())?;
    Ok(daisugi_data(data, message_ssz, body_ssz))
}

pub(crate) fn convert_daisugi_proposal(block: daisugi::BeaconBlockDaisugi<Spec>) -> Result<BlockData> {
    let message_ssz = block.as_ssz_bytes();
    let body_ssz = block.body.as_ssz_bytes();
    let data = convert_proposal(&block.into_electra())?;
    Ok(daisugi_data(data, message_ssz, body_ssz))
}

fn daisugi_data(data: BlockData, message_ssz: Vec<u8>, body_ssz: Vec<u8>) -> BlockData {
    BlockData {
        version: daisugi::VERSION,
        message_ssz,
        body_ssz,
        ..data
    }
}

pub(crate) fn convert_gloas_proposal(block: &types::BeaconBlockGloas<Spec>) -> Result<BlockData> {
    convert_ref(BeaconBlockRef::Gloas(block), String::new())
}
