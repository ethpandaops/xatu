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
    execution_block_hash: &'a str,
    justified_epoch: Option<u64>,
    finalized_epoch: Option<u64>,
}

struct Branch<'a> {
    head: &'a str,
    head_slot: u64,
    fork_slot: u64,
    weight: u64,
    head_chain_weight: u64,
}

struct Summary<'a> {
    node_count: usize,
    blocks: HashMap<&'a str, Block<'a>>,
    head: &'a str,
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
            execution_block_hash: n.execution_block_hash.as_str(),
            justified_epoch: n.justified_epoch.map(|v| v.value),
            finalized_epoch: n.finalized_epoch.map(|v| v.value),
        });
        b.weight = b.weight.max(weight);
        b.parent = b.parent.or(parent_of(n));
        b.invalid &= n.validity == "invalid";
        b.optimistic |= n.validity == "optimistic";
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

fn heaviest<'a>(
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
        .filter(|r| r.len() == ZERO_ROOT.len() && r.starts_with("0x"))
        .map(str::to_lowercase)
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

    let mut head = justified
        .or(finalized)
        .or_else(|| heaviest(&blocks, tops.iter().copied()))?;
    while let Some(next) = children
        .get(head)
        .and_then(|c| heaviest(&blocks, c.iter().copied()))
    {
        head = next;
    }

    let mut next_on_head_chain: HashMap<&str, &str> = HashMap::new();
    let mut cur = head;
    while let Some(p) = blocks[cur].parent {
        next_on_head_chain.insert(p, cur);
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
    if !leaves.contains(&head) {
        leaves.push(head);
    }

    let hb = &blocks[head];
    let mut branches: Vec<Branch<'_>> = leaves
        .iter()
        .map(|&leaf| {
            let lb = &blocks[leaf];
            let (fork_slot, weight, head_chain_weight) = if leaf == head {
                (hb.slot, hb.weight, hb.weight)
            } else {
                let mut first = leaf;
                let mut fork = lb.parent;
                while let Some(f) = fork {
                    if f == head || next_on_head_chain.contains_key(f) {
                        break;
                    }
                    first = f;
                    fork = blocks[f].parent;
                }
                match fork {
                    Some(f) => (
                        blocks[f].slot,
                        blocks[first].weight,
                        next_on_head_chain.get(f).map_or(0, |c| blocks[c].weight),
                    ),
                    None => (0, blocks[first].weight, 0),
                }
            };
            Branch {
                head: leaf,
                head_slot: lb.slot,
                fork_slot,
                weight,
                head_chain_weight,
            }
        })
        .collect();
    branches.sort_by(|a, b| {
        (b.head == head, b.weight, b.head_slot, b.head).cmp(&(a.head == head, a.weight, a.head_slot, a.head))
    });
    let branch_count = branches.len();
    branches.truncate(MAX_BRANCHES);

    Some(Summary {
        node_count: fc.fork_choice_nodes.len(),
        blocks,
        head,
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
        reorg: Option<&EventChainReorgV2>,
    ) -> Result<(), FlattenError> {
        let (Some(justified), Some(finalized)) = (&fc.justified_checkpoint, &fc.finalized_checkpoint) else {
            return Err(invalid("nil checkpoint"));
        };
        let Some(s) = summarize(fc) else {
            return Err(invalid("no valid fork choice nodes"));
        };
        let (slot, slot_start) = slot_v2(snapshot.request_slot.as_ref());
        let (epoch, epoch_start) = epoch_v2(snapshot.request_epoch.as_ref());
        let head = &s.blocks[s.head];

        self.updated_date_time.push(now_secs());
        self.event_date_time
            .push(snapshot.timestamp.as_ref().or(event_ts(event)));
        self.trigger
            .push(if reorg.is_some() { "reorg" } else { "interval" });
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
        self.head_block_root.push(s.head);
        self.head_slot.push(head.slot as u32);
        self.head_weight.push(head.weight);
        self.head_execution_block_hash.push(head.execution_block_hash);
        self.head_justified_epoch
            .push(head.justified_epoch.map(|v| v as u32));
        self.head_finalized_epoch
            .push(head.finalized_epoch.map(|v| v as u32));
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
        self.branch_head_roots
            .push(s.branches.iter().map(|b| b.head.to_string()).collect::<Vec<_>>());
        self.branch_head_slots
            .push(s.branches.iter().map(|b| b.head_slot as u32).collect::<Vec<_>>());
        self.branch_fork_slots
            .push(s.branches.iter().map(|b| b.fork_slot as u32).collect::<Vec<_>>());
        self.branch_weights
            .push(s.branches.iter().map(|b| b.weight).collect::<Vec<_>>());
        self.branch_head_chain_weights
            .push(s.branches.iter().map(|b| b.head_chain_weight).collect::<Vec<_>>());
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
                self.push_summary(event, fc, snapshot, None)
            }
            (Some(Data::EthV1ForkChoiceReorgV2(r)), Some(AdditionalData::EthV1DebugForkChoiceReorgV2(a))) => {
                let (Some(fc), Some(snapshot)) = (&r.after, &a.after) else {
                    return Err(invalid("fork choice reorg without an after snapshot"));
                };
                self.push_summary(event, fc, snapshot, Some(&r.event.clone().unwrap_or_default()))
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
