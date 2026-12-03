use std::{collections::HashMap, io::Read};

use anyhow::{Result, anyhow, bail};

pub(super) const TYPE_COMPRESSED_SIGNED_BEACON_BLOCK: u16 = 0x0001;
const TYPE_SLOT_INDEX: u16 = 0x3269;
/// block-archiver's envelope sidecar entry (type bytes `0x80 0x01`): a snappy-framed SSZ
/// `SignedExecutionPayloadEnvelope`.
pub(super) const TYPE_COMPRESSED_ENVELOPE: u16 = 0x0180;

const ENTRY_HEADER_SIZE: u64 = 8;
const MAX_ENTRY_SIZE: u64 = 64 << 20;

struct Entry<'a> {
    typ: u16,
    offset: u64,
    data: &'a [u8],
}

fn le_u16(b: &[u8]) -> u16 {
    u16::from_le_bytes([b[0], b[1]])
}

fn le_u64(b: &[u8]) -> u64 {
    let mut out = [0; 8];
    out.copy_from_slice(&b[..8]);
    u64::from_le_bytes(out)
}

fn read_entries(buf: &[u8], base: u64) -> Result<Vec<Entry<'_>>> {
    let mut out = Vec::new();
    let mut pos = 0usize;
    while pos < buf.len() {
        let at = base + pos as u64;
        if buf.len() - pos < ENTRY_HEADER_SIZE as usize {
            bail!("truncated e2store header at offset {at}");
        }
        let header = &buf[pos..pos + ENTRY_HEADER_SIZE as usize];
        let length = u32::from_le_bytes([header[2], header[3], header[4], header[5]]) as usize;
        if le_u16(&header[6..8]) != 0 {
            bail!("e2store entry at offset {at} has a non-zero reserved field");
        }
        let start = pos + ENTRY_HEADER_SIZE as usize;
        if length > buf.len() - start {
            bail!("e2store entry at offset {at} overruns the data ({length} bytes)");
        }
        out.push(Entry {
            typ: le_u16(&header[0..2]),
            offset: at,
            data: &buf[start..start + length],
        });
        pos = start + length;
    }
    Ok(out)
}

pub(super) struct SlotIndex {
    pub(super) start: u64,
    offsets: Vec<i64>,
    pub(super) pos: u64,
}

pub(super) const fn slot_index_size(count: u64) -> u64 {
    ENTRY_HEADER_SIZE + 16 + 8 * count
}

impl SlotIndex {
    pub(super) fn parse(rec: &[u8], pos: u64) -> Result<Self> {
        let entries = read_entries(rec, pos)?;
        let [entry] = entries.as_slice() else {
            bail!("no slot index at offset {pos}");
        };
        if entry.typ != TYPE_SLOT_INDEX {
            bail!("no slot index at offset {pos}");
        }
        let data = entry.data;
        if data.len() < 16 || data.len() % 8 != 0 {
            bail!("slot index at offset {pos} has invalid length {}", data.len());
        }
        let count = le_u64(&data[data.len() - 8..]);
        let offsets = data.len() / 8 - 2;
        if count != offsets as u64 {
            bail!("slot index at offset {pos} has count {count} for {offsets} offsets");
        }
        Ok(Self {
            start: le_u64(data),
            offsets: (0..offsets)
                .map(|i| le_u64(&data[8 + 8 * i..]).cast_signed())
                .collect(),
            pos,
        })
    }

    pub(super) fn len(&self) -> u64 {
        self.offsets.len() as u64
    }

    fn covers(&self, slot: u64) -> bool {
        slot >= self.start && slot - self.start < self.len()
    }

    pub(super) fn entry_at(&self, slot: u64) -> Option<u64> {
        if !self.covers(slot) {
            return None;
        }
        let off = self.offsets[(slot - self.start) as usize];
        let pos = self.pos.checked_add_signed(off)?;
        // Writers mark an empty slot with a zero offset or, as Nimbus does, one resolving to the start
        // of the file.
        (off != 0 && pos != 0).then_some(pos)
    }

    pub(super) fn prev_entry(&self, mut slot: u64) -> Option<u64> {
        while slot > self.start {
            slot -= 1;
            if self.entry_at(slot).is_some() {
                return Some(slot);
            }
        }
        None
    }

    pub(super) fn next_entry(&self, mut slot: u64) -> Option<u64> {
        slot += 1;
        while self.covers(slot) {
            if self.entry_at(slot).is_some() {
                return Some(slot);
            }
            slot += 1;
        }
        None
    }

    pub(super) fn validate(&self, lo: u64, hi: u64) -> Result<()> {
        let mut prev = i128::from(lo) - 1;
        for (slot, off) in (self.start..).zip(&self.offsets) {
            let pos = i128::from(self.pos) + i128::from(*off);
            if *off == 0 || pos == 0 {
                continue;
            }
            if pos <= prev || pos >= i128::from(hi) {
                bail!("slot {slot} entry offset {pos} is out of order or outside [{lo}, {hi})");
            }
            prev = pos;
        }
        Ok(())
    }

    pub(super) fn span(&self, first: u64, last: u64, end: u64) -> Option<(u64, u64)> {
        let lo = (first..=last).find_map(|slot| self.entry_at(slot))?;
        let mut hi = end;
        let mut slot = last + 1;
        while self.covers(slot) {
            if let Some(pos) = self.entry_at(slot) {
                hi = pos;
                break;
            }
            slot += 1;
        }
        Some((lo, hi))
    }
}

