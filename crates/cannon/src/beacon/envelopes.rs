use std::{str::FromStr, sync::Arc};

use anyhow::{Context, Result, anyhow, bail};
use eth2::{
    mixin::RequestAccept,
    types::{Accept, BlockId, GenericResponse},
};
use types::{ForkName, Hash256, SignedExecutionPayloadEnvelope};
use xatu_ethereum::{
    beacon::{self as eth_beacon, error, is_status},
    beacon_block::{SignedBlock, SignedEnvelope},
    heze,
};

use super::{BEACON_MODULE, BeaconNode, E, SharedEnvelope};

impl BeaconNode {
    // A Gloas payload is canonical only when the next canonical block's bid builds on it. The beacon API
    // still serves an orphaned payload's envelope, and 404s a withheld payload's envelope forever.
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
        let url = eth_beacon::endpoint(
            &self.client,
            &["eth", "v1", "beacon", "execution_payload_envelopes", block_id],
        )
        .ok_or_else(|| anyhow!("invalid beacon node url"))?;
        let response = match self.client.get_response(url, |b| b.accept(Accept::Ssz)).await {
            Ok(r) => r,
            Err(e) if is_status(&e, &[404]) => {
                return match self.payload_applied(block_id).await {
                    Ok(false) => {
                        tracing::info!(
                            module = BEACON_MODULE,
                            block_id,
                            "Execution payload envelope permanently absent: builder withheld the payload"
                        );
                        Ok(None)
                    }
                    Ok(true) => Err(error(e)),
                    Err(w) => Err(anyhow!(
                        "envelope absent and reveal status undetermined ({w:#}): {e}"
                    )),
                };
            }
            Err(e) => return Err(error(e)),
        };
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
        let applied = self
            .payload_applied(block_id)
            .await
            .context("execution payload envelope served but whether the chain applied it is undetermined")?;
        if !applied {
            tracing::info!(
                module = BEACON_MODULE,
                block_id,
                "Execution payload envelope orphaned: the next canonical block builds on its parent"
            );
            return Ok(None);
        }
        Ok(Some(Arc::new(envelope)))
    }

    async fn payload_applied(&self, block_id: &str) -> Result<bool> {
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
                return Ok(true);
            }
            if next_bid.parent_block_hash == bid.parent_block_hash {
                return Ok(false);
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
