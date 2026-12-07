use xatu_proto::{
    Timestamp,
    xatu::{EpochV2, SlotV2},
};

use crate::util::{saturating_diff_ns, timestamp, u64v};

/// Slot and epoch arithmetic on nanosecond timestamps. Differences saturate at
/// the int64 nanosecond range.
#[derive(Debug, Clone, Copy)]
pub struct Wallclock {
    genesis_ns: i128,
    slot_ns: i64,
    slots_per_epoch: u64,
}

#[derive(Debug, Clone, Copy)]
pub struct Window {
    pub number: u64,
    pub start_ns: i128,
}

impl Window {
    pub fn slot_v2(self) -> SlotV2 {
        SlotV2 {
            number: u64v(self.number),
            start_date_time: Some(self.start()),
        }
    }

    pub fn epoch_v2(self) -> EpochV2 {
        EpochV2 {
            number: u64v(self.number),
            start_date_time: Some(self.start()),
        }
    }

    pub fn start(self) -> Timestamp {
        timestamp(self.start_ns)
    }
}

impl Wallclock {
    pub fn new(genesis_unix_secs: i64, seconds_per_slot: u64, slots_per_epoch: u64) -> Self {
        Self {
            genesis_ns: i128::from(genesis_unix_secs) * 1_000_000_000,
            slot_ns: (seconds_per_slot as i64).wrapping_mul(1_000_000_000),
            slots_per_epoch: slots_per_epoch.max(1),
        }
    }

    pub fn slot(&self, number: u64) -> Window {
        Window {
            number,
            start_ns: self.genesis_ns + i128::from((number as i64).wrapping_mul(self.slot_ns)),
        }
    }

    pub fn slot_at(&self, t_ns: i128) -> Window {
        self.slot((saturating_diff_ns(t_ns, self.genesis_ns) / self.slot_ns.max(1)) as u64)
    }

    pub fn epoch(&self, number: u64) -> Window {
        Window {
            number,
            start_ns: self.genesis_ns
                + i128::from((number.wrapping_mul(self.slots_per_epoch) as i64).wrapping_mul(self.slot_ns)),
        }
    }

    pub fn epoch_at(&self, t_ns: i128) -> Window {
        let epoch_ns = self.slot_ns.wrapping_mul(self.slots_per_epoch as i64).max(1);
        self.epoch((saturating_diff_ns(t_ns, self.genesis_ns) / epoch_ns) as u64)
    }

    pub fn epoch_of_slot(&self, slot: u64) -> Window {
        self.epoch(slot / self.slots_per_epoch)
    }

    pub fn from_time(&self, t_ns: i128) -> (Window, Window) {
        (self.slot_at(t_ns), self.epoch_at(t_ns))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mainnet_slot_math() {
        let w = Wallclock::new(1_606_824_023, 12, 32);
        let t: i128 = (1_606_824_023 + 12 * 100 + 5) * 1_000_000_000;
        let (slot, epoch) = w.from_time(t);
        assert_eq!(slot.number, 100);
        assert_eq!(epoch.number, 3);
        assert_eq!(
            w.epoch_of_slot(100).start_ns,
            (1_606_824_023 + 96 * 12) * 1_000_000_000
        );
    }

    #[test]
    fn times_before_genesis_and_overflowing_numbers_wrap_as_int64_nanoseconds() {
        let w = Wallclock::new(1_606_824_023, 12, 32);
        let genesis: i128 = 1_606_824_023 * 1_000_000_000;
        assert_eq!(w.slot_at(genesis - 13 * 1_000_000_000).number, u64::MAX);
        assert_eq!(w.epoch_at(genesis - 400 * 1_000_000_000).number, u64::MAX);
        assert_eq!(w.slot(u64::MAX).start_ns, genesis - 12 * 1_000_000_000);
        assert_eq!(w.epoch(u64::MAX).start_ns, genesis - 384 * 1_000_000_000);
    }
}
