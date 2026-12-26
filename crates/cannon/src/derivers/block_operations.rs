use anyhow::{Result, anyhow};
use types::{IndexedAttestationRef, SignedBeaconBlock};
use xatu_ethereum::beacon_block::SignedBlock;
use xatu_proto::xatu::{
    DecoratedEvent,
    client_meta::{self as cm, AdditionalData as AD},
    decorated_event::Data as D,
    eth::{v1, v2},
    event::Name,
};

use crate::{
    beacon::{Block, E},
    convert::{address, root, ssz_hex},
    events::Ctx,
    util::{hex0x, u64v},
};

pub(super) fn attester_slashing_events(ctx: &Ctx, block: &Block) -> Vec<DecoratedEvent> {
    let id = || ctx.block_identifier(block);
    attester_slashings(&block.block)
        .into_iter()
        .map(|s| {
            ctx.event(
                Name::BeaconApiEthV2BeaconBlockAttesterSlashing,
                D::EthV2BeaconBlockAttesterSlashing(s),
                AD::EthV2BeaconBlockAttesterSlashing(cm::AdditionalEthV2BeaconBlockAttesterSlashingData {
                    block: Some(id()),
                }),
            )
        })
        .collect()
}

pub(super) fn proposer_slashing_events(ctx: &Ctx, block: &Block) -> Vec<DecoratedEvent> {
    let id = || ctx.block_identifier(block);
    proposer_slashings(&block.block)
        .into_iter()
        .map(|s| {
            ctx.event(
                Name::BeaconApiEthV2BeaconBlockProposerSlashing,
                D::EthV2BeaconBlockProposerSlashing(s),
                AD::EthV2BeaconBlockProposerSlashing(cm::AdditionalEthV2BeaconBlockProposerSlashingData {
                    block: Some(id()),
                }),
            )
        })
        .collect()
}

pub(super) fn voluntary_exit_events(ctx: &Ctx, block: &Block) -> Vec<DecoratedEvent> {
    let id = || ctx.block_identifier(block);
    voluntary_exits(&block.block)
        .into_iter()
        .map(|e| {
            ctx.event(
                Name::BeaconApiEthV2BeaconBlockVoluntaryExit,
                D::EthV2BeaconBlockVoluntaryExit(e),
                AD::EthV2BeaconBlockVoluntaryExit(cm::AdditionalEthV2BeaconBlockVoluntaryExitData {
                    block: Some(id()),
                }),
            )
        })
        .collect()
}

pub(super) fn deposit_events(ctx: &Ctx, block: &Block) -> Vec<DecoratedEvent> {
    let id = || ctx.block_identifier(block);
    deposits(&block.block)
        .into_iter()
        .map(|d| {
            ctx.event(
                Name::BeaconApiEthV2BeaconBlockDeposit,
                D::EthV2BeaconBlockDeposit(d),
                AD::EthV2BeaconBlockDeposit(cm::AdditionalEthV2BeaconBlockDepositData { block: Some(id()) }),
            )
        })
        .collect()
}

pub(super) fn bls_to_execution_change_events(ctx: &Ctx, block: &Block) -> Result<Vec<DecoratedEvent>> {
    let id = || ctx.block_identifier(block);
    Ok(bls_changes(&block.block)?
        .into_iter()
        .map(|c| {
            ctx.event(
                Name::BeaconApiEthV2BeaconBlockBlsToExecutionChange,
                D::EthV2BeaconBlockBlsToExecutionChange(c),
                AD::EthV2BeaconBlockBlsToExecutionChange(
                    cm::AdditionalEthV2BeaconBlockBlsToExecutionChangeData { block: Some(id()) },
                ),
            )
        })
        .collect())
}

