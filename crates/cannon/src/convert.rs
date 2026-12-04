use anyhow::{Result, bail};
use ssz::Encode;
use types::{
    AttestationData, AttestationRef, AttesterSlashingPq, AttesterSlashingRef, ConsolidationRequest, Deposit,
    DepositRequest, Eth1Data, ExecutionRequestsElectra, ExecutionRequestsGloas, ExecutionRequestsPq,
    IndexedAttestationPq, ProposerSlashingBase, ProposerSlashingPq, SignedBeaconBlock,
    SignedBeaconBlockHeaderPq, SignedBlsToExecutionChange, SignedVoluntaryExit, SyncAggregate, Withdrawal,
    WithdrawalRequest,
};
use xatu_proto::xatu::eth::{
    v1,
    v2::{self, event_block_v2::Message},
};

use crate::{
    beacon::{E, signature_bytes},
    gloas,
    util::{hex0x, strv, u64v},
};

pub(crate) fn ssz_hex<T: Encode>(v: &T) -> String {
    hex0x(&v.as_ssz_bytes())
}

pub(crate) fn root(h: &types::Hash256) -> String {
    hex0x(h.as_slice())
}

pub(crate) fn address(a: &alloy_primitives::Address) -> String {
    a.to_checksum(None)
}

#[expect(
    clippy::unnecessary_wraps,
    reason = "optional proto message fields take an Option"
)]
fn eth1(d: &Eth1Data) -> Option<v1::Eth1Data> {
    Some(v1::Eth1Data {
        deposit_root: root(&d.deposit_root),
        deposit_count: d.deposit_count,
        block_hash: root(&d.block_hash),
    })
}

#[expect(
    clippy::unnecessary_wraps,
    reason = "optional proto message fields take an Option"
)]
fn checkpoint(c: &types::Checkpoint) -> Option<v1::Checkpoint> {
    Some(v1::Checkpoint {
        epoch: c.epoch.as_u64(),
        root: root(&c.root),
    })
}

#[expect(
    clippy::unnecessary_wraps,
    reason = "optional proto message fields take an Option"
)]
fn attestation_data(d: &AttestationData) -> Option<v1::AttestationData> {
    Some(v1::AttestationData {
        slot: d.slot.as_u64(),
        index: d.index,
        beacon_block_root: root(&d.beacon_block_root),
        source: checkpoint(&d.source),
        target: checkpoint(&d.target),
    })
}

fn attestations<'a>(atts: impl Iterator<Item = AttestationRef<'a, E>>) -> Vec<v1::Attestation> {
    atts.map(|a| match a {
        AttestationRef::Base(a) => v1::Attestation {
            aggregation_bits: ssz_hex(&a.aggregation_bits),
            data: attestation_data(&a.data),
            signature: ssz_hex(&a.signature),
        },
        AttestationRef::Electra(a) => v1::Attestation {
            aggregation_bits: ssz_hex(&a.aggregation_bits),
            data: attestation_data(&a.data),
            signature: ssz_hex(&a.signature),
        },
        AttestationRef::Gloas(a) => v1::Attestation {
            aggregation_bits: ssz_hex(&a.aggregation_bits),
            data: attestation_data(&a.data),
            signature: ssz_hex(&a.signature),
        },
        AttestationRef::Pq(a) => v1::Attestation {
            aggregation_bits: ssz_hex(&a.aggregation_bits),
            data: attestation_data(&a.data),
            signature: String::new(),
        },
    })
    .collect()
}

#[expect(
    clippy::unnecessary_wraps,
    reason = "optional proto message fields take an Option"
)]
fn indexed(indices: &[u64], data: &AttestationData, signature: String) -> Option<v1::IndexedAttestation> {
    Some(v1::IndexedAttestation {
        attesting_indices: indices.to_vec(),
        data: attestation_data(data),
        signature,
    })
}

