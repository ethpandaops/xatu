//! Beacon blocks as xatu `EventBlockV2` messages, shared by the sentry and cannon block events.

use anyhow::{Result, bail};
use ssz::Encode;
use types::{
    Address, AttestationRef, AttesterSlashingRef, BeaconBlockBodyAltair, BeaconBlockBodyBase,
    BeaconBlockBodyBellatrix, BeaconBlockBodyCapella, BeaconBlockBodyDeneb, BeaconBlockBodyElectra,
    BeaconBlockBodyFulu, BeaconBlockBodyGloas, BeaconBlockBodyPq, BeaconBlockRef, BuilderDepositRequest,
    BuilderExitRequest, ConsolidationRequest, Deposit, DepositRequest, Eth1Data, EthSpec,
    ExecutionPayloadBid, ExecutionPayloadGloas, ExecutionRequestsElectra, ExecutionRequestsGloas,
    ExecutionRequestsPq, Hash256, IndexedAttestationPq, IndexedAttestationRef, KzgCommitment,
    PayloadAttestation, PayloadAttestationData, SignedBeaconBlockHeaderPq, SignedBlsToExecutionChange,
    SignedExecutionPayloadBid, SignedExecutionPayloadBidPq, SignedVoluntaryExit, SyncAggregate, Withdrawal,
    WithdrawalRequest, XmssSignature,
};
use xatu_proto::{
    wrappers::{sv, u64v},
    xatu::eth::{
        v1 as ev1,
        v2::{self as ev2, BlockVersion, event_block_v2::Message},
    },
};

use xatu_common::bytes::hex0x;

pub use crate::block::{SignedBlock, SignedEnvelope};
use crate::heze;

fn root(h: &Hash256) -> String {
    hex0x(h.as_slice())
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

fn indexed<E: EthSpec>(a: IndexedAttestationRef<'_, E>) -> ev1::IndexedAttestation {
    ev1::IndexedAttestation {
        attesting_indices: a.attesting_indices_iter().copied().collect(),
        data: att_data(a.data()),
        signature: a
            .signature()
            .map_or_else(|_| String::new(), |s| hex0x(&s.serialize())),
    }
}

fn attester_slashings<'a, E: EthSpec>(
    list: impl Iterator<Item = impl Into<AttesterSlashingRef<'a, E>>>,
) -> Vec<ev1::AttesterSlashing> {
    list.map(Into::into)
        .map(|s| ev1::AttesterSlashing {
            attestation_1: Some(indexed(s.attestation_1())),
            attestation_2: Some(indexed(s.attestation_2())),
        })
        .collect()
}

fn aggregation_bits<E: EthSpec>(a: AttestationRef<'_, E>) -> Vec<u8> {
    match a {
        AttestationRef::Base(a) => a.aggregation_bits.as_ssz_bytes(),
        AttestationRef::Electra(a) => a.aggregation_bits.as_ssz_bytes(),
        AttestationRef::Gloas(a) => a.aggregation_bits.as_ssz_bytes(),
        AttestationRef::Pq(a) => a.aggregation_bits.as_ssz_bytes(),
    }
}

fn attestations<'a, E: EthSpec>(
    list: impl Iterator<Item = impl Into<AttestationRef<'a, E>>>,
) -> Vec<ev1::Attestation> {
    list.map(Into::into)
        .map(|a| ev1::Attestation {
            aggregation_bits: hex0x(&aggregation_bits(a)),
            signature: a
                .signature()
                .map_or_else(|_| String::new(), |s| hex0x(&s.serialize())),
            data: att_data(a.data()),
        })
        .collect()
}

fn deposits(d: &[Deposit]) -> Vec<ev1::Deposit> {
    d.iter()
        .map(|d| ev1::Deposit {
            proof: d.proof.iter().map(root).collect(),
            data: Some(ev1::deposit::Data {
                pubkey: hex0x(&d.data.pubkey.serialize()),
                withdrawal_credentials: root(&d.data.withdrawal_credentials),
                amount: d.data.amount,
                signature: hex0x(&d.data.signature.serialize()),
            }),
        })
        .collect()
}