fn attester_slashings(b: &SignedBlock<E>) -> Vec<v1::AttesterSlashingV2> {
    #[expect(
        clippy::unnecessary_wraps,
        reason = "optional proto message fields take an Option"
    )]
    fn conv(a: IndexedAttestationRef<'_, E>) -> Option<v1::IndexedAttestationV2> {
        let data = a.data();
        Some(v1::IndexedAttestationV2 {
            attesting_indices: a.attesting_indices_iter().copied().filter_map(u64v).collect(),
            data: Some(v1::AttestationDataV2 {
                slot: u64v(data.slot.as_u64()),
                index: u64v(data.index),
                beacon_block_root: root(&data.beacon_block_root),
                source: Some(v1::CheckpointV2 {
                    epoch: u64v(data.source.epoch.as_u64()),
                    root: root(&data.source.root),
                }),
                target: Some(v1::CheckpointV2 {
                    epoch: u64v(data.target.epoch.as_u64()),
                    root: root(&data.target.root),
                }),
                original_data_index: None,
            }),
            signature: a.signature().map_or_else(|_| String::new(), ssz_hex),
        })
    }
    b.attester_slashings()
        .into_iter()
        .map(|s| v1::AttesterSlashingV2 {
            attestation_1: conv(s.attestation_1()),
            attestation_2: conv(s.attestation_2()),
        })
        .collect()
}

const ZERO_BLS_SIGNATURE: [u8; 96] = [0; 96];

fn proposer_slashings(b: &SignedBlock<E>) -> Vec<v1::ProposerSlashingV2> {
    let header = |h: &types::BeaconBlockHeader, signature: String| {
        Some(v1::SignedBeaconBlockHeaderV2 {
            message: Some(v1::BeaconBlockHeaderV2 {
                slot: u64v(h.slot.as_u64()),
                proposer_index: u64v(h.proposer_index),
                parent_root: root(&h.parent_root),
                state_root: root(&h.state_root),
                body_root: root(&h.body_root),
            }),
            signature,
        })
    };
    if let SignedBlock::Lighthouse(SignedBeaconBlock::Izar(b)) = b {
        return b
            .message
            .body
            .proposer_slashings
            .iter()
            .map(|s| v1::ProposerSlashingV2 {
                signed_header_1: header(&s.signed_header_1.message, hex0x(&ZERO_BLS_SIGNATURE)),
                signed_header_2: header(&s.signed_header_2.message, hex0x(&ZERO_BLS_SIGNATURE)),
            })
            .collect();
    }
    b.proposer_slashings()
        .iter()
        .map(|s| v1::ProposerSlashingV2 {
            signed_header_1: header(&s.signed_header_1.message, ssz_hex(&s.signed_header_1.signature)),
            signed_header_2: header(&s.signed_header_2.message, ssz_hex(&s.signed_header_2.signature)),
        })
        .collect()
}

fn voluntary_exits(b: &SignedBlock<E>) -> Vec<v1::SignedVoluntaryExitV2> {
    b.voluntary_exits()
        .iter()
        .map(|e| v1::SignedVoluntaryExitV2 {
            message: Some(v1::VoluntaryExitV2 {
                epoch: u64v(e.message.epoch.as_u64()),
                validator_index: u64v(e.message.validator_index),
            }),
            signature: ssz_hex(&e.signature),
        })
        .collect()
}

fn deposits(b: &SignedBlock<E>) -> Vec<v1::DepositV2> {
    b.deposits()
        .iter()
        .map(|d| v1::DepositV2 {
            proof: d.proof.iter().map(root).collect(),
            data: Some(v1::deposit_v2::Data {
                pubkey: ssz_hex(&d.data.pubkey),
                withdrawal_credentials: root(&d.data.withdrawal_credentials),
                amount: u64v(d.data.amount),
                signature: ssz_hex(&d.data.signature),
            }),
        })
        .collect()
}

fn bls_changes(b: &SignedBlock<E>) -> Result<Vec<v2::SignedBlsToExecutionChangeV2>> {
    let changes = b.bls_to_execution_changes().ok_or_else(|| {
        anyhow!(
            "failed to obtain BLS to execution changes: unsupported block version {}",
            b.fork_name_unchecked()
        )
    })?;
    Ok(changes
        .iter()
        .map(|c| v2::SignedBlsToExecutionChangeV2 {
            message: Some(v2::BlsToExecutionChangeV2 {
                validator_index: u64v(c.message.validator_index),
                from_bls_pubkey: ssz_hex(&c.message.from_bls_pubkey),
                to_execution_address: address(&c.message.to_execution_address),
            }),
            signature: ssz_hex(&c.signature),
        })
        .collect())
}