fn attester_slashings<'a>(
    slashings: impl Iterator<Item = AttesterSlashingRef<'a, E>>,
) -> Vec<v1::AttesterSlashing> {
    slashings
        .map(|s| match s {
            AttesterSlashingRef::Base(s) => v1::AttesterSlashing {
                attestation_1: indexed(
                    &s.attestation_1.attesting_indices,
                    &s.attestation_1.data,
                    ssz_hex(&s.attestation_1.signature),
                ),
                attestation_2: indexed(
                    &s.attestation_2.attesting_indices,
                    &s.attestation_2.data,
                    ssz_hex(&s.attestation_2.signature),
                ),
            },
            AttesterSlashingRef::Electra(s) => v1::AttesterSlashing {
                attestation_1: indexed(
                    &s.attestation_1.attesting_indices,
                    &s.attestation_1.data,
                    ssz_hex(&s.attestation_1.signature),
                ),
                attestation_2: indexed(
                    &s.attestation_2.attesting_indices,
                    &s.attestation_2.data,
                    ssz_hex(&s.attestation_2.signature),
                ),
            },
            AttesterSlashingRef::Gloas(s) => v1::AttesterSlashing {
                attestation_1: indexed(
                    &s.attestation_1.attesting_indices,
                    &s.attestation_1.data,
                    ssz_hex(&s.attestation_1.signature),
                ),
                attestation_2: indexed(
                    &s.attestation_2.attesting_indices,
                    &s.attestation_2.data,
                    ssz_hex(&s.attestation_2.signature),
                ),
            },
            AttesterSlashingRef::Pq(s) => v1::AttesterSlashing {
                attestation_1: indexed(
                    &s.attestation_1.attesting_indices,
                    &s.attestation_1.data,
                    String::new(),
                ),
                attestation_2: indexed(
                    &s.attestation_2.attesting_indices,
                    &s.attestation_2.data,
                    String::new(),
                ),
            },
        })
        .collect()
}

fn deposits(ds: &[Deposit]) -> Vec<v1::Deposit> {
    ds.iter()
        .map(|d| v1::Deposit {
            proof: d.proof.iter().map(root).collect(),
            data: Some(v1::deposit::Data {
                pubkey: ssz_hex(&d.data.pubkey),
                withdrawal_credentials: root(&d.data.withdrawal_credentials),
                amount: d.data.amount,
                signature: ssz_hex(&d.data.signature),
            }),
        })
        .collect()
}

fn exits(es: &[SignedVoluntaryExit]) -> Vec<v1::SignedVoluntaryExit> {
    es.iter()
        .map(|e| v1::SignedVoluntaryExit {
            message: Some(v1::VoluntaryExit {
                epoch: e.message.epoch.as_u64(),
                validator_index: e.message.validator_index,
            }),
            signature: ssz_hex(&e.signature),
        })
        .collect()
}

#[expect(
    clippy::unnecessary_wraps,
    reason = "optional proto message fields take an Option"
)]
fn sync_aggregate(s: &SyncAggregate<E>) -> Option<v1::SyncAggregate> {
    Some(v1::SyncAggregate {
        sync_committee_bits: ssz_hex(&s.sync_committee_bits),
        sync_committee_signature: ssz_hex(&s.sync_committee_signature),
    })
}

pub(crate) fn withdrawals(ws: &[Withdrawal]) -> Vec<v1::WithdrawalV2> {
    ws.iter()
        .map(|w| v1::WithdrawalV2 {
            index: u64v(w.index),
            validator_index: u64v(w.validator_index),
            address: address(&w.address),
            amount: u64v(w.amount),
            withdrawal_type: String::new(),
        })
        .collect()
}

// EIP-7732: validator indexes from this bit up are builder withdrawals.
const BUILDER_WITHDRAWAL_INDEX_FLAG: u64 = 1 << 40;

