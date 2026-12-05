use std::{collections::HashMap, sync::Arc, time::Instant};

use anyhow::{Result, bail};
use futures::future::BoxFuture;
use tokio::time::timeout_at;
use types::Hash256;

use super::fetch::FetchError;
use crate::beacon::Block;

#[derive(Clone, PartialEq, Eq)]
pub(crate) struct BlockId {
    pub(crate) root: Hash256,
    pub(crate) signature: Vec<u8>,
}

pub(crate) type CanonicalBlock =
    Box<dyn Fn(u64) -> BoxFuture<'static, Result<Option<BlockId>>> + Send + Sync>;

pub(super) async fn canonical_block(
    canonical: &CanonicalBlock,
    slot: u64,
    deadline: Instant,
) -> std::result::Result<BlockId, FetchError> {
    match timeout_at(deadline.into(), canonical(slot)).await {
        Ok(Ok(Some(id))) => Ok(id),
        Ok(Ok(None)) => Err(FetchError::BeaconMissing(slot)),
        Ok(Err(e)) => Err(FetchError::Beacon(format!("block at slot {slot}: {e:#}"))),
        Err(_) => Err(FetchError::Beacon(format!(
            "block at slot {slot}: context deadline exceeded"
        ))),
    }
}

pub(super) fn check_anchor(
    file: &str,
    blocks: &HashMap<u64, Arc<Block>>,
    anchor: u64,
    want: &BlockId,
) -> std::result::Result<(), FetchError> {
    let Some(got) = blocks.get(&anchor) else {
        return Err(FetchError::Corrupt(format!(
            "{file}: no block at indexed slot {anchor}"
        )));
    };
    let got_sig = got.block.signature().serialize().to_vec();
    if got.root != want.root || got_sig != want.signature {
        return Err(FetchError::NotCanonical(format!(
            "{file} has block {:?} signed {} at slot {anchor}, the beacon node {:?} signed {}",
            got.root,
            crate::util::hex0x(&got_sig),
            want.root,
            crate::util::hex0x(&want.signature)
        )));
    }
    Ok(())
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