fn exits(e: &[SignedVoluntaryExit]) -> Vec<ev1::SignedVoluntaryExit> {
    e.iter()
        .map(|e| ev1::SignedVoluntaryExit {
            message: Some(ev1::VoluntaryExit {
                epoch: e.message.epoch.as_u64(),
                validator_index: e.message.validator_index,
            }),
            signature: hex0x(&e.signature.serialize()),
        })
        .collect()
}

#[expect(clippy::unnecessary_wraps, reason = "builds optional proto message fields")]
fn sync_aggregate<E: EthSpec>(s: &SyncAggregate<E>) -> Option<ev1::SyncAggregate> {
    Some(ev1::SyncAggregate {
        sync_committee_bits: hex0x(&s.sync_committee_bits.as_ssz_bytes()),
        sync_committee_signature: hex0x(&s.sync_committee_signature.serialize()),
    })
}

fn bls_changes(c: &[SignedBlsToExecutionChange]) -> Vec<ev2::SignedBlsToExecutionChange> {
    c.iter()
        .map(|c| ev2::SignedBlsToExecutionChange {
            message: Some(ev2::BlsToExecutionChange {
                validator_index: c.message.validator_index,
                from_bls_pubkey: hex0x(&c.message.from_bls_pubkey.serialize()),
                to_execution_address: checksum(&c.message.to_execution_address),
            }),
            signature: hex0x(&c.signature.serialize()),
        })
        .collect()
}

/// Execution payload withdrawals, with an empty `withdrawal_type`.
pub fn withdrawals(w: &[Withdrawal]) -> Vec<ev1::WithdrawalV2> {
    w.iter()
        .map(|w| ev1::WithdrawalV2 {
            index: u64v(w.index),
            validator_index: u64v(w.validator_index),
            address: checksum(&w.address),
            amount: u64v(w.amount),
            withdrawal_type: String::new(),
        })
        .collect()
}

fn commitments(c: &[KzgCommitment]) -> Vec<String> {
    c.iter().map(|c| hex0x(&c.0)).collect()
}

fn requests<'a>(
    deposits: impl Iterator<Item = &'a DepositRequest>,
    withdrawals: impl Iterator<Item = &'a WithdrawalRequest>,
    consolidations: impl Iterator<Item = &'a ConsolidationRequest>,
    builder_deposits: Vec<ev1::GloasBuilderDepositRequest>,
    builder_exits: Vec<ev1::GloasBuilderExitRequest>,
) -> ev1::ElectraExecutionRequests {
    ev1::ElectraExecutionRequests {
        consolidations: consolidations
            .map(|c| ev1::ElectraExecutionRequestConsolidation {
                source_address: sv(checksum(&c.source_address)),
                source_pubkey: sv(hex0x(&c.source_pubkey.serialize())),
                target_pubkey: sv(hex0x(&c.target_pubkey.serialize())),
            })
            .collect(),
        deposits: deposits
            .map(|d| ev1::ElectraExecutionRequestDeposit {
                pubkey: sv(hex0x(&d.pubkey.serialize())),
                withdrawal_credentials: sv(root(&d.withdrawal_credentials)),
                amount: u64v(d.amount),
                signature: sv(hex0x(&d.signature.serialize())),
                index: u64v(d.index),
            })
            .collect(),
        withdrawals: withdrawals
            .map(|w| ev1::ElectraExecutionRequestWithdrawal {
                source_address: sv(checksum(&w.source_address)),
                validator_pubkey: sv(hex0x(&w.validator_pubkey.serialize())),
                amount: u64v(w.amount),
            })
            .collect(),
        builder_deposits,
        builder_exits,
        validator_pq_registrations: Vec::new(),
        builder_pq_registrations: Vec::new(),
    }
}

/// Electra and Fulu execution requests, with no builder requests.
pub fn execution_requests<E: EthSpec>(r: &ExecutionRequestsElectra<E>) -> ev1::ElectraExecutionRequests {
    requests(
        r.deposits.iter(),
        r.withdrawals.iter(),
        r.consolidations.iter(),
        Vec::new(),
        Vec::new(),
    )
}