pub(super) fn indexed_entries(
    idx: &SlotIndex,
    typ: u16,
    first: u64,
    last: u64,
    buf: &[u8],
    base: u64,
) -> Result<HashMap<u64, Vec<u8>>> {
    let by_offset: HashMap<u64, &[u8]> = read_entries(buf, base)?
        .into_iter()
        .filter(|e| e.typ == typ)
        .map(|e| (e.offset, e.data))
        .collect();
    let mut out = HashMap::with_capacity(by_offset.len());
    for slot in first..=last {
        let Some(pos) = idx.entry_at(slot) else {
            continue;
        };
        let data = by_offset
            .get(&pos)
            .ok_or_else(|| anyhow!("slot {slot}: no entry of type {typ:#06x} at offset {pos}"))?;
        out.insert(slot, data.to_vec());
    }
    if out.len() != by_offset.len() {
        bail!(
            "{} entries of type {typ:#06x} are not in the slot index",
            by_offset.len() - out.len()
        );
    }
    Ok(out)
}

pub(super) fn decompress(data: &[u8]) -> Result<Vec<u8>> {
    let mut out = Vec::new();
    snap::read::FrameDecoder::new(data)
        .take(MAX_ENTRY_SIZE + 1)
        .read_to_end(&mut out)
        .map_err(|e| anyhow!("failed to decompress entry: {e}"))?;
    if out.len() as u64 > MAX_ENTRY_SIZE {
        bail!("entry decompresses to more than {MAX_ENTRY_SIZE} bytes");
    }
    Ok(out)
}

pub(super) struct FileIndex {
    pub(super) slots: SlotIndex,
    pub(super) end: u64,
}

pub(super) const fn era_tail_size(slots_per_era: u64) -> u64 {
    slot_index_size(slots_per_era) + slot_index_size(1)
}

pub(super) fn parse_era_tail(tail: &[u8], size: u64, era: u64, slots_per_era: u64) -> Result<FileIndex> {
    let (state_idx_size, block_idx_size) = (slot_index_size(1), slot_index_size(slots_per_era));
    if tail.len() as u64 != state_idx_size + block_idx_size || size < tail.len() as u64 {
        bail!("era tail is {} bytes of a {size} byte file", tail.len());
    }
    let state_idx = SlotIndex::parse(&tail[block_idx_size as usize..], size - state_idx_size)
        .map_err(|e| anyhow!("state index: {e}"))?;
    if state_idx.start != era * slots_per_era {
        bail!(
            "state index is for slot {}, want era {era} slot {}",
            state_idx.start,
            era * slots_per_era
        );
    }
    let state_pos = state_idx
        .entry_at(state_idx.start)
        .ok_or_else(|| anyhow!("state index has no state entry"))?;
    let block_idx = SlotIndex::parse(
        &tail[..block_idx_size as usize],
        size - state_idx_size - block_idx_size,
    )
    .map_err(|e| anyhow!("block index: {e}"))?;
    if block_idx.start != (era - 1) * slots_per_era || block_idx.len() != slots_per_era {
        bail!(
            "block index covers {} slots from {}, want {slots_per_era} from {}",
            block_idx.len(),
            block_idx.start,
            (era - 1) * slots_per_era
        );
    }
    if state_pos >= block_idx.pos {
        bail!("state entry offset {state_pos} is past the block index");
    }
    block_idx
        .validate(ENTRY_HEADER_SIZE, state_pos)
        .map_err(|e| anyhow!("block index: {e}"))?;
    Ok(FileIndex {
        slots: block_idx,
        end: state_pos,
    })
}

pub(super) fn parse_envelope_tail(tail: &[u8], size: u64, era: u64, slots_per_era: u64) -> Result<FileIndex> {
    if tail.len() as u64 != slot_index_size(slots_per_era) || size < tail.len() as u64 {
        bail!("sidecar tail is {} bytes of a {size} byte file", tail.len());
    }
    let idx = SlotIndex::parse(tail, size - tail.len() as u64)?;
    if idx.start != (era - 1) * slots_per_era || idx.len() != slots_per_era {
        bail!(
            "sidecar index covers {} slots from {}, want {slots_per_era} from {}",
            idx.len(),
            idx.start,
            (era - 1) * slots_per_era
        );
    }
    idx.validate(ENTRY_HEADER_SIZE, idx.pos)?;
    let end = idx.pos;
    Ok(FileIndex { slots: idx, end })
}

#[derive(Debug, PartialEq, Eq)]
pub(super) struct WindowPlan {
    pub(super) read_first: u64,
    pub(super) read_last: u64,
    pub(super) lo: u64,
    pub(super) hi: u64,
    pub(super) anchor: u64,
    pub(super) succ: bool,
}

pub(super) fn plan_window(idx: &SlotIndex, first: u64, last: u64) -> Option<WindowPlan> {
    let pred = idx.prev_entry(first);
    let succ = idx.next_entry(last);
    let lowest = if idx.entry_at(first).is_some() {
        Some(first)
    } else {
        idx.next_entry(first).filter(|next| *next <= last)
    };
    let Some(lowest) = lowest else {
        let (pred, succ) = (pred?, succ?);
        return Some(WindowPlan {
            read_first: pred,
            read_last: succ,
            lo: first,
            hi: last,
            anchor: succ,
            succ: true,
        });
    };
    let highest = if idx.entry_at(last).is_some() {
        last
    } else {
        idx.prev_entry(last).unwrap_or(lowest)
    };
    let mut p = WindowPlan {
        read_first: lowest,
        read_last: highest,
        lo: lowest,
        hi: highest,
        anchor: highest,
        succ: false,
    };
    if let Some(pred) = pred {
        p.read_first = pred;
        p.lo = first;
    }
    if let Some(succ) = succ {
        p.read_last = succ;
        p.hi = last;
        p.anchor = succ;
        p.succ = true;
    }
    Some(p)
}
