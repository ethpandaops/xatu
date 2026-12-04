use anyhow::{Result, bail};
use ssz::Encode;
use types::{
    AttestationData, AttestationRef, AttesterSlashingRef, ConsolidationRequest, Deposit, DepositRequest,
    Eth1Data, ExecutionRequestsElectra, ExecutionRequestsGloas, IndexedAttestationRef, SignedBeaconBlock,
    SignedBlsToExecutionChange, SignedVoluntaryExit, SyncAggregate, Withdrawal, WithdrawalRequest,
};
use xatu_proto::xatu::eth::{
    v1,
    v2::{self, event_block_v2::Message},
};

use crate::{
    beacon::E,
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
    atts.map(|a| v1::Attestation {
        aggregation_bits: match a {
            AttestationRef::Base(a) => ssz_hex(&a.aggregation_bits),
            AttestationRef::Electra(a) => ssz_hex(&a.aggregation_bits),
            AttestationRef::Gloas(a) => ssz_hex(&a.aggregation_bits),
        },
        data: attestation_data(a.data()),
        signature: ssz_hex(a.signature()),
    })
    .collect()
}

#[expect(
    clippy::unnecessary_wraps,
    reason = "optional proto message fields take an Option"
)]
fn indexed(a: IndexedAttestationRef<'_, E>) -> Option<v1::IndexedAttestation> {
    Some(v1::IndexedAttestation {
        attesting_indices: a.attesting_indices_to_vec(),
        data: attestation_data(a.data()),
        signature: ssz_hex(a.signature()),
    })
}