/// Gloas execution requests, including the builder deposits and exits.
pub fn gloas_execution_requests<E: EthSpec>(r: &ExecutionRequestsGloas<E>) -> ev1::ElectraExecutionRequests {
    requests(
        r.deposits.iter(),
        r.withdrawals.iter(),
        r.consolidations.iter(),
        r.builder_deposits.iter().map(builder_deposit).collect(),
        r.builder_exits.iter().map(builder_exit).collect(),
    )
}

/// Heze execution requests, including the builder and PQ registration requests.
pub fn heze_execution_requests<E: EthSpec>(r: &heze::ExecutionRequests<E>) -> ev1::ElectraExecutionRequests {
    ev1::ElectraExecutionRequests {
        validator_pq_registrations: r
            .validator_pq_registrations
            .iter()
            .map(validator_pq_registration)
            .collect(),
        builder_pq_registrations: r
            .builder_pq_registrations
            .iter()
            .map(builder_pq_registration)
            .collect(),
        ..requests(
            r.deposits.iter(),
            r.withdrawals.iter(),
            r.consolidations.iter(),
            r.builder_deposits.iter().map(builder_deposit).collect(),
            r.builder_exits.iter().map(builder_exit).collect(),
        )
    }
}

/// A Heze validator PQ registration request.
pub fn validator_pq_registration(
    r: &heze::ValidatorPqRegistrationRequest,
) -> ev1::HezeValidatorPqRegistrationRequest {
    ev1::HezeValidatorPqRegistrationRequest {
        source_address: sv(checksum(&r.source_address)),
        validator_pubkey: sv(hex0x(&r.validator_pubkey.serialize())),
        pq_data: sv(hex0x(&r.pq_data)),
    }
}

/// A Heze builder PQ registration request.
pub fn builder_pq_registration(
    r: &heze::BuilderPqRegistrationRequest,
) -> ev1::HezeBuilderPqRegistrationRequest {
    ev1::HezeBuilderPqRegistrationRequest {
        source_address: sv(checksum(&r.source_address)),
        builder_pubkey: sv(hex0x(&r.builder_pubkey.serialize())),
        pq_data: sv(hex0x(&r.pq_data)),
    }
}

/// A Gloas builder deposit request.
pub fn builder_deposit(d: &BuilderDepositRequest) -> ev1::GloasBuilderDepositRequest {
    ev1::GloasBuilderDepositRequest {
        pubkey: sv(hex0x(&d.pubkey.serialize())),
        withdrawal_credentials: sv(root(&d.withdrawal_credentials)),
        amount: u64v(d.amount),
        signature: sv(hex0x(&d.signature.serialize())),
    }
}

/// A Gloas builder exit request.
pub fn builder_exit(e: &BuilderExitRequest) -> ev1::GloasBuilderExitRequest {
    ev1::GloasBuilderExitRequest {
        source_address: sv(checksum(&e.source_address)),
        pubkey: sv(hex0x(&e.pubkey.serialize())),
    }
}

/// A Gloas signed execution payload bid.
pub fn signed_bid<E: EthSpec>(b: &SignedExecutionPayloadBid<E>) -> ev1::SignedExecutionPayloadBid {
    bid(&b.message, hex0x(&b.signature.serialize()))
}

/// A PQ signed execution payload bid, whose signature is an XMSS signature.
pub fn signed_bid_pq<E: EthSpec>(b: &SignedExecutionPayloadBidPq<E>) -> ev1::SignedExecutionPayloadBid {
    bid(&b.message, hex0x(b.signature.as_bytes()))
}

fn bid<E: EthSpec>(m: &ExecutionPayloadBid<E>, signature: String) -> ev1::SignedExecutionPayloadBid {
    ev1::SignedExecutionPayloadBid {
        message: Some(ev1::ExecutionPayloadBid {
            parent_block_hash: root(&m.parent_block_hash.into_root()),
            parent_block_root: root(&m.parent_block_root),
            block_hash: root(&m.block_hash.into_root()),
            prev_randao: root(&m.prev_randao),
            fee_recipient: checksum(&m.fee_recipient),
            gas_limit: u64v(m.gas_limit),
            builder_index: u64v(m.builder_index),
            slot: u64v(m.slot.as_u64()),
            value: u64v(m.value),
            execution_payment: u64v(m.execution_payment),
            blob_kzg_commitments: commitments(&m.blob_kzg_commitments),
            execution_requests_root: root(&m.execution_requests_root),
        }),
        signature,
    }
}

