use std::{str::FromStr, sync::Arc};

use anyhow::{Context, Result, anyhow, bail};
use eth2::{
    mixin::RequestAccept,
    types::{Accept, BlockId, GenericResponse},
};
use ssz::Decode;
use types::{ForkName, Hash256, SignedBeaconBlock, SignedExecutionPayloadEnvelope};
use xatu_ethereum::{
    beacon::{self as eth_beacon, error, is_status},
    beacon_block::{SignedBlock, SignedEnvelope},
    heze,
};

use super::{BEACON_MODULE, BeaconNode, E, SharedBlock, SharedEnvelope};

impl BeaconNode {
    // A Gloas payload is canonical only when the next canonical block's bid builds on it.
    pub(crate) async fn execution_payload_envelope(&self, block_id: &str) -> Result<SharedEnvelope> {
        if let Some(e) = self.envelopes.get(block_id).await {
            return Ok(e);
        }
        self.envelopes
            .try_get_with(block_id.to_string(), async {
                if let Some(envelope) = self.envelope_from_archive(block_id).await {
                    return Ok(envelope);
                }
                self.fetch_envelope(block_id).await
            })
            .await
            .map_err(|e| anyhow!("{e:#}"))
    }

    async fn fetch_envelope(&self, block_id: &str) -> Result<SharedEnvelope> {
        let Some(block) = self.applied_block(block_id).await.context(
            "execution payload envelope requested but whether the chain applied it is undetermined",
        )?
        else {
            tracing::info!(
                module = BEACON_MODULE,
                block_id,
                "Execution payload not applied: the builder withheld it or the next canonical block builds on its parent"
            );
            return Ok(None);
        };
        let url = eth_beacon::endpoint(
            &self.client,
            &["eth", "v1", "beacon", "execution_payload_envelopes", block_id],
        )
        .ok_or_else(|| anyhow!("invalid beacon node url"))?;
        let response = self
            .client
            .get_response(url, |b| b.accept(Accept::Ssz))
            .await
            .map_err(error)?;
        let version = eth_beacon::consensus_version(&response);
        let fork = match version.as_str() {
            "gloas" => ForkName::Gloas,
            "heze" => ForkName::Heze,
            _ => bail!("execution payload envelope not available for block version {version}"),
        };
        let ssz = eth_beacon::is_ssz(&response);
        let bytes = response.bytes().await?;
        let envelope = if ssz {
            SignedEnvelope::from_ssz_bytes_by_fork(&bytes, fork)
                .map_err(|e| anyhow!("failed to decode {version} signed execution payload envelope: {e:?}"))?
        } else if fork == ForkName::Heze {
            serde_json::from_slice::<GenericResponse<heze::SignedExecutionPayloadEnvelope<E>>>(&bytes)
                .map(|r| SignedEnvelope::Heze(r.data))
                .map_err(|e| anyhow!("failed to decode {version} signed execution payload envelope: {e}"))?
        } else {
            serde_json::from_slice::<GenericResponse<SignedExecutionPayloadEnvelope<E>>>(&bytes)
                .map(|r| SignedEnvelope::Gloas(r.data))
                .map_err(|e| anyhow!("failed to decode {version} signed execution payload envelope: {e}"))?
        };
        if envelope.message.beacon_block_root != block.root {
            bail!(
                "envelope commits to block {:?}, not {:?}",
                envelope.message.beacon_block_root,
                block.root
            );
        }
        let bid = gloas_bid(&block.block)?;
        if envelope.message.payload.block_hash != bid.block_hash {
            bail!(
                "envelope payload hash {:?} does not match bid block hash {:?}",
                envelope.message.payload.block_hash.into_root(),
                bid.block_hash.into_root()
            );
        }
        Ok(Some(Arc::new(envelope)))
    }

    // Decided from the next canonical block's bid alone, because clients answer an envelope request for an
    // orphaned payload differently: Lighthouse, Teku and Lodestar 404, Prysm and Grandine 500, Nimbus serves it.
    async fn applied_block(&self, block_id: &str) -> Result<SharedBlock> {
        let slot = if let Ok(slot) = block_id.parse::<u64>() {
            slot
        } else {
            let root =
                Hash256::from_str(block_id).map_err(|e| anyhow!("invalid block id {block_id}: {e}"))?;
            self.client
                .get_beacon_headers_block_id(BlockId::Root(root))
                .await
                .map_err(error)
                .with_context(|| format!("failed to get block {block_id}"))?
                .ok_or_else(|| anyhow!("no canonical block for id {block_id}"))?
                .data
                .header
                .message
                .slot
                .as_u64()
        };
        let block = self
            .get_block(slot, false)
            .await
            .with_context(|| format!("failed to get block {block_id}"))?
            .ok_or_else(|| anyhow!("no canonical block for id {block_id}"))?;
        let bid = gloas_bid(&block.block)?;
        let lookahead = 2 * self.meta()?.slots_per_epoch;
        for next in slot + 1..=slot + lookahead {
            let Some(next_block) = self
                .get_block(next, false)
                .await
                .with_context(|| format!("failed to get block at slot {next}"))?
            else {
                continue;
            };
            let next_bid = gloas_bid(&next_block.block)?;
            if next_bid.parent_block_hash == bid.block_hash {
                return Ok(Some(block));
            }
            if next_bid.parent_block_hash == bid.parent_block_hash {
                return Ok(None);
            }
            bail!(
                "next bid parent block hash {:?} matches neither promised block hash {:?} nor parent {:?}",
                next_bid.parent_block_hash.into_root(),
                bid.block_hash.into_root(),
                bid.parent_block_hash.into_root()
            );
        }
        bail!("no canonical block within {lookahead} slots after slot {slot}")
    }
}

pub(crate) fn gloas_bid(block: &SignedBlock<E>) -> Result<&types::ExecutionPayloadBidGloas<E>> {
    match block.signed_execution_payload_bid() {
        Some(b) => Ok(&b.message),
        None if !block.fork_name_unchecked().gloas_enabled() => {
            bail!("block version {} predates gloas", block.fork_name_unchecked())
        }
        None => bail!("gloas block is missing its execution payload bid"),
    }
}