pub(crate) fn gloas_withdrawals(ws: &[Withdrawal]) -> Vec<v1::WithdrawalV2> {
    let mut out = withdrawals(ws);
    for w in &mut out {
        let builder = w
            .validator_index
            .as_ref()
            .is_some_and(|i| i.value >= BUILDER_WITHDRAWAL_INDEX_FLAG);
        w.withdrawal_type = if builder { "builder" } else { "validator" }.to_string();
    }
    out
}

fn bls_changes(cs: &[SignedBlsToExecutionChange]) -> Vec<v2::SignedBlsToExecutionChange> {
    cs.iter()
        .map(|c| v2::SignedBlsToExecutionChange {
            message: Some(v2::BlsToExecutionChange {
                validator_index: c.message.validator_index,
                from_bls_pubkey: ssz_hex(&c.message.from_bls_pubkey),
                to_execution_address: address(&c.message.to_execution_address),
            }),
            signature: ssz_hex(&c.signature),
        })
        .collect()
}

fn requests(
    deposits: &[DepositRequest],
    withdrawals: &[WithdrawalRequest],
    consolidations: &[ConsolidationRequest],
) -> v1::ElectraExecutionRequests {
    v1::ElectraExecutionRequests {
        deposits: deposits
            .iter()
            .map(|d| v1::ElectraExecutionRequestDeposit {
                pubkey: strv(ssz_hex(&d.pubkey)),
                withdrawal_credentials: strv(root(&d.withdrawal_credentials)),
                amount: u64v(d.amount),
                signature: strv(ssz_hex(&d.signature)),
                index: u64v(d.index),
            })
            .collect(),
        withdrawals: withdrawals
            .iter()
            .map(|w| v1::ElectraExecutionRequestWithdrawal {
                source_address: strv(address(&w.source_address)),
                validator_pubkey: strv(ssz_hex(&w.validator_pubkey)),
                amount: u64v(w.amount),
            })
            .collect(),
        consolidations: consolidations
            .iter()
            .map(|c| v1::ElectraExecutionRequestConsolidation {
                source_address: strv(address(&c.source_address)),
                source_pubkey: strv(ssz_hex(&c.source_pubkey)),
                target_pubkey: strv(ssz_hex(&c.target_pubkey)),
            })
            .collect(),
        builder_deposits: Vec::new(),
        builder_exits: Vec::new(),
    }
}

pub(crate) fn execution_requests(r: &ExecutionRequestsElectra<E>) -> v1::ElectraExecutionRequests {
    requests(&r.deposits, &r.withdrawals, &r.consolidations)
}

pub(crate) fn gloas_execution_requests(r: &ExecutionRequestsGloas<E>) -> v1::ElectraExecutionRequests {
    v1::ElectraExecutionRequests {
        builder_deposits: r.builder_deposits.iter().map(gloas::builder_deposit).collect(),
        builder_exits: r.builder_exits.iter().map(gloas::builder_exit).collect(),
        ..requests(&r.deposits, &r.withdrawals, &r.consolidations)
    }
}

pub(crate) fn hex_or_empty(bytes: &[u8]) -> String {
    if bytes.is_empty() {
        String::new()
    } else {
        hex0x(bytes)
    }
}

#[expect(
    clippy::unnecessary_wraps,
    reason = "optional proto message fields take an Option"
)]
fn pq_header(h: &SignedBeaconBlockHeaderPq) -> Option<v1::SignedBeaconBlockHeader> {
    Some(v1::SignedBeaconBlockHeader {
        message: Some(v1::BeaconBlockHeader {
            slot: h.message.slot.as_u64(),
            proposer_index: h.message.proposer_index,
            parent_root: root(&h.message.parent_root),
            state_root: root(&h.message.state_root),
            body_root: root(&h.message.body_root),
        }),
        signature: hex0x(h.signature.as_bytes()),
    })
}