pub fn gloas_payload_summary<E: EthSpec>(p: &ExecutionPayloadGloas<E>) -> ev1::ExecutionPayloadGloasSummary {
    ev1::ExecutionPayloadGloasSummary {
        parent_hash: root(&p.parent_hash.into_root()),
        fee_recipient: checksum(&p.fee_recipient),
        state_root: root(&p.state_root),
        receipts_root: root(&p.receipts_root),
        logs_bloom: hex0x(&p.logs_bloom[..]),
        prev_randao: root(&p.prev_randao),
        block_number: u64v(p.block_number),
        gas_limit: u64v(p.gas_limit),
        gas_used: u64v(p.gas_used),
        timestamp: u64v(p.timestamp),
        extra_data: hex0x(&p.extra_data[..]),
        base_fee_per_gas: p.base_fee_per_gas.to_string(),
        block_hash: root(&p.block_hash.into_root()),
        blob_gas_used: u64v(p.blob_gas_used),
        excess_blob_gas: u64v(p.excess_blob_gas),
        slot_number: u64v(p.slot_number.as_u64()),
    }
}

/// The data a payload attestation attests to.
pub fn payload_attestation_data(d: &PayloadAttestationData) -> Option<ev1::PayloadAttestationData> {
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
            parent_hash: root(&$p.parent_hash.into_root()),
            fee_recipient: checksum(&$p.fee_recipient),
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
            block_hash: root(&$p.block_hash.into_root()),
            transactions: $p.transactions.iter().map(|t| hex0x(&t[..])).collect(),
            $($extra)*
        })
    }};
}

macro_rules! body {
    ($module:ident::$ty:ident, $b:ident, { $($extra:tt)* }) => {
        $module::$ty {
            randao_reveal: hex0x(&$b.randao_reveal.serialize()),
            eth1_data: eth1(&$b.eth1_data),
            graffiti: hex0x(&$b.graffiti.0),
            proposer_slashings: Vec::new(),
            attester_slashings: attester_slashings($b.attester_slashings.iter()),
            attestations: attestations($b.attestations.iter()),
            deposits: deposits(&$b.deposits),
            voluntary_exits: exits(&$b.voluntary_exits),
            $($extra)*
        }
    };
}

fn phase0_body<E: EthSpec>(b: &BeaconBlockBodyBase<E>) -> ev1::BeaconBlockBody {
    body!(ev1::BeaconBlockBody, b, {})
}

fn altair_body<E: EthSpec>(b: &BeaconBlockBodyAltair<E>) -> ev2::BeaconBlockBodyAltairV2 {
    body!(ev2::BeaconBlockBodyAltairV2, b, {
        sync_aggregate: sync_aggregate(&b.sync_aggregate),
    })
}

fn bellatrix_body<E: EthSpec>(b: &BeaconBlockBodyBellatrix<E>) -> ev2::BeaconBlockBodyBellatrixV2 {
    body!(ev2::BeaconBlockBodyBellatrixV2, b, {
        sync_aggregate: sync_aggregate(&b.sync_aggregate),
        execution_payload: execution_payload!(
            ExecutionPayloadV2,
            p = &b.execution_payload.execution_payload,
            {}
        ),
    })
}

fn capella_body<E: EthSpec>(b: &BeaconBlockBodyCapella<E>) -> ev2::BeaconBlockBodyCapellaV2 {
    body!(ev2::BeaconBlockBodyCapellaV2, b, {
        sync_aggregate: sync_aggregate(&b.sync_aggregate),
        execution_payload: execution_payload!(
            ExecutionPayloadCapellaV2,
            p = &b.execution_payload.execution_payload,
            { withdrawals: withdrawals(&p.withdrawals) }
        ),
        bls_to_execution_changes: bls_changes(&b.bls_to_execution_changes),
    })
}

