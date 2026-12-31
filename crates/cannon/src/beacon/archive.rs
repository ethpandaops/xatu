use std::sync::Arc;

use anyhow::{Context, Result, anyhow};
use eth2::{
    BeaconNodeHttpClient,
    types::{BlockId, SignedBeaconBlockHeader},
};
use types::Slot;
use xatu_ethereum::beacon::error;

use crate::blockarchive::{self};

use super::{BEACON_MODULE, BeaconNode, SharedEnvelope};

impl BeaconNode {
    fn archive_network(&self) -> String {
        if self.archive_network.is_empty() {
            self.network_name().to_string()
        } else {
            self.archive_network.clone()
        }
    }

    fn archive_chain(&self) -> Result<blockarchive::Chain> {
        let meta = self.meta()?;
        Ok(blockarchive::Chain {
            spec: Arc::clone(&meta.spec),
            slots_per_epoch: meta.slots_per_epoch,
            slots_per_era: meta
                .spec_u64("SLOTS_PER_HISTORICAL_ROOT")
                .ok_or_else(|| anyhow!("spec has no SLOTS_PER_HISTORICAL_ROOT"))?,
        })
    }

    pub(super) async fn archive_slot(&self, slot: u64) -> Option<blockarchive::Slot> {
        let archive = self.archive.as_ref()?;
        let slots = match archive
            .slots(&self.archive_network(), || self.archive_chain(), slot)
            .await
        {
            Ok(slots) => slots?,
            Err(e) => {
                tracing::warn!(module = BEACON_MODULE, error = %e, slot, "Block archive fetch failed, falling back to beacon node");
                return None;
            }
        };
        for (s, content) in slots.iter() {
            self.blocks.insert(*s, content.block.clone()).await;
            if content.envelope_known {
                self.envelopes
                    .insert(s.to_string(), content.envelope.clone())
                    .await;
            }
        }
        slots.get(&slot).cloned()
    }

    pub(super) async fn envelope_from_archive(&self, block_id: &str) -> Option<SharedEnvelope> {
        let archive = self.archive.as_ref()?;
        let slot = block_id.parse::<u64>().ok()?;
        match archive
            .has_envelopes(&self.archive_network(), || self.archive_chain(), slot)
            .await
        {
            Ok(true) => {}
            Ok(false) => return None,
            Err(e) => {
                tracing::warn!(module = BEACON_MODULE, error = %e, slot, "Block archive lookup failed, falling back to beacon node");
                return None;
            }
        }
        let content = self.archive_slot(slot).await?;
        content.envelope_known.then_some(content.envelope)
    }
}

pub(super) fn canonical_block(client: BeaconNodeHttpClient) -> blockarchive::CanonicalBlock {
    Box::new(move |slot| {
        let client = client.clone();
        Box::pin(async move {
            let header = client
                .get_beacon_headers_block_id(BlockId::Slot(Slot::new(slot)))
                .await
                .map_err(error)
                .with_context(|| format!("failed to fetch block header at slot {slot}"))?;
            Ok(header.map(|h| blockarchive::BlockId {
                root: h.data.root,
                signature: match h.data.header {
                    SignedBeaconBlockHeader::Base(h) => h.signature.serialize().to_vec(),
                    SignedBeaconBlockHeader::Izar(h) => h.signature.as_bytes().to_vec(),
                },
            }))
        })
    })
}