fn pq_proposer_slashing(s: &ProposerSlashingPq) -> v1::ProposerSlashing {
    v1::ProposerSlashing {
        signed_header_1: pq_header(&s.signed_header_1),
        signed_header_2: pq_header(&s.signed_header_2),
    }
}

fn pq_attester_slashing(s: &AttesterSlashingPq<E>) -> v2::AttesterSlashingPq {
    let indexed = |a: &IndexedAttestationPq<E>| v2::IndexedAttestationPq {
        attesting_indices: a.attesting_indices.to_vec(),
        data: attestation_data(&a.data),
        proof: hex_or_empty(&a.proof),
    };
    v2::AttesterSlashingPq {
        attestation_1: Some(indexed(&s.attestation_1)),
        attestation_2: Some(indexed(&s.attestation_2)),
    }
}

pub(crate) fn pq_execution_requests(r: &ExecutionRequestsPq<E>) -> v2::ExecutionRequestsPq {
    let shared = gloas_execution_requests(&r.common_requests());
    v2::ExecutionRequestsPq {
        deposits: shared.deposits,
        withdrawals: shared.withdrawals,
        consolidations: shared.consolidations,
        builder_deposits: shared.builder_deposits,
        builder_exits: shared.builder_exits,
        validator_preregistrations: r
            .validator_preregistrations
            .iter()
            .map(|p| v2::ValidatorPreregistrationRequestPq {
                pubkey: strv(hex0x(p.pubkey.as_bytes())),
                withdrawal_credentials: strv(root(&p.withdrawal_credentials)),
                vrf_root: strv(root(&p.vrf_root)),
            })
            .collect(),
        builder_preregistrations: r
            .builder_preregistrations
            .iter()
            .map(|p| v2::BuilderPreregistrationRequestPq {
                pubkey: strv(hex0x(p.pubkey.as_bytes())),
                withdrawal_credentials: strv(root(&p.withdrawal_credentials)),
            })
            .collect(),
        voluntary_exits: r
            .voluntary_exits
            .iter()
            .map(|e| v2::VoluntaryExitRequestPq {
                pubkey: strv(hex0x(e.pubkey.as_bytes())),
            })
            .collect(),
    }
}

macro_rules! payload {
    ($ty:ident, $p:ident = $e:expr, { $($extra:tt)* }) => {{
        let $p = $e;
        Some(v1::$ty {
            parent_hash: root(&$p.parent_hash.0),
            fee_recipient: address(&$p.fee_recipient),
            state_root: root(&$p.state_root),
            receipts_root: root(&$p.receipts_root),
            logs_bloom: hex0x(&$p.logs_bloom[..]),
            prev_randao: root(&$p.prev_randao),
            block_number: u64v($p.block_number),
            gas_limit: u64v($p.gas_limit),
            gas_used: u64v($p.gas_used),
            timestamp: u64v($p.timestamp),
            extra_data: hex0x(&$p.extra_data[..]),
            base_fee_per_gas: $p.base_fee_per_gas.to_string(),
            block_hash: root(&$p.block_hash.0),
            transactions: $p.transactions.iter().map(|t| hex0x(&t[..])).collect(),
            $($extra)*
        })
    }};
}

macro_rules! header {
    ($ty:ident, $m:expr, $body:expr) => {
        v2::$ty {
            slot: u64v($m.slot.as_u64()),
            proposer_index: u64v($m.proposer_index),
            parent_root: root(&$m.parent_root),
            state_root: root(&$m.state_root),
            body: Some($body),
        }
    };
}