fn deneb_body<E: EthSpec>(b: &BeaconBlockBodyDeneb<E>) -> ev2::BeaconBlockBodyDeneb {
    body!(ev2::BeaconBlockBodyDeneb, b, {
        sync_aggregate: sync_aggregate(&b.sync_aggregate),
        execution_payload: execution_payload!(
            ExecutionPayloadDeneb,
            p = &b.execution_payload.execution_payload,
            {
                withdrawals: withdrawals(&p.withdrawals),
                blob_gas_used: u64v(p.blob_gas_used),
                excess_blob_gas: u64v(p.excess_blob_gas),
            }
        ),
        bls_to_execution_changes: bls_changes(&b.bls_to_execution_changes),
        blob_kzg_commitments: commitments(&b.blob_kzg_commitments),
    })
}

fn electra_body<E: EthSpec>(b: &BeaconBlockBodyElectra<E>) -> ev2::BeaconBlockBodyElectra {
    body!(ev2::BeaconBlockBodyElectra, b, {
        sync_aggregate: sync_aggregate(&b.sync_aggregate),
        execution_payload: execution_payload!(
            ExecutionPayloadElectra,
            p = &b.execution_payload.execution_payload,
            {
                withdrawals: withdrawals(&p.withdrawals),
                blob_gas_used: u64v(p.blob_gas_used),
                excess_blob_gas: u64v(p.excess_blob_gas),
            }
        ),
        bls_to_execution_changes: bls_changes(&b.bls_to_execution_changes),
        blob_kzg_commitments: commitments(&b.blob_kzg_commitments),
        execution_requests: Some(execution_requests(&b.execution_requests)),
    })
}

fn fulu_body<E: EthSpec>(b: &BeaconBlockBodyFulu<E>) -> ev2::BeaconBlockBodyFulu {
    body!(ev2::BeaconBlockBodyFulu, b, {
        sync_aggregate: sync_aggregate(&b.sync_aggregate),
        execution_payload: execution_payload!(
            ExecutionPayloadElectra,
            p = &b.execution_payload.execution_payload,
            {
                withdrawals: withdrawals(&p.withdrawals),
                blob_gas_used: u64v(p.blob_gas_used),
                excess_blob_gas: u64v(p.excess_blob_gas),
            }
        ),
        bls_to_execution_changes: bls_changes(&b.bls_to_execution_changes),
        blob_kzg_commitments: commitments(&b.blob_kzg_commitments),
        execution_requests: Some(execution_requests(&b.execution_requests)),
    })
}

fn gloas_body<E: EthSpec>(b: &BeaconBlockBodyGloas<E>) -> ev2::BeaconBlockBodyGloas {
    body!(ev2::BeaconBlockBodyGloas, b, {
        sync_aggregate: sync_aggregate(&b.sync_aggregate),
        bls_to_execution_changes: bls_changes(&b.bls_to_execution_changes),
        signed_execution_payload_bid: Some(signed_bid(&b.signed_execution_payload_bid)),
        payload_attestations: payload_attestations(&b.payload_attestations),
        parent_execution_requests: Some(gloas_execution_requests(&b.parent_execution_requests)),
    })
}

fn payload_attestations<E: EthSpec>(a: &[PayloadAttestation<E>]) -> Vec<ev1::PayloadAttestation> {
    a.iter()
        .map(|a| ev1::PayloadAttestation {
            aggregation_bits: hex0x(&a.aggregation_bits.as_ssz_bytes()),
            data: payload_attestation_data(&a.data),
            signature: hex0x(&a.signature.serialize()),
        })
        .collect()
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
        signature: hex0x(h.signature.as_bytes()),
    })
}

#[expect(clippy::unnecessary_wraps, reason = "builds optional proto message fields")]
fn pq_indexed<E: EthSpec>(a: &IndexedAttestationPq<E>) -> Option<ev2::IndexedAttestationPq> {
    Some(ev2::IndexedAttestationPq {
        attesting_indices: a.attesting_indices.iter().copied().collect(),
        data: att_data(&a.data),
        signature: xmss_signatures(&a.signature),
    })
}

