//! Daisugi, the daisugi-devnet-0 consensus fork: Electra with an EIP-8288 recursive STARK proof as the
//! execution payload's last field (`recursive_stark_proof: ByteList[8388608]`). Lighthouse has no Daisugi
//! containers, so a Daisugi block is decoded here and handed on as the Electra block it extends. Its root
//! and SSZ sizes still cover the proof.

use bls::Signature;
use eth2::{
    BeaconNodeHttpClient, Error,
    mixin::{RequestAccept, ResponseOptional},
    types::{Accept, BlockId},
};
use std::str::FromStr;

use ssz::{Decode, DecodeError};
use ssz_derive::{Decode, Encode};
use ssz_types::{
    FixedVector, VariableList,
    typenum::{U8388608, Unsigned},
};
use tree_hash::TreeHash;
use types::{
    Address, AttestationElectra, AttesterSlashingElectra, BeaconBlock, BeaconBlockBodyElectra,
    BeaconBlockElectra, BeaconBlockHeader, BlobsList, Deposit, Eth1Data, EthSpec, ExecutionBlockHash,
    ExecutionPayloadElectra, ExecutionRequestsElectra, ForkName, ForkVersionDecode, FullPayloadElectra,
    Graffiti, Hash256, KzgCommitments, KzgProofs, ProposerSlashing, SignedBeaconBlock,
    SignedBeaconBlockElectra, SignedBlsToExecutionChange, SignedVoluntaryExit, Slot, SyncAggregate,
    Transactions, Uint256, Withdrawals,
};

/// The `Eth-Consensus-Version` and event `version` of a Daisugi block.
pub const VERSION: &str = "daisugi";

/// EIP-8288's `MAX_RECURSIVE_PROOF_BYTES`.
pub type MaxRecursiveProofBytes = U8388608;

#[derive(Debug, Clone, Encode, Decode)]
pub struct ExecutionPayloadDaisugi<E: EthSpec> {
    pub parent_hash: ExecutionBlockHash,
    pub fee_recipient: Address,
    pub state_root: Hash256,
    pub receipts_root: Hash256,
    pub logs_bloom: FixedVector<u8, E::BytesPerLogsBloom>,
    pub prev_randao: Hash256,
    pub block_number: u64,
    pub gas_limit: u64,
    pub gas_used: u64,
    pub timestamp: u64,
    pub extra_data: VariableList<u8, E::MaxExtraDataBytes>,
    pub base_fee_per_gas: Uint256,
    pub block_hash: ExecutionBlockHash,
    pub transactions: Transactions<E>,
    pub withdrawals: Withdrawals<E>,
    pub blob_gas_used: u64,
    pub excess_blob_gas: u64,
    pub recursive_stark_proof: VariableList<u8, MaxRecursiveProofBytes>,
}

#[derive(Debug, Clone, Encode, Decode)]
pub struct BeaconBlockBodyDaisugi<E: EthSpec> {
    pub randao_reveal: Signature,
    pub eth1_data: Eth1Data,
    pub graffiti: Graffiti,
    pub proposer_slashings: VariableList<ProposerSlashing, E::MaxProposerSlashings>,
    pub attester_slashings: VariableList<AttesterSlashingElectra<E>, E::MaxAttesterSlashingsElectra>,
    pub attestations: VariableList<AttestationElectra<E>, E::MaxAttestationsElectra>,
    pub deposits: VariableList<Deposit, E::MaxDeposits>,
    pub voluntary_exits: VariableList<SignedVoluntaryExit, E::MaxVoluntaryExits>,
    pub sync_aggregate: SyncAggregate<E>,
    pub execution_payload: ExecutionPayloadDaisugi<E>,
    pub bls_to_execution_changes: VariableList<SignedBlsToExecutionChange, E::MaxBlsToExecutionChanges>,
    pub blob_kzg_commitments: KzgCommitments<E>,
    pub execution_requests: ExecutionRequestsElectra<E>,
}

#[derive(Debug, Clone, Encode, Decode)]
pub struct BeaconBlockDaisugi<E: EthSpec> {
    pub slot: Slot,
    pub proposer_index: u64,
    pub parent_root: Hash256,
    pub state_root: Hash256,
    pub body: BeaconBlockBodyDaisugi<E>,
}

#[derive(Debug, Clone, Encode, Decode)]
pub struct SignedBeaconBlockDaisugi<E: EthSpec> {
    pub message: BeaconBlockDaisugi<E>,
    pub signature: Signature,
}