// The event's proposer slashings are always empty.
pub(crate) fn event_block_v2(block: &SignedBeaconBlock<E>) -> Result<v2::EventBlockV2> {
    let atts = || attestations(block.message().body().attestations());
    let slashings = || attester_slashings(block.message().body().attester_slashings());
    let commitments = |c: &types::KzgCommitments<E>| c.iter().map(ssz_hex).collect::<Vec<_>>();
    let (version, message) = match block {
        SignedBeaconBlock::Base(b) => {
            let m = &b.message;
            let x = &m.body;
            (
                v2::BlockVersion::Phase0,
                Message::Phase0Block(v1::BeaconBlockV2 {
                    slot: u64v(m.slot.as_u64()),
                    proposer_index: u64v(m.proposer_index),
                    parent_root: root(&m.parent_root),
                    state_root: root(&m.state_root),
                    body: Some(v1::BeaconBlockBody {
                        randao_reveal: ssz_hex(&x.randao_reveal),
                        eth1_data: eth1(&x.eth1_data),
                        graffiti: hex0x(&x.graffiti.0),
                        proposer_slashings: proposer_slashings(&x.proposer_slashings),
                        attester_slashings: slashings(),
                        attestations: atts(),
                        deposits: deposits(&x.deposits),
                        voluntary_exits: exits(&x.voluntary_exits),
                    }),
                }),
            )
        }
        SignedBeaconBlock::Altair(b) => {
            let m = &b.message;
            let x = &m.body;
            (
                v2::BlockVersion::Altair,
                Message::AltairBlock(header!(
                    BeaconBlockAltairV2,
                    m,
                    v2::BeaconBlockBodyAltairV2 {
                        randao_reveal: ssz_hex(&x.randao_reveal),
                        eth1_data: eth1(&x.eth1_data),
                        graffiti: hex0x(&x.graffiti.0),
                        proposer_slashings: proposer_slashings(&x.proposer_slashings),
                        attester_slashings: slashings(),
                        attestations: atts(),
                        deposits: deposits(&x.deposits),
                        voluntary_exits: exits(&x.voluntary_exits),
                        sync_aggregate: sync_aggregate(&x.sync_aggregate),
                    }
                )),
            )
        }
        SignedBeaconBlock::Bellatrix(b) => {
            let m = &b.message;
            let x = &m.body;
            (
                v2::BlockVersion::Bellatrix,
                Message::BellatrixBlock(header!(
                    BeaconBlockBellatrixV2,
                    m,
                    v2::BeaconBlockBodyBellatrixV2 {
                        randao_reveal: ssz_hex(&x.randao_reveal),
                        eth1_data: eth1(&x.eth1_data),
                        graffiti: hex0x(&x.graffiti.0),
                        proposer_slashings: proposer_slashings(&x.proposer_slashings),
                        attester_slashings: slashings(),
                        attestations: atts(),
                        deposits: deposits(&x.deposits),
                        voluntary_exits: exits(&x.voluntary_exits),
                        sync_aggregate: sync_aggregate(&x.sync_aggregate),
                        execution_payload: payload!(
                            ExecutionPayloadV2,
                            p = &x.execution_payload.execution_payload,
                            {}
                        ),
                    }
                )),
            )
        }
        SignedBeaconBlock::Capella(b) => {
            let m = &b.message;
            let x = &m.body;
            (
                v2::BlockVersion::Capella,
                Message::CapellaBlock(header!(
                    BeaconBlockCapellaV2,
                    m,
                    v2::BeaconBlockBodyCapellaV2 {
                        randao_reveal: ssz_hex(&x.randao_reveal),
                        eth1_data: eth1(&x.eth1_data),
                        graffiti: hex0x(&x.graffiti.0),
                        proposer_slashings: proposer_slashings(&x.proposer_slashings),
                        attester_slashings: slashings(),
                        attestations: atts(),
                        deposits: deposits(&x.deposits),
                        voluntary_exits: exits(&x.voluntary_exits),
                        sync_aggregate: sync_aggregate(&x.sync_aggregate),
                        execution_payload: payload!(ExecutionPayloadCapellaV2, p = &x.execution_payload.execution_payload, {
                            withdrawals: withdrawals(&p.withdrawals),
                        }),
                        bls_to_execution_changes: bls_changes(&x.bls_to_execution_changes),
                    }
                )),
            )
        }
        SignedBeaconBlock::Deneb(b) => {
            let m = &b.message;
            let x = &m.body;
            (
                v2::BlockVersion::Deneb,
                Message::DenebBlock(header!(
                    BeaconBlockDeneb,
                    m,
                    v2::BeaconBlockBodyDeneb {
                        randao_reveal: ssz_hex(&x.randao_reveal),
                        eth1_data: eth1(&x.eth1_data),
                        graffiti: hex0x(&x.graffiti.0),
                        proposer_slashings: proposer_slashings(&x.proposer_slashings),
                        attester_slashings: slashings(),
                        attestations: atts(),
                        deposits: deposits(&x.deposits),
                        voluntary_exits: exits(&x.voluntary_exits),
                        sync_aggregate: sync_aggregate(&x.sync_aggregate),
                        execution_payload: payload!(ExecutionPayloadDeneb, p = &x.execution_payload.execution_payload, {
                            withdrawals: withdrawals(&p.withdrawals),
                            blob_gas_used: u64v(p.blob_gas_used),
                            excess_blob_gas: u64v(p.excess_blob_gas),
                        }),
                        bls_to_execution_changes: bls_changes(&x.bls_to_execution_changes),
                        blob_kzg_commitments: commitments(&x.blob_kzg_commitments),
                    }
                )),
            )
        }
        SignedBeaconBlock::Electra(b) => {
            let m = &b.message;
            let x = &m.body;
            (
                v2::BlockVersion::Electra,
                Message::ElectraBlock(header!(
                    BeaconBlockElectra,
                    m,
                    v2::BeaconBlockBodyElectra {
                        randao_reveal: ssz_hex(&x.randao_reveal),
                        eth1_data: eth1(&x.eth1_data),
                        graffiti: hex0x(&x.graffiti.0),
                        proposer_slashings: proposer_slashings(&x.proposer_slashings),
                        attester_slashings: slashings(),
                        attestations: atts(),
                        deposits: deposits(&x.deposits),
                        voluntary_exits: exits(&x.voluntary_exits),
                        sync_aggregate: sync_aggregate(&x.sync_aggregate),
                        execution_payload: payload!(ExecutionPayloadElectra, p = &x.execution_payload.execution_payload, {
                            withdrawals: withdrawals(&p.withdrawals),
                            blob_gas_used: u64v(p.blob_gas_used),
                            excess_blob_gas: u64v(p.excess_blob_gas),
                        }),
                        bls_to_execution_changes: bls_changes(&x.bls_to_execution_changes),
                        blob_kzg_commitments: commitments(&x.blob_kzg_commitments),
                        execution_requests: Some(execution_requests(&x.execution_requests)),
                    }
                )),
            )
        }
        SignedBeaconBlock::Fulu(b) => {
            let m = &b.message;
            let x = &m.body;
            (
                v2::BlockVersion::Fulu,
                Message::FuluBlock(header!(
                    BeaconBlockFulu,
                    m,
                    v2::BeaconBlockBodyFulu {
                        randao_reveal: ssz_hex(&x.randao_reveal),
                        eth1_data: eth1(&x.eth1_data),
                        graffiti: hex0x(&x.graffiti.0),
                        proposer_slashings: proposer_slashings(&x.proposer_slashings),
                        attester_slashings: slashings(),
                        attestations: atts(),
                        deposits: deposits(&x.deposits),
                        voluntary_exits: exits(&x.voluntary_exits),
                        sync_aggregate: sync_aggregate(&x.sync_aggregate),
                        execution_payload: payload!(ExecutionPayloadElectra, p = &x.execution_payload.execution_payload, {
                            withdrawals: withdrawals(&p.withdrawals),
                            blob_gas_used: u64v(p.blob_gas_used),
                            excess_blob_gas: u64v(p.excess_blob_gas),
                        }),
                        bls_to_execution_changes: bls_changes(&x.bls_to_execution_changes),
                        blob_kzg_commitments: commitments(&x.blob_kzg_commitments),
                        execution_requests: Some(execution_requests(&x.execution_requests)),
                    }
                )),
            )
        }
        SignedBeaconBlock::Gloas(b) => {
            let m = &b.message;
            let x = &m.body;
            (
                v2::BlockVersion::Gloas,
                Message::GloasBlock(header!(
                    BeaconBlockGloas,
                    m,
                    v2::BeaconBlockBodyGloas {
                        randao_reveal: ssz_hex(&x.randao_reveal),
                        eth1_data: eth1(&x.eth1_data),
                        graffiti: hex0x(&x.graffiti.0),
                        proposer_slashings: proposer_slashings(&x.proposer_slashings),
                        attester_slashings: slashings(),
                        attestations: atts(),
                        deposits: deposits(&x.deposits),
                        voluntary_exits: exits(&x.voluntary_exits),
                        sync_aggregate: sync_aggregate(&x.sync_aggregate),
                        bls_to_execution_changes: bls_changes(&x.bls_to_execution_changes),
                        signed_execution_payload_bid: Some(gloas::signed_bid(
                            &x.signed_execution_payload_bid
                        )),
                        payload_attestations: x
                            .payload_attestations
                            .iter()
                            .map(gloas::payload_attestation)
                            .collect(),
                        parent_execution_requests: Some(gloas_execution_requests(
                            &x.parent_execution_requests
                        )),
                    }
                )),
            )
        }
        SignedBeaconBlock::Pq(b) => {
            let m = &b.message;
            let x = &m.body;
            (
                v2::BlockVersion::Pq,
                Message::PqBlock(header!(
                    BeaconBlockPq,
                    m,
                    v2::BeaconBlockBodyPq {
                        randao_reveal: ssz_hex(&x.randao_reveal),
                        eth1_data: eth1(&x.eth1_data),
                        graffiti: hex0x(&x.graffiti.0),
                        proposer_slashings: x.proposer_slashings.iter().map(pq_proposer_slashing).collect(),
                        attester_slashings: x.attester_slashings.iter().map(pq_attester_slashing).collect(),
                        attestations: atts(),
                        deposits: deposits(&x.deposits),
                        signed_execution_payload_bid: Some(gloas::signed_bid_pq(
                            &x.signed_execution_payload_bid
                        )),
                        parent_execution_requests: Some(pq_execution_requests(&x.parent_execution_requests)),
                        proof: hex_or_empty(&x.proof),
                    }
                )),
            )
        }
        other @ SignedBeaconBlock::Heze(_) => {
            bail!("unsupported block version: {}", other.fork_name_unchecked())
        }
    };
    let signature = signature_bytes(block);
    let signature = if signature.iter().all(|b| *b == 0) {
        String::new()
    } else {
        hex0x(&signature)
    };
    Ok(v2::EventBlockV2 {
        signature,
        version: version as i32,
        message: Some(message),
    })
}

