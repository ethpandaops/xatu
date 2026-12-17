use std::collections::{HashMap, HashSet};

use xatu_proto::xatu::client_meta::ForkChoiceSnapshotV2;
use xatu_proto::xatu::eth::v1::{CheckpointV2, EventChainReorgV2, ForkChoiceNodeV2, ForkChoiceV2};

use crate::route::generated::beacon_api_eth_v1_debug_fork_choice_summary::Batch;
use crate::route::prelude::*;

const MAX_BRANCHES: usize = 32;
const ZERO_ROOT: &str = "0x0000000000000000000000000000000000000000000000000000000000000000";
const CLIENT_HEAD_KEYS: [&str; 2] = ["head_root", "current_slot_head"];

pub(crate) fn route() -> Box<dyn Route> {
    StaticRoute::<Batch>::boxed(&[
        Name::BeaconApiEthV1DebugForkChoiceV2,
        Name::BeaconApiEthV1DebugForkChoiceReorgV2,
    ])
}

struct Block<'a> {
    slot: u64,
    parent: Option<&'a str>,
    weight: u64,
    invalid: bool,
    optimistic: bool,
}

struct Branch<'a> {
    tip: &'a str,
    tip_slot: u64,
    fork_slot: u64,
    weight: u64,
    heaviest_chain_weight: u64,
}

struct Summary<'a> {
    node_count: usize,
    blocks: HashMap<&'a str, Block<'a>>,
    heaviest: &'a str,
    branch_count: usize,
    branches: Vec<Branch<'a>>,
}

fn parent_of(node: &ForkChoiceNodeV2) -> Option<&str> {
    let p = node.parent_root.as_str();
    (!p.is_empty() && p != ZERO_ROOT && p != node.block_root).then_some(p)
}

fn blocks(nodes: &[ForkChoiceNodeV2]) -> HashMap<&str, Block<'_>> {
    let mut blocks: HashMap<&str, Block<'_>> = HashMap::with_capacity(nodes.len());
    for n in nodes {
        let weight = u64v(n.weight.as_ref());
        let b = blocks.entry(n.block_root.as_str()).or_insert_with(|| Block {
            slot: u64v(n.slot.as_ref()),
            parent: None,
            weight,
            invalid: true,
            optimistic: false,
        });
        b.weight = b.weight.max(weight);
        b.parent = b.parent.or(parent_of(n));
        b.invalid &= n.validity == "invalid";
        b.optimistic |= matches!(n.validity.as_str(), "optimistic" | "not_yet_revealed");
    }
    let orphans: Vec<&str> = blocks
        .iter()
        .filter(|(_, b)| {
            b.parent
                .is_some_and(|p| blocks.get(p).is_none_or(|parent| parent.slot >= b.slot))
        })
        .map(|(r, _)| *r)
        .collect();
    for r in orphans {
        if let Some(b) = blocks.get_mut(r) {
            b.parent = None;
        }
    }
    blocks
}

fn heaviest_of<'a>(
    blocks: &HashMap<&'a str, Block<'a>>,
    roots: impl Iterator<Item = &'a str>,
) -> Option<&'a str> {
    roots
        .filter(|r| blocks.get(r).is_some_and(|b| !b.invalid))
        .max_by_key(|r| (blocks[r].weight, blocks[r].slot, *r))
}

fn client_head(extra_data: &str) -> Option<String> {
    let extra: serde_json::Map<String, serde_json::Value> = serde_json::from_str(extra_data).ok()?;
    CLIENT_HEAD_KEYS
        .iter()
        .find_map(|k| extra.get(*k)?.as_str())
        .filter(|r| is_root(r))
        .map(str::to_lowercase)
}

fn is_root(r: &str) -> bool {
    r.len() == ZERO_ROOT.len() && r.starts_with("0x") && r[2..].bytes().all(|b| b.is_ascii_hexdigit())
}

fn present<'a>(blocks: &HashMap<&'a str, Block<'a>>, c: Option<&'a CheckpointV2>) -> Option<&'a str> {
    c.map(|c| c.root.as_str()).filter(|r| blocks.contains_key(r))
}