/// The unblinded `produceBlockV3` SSZ response body of a Daisugi proposal.
#[derive(Debug, Clone, Decode)]
pub struct BlockContentsDaisugi<E: EthSpec> {
    pub block: BeaconBlockDaisugi<E>,
    pub kzg_proofs: KzgProofs<E>,
    pub blobs: BlobsList<E>,
}

impl<E: EthSpec> ExecutionPayloadDaisugi<E> {
    fn tree_hash_root(&self) -> Hash256 {
        container_root(&[
            self.parent_hash.tree_hash_root(),
            self.fee_recipient.tree_hash_root(),
            self.state_root.tree_hash_root(),
            self.receipts_root.tree_hash_root(),
            self.logs_bloom.tree_hash_root(),
            self.prev_randao.tree_hash_root(),
            self.block_number.tree_hash_root(),
            self.gas_limit.tree_hash_root(),
            self.gas_used.tree_hash_root(),
            self.timestamp.tree_hash_root(),
            self.extra_data.tree_hash_root(),
            self.base_fee_per_gas.tree_hash_root(),
            self.block_hash.tree_hash_root(),
            transactions_root::<E>(&self.transactions),
            self.withdrawals.tree_hash_root(),
            self.blob_gas_used.tree_hash_root(),
            self.excess_blob_gas.tree_hash_root(),
            byte_list_root(&self.recursive_stark_proof, MaxRecursiveProofBytes::to_usize()),
        ])
    }

    fn into_electra(self) -> ExecutionPayloadElectra<E> {
        ExecutionPayloadElectra {
            parent_hash: self.parent_hash,
            fee_recipient: self.fee_recipient,
            state_root: self.state_root,
            receipts_root: self.receipts_root,
            logs_bloom: self.logs_bloom,
            prev_randao: self.prev_randao,
            block_number: self.block_number,
            gas_limit: self.gas_limit,
            gas_used: self.gas_used,
            timestamp: self.timestamp,
            extra_data: self.extra_data,
            base_fee_per_gas: self.base_fee_per_gas,
            block_hash: self.block_hash,
            transactions: self.transactions,
            withdrawals: self.withdrawals,
            blob_gas_used: self.blob_gas_used,
            excess_blob_gas: self.excess_blob_gas,
        }
    }
}

impl<E: EthSpec> BeaconBlockBodyDaisugi<E> {
    fn tree_hash_root(&self) -> Hash256 {
        container_root(&[
            self.randao_reveal.tree_hash_root(),
            self.eth1_data.tree_hash_root(),
            self.graffiti.tree_hash_root(),
            self.proposer_slashings.tree_hash_root(),
            self.attester_slashings.tree_hash_root(),
            self.attestations.tree_hash_root(),
            self.deposits.tree_hash_root(),
            self.voluntary_exits.tree_hash_root(),
            self.sync_aggregate.tree_hash_root(),
            self.execution_payload.tree_hash_root(),
            self.bls_to_execution_changes.tree_hash_root(),
            self.blob_kzg_commitments.tree_hash_root(),
            self.execution_requests.tree_hash_root(),
        ])
    }

    fn into_electra(self) -> BeaconBlockBodyElectra<E> {
        BeaconBlockBodyElectra {
            randao_reveal: self.randao_reveal,
            eth1_data: self.eth1_data,
            graffiti: self.graffiti,
            proposer_slashings: self.proposer_slashings,
            attester_slashings: self.attester_slashings,
            attestations: self.attestations,
            deposits: self.deposits,
            voluntary_exits: self.voluntary_exits,
            sync_aggregate: self.sync_aggregate,
            execution_payload: FullPayloadElectra {
                execution_payload: self.execution_payload.into_electra(),
            },
            bls_to_execution_changes: self.bls_to_execution_changes,
            blob_kzg_commitments: self.blob_kzg_commitments,
            execution_requests: self.execution_requests,
        }
    }
}

impl<E: EthSpec> BeaconBlockDaisugi<E> {
    /// The block's `hash_tree_root`, which commits to the recursive STARK proof.
    pub fn canonical_root(&self) -> Hash256 {
        BeaconBlockHeader {
            slot: self.slot,
            proposer_index: self.proposer_index,
            parent_root: self.parent_root,
            state_root: self.state_root,
            body_root: self.body.tree_hash_root(),
        }
        .tree_hash_root()
    }

    /// The Electra block this block extends: the same block without the recursive STARK proof.
    pub fn into_electra(self) -> BeaconBlock<E> {
        BeaconBlock::Electra(self.into_electra_message())
    }

