use std::sync::Arc;

use anyhow::{Context, Result, anyhow, bail};
use eth2::{
    BeaconNodeHttpClient,
    mixin::{RequestAccept, ResponseOptional},
    types::{Accept, BlockId},
};
use types::{ChainSpec, EthSpec, Hash256, SignedBeaconBlock, SignedBlindedBeaconBlock, Slot, Transactions};
use xatu_ethereum::{beacon::error, beacon_block::SignedBlock};

use super::{BeaconNode, Block, E, SharedBlock};

const MAX_SLOT_GAPS: usize = 32;

#[derive(Clone, Copy)]
pub(super) struct SlotGap {
    after: u64,
    next: u64,
}

impl BeaconNode {
    pub(crate) async fn lazy_load_block(&self, slot: u64) {
        if self.blocks.contains_key(&slot) {
            return;
        }
        let _ = self.preload_tx.send(slot).await;
    }

    pub(crate) async fn get_block(&self, slot: u64, preload: bool) -> Result<SharedBlock> {
        let labels = [self.network_name(), self.name.as_str()];
        self.metrics.fetched.with_label_values(&labels).inc();
        if let Some(b) = self.blocks.get(&slot).await {
            if preload {
                self.metrics.hit.with_label_values(&labels).inc();
            }
            return Ok(b);
        }
        if preload {
            self.metrics.miss.with_label_values(&labels).inc();
        }
        let res = self
            .blocks
            .try_get_with(slot, async {
                if let Some(content) = self.archive_slot(slot).await {
                    return Ok(content.block);
                }
                let _permit = self.fetch_sem.acquire().await?;
                let block = self.fetch_block(slot).await?;
                if block.is_none() {
                    self.confirm_missed_slot(slot).await?;
                }
                Ok::<_, anyhow::Error>(block)
            })
            .await;
        match res {
            Ok(b) => Ok(b),
            Err(e) => {
                if preload {
                    self.metrics.errors.with_label_values(&labels).inc();
                }
                Err(anyhow!("{e:#}"))
            }
        }
    }

    async fn fetch_block(&self, slot: u64) -> Result<SharedBlock> {
        let spec = Arc::clone(&self.meta()?.spec);
        let block = get_block_ssz(&self.client, BlockId::Slot(Slot::new(slot)), &spec)
            .await
            .map_err(|e| match e.status().map(|s| s.as_u16()) {
                Some(503) => anyhow!("beacon node is syncing"),
                _ => error(e),
            })?;
        Ok(block.map(|block| Arc::new(Block::new(block))))
    }

    async fn confirm_missed_slot(&self, slot: u64) -> Result<()> {
        let (_, next, parent_slot) = self.next_canonical_block(slot).await?;
        if parent_slot >= slot {
            bail!(
                "beacon node has no block at slot {slot}, but the block at slot {next} builds on a block at slot {parent_slot}"
            );
        }
        Ok(())
    }

    pub(super) async fn next_canonical_block(&self, slot: u64) -> Result<(Arc<Block>, u64, u64)> {
        if let Some(gap) = self.known_slot_gap(slot)
            && let Some(block) = self.fetch_slot_block(gap.next).await?
        {
            return Ok((block, gap.next, gap.after));
        }
        let lookahead = 2 * self.meta()?.slots_per_epoch;
        for next in slot + 1..=slot + lookahead {
            let Some(block) = self
                .fetch_slot_block(next)
                .await
                .with_context(|| format!("failed to get block at slot {next} after slot {slot}"))?
            else {
                continue;
            };
            let Some(parent) = self
                .block_header(BlockId::Root(block.block.parent_root()))
                .await?
            else {
                bail!(
                    "beacon node has no block at slot {slot} nor the parent of the block at slot {next}: its block history does not reach slot {slot}"
                );
            };
            return Ok((block, next, parent.slot.as_u64()));
        }
        let head = self
            .block_header(BlockId::Head)
            .await?
            .ok_or_else(|| anyhow!("beacon node has no head block"))?
            .slot
            .as_u64();
        let mut probe = slot + 2 * lookahead;
        while probe <= head + lookahead {
            let at = probe.min(head);
            probe += lookahead;
            let Some(block) = self
                .fetch_slot_block(at)
                .await
                .with_context(|| format!("failed to get block at slot {at} after slot {slot}"))?
            else {
                continue;
            };
            let mut child = block.block.slot().as_u64();
            let mut parent_root = block.block.parent_root();
            loop {
                let Some(parent) = self.block_header(BlockId::Root(parent_root)).await? else {
                    bail!(
                        "beacon node has no block at slot {slot} nor the parent of the block at slot {child}: its block history does not reach slot {slot}"
                    );
                };
                let parent_slot = parent.slot.as_u64();
                if parent_slot <= slot {
                    self.record_slot_gap(SlotGap {
                        after: parent_slot,
                        next: child,
                    });
                    let first = self.fetch_slot_block(child).await?.ok_or_else(|| {
                        anyhow!("beacon node has no block at slot {child}, the child of the block at slot {parent_slot}")
                    })?;
                    return Ok((first, child, parent_slot));
                }
                child = parent_slot;
                parent_root = parent.parent_root;
            }
        }
        bail!("beacon node has no block after slot {slot} up to its head at slot {head}")
    }