fn summarize(fc: &ForkChoiceV2) -> Option<Summary<'_>> {
    let blocks = blocks(&fc.fork_choice_nodes);
    let mut children: HashMap<&str, Vec<&str>> = HashMap::new();
    for (root, b) in &blocks {
        if let Some(p) = b.parent {
            children.entry(p).or_default().push(root);
        }
    }
    let justified = present(&blocks, fc.justified_checkpoint.as_ref());
    let finalized = present(&blocks, fc.finalized_checkpoint.as_ref());
    let tops: Vec<&str> = blocks
        .iter()
        .filter(|(_, b)| b.parent.is_none())
        .map(|(r, _)| *r)
        .collect();

    let mut heaviest = justified
        .or(finalized)
        .or_else(|| heaviest_of(&blocks, tops.iter().copied()))?;
    while let Some(next) = children
        .get(heaviest)
        .and_then(|c| heaviest_of(&blocks, c.iter().copied()))
    {
        heaviest = next;
    }

    let mut next_on_heaviest_chain: HashMap<&str, &str> = HashMap::new();
    let mut cur = heaviest;
    while let Some(p) = blocks[cur].parent {
        next_on_heaviest_chain.insert(p, cur);
        cur = p;
    }

    let mut stack: Vec<&str> = match finalized {
        Some(f) => vec![f],
        None => tops,
    };
    let mut seen: HashSet<&str> = HashSet::new();
    let mut leaves = Vec::new();
    while let Some(r) = stack.pop() {
        if !seen.insert(r) {
            continue;
        }
        match children.get(r) {
            Some(c) => stack.extend(c.iter().copied()),
            None => leaves.push(r),
        }
    }
    if !leaves.contains(&heaviest) {
        leaves.push(heaviest);
    }

    let on_heaviest_chain = |r: &str| r == heaviest || next_on_heaviest_chain.contains_key(r);
    let mut by_slot: Vec<&str> = blocks.keys().copied().collect();
    by_slot.sort_by_key(|r| blocks[r].slot);
    let mut forks: HashMap<&str, (Option<&str>, &str)> = HashMap::with_capacity(blocks.len());
    for r in by_slot {
        let fork = match blocks[r].parent {
            Some(p) if on_heaviest_chain(p) => (Some(p), r),
            Some(p) => forks.get(p).copied().unwrap_or((None, r)),
            None => (None, r),
        };
        forks.insert(r, fork);
    }

    let hw = &blocks[heaviest];
    let mut branches: Vec<Branch<'_>> = leaves
        .iter()
        .map(|&leaf| {
            let lb = &blocks[leaf];
            let (fork_slot, weight, heaviest_chain_weight) = if leaf == heaviest {
                (hw.slot, hw.weight, hw.weight)
            } else {
                match forks.get(leaf).copied().unwrap_or((None, leaf)) {
                    (Some(f), first) => (
                        blocks[f].slot,
                        blocks[first].weight,
                        next_on_heaviest_chain.get(f).map_or(0, |c| blocks[c].weight),
                    ),
                    (None, first) => (0, blocks[first].weight, 0),
                }
            };
            Branch {
                tip: leaf,
                tip_slot: lb.slot,
                fork_slot,
                weight,
                heaviest_chain_weight,
            }
        })
        .collect();
    branches.sort_by(|a, b| {
        (b.tip == heaviest, b.weight, b.tip_slot, b.tip).cmp(&(
            a.tip == heaviest,
            a.weight,
            a.tip_slot,
            a.tip,
        ))
    });
    let branch_count = branches.len();
    branches.truncate(MAX_BRANCHES);

    Some(Summary {
        node_count: fc.fork_choice_nodes.len(),
        blocks,
        heaviest,
        branch_count,
        branches,
    })
}