fn xmss_signatures(signatures: &[XmssSignature]) -> Vec<String> {
    signatures.iter().map(|s| hex0x(s.as_bytes())).collect()
}

/// PQ execution requests: the Gloas requests plus the PQ registrations, preregistrations and
/// voluntary exits.
pub fn pq_execution_requests<E: EthSpec>(r: &ExecutionRequestsPq<E>) -> ev2::ExecutionRequestsPq {
    let shared = pq_envelope_execution_requests(r);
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
                pubkey: sv(hex0x(p.pubkey.as_bytes())),
                withdrawal_credentials: sv(root(&p.withdrawal_credentials)),
                vrf_root: sv(hex0x(p.vrf_root.as_slice())),
            })
            .collect(),
        builder_preregistrations: r
            .builder_preregistrations
            .iter()
            .map(|p| ev2::BuilderPreregistrationRequestPq {
                pubkey: sv(hex0x(p.pubkey.as_bytes())),
                withdrawal_credentials: sv(root(&p.withdrawal_credentials)),
            })
            .collect(),
        voluntary_exits: r
            .voluntary_exits
            .iter()
            .map(|e| ev2::VoluntaryExitRequestPq {
                pubkey: sv(hex0x(e.pubkey.as_bytes())),
            })
            .collect(),
        validator_pq_registrations: shared.validator_pq_registrations,
        builder_pq_registrations: shared.builder_pq_registrations,
    }
}

/// The requests of a PQ execution payload envelope that the Electra execution requests message
/// carries: the Gloas requests and the PQ registrations.
pub fn pq_envelope_execution_requests<E: EthSpec>(
    r: &ExecutionRequestsPq<E>,
) -> ev1::ElectraExecutionRequests {
    ev1::ElectraExecutionRequests {
        validator_pq_registrations: r
            .validator_pq_registrations
            .iter()
            .map(|p| ev1::HezeValidatorPqRegistrationRequest {
                source_address: sv(checksum(&p.source_address)),
                validator_pubkey: sv(hex0x(&p.validator_pubkey.serialize())),
                pq_data: sv(hex0x(&p.pq_data)),
            })
            .collect(),
        builder_pq_registrations: r
            .builder_pq_registrations
            .iter()
            .map(|p| ev1::HezeBuilderPqRegistrationRequest {
                source_address: sv(checksum(&p.source_address)),
                builder_pubkey: sv(hex0x(&p.builder_pubkey.serialize())),
                pq_data: sv(hex0x(p.pq_data.as_slice())),
            })
            .collect(),
        ..requests(
            r.deposits.iter(),
            r.withdrawals.iter(),
            r.consolidations.iter(),
            r.builder_deposits.iter().map(builder_deposit).collect(),
            r.builder_exits.iter().map(builder_exit).collect(),
        )
    }
}

fn pq_body<E: EthSpec>(b: &BeaconBlockBodyPq<E>) -> ev2::BeaconBlockBodyPq {
    ev2::BeaconBlockBodyPq {
        randao_reveal: hex0x(&b.randao_reveal.as_ssz_bytes()),
        graffiti: hex0x(&b.graffiti.0),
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
            .map(|a| ev2::AttestationPq {
                aggregation_bits: hex0x(&a.aggregation_bits.as_ssz_bytes()),
                data: att_data(&a.data),
                signature: xmss_signatures(&a.signature),
                committee_bits: hex0x(&a.committee_bits.as_ssz_bytes()),
            })
            .collect(),
        signed_execution_payload_bid: Some(signed_bid_pq(&b.signed_execution_payload_bid)),
        parent_execution_requests: Some(pq_execution_requests(&b.parent_execution_requests)),
    }
}