    fn known_slot_gap(&self, slot: u64) -> Option<SlotGap> {
        let gaps = self.slot_gaps.lock().ok()?;
        gaps.iter().find(|g| g.after <= slot && slot < g.next).copied()
    }

    fn record_slot_gap(&self, gap: SlotGap) {
        if let Ok(mut gaps) = self.slot_gaps.lock() {
            gaps.push_back(gap);
            if gaps.len() > MAX_SLOT_GAPS {
                gaps.pop_front();
            }
        }
    }

    async fn fetch_slot_block(&self, slot: u64) -> Result<SharedBlock> {
        if let Some(block) = self.blocks.get(&slot).await {
            return Ok(block);
        }
        if let Some(content) = self.archive_slot(slot).await {
            return Ok(content.block);
        }
        let block = self.fetch_block(slot).await?;
        if block.is_some() {
            self.blocks.insert(slot, block.clone()).await;
        }
        Ok(block)
    }

    async fn block_header(&self, id: BlockId) -> Result<Option<types::BeaconBlockHeader>> {
        Ok(self
            .client
            .get_beacon_headers_block_id(id)
            .await
            .map_err(error)
            .with_context(|| format!("failed to fetch block header {id}"))?
            .map(|h| h.data.header.message().clone()))
    }
}

/// `GET beacon/blocks/{block_id}` as SSZ, returning `None` on a 404. Lighthouse's
/// [`BeaconNodeHttpClient::get_beacon_blocks_ssz`] decodes Heze blocks as an earlier draft of the
/// fork, so they decode through [`SignedBlock`] instead.
pub(crate) async fn get_block_ssz(
    client: &BeaconNodeHttpClient,
    block_id: BlockId,
    spec: &ChainSpec,
) -> Result<Option<SignedBlock<E>>, eth2::Error> {
    let path = client.get_beacon_blocks_path(block_id)?;
    let Some(response) = client
        .get_response(path, |b| b.accept(Accept::Ssz))
        .await
        .optional()?
    else {
        return Ok(None);
    };
    let bytes = response.bytes().await?;
    SignedBlock::from_ssz_bytes(&bytes, spec)
        .map(Some)
        .map_err(eth2::Error::InvalidSsz)
}

// `ssz_types` hashes byte lists one byte at a time, so the transactions root is computed from whole
// transactions and spliced into the blinded block, whose root equals the full block's.
pub(crate) fn block_root(block: &mut SignedBeaconBlock<E>) -> Hash256 {
    let Some(transactions) = transactions_mut(block).map(std::mem::take) else {
        return block.canonical_root();
    };
    let mut blinded = block.clone_as_blinded();
    if let Some(root) = transactions_root_mut(&mut blinded) {
        *root = transactions_root(&transactions);
    }
    if let Some(slot) = transactions_mut(block) {
        *slot = transactions;
    }
    blinded.canonical_root()
}

pub(super) fn transactions_mut(block: &mut SignedBeaconBlock<E>) -> Option<&mut Transactions<E>> {
    Some(match block {
        SignedBeaconBlock::Bellatrix(b) => {
            &mut b.message.body.execution_payload.execution_payload.transactions
        }
        SignedBeaconBlock::Capella(b) => &mut b.message.body.execution_payload.execution_payload.transactions,
        SignedBeaconBlock::Deneb(b) => &mut b.message.body.execution_payload.execution_payload.transactions,
        SignedBeaconBlock::Electra(b) => &mut b.message.body.execution_payload.execution_payload.transactions,
        SignedBeaconBlock::Fulu(b) => &mut b.message.body.execution_payload.execution_payload.transactions,
        _ => return None,
    })
}

fn transactions_root_mut(block: &mut SignedBlindedBeaconBlock<E>) -> Option<&mut Hash256> {
    Some(match block {
        SignedBlindedBeaconBlock::Bellatrix(b) => {
            &mut b
                .message
                .body
                .execution_payload
                .execution_payload_header
                .transactions_root
        }
        SignedBlindedBeaconBlock::Capella(b) => {
            &mut b
                .message
                .body
                .execution_payload
                .execution_payload_header
                .transactions_root
        }
        SignedBlindedBeaconBlock::Deneb(b) => {
            &mut b
                .message
                .body
                .execution_payload
                .execution_payload_header
                .transactions_root
        }
        SignedBlindedBeaconBlock::Electra(b) => {
            &mut b
                .message
                .body
                .execution_payload
                .execution_payload_header
                .transactions_root
        }
        SignedBlindedBeaconBlock::Fulu(b) => {
            &mut b
                .message
                .body
                .execution_payload
                .execution_payload_header
                .transactions_root
        }
        _ => return None,
    })
}

fn transactions_root(transactions: &Transactions<E>) -> Hash256 {
    let leaves = E::max_bytes_per_transaction().div_ceil(32);
    let roots: Vec<u8> = transactions
        .iter()
        .flat_map(|tx| tree_hash::mix_in_length(&tree_hash::merkle_root(tx, leaves), tx.len()).0)
        .collect();
    tree_hash::mix_in_length(
        &tree_hash::merkle_root(&roots, E::max_transactions_per_payload()),
        transactions.len(),
    )
}