impl Batch {
    fn push_summary(
        &mut self,
        event: &DecoratedEvent,
        fc: &ForkChoiceV2,
        snapshot: &ForkChoiceSnapshotV2,
        trigger: &str,
        reorg: Option<&EventChainReorgV2>,
    ) -> Result<(), FlattenError> {
        let (Some(justified), Some(finalized)) = (&fc.justified_checkpoint, &fc.finalized_checkpoint) else {
            return Err(invalid("nil checkpoint"));
        };
        let roots = [justified.root.as_str(), finalized.root.as_str()]
            .into_iter()
            .chain(fc.fork_choice_nodes.iter().map(|n| n.block_root.as_str()))
            .chain(
                fc.fork_choice_nodes
                    .iter()
                    .map(|n| n.parent_root.as_str())
                    .filter(|r| !r.is_empty()),
            );
        if let Some(bad) = roots.into_iter().find(|r| !is_root(r)) {
            return Err(invalid(format!("malformed root {bad:?}")));
        }
        let Some(s) = summarize(fc) else {
            return Err(invalid("no valid fork choice nodes"));
        };
        let (slot, slot_start) = slot_v2(snapshot.request_slot.as_ref());
        let (epoch, epoch_start) = epoch_v2(snapshot.request_epoch.as_ref());
        let heaviest = &s.blocks[s.heaviest];

        self.updated_date_time.push(now_secs());
        self.event_date_time
            .push(snapshot.timestamp.as_ref().or(event_ts(event)));
        self.trigger.push(trigger);
        self.wallclock_slot.push(slot as u32);
        self.wallclock_slot_start_date_time.push(slot_start);
        self.wallclock_epoch.push(epoch as u32);
        self.wallclock_epoch_start_date_time.push(epoch_start);
        self.requested_at_slot_start_diff_ms
            .push(u64v(snapshot.requested_at_slot_start_diff_ms.as_ref()) as u32);
        self.request_duration_ms
            .push(snapshot.request_duration_ms.map(|v| v.value as u32));
        self.justified_epoch.push(u64v(justified.epoch.as_ref()) as u32);
        self.justified_root.push(&justified.root);
        self.finalized_epoch.push(u64v(finalized.epoch.as_ref()) as u32);
        self.finalized_root.push(&finalized.root);
        self.heaviest_block_root.push(s.heaviest);
        self.heaviest_slot.push(heaviest.slot as u32);
        self.heaviest_weight.push(heaviest.weight);
        self.client_head_block_root
            .push(client_head(&fc.extra_data).as_deref());
        self.newest_slot
            .push(s.blocks.values().map(|b| b.slot).max().unwrap_or_default() as u32);
        self.node_count.push(s.node_count as u32);
        self.block_count.push(s.blocks.len() as u32);
        self.oldest_slot
            .push(s.blocks.values().map(|b| b.slot).min().unwrap_or_default() as u32);
        self.optimistic_block_count
            .push(s.blocks.values().filter(|b| b.optimistic).count() as u32);
        self.invalid_block_count
            .push(s.blocks.values().filter(|b| b.invalid).count() as u32);
        self.branch_count.push(s.branch_count as u32);
        self.branch_tip_roots
            .push(s.branches.iter().map(|b| b.tip.to_string()).collect::<Vec<_>>());
        self.branch_tip_slots
            .push(s.branches.iter().map(|b| b.tip_slot as u32).collect::<Vec<_>>());
        self.branch_fork_slots
            .push(s.branches.iter().map(|b| b.fork_slot as u32).collect::<Vec<_>>());
        self.branch_weights
            .push(s.branches.iter().map(|b| b.weight).collect::<Vec<_>>());
        self.branch_heaviest_chain_weights.push(
            s.branches
                .iter()
                .map(|b| b.heaviest_chain_weight)
                .collect::<Vec<_>>(),
        );
        self.reorg_slot
            .push(reorg.and_then(|r| r.slot).map(|v| v.value as u32));
        self.reorg_depth
            .push(reorg.and_then(|r| r.depth).map(|v| v.value as u16));
        self.reorg_old_head_block
            .push(reorg.map(|r| r.old_head_block.as_str()).filter(|v| !v.is_empty()));
        self.reorg_new_head_block
            .push(reorg.map(|r| r.new_head_block.as_str()).filter(|v| !v.is_empty()));
        self.append_metadata(event);
        self.rows += 1;
        Ok(())
    }
}

impl Flatten for Batch {
    fn flatten_to(&mut self, event: &DecoratedEvent) -> Result<(), FlattenError> {
        if event.event.is_none() {
            return Ok(());
        }
        if network_name(event).is_empty() {
            return Err(invalid("empty meta_network_name"));
        }
        match (&event.data, additional(event)) {
            (Some(Data::EthV1ForkChoiceV2(fc)), Some(AdditionalData::EthV1DebugForkChoiceV2(a))) => {
                let Some(snapshot) = &a.snapshot else {
                    return Err(invalid("nil Snapshot"));
                };
                self.push_summary(event, fc, snapshot, "interval", None)
            }
            (Some(Data::EthV1ForkChoiceReorgV2(r)), Some(AdditionalData::EthV1DebugForkChoiceReorgV2(a))) => {
                let (Some(fc), Some(snapshot)) = (&r.after, &a.after) else {
                    return Err(invalid("fork choice reorg without an after snapshot"));
                };
                self.push_summary(event, fc, snapshot, "reorg", r.event.as_ref())
            }
            (Some(Data::EthV1ForkChoiceV2(_)), _) => {
                Err(invalid("nil additional EthV1DebugForkChoiceV2 data"))
            }
            (Some(Data::EthV1ForkChoiceReorgV2(_)), _) => {
                Err(invalid("nil additional EthV1DebugForkChoiceReorgV2 data"))
            }
            _ => Err(invalid("nil fork choice payload")),
        }
    }
}