fn attester_slashings<'a>(
    slashings: impl Iterator<Item = AttesterSlashingRef<'a, E>>,
) -> Vec<v1::AttesterSlashing> {
    slashings
        .map(|s| v1::AttesterSlashing {
            attestation_1: indexed(s.attestation_1()),
            attestation_2: indexed(s.attestation_2()),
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

// The event's proposer slashings are always empty.
macro_rules! block {
    ($b:ident => $x:ident, $version:ident: $variant:ident($hm:ident::$header:ident, $bm:ident::$body:ident) { $($extra:tt)* }) => {{
        let m = &$b.message;
        let $x = &m.body;
        (
            v2::BlockVersion::$version,
            Message::$variant($hm::$header {
                slot: u64v(m.slot.as_u64()),
                proposer_index: u64v(m.proposer_index),
                parent_root: root(&m.parent_root),
                state_root: root(&m.state_root),
                body: Some($bm::$body {
                    randao_reveal: ssz_hex(&$x.randao_reveal),
                    eth1_data: eth1(&$x.eth1_data),
                    graffiti: hex0x(&$x.graffiti.0),
                    proposer_slashings: Vec::new(),
                    attester_slashings: attester_slashings($x.attester_slashings.iter().map(Into::into)),
                    attestations: attestations($x.attestations.iter().map(Into::into)),
                    deposits: deposits(&$x.deposits),
                    voluntary_exits: exits(&$x.voluntary_exits),
                    $($extra)*
                }),
            }),
        )
    }};
}

pub(crate) fn event_block_v2(block: &SignedBeaconBlock<E>) -> Result<v2::EventBlockV2> {
    let commitments = |c: &types::KzgCommitments<E>| c.iter().map(ssz_hex).collect::<Vec<_>>();
    let (version, message) = match block {
        SignedBeaconBlock::Base(b) => {
            block!(b => x, Phase0: Phase0Block(v1::BeaconBlockV2, v1::BeaconBlockBody) {})
        }
        SignedBeaconBlock::Altair(b) => {
            block!(b => x, Altair: AltairBlock(v2::BeaconBlockAltairV2, v2::BeaconBlockBodyAltairV2) {
                sync_aggregate: sync_aggregate(&x.sync_aggregate),
            })
        }
        SignedBeaconBlock::Bellatrix(b) => {
            block!(b => x, Bellatrix: BellatrixBlock(v2::BeaconBlockBellatrixV2, v2::BeaconBlockBodyBellatrixV2) {
                sync_aggregate: sync_aggregate(&x.sync_aggregate),
                execution_payload: payload!(ExecutionPayloadV2, p = &x.execution_payload.execution_payload, {}),
            })
        }
        SignedBeaconBlock::Capella(b) => {
            block!(b => x, Capella: CapellaBlock(v2::BeaconBlockCapellaV2, v2::BeaconBlockBodyCapellaV2) {
                sync_aggregate: sync_aggregate(&x.sync_aggregate),
                execution_payload: payload!(ExecutionPayloadCapellaV2, p = &x.execution_payload.execution_payload, {
                    withdrawals: withdrawals(&p.withdrawals),
                }),
                bls_to_execution_changes: bls_changes(&x.bls_to_execution_changes),
            })
        }
        SignedBeaconBlock::Deneb(b) => {
            block!(b => x, Deneb: DenebBlock(v2::BeaconBlockDeneb, v2::BeaconBlockBodyDeneb) {
                sync_aggregate: sync_aggregate(&x.sync_aggregate),
                execution_payload: payload!(ExecutionPayloadDeneb, p = &x.execution_payload.execution_payload, {
                    withdrawals: withdrawals(&p.withdrawals),
                    blob_gas_used: u64v(p.blob_gas_used),
                    excess_blob_gas: u64v(p.excess_blob_gas),
                }),
                bls_to_execution_changes: bls_changes(&x.bls_to_execution_changes),
                blob_kzg_commitments: commitments(&x.blob_kzg_commitments),
            })
        }
        SignedBeaconBlock::Electra(b) => {
            block!(b => x, Electra: ElectraBlock(v2::BeaconBlockElectra, v2::BeaconBlockBodyElectra) {
                sync_aggregate: sync_aggregate(&x.sync_aggregate),
                execution_payload: payload!(ExecutionPayloadElectra, p = &x.execution_payload.execution_payload, {
                    withdrawals: withdrawals(&p.withdrawals),
                    blob_gas_used: u64v(p.blob_gas_used),
                    excess_blob_gas: u64v(p.excess_blob_gas),
                }),
                bls_to_execution_changes: bls_changes(&x.bls_to_execution_changes),
                blob_kzg_commitments: commitments(&x.blob_kzg_commitments),
                execution_requests: Some(execution_requests(&x.execution_requests)),
            })
        }
        SignedBeaconBlock::Fulu(b) => {
            block!(b => x, Fulu: FuluBlock(v2::BeaconBlockFulu, v2::BeaconBlockBodyFulu) {
                sync_aggregate: sync_aggregate(&x.sync_aggregate),
                execution_payload: payload!(ExecutionPayloadElectra, p = &x.execution_payload.execution_payload, {
                    withdrawals: withdrawals(&p.withdrawals),
                    blob_gas_used: u64v(p.blob_gas_used),
                    excess_blob_gas: u64v(p.excess_blob_gas),
                }),
                bls_to_execution_changes: bls_changes(&x.bls_to_execution_changes),
                blob_kzg_commitments: commitments(&x.blob_kzg_commitments),
                execution_requests: Some(execution_requests(&x.execution_requests)),
            })
        }
        SignedBeaconBlock::Gloas(b) => {
            block!(b => x, Gloas: GloasBlock(v2::BeaconBlockGloas, v2::BeaconBlockBodyGloas) {
                sync_aggregate: sync_aggregate(&x.sync_aggregate),
                bls_to_execution_changes: bls_changes(&x.bls_to_execution_changes),
                signed_execution_payload_bid: Some(gloas::signed_bid(&x.signed_execution_payload_bid)),
                payload_attestations: x.payload_attestations.iter().map(gloas::payload_attestation).collect(),
                parent_execution_requests: Some(gloas_execution_requests(&x.parent_execution_requests)),
            })
        }
        other @ SignedBeaconBlock::Heze(_) => {
            bail!("unsupported block version: {}", other.fork_name_unchecked())
        }
    };
    let signature = if block.signature().as_ssz_bytes().iter().all(|b| *b == 0) {
        String::new()
    } else {
        ssz_hex(block.signature())
    };
    Ok(v2::EventBlockV2 {
        signature,
        version: version as i32,
        message: Some(message),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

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
