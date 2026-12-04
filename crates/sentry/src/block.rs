use anyhow::{Result, bail};
use ssz::Encode;
use types::{
    Address, BeaconBlock, BeaconBlockBodyAltair, BeaconBlockBodyBase, BeaconBlockBodyBellatrix,
    BeaconBlockBodyCapella, BeaconBlockBodyDeneb, BeaconBlockBodyElectra, BeaconBlockBodyFulu,
    BeaconBlockBodyGloas, BeaconBlockBodyPq, BeaconBlockRef, Deposit, Eth1Data, ExecutionPayloadBidGloas,
    ExecutionRequestsElectra, ExecutionRequestsGloas, ExecutionRequestsPq, IndexedAttestationPq,
    KzgCommitment, PayloadAttestationData, SignedBeaconBlock, SignedBeaconBlockHeaderPq,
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

use crate::{
    beacon::Spec,
    events::root,
    hexfmt::{prefixed, prefixed_or_empty},
};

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
    signed_bid_message(&b.message, prefixed(&b.signature.serialize()))
}

fn signed_bid_message(
    m: &ExecutionPayloadBidGloas<Spec>,
    signature: String,
) -> ev1::SignedExecutionPayloadBid {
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
        signature,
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

#[expect(clippy::unnecessary_wraps, reason = "builds optional proto message fields")]
fn pq_header(h: &SignedBeaconBlockHeaderPq) -> Option<ev1::SignedBeaconBlockHeader> {
    Some(ev1::SignedBeaconBlockHeader {
        message: Some(ev1::BeaconBlockHeader {
            slot: h.message.slot.as_u64(),
            proposer_index: h.message.proposer_index,
            parent_root: root(&h.message.parent_root),
            state_root: root(&h.message.state_root),
            body_root: root(&h.message.body_root),
        }),
        signature: prefixed(h.signature.as_bytes()),
    })
}

#[expect(clippy::unnecessary_wraps, reason = "builds optional proto message fields")]
fn pq_indexed(a: &IndexedAttestationPq<Spec>) -> Option<ev2::IndexedAttestationPq> {
    Some(ev2::IndexedAttestationPq {
        attesting_indices: a.attesting_indices.iter().copied().collect(),
        data: att_data(&a.data),
        proof: prefixed_or_empty(&a.proof),
    })
}

fn pq_requests(r: &ExecutionRequestsPq<Spec>) -> ev2::ExecutionRequestsPq {
    let shared = gloas_requests(&r.common_requests()).unwrap_or_default();
    ev2::ExecutionRequestsPq {
        deposits: shared.deposits,
        withdrawals: shared.withdrawals,
        consolidations: shared.consolidations,
        builder_deposits: shared.builder_deposits,
        builder_exits: shared.builder_exits,
        validator_preregistrations: r
            .validator_preregistrations
            .iter()
            .map(|p| ev2::ValidatorPreregistrationRequestPq {
                pubkey: sv(prefixed(p.pubkey.as_bytes())),
                withdrawal_credentials: sv(root(&p.withdrawal_credentials)),
                vrf_root: sv(root(&p.vrf_root)),
            })
            .collect(),
        builder_preregistrations: r
            .builder_preregistrations
            .iter()
            .map(|p| ev2::BuilderPreregistrationRequestPq {
                pubkey: sv(prefixed(p.pubkey.as_bytes())),
                withdrawal_credentials: sv(root(&p.withdrawal_credentials)),
            })
            .collect(),
        voluntary_exits: r
            .voluntary_exits
            .iter()
            .map(|e| ev2::VoluntaryExitRequestPq {
                pubkey: sv(prefixed(e.pubkey.as_bytes())),
            })
            .collect(),
    }
}

fn pq_body(b: &BeaconBlockBodyPq<Spec>) -> ev2::BeaconBlockBodyPq {
    ev2::BeaconBlockBodyPq {
        randao_reveal: prefixed(&b.randao_reveal.as_ssz_bytes()),
        eth1_data: eth1(&b.eth1_data),
        graffiti: prefixed(&b.graffiti.0),
        proposer_slashings: b
            .proposer_slashings
            .iter()
            .map(|s| ev1::ProposerSlashing {
                signed_header_1: pq_header(&s.signed_header_1),
                signed_header_2: pq_header(&s.signed_header_2),
            })
            .collect(),
        attester_slashings: b
            .attester_slashings
            .iter()
            .map(|s| ev2::AttesterSlashingPq {
                attestation_1: pq_indexed(&s.attestation_1),
                attestation_2: pq_indexed(&s.attestation_2),
            })
            .collect(),
        attestations: b
            .attestations
            .iter()
            .map(|a| ev1::Attestation {
                aggregation_bits: prefixed(&a.aggregation_bits.as_ssz_bytes()),
                signature: String::new(),
                data: att_data(&a.data),
            })
            .collect(),
        deposits: deposits(b.deposits.iter()),
        signed_execution_payload_bid: Some(signed_bid_message(
            &b.signed_execution_payload_bid.message,
            prefixed(b.signed_execution_payload_bid.signature.as_bytes()),
        )),
        parent_execution_requests: Some(pq_requests(&b.parent_execution_requests)),
        proof: prefixed_or_empty(&b.proof),
    }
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
        BeaconBlockRef::Pq(m) => fork!(
            m,
            Pq,
            "pq",
            PqBlock,
            ev2::BeaconBlockPq,
            pq_body,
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
        let s = match block {
            SignedBeaconBlock::Pq(b) => b.signature.as_bytes().to_vec(),
            _ => block.signature().map_or_default(|s| s.serialize().to_vec()),
        };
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

pub(crate) fn convert_gloas_proposal(block: &types::BeaconBlockGloas<Spec>) -> Result<BlockData> {
    convert_ref(BeaconBlockRef::Gloas(block), String::new())
}

#[cfg(test)]
mod tests {
    use types::SignedBeaconBlockPq;

    use super::*;

    #[test]
    fn pq_blocks_convert_with_their_xmss_signatures_and_proof() {
        let raw = include_str!("../../../pkg/proto/eth/testdata/pq_signed_beacon_block.json");
        let json: serde_json::Value = serde_json::from_str(raw).unwrap();
        let block = SignedBeaconBlock::Pq(serde_json::from_str::<SignedBeaconBlockPq<Spec>>(raw).unwrap());
        let data = convert(&block).unwrap();
        assert_eq!((data.version, data.slot), ("pq", 10617));
        assert_eq!(data.event.version, BlockVersion::Pq as i32);
        assert_eq!(data.event.signature, json["signature"].as_str().unwrap());
        let Some(Message::PqBlock(m)) = data.event.message else {
            panic!("not a pq block");
        };
        let body = m.body.unwrap();
        let want = &json["message"]["body"];
        assert_eq!(body.proof, want["proof"].as_str().unwrap());
        assert_eq!(body.attestations[0].signature, "");
        assert_eq!(
            body.proposer_slashings[0]
                .signed_header_2
                .as_ref()
                .unwrap()
                .signature,
            want["proposer_slashings"][0]["signed_header_2"]["signature"]
                .as_str()
                .unwrap()
        );
        assert_eq!(
            body.attester_slashings[0].attestation_2.as_ref().unwrap().proof,
            "0x0304"
        );
        assert_eq!(
            body.signed_execution_payload_bid.unwrap().signature,
            want["signed_execution_payload_bid"]["signature"]
                .as_str()
                .unwrap()
        );
        let requests = body.parent_execution_requests.unwrap();
        assert_eq!(
            requests.voluntary_exits[0].pubkey.as_ref().unwrap().value,
            format!("0x{}", "66".repeat(32))
        );
    }
}
