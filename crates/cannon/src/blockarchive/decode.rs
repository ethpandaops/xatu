use std::{collections::HashMap, sync::Arc, thread};

use anyhow::{Result, anyhow, bail};
use types::{
    ChainSpec, ExecutionBlockHash, ForkName, SignedBeaconBlock, SignedExecutionPayloadEnvelopeGloas,
};

use super::e2store::decompress;
use crate::beacon::{Block, E, block_root, decode_envelope};

fn decode_parallel<T: Send>(
    raw: &HashMap<u64, Vec<u8>>,
    decode: impl Fn(u64, &[u8]) -> Result<T> + Sync,
) -> Result<HashMap<u64, T>> {
    let entries: Vec<(u64, &Vec<u8>)> = raw.iter().map(|(slot, data)| (*slot, data)).collect();
    let workers = thread::available_parallelism().map_or(1, std::num::NonZero::get);
    let chunk = entries.len().div_ceil(workers).max(1);
    thread::scope(|scope| {
        let handles: Vec<_> = entries
            .chunks(chunk)
            .map(|part| {
                let decode = &decode;
                scope.spawn(move || {
                    part.iter()
                        .map(|(slot, data)| {
                            decode(*slot, data)
                                .map(|v| (*slot, v))
                                .map_err(|e| anyhow!("slot {slot}: {e}"))
                        })
                        .collect::<Result<Vec<_>>>()
                })
            })
            .collect();
        let mut out = HashMap::with_capacity(entries.len());
        for handle in handles {
            let part = handle
                .join()
                .map_err(|_| anyhow!("era decode worker panicked"))??;
            out.extend(part);
        }
        Ok(out)
    })
}

pub(super) fn decode_blocks(
    spec: &ChainSpec,
    raw: &HashMap<u64, Vec<u8>>,
) -> Result<HashMap<u64, Arc<Block>>> {
    decode_parallel(raw, |slot, compressed| {
        let ssz = decompress(compressed)?;
        let mut block = SignedBeaconBlock::<E>::from_ssz_bytes(&ssz, spec)
            .map_err(|e| anyhow!("failed to decode block: {e:?}"))?;
        let got = block.slot().as_u64();
        if got != slot {
            bail!("block decodes to slot {got}");
        }
        let root = block_root(&mut block);
        Ok(Arc::new(Block { block, root }))
    })
}

pub(super) fn check_links(blocks: &HashMap<u64, Arc<Block>>) -> Result<()> {
    let mut slots: Vec<u64> = blocks.keys().copied().collect();
    slots.sort_unstable();
    for pair in slots.windows(2) {
        let (prev, slot) = (&blocks[&pair[0]], pair[1]);
        let parent = blocks[&slot].block.parent_root();
        if parent != prev.root {
            bail!(
                "slot {slot} builds on {parent:?}, not on slot {} block {:?}",
                pair[0],
                prev.root
            );
        }
    }
    Ok(())
}

pub(super) fn has_envelopes(block: &SignedBeaconBlock<E>) -> bool {
    block.fork_name_unchecked().gloas_enabled()
}

fn bid_hashes(block: &SignedBeaconBlock<E>) -> Result<(ExecutionBlockHash, ExecutionBlockHash)> {
    let bid = block
        .message()
        .body()
        .signed_execution_payload_bid()
        .map_err(|_| {
            anyhow!(
                "{} block has no execution payload bid",
                block.fork_name_unchecked()
            )
        })?
        .message();
    Ok((bid.parent_block_hash(), bid.block_hash()))
}

type Envelope = Option<Arc<SignedExecutionPayloadEnvelopeGloas<E>>>;

pub(super) fn decode_envelopes(
    blocks: &HashMap<u64, Arc<Block>>,
    raw: &HashMap<u64, Vec<u8>>,
    next: Option<&Arc<Block>>,
) -> Result<HashMap<u64, Envelope>> {
    let mut out: HashMap<u64, Envelope> = blocks
        .iter()
        .filter(|(_, b)| has_envelopes(&b.block))
        .map(|(slot, _)| (*slot, None))
        .collect();
    if let Some(slot) = raw.keys().find(|slot| !out.contains_key(slot)) {
        bail!("slot {slot}: envelope without a gloas block");
    }
    let decoded = decode_parallel(raw, |slot, compressed| {
        let block = &blocks[&slot];
        let ssz = decompress(compressed)?;
        let pq = block.block.fork_name_unchecked() == ForkName::Pq;
        let envelope = decode_envelope(&ssz, pq).map_err(|e| anyhow!("failed to decode envelope: {e:?}"))?;
        if envelope.message.beacon_block_root != block.root {
            bail!(
                "envelope commits to block {:?}, not {:?}",
                envelope.message.beacon_block_root,
                block.root
            );
        }
        let (_, hash) = bid_hashes(&block.block)?;
        if envelope.message.payload.block_hash != hash {
            bail!(
                "envelope payload hash {:?} does not match bid block hash {:?}",
                envelope.message.payload.block_hash.into_root(),
                hash.into_root()
            );
        }
        Ok(Arc::new(envelope))
    })?;
    for (slot, envelope) in decoded {
        out.insert(slot, Some(envelope));
    }
    for slot in check_payloads(blocks, &out, next)? {
        out.remove(&slot);
    }
    Ok(out)
}

fn check_payloads(
    blocks: &HashMap<u64, Arc<Block>>,
    envelopes: &HashMap<u64, Envelope>,
    next: Option<&Arc<Block>>,
) -> Result<Vec<u64>> {
    let mut slots: Vec<u64> = envelopes.keys().copied().collect();
    slots.sort_unstable();
    let mut unproven = Vec::new();
    for (i, slot) in slots.iter().enumerate() {
        let successor = slots.get(i + 1).map(|s| &blocks[s]).or(next);
        let applied = envelopes[slot].is_some();
        let Some(successor) = successor else {
            if !applied {
                unproven.push(*slot);
            }
            continue;
        };
        let (parent, hash) = bid_hashes(&blocks[slot].block).map_err(|e| anyhow!("slot {slot}: {e}"))?;
        let (built_on, _) =
            bid_hashes(&successor.block).map_err(|e| anyhow!("block after slot {slot}: {e}"))?;
        let want = if applied { hash } else { parent };
        if built_on != want {
            bail!(
                "the next bid builds on {:?}, which contradicts slot {slot} payload being {}",
                built_on.into_root(),
                if applied { "applied" } else { "withheld" }
            );
        }
    }
    Ok(unproven)
}