    fn into_electra_message(self) -> BeaconBlockElectra<E> {
        BeaconBlockElectra {
            slot: self.slot,
            proposer_index: self.proposer_index,
            parent_root: self.parent_root,
            state_root: self.state_root,
            body: self.body.into_electra(),
        }
    }
}

impl<E: EthSpec> SignedBeaconBlockDaisugi<E> {
    /// The Electra block this block extends: the same block without the recursive STARK proof.
    pub fn into_electra(self) -> SignedBeaconBlock<E> {
        SignedBeaconBlock::Electra(SignedBeaconBlockElectra {
            message: self.message.into_electra_message(),
            signature: self.signature,
        })
    }
}

/// A block fetched by [`get_block_ssz`]: a Daisugi block, or a block of a fork Lighthouse knows.
pub enum FetchedBlock<E: EthSpec> {
    Daisugi(Box<SignedBeaconBlockDaisugi<E>>),
    Other(Box<SignedBeaconBlock<E>>),
}

/// `GET /eth/v2/beacon/blocks/{block_id}` as SSZ, decoded for the fork its `Eth-Consensus-Version` names.
///
/// Returns `Ok(None)` on a 404 error.
pub async fn get_block_ssz<E: EthSpec>(
    client: &BeaconNodeHttpClient,
    block_id: BlockId,
) -> Result<Option<FetchedBlock<E>>, Error> {
    let path = client.get_beacon_blocks_path(block_id)?;
    let Some(response) = client
        .get_response(path, |b| b.accept(Accept::Ssz))
        .await
        .optional()?
    else {
        return Ok(None);
    };
    let version = response
        .headers()
        .get("Eth-Consensus-Version")
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default()
        .to_ascii_lowercase();
    let bytes = response.bytes().await?;
    let block = if version == VERSION {
        FetchedBlock::Daisugi(Box::new(
            SignedBeaconBlockDaisugi::from_ssz_bytes(&bytes).map_err(Error::InvalidSsz)?,
        ))
    } else {
        let fork = ForkName::from_str(&version).map_err(|_| {
            Error::InvalidSsz(DecodeError::BytesInvalid(format!(
                "unknown block version {version:?}"
            )))
        })?;
        FetchedBlock::Other(Box::new(
            SignedBeaconBlock::from_ssz_bytes_by_fork(&bytes, fork).map_err(Error::InvalidSsz)?,
        ))
    };
    Ok(Some(block))
}

fn container_root(fields: &[Hash256]) -> Hash256 {
    let leaves: Vec<u8> = fields.iter().flat_map(|f| f.0).collect();
    tree_hash::merkle_root(&leaves, fields.len())
}

fn byte_list_root(bytes: &[u8], max_len: usize) -> Hash256 {
    tree_hash::mix_in_length(&tree_hash::merkle_root(bytes, max_len.div_ceil(32)), bytes.len())
}

// `ssz_types` hashes byte lists one byte at a time, so each transaction is hashed from its bytes.
fn transactions_root<E: EthSpec>(transactions: &Transactions<E>) -> Hash256 {
    let roots: Vec<u8> = transactions
        .iter()
        .flat_map(|tx| byte_list_root(tx, E::max_bytes_per_transaction()).0)
        .collect();
    tree_hash::mix_in_length(
        &tree_hash::merkle_root(&roots, E::max_transactions_per_payload()),
        transactions.len(),
    )
}

#[cfg(test)]
mod tests {
    use types::{ExecPayload, MainnetEthSpec};

    use ssz::Encode;

    use super::*;

    const SLOT_320: &[u8] = include_bytes!("../testdata/daisugi-devnet-0-320.ssz");

    #[test]
    fn decodes_a_daisugi_block_as_the_network_does() {
        let block = SignedBeaconBlockDaisugi::<MainnetEthSpec>::from_ssz_bytes(SLOT_320).unwrap();
        assert_eq!(
            format!("{:?}", block.message.canonical_root()),
            "0x390bec32bb94042de263be2c8b972058f8a4d6d89bd0760dc675c7f584917da4"
        );
        assert_eq!(block.as_ssz_bytes(), SLOT_320);

        let block_hash = block.message.body.execution_payload.block_hash;
        let electra = block.into_electra();
        assert_eq!(electra.fork_name_unchecked(), ForkName::Electra);
        assert_eq!(electra.slot(), Slot::new(320));
        assert_eq!(
            electra.message().body().execution_payload().unwrap().block_hash(),
            block_hash
        );
    }
}