fn proposer_slashings(_slashings: &[ProposerSlashingBase]) -> Vec<v1::ProposerSlashing> {
    Vec::new()
}

#[cfg(test)]
mod tests {
    use types::SignedBeaconBlockPq;

    use super::*;

    #[test]
    fn pq_block_converts_like_the_beacon_api_reports_it() {
        let raw = include_str!("../../../pkg/proto/eth/testdata/pq_signed_beacon_block.json");
        let json: serde_json::Value = serde_json::from_str(raw).unwrap();
        let block = SignedBeaconBlock::Pq(serde_json::from_str::<SignedBeaconBlockPq<E>>(raw).unwrap());
        let event = event_block_v2(&block).unwrap();
        assert_eq!(event.version, v2::BlockVersion::Pq as i32);
        assert_eq!(event.signature, json["signature"].as_str().unwrap());
        assert_eq!(event.signature.len(), 2 + 2 * 2404);
        let Some(Message::PqBlock(m)) = event.message else {
            panic!("not a pq block");
        };
        assert_eq!(m.slot.unwrap().value, 10617);
        assert_eq!(m.proposer_index.unwrap().value, 6961);
        assert_eq!(
            m.state_root,
            "0x38808cfb07e862c9f08120bf52ac8e0eaccfb654ae46bf638d9d006dd072e8b8"
        );
        let body = m.body.unwrap();
        let want = &json["message"]["body"];
        assert_eq!(
            body.graffiti,
            "0x6e696d6275732d676574682d3200000000000000000000000000000000000000"
        );
        let reveal: String = want["randao_reveal"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| r.as_str().unwrap().trim_start_matches("0x"))
            .collect();
        assert_eq!(body.randao_reveal, format!("0x{reveal}"));
        assert_eq!(body.proof, want["proof"].as_str().unwrap());
        assert_eq!(body.attestations.len(), 1);
        assert_eq!(
            body.attestations[0].aggregation_bits,
            want["attestations"][0]["aggregation_bits"].as_str().unwrap()
        );
        assert_eq!(body.attestations[0].signature, "");
        assert_eq!(body.attestations[0].data.as_ref().unwrap().slot, 10615);
        let header = body.proposer_slashings[0].signed_header_2.as_ref().unwrap();
        let want_header = &want["proposer_slashings"][0]["signed_header_2"];
        assert_eq!(
            header.message.as_ref().unwrap().body_root,
            want_header["message"]["body_root"].as_str().unwrap()
        );
        assert_eq!(header.signature, want_header["signature"].as_str().unwrap());
        let slashing = &body.attester_slashings[0];
        assert_eq!(slashing.attestation_1.as_ref().unwrap().attesting_indices, [3, 9]);
        assert_eq!(slashing.attestation_1.as_ref().unwrap().proof, "0x0102");
        assert_eq!(slashing.attestation_2.as_ref().unwrap().proof, "0x0304");
        let bid = body.signed_execution_payload_bid.unwrap();
        let want_bid = &want["signed_execution_payload_bid"];
        assert_eq!(
            bid.message.as_ref().unwrap().block_hash,
            want_bid["message"]["block_hash"].as_str().unwrap()
        );
        assert_eq!(bid.message.unwrap().builder_index.unwrap().value, u64::MAX);
        assert_eq!(bid.signature, want_bid["signature"].as_str().unwrap());
        let requests = body.parent_execution_requests.unwrap();
        let value = |v: &Option<xatu_proto::pbjson_types::StringValue>| v.as_ref().unwrap().value.clone();
        assert_eq!(
            value(&requests.validator_preregistrations[0].pubkey),
            format!("0x{}", "11".repeat(32))
        );
        assert_eq!(
            value(&requests.validator_preregistrations[0].vrf_root),
            format!("0x{}", "33".repeat(32))
        );
        assert_eq!(
            value(&requests.builder_preregistrations[0].withdrawal_credentials),
            format!("0x{}", "55".repeat(32))
        );
        assert_eq!(
            value(&requests.voluntary_exits[0].pubkey),
            format!("0x{}", "66".repeat(32))
        );
    }

    #[test]
    fn gloas_withdrawals_flag_builder_indexes() {
        let withdrawal = |validator_index| Withdrawal {
            index: 1,
            validator_index,
            address: alloy_primitives::Address::ZERO,
            amount: 2,
        };
        let out = gloas_withdrawals(&[withdrawal(7), withdrawal((1 << 40) + 7)]);
        assert_eq!(out[0].withdrawal_type, "validator");
        assert_eq!(out[1].withdrawal_type, "builder");
        assert_eq!(withdrawals(&[withdrawal(7)])[0].withdrawal_type, "");
    }
}