fn heze_body<E: EthSpec>(b: &heze::BeaconBlockBody<E>) -> ev2::BeaconBlockBodyGloas {
    ev2::BeaconBlockBodyGloas {
        randao_reveal: hex0x(&b.randao_reveal.serialize()),
        eth1_data: None,
        graffiti: hex0x(&b.graffiti.0),
        proposer_slashings: Vec::new(),
        attester_slashings: attester_slashings(b.attester_slashings.iter()),
        attestations: attestations(b.attestations.iter()),
        deposits: Vec::new(),
        voluntary_exits: exits(&b.voluntary_exits),
        sync_aggregate: sync_aggregate(&b.sync_aggregate),
        bls_to_execution_changes: bls_changes(&b.bls_to_execution_changes),
        signed_execution_payload_bid: Some(signed_bid(&b.signed_execution_payload_bid)),
        payload_attestations: payload_attestations(&b.payload_attestations),
        parent_execution_requests: Some(heze_execution_requests(&b.parent_execution_requests)),
    }
}

macro_rules! block {
    ($m:ident, $version:ident, $variant:ident, $module:ident::$ty:ident, $body:ident) => {
        (
            BlockVersion::$version,
            Message::$variant($module::$ty {
                slot: u64v($m.slot.as_u64()),
                proposer_index: u64v($m.proposer_index),
                parent_root: root(&$m.parent_root),
                state_root: root(&$m.state_root),
                body: Some($body(&$m.body)),
            }),
        )
    };
}

/// A Heze block's `EventBlockV2` version and message: the Gloas message without `eth1_data` and
/// `deposits`. Proposer slashings are always left empty.
pub fn heze_message<E: EthSpec>(m: &heze::BeaconBlock<E>) -> (BlockVersion, Message) {
    block!(m, Heze, GloasBlock, ev2::BeaconBlockGloas, heze_body)
}

/// A block's `EventBlockV2` version and message. Proposer slashings are always left empty, and
/// Lighthouse's Heze variant, which predates the Heze this crate decodes, is rejected.
pub fn message<E: EthSpec>(block: BeaconBlockRef<'_, E>) -> Result<(BlockVersion, Message)> {
    Ok(match block {
        BeaconBlockRef::Base(m) => block!(m, Phase0, Phase0Block, ev1::BeaconBlockV2, phase0_body),
        BeaconBlockRef::Altair(m) => block!(m, Altair, AltairBlock, ev2::BeaconBlockAltairV2, altair_body),
        BeaconBlockRef::Bellatrix(m) => {
            block!(
                m,
                Bellatrix,
                BellatrixBlock,
                ev2::BeaconBlockBellatrixV2,
                bellatrix_body
            )
        }
        BeaconBlockRef::Capella(m) => {
            block!(m, Capella, CapellaBlock, ev2::BeaconBlockCapellaV2, capella_body)
        }
        BeaconBlockRef::Deneb(m) => block!(m, Deneb, DenebBlock, ev2::BeaconBlockDeneb, deneb_body),
        BeaconBlockRef::Electra(m) => block!(m, Electra, ElectraBlock, ev2::BeaconBlockElectra, electra_body),
        BeaconBlockRef::Fulu(m) => block!(m, Fulu, FuluBlock, ev2::BeaconBlockFulu, fulu_body),
        BeaconBlockRef::Gloas(m) => block!(m, Gloas, GloasBlock, ev2::BeaconBlockGloas, gloas_body),
        BeaconBlockRef::Pq(m) => block!(m, Pq, PqBlock, ev2::BeaconBlockPq, pq_body),
        other @ BeaconBlockRef::Heze(_) => {
            bail!("unsupported block version: {}", other.fork_name_unchecked())
        }
    })
}

/// A signed block as an `EventBlockV2`, with an all-zero signature written as an empty string.
pub fn event_block_v2<E: EthSpec>(block: &SignedBlock<E>) -> Result<ev2::EventBlockV2> {
    let (version, message) = match block {
        SignedBlock::Lighthouse(b) => message(b.message())?,
        SignedBlock::Heze(b) => heze_message(&b.message),
    };
    let signature = block.signature_bytes();
    Ok(ev2::EventBlockV2 {
        signature: if signature.iter().all(|b| *b == 0) {
            String::new()
        } else {
            hex0x(&signature)
        },
        version: version as i32,
        message: Some(message),
    })
}
