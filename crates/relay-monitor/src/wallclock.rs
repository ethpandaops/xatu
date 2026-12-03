use std::time::{Duration, SystemTime, UNIX_EPOCH};

use slot_clock::{SlotClock, SystemTimeSlotClock};
use types::Slot;
use xatu_proto::{
    Timestamp,
    xatu::{EpochV2, SlotV2},
};

#[derive(Clone)]
pub(crate) struct Wallclock {
    clock: SystemTimeSlotClock,
    genesis: Duration,
    slot_duration: Duration,
    slots_per_epoch: u64,
}

impl Wallclock {
    pub(crate) fn new(genesis_time: u64, slot_duration: Duration, slots_per_epoch: u64) -> Self {
        let genesis = Duration::from_secs(genesis_time);
        Self {
            clock: SystemTimeSlotClock::new(Slot::new(0), genesis, slot_duration),
            genesis,
            slot_duration,
            slots_per_epoch: slots_per_epoch.max(1),
        }
    }

    fn since_unix(t: SystemTime) -> Duration {
        t.duration_since(UNIX_EPOCH).unwrap_or_default()
    }

    pub(crate) fn slot_at(&self, t: SystemTime) -> u64 {
        self.clock.slot_of(Self::since_unix(t)).map_or(0, |s| s.as_u64())
    }

    pub(crate) fn current_slot(&self) -> u64 {
        self.slot_at(SystemTime::now())
    }

    pub(crate) fn epoch_at(&self, t: SystemTime) -> u64 {
        self.slot_at(t) / self.slots_per_epoch
    }

    pub(crate) fn epoch_of_slot(&self, slot: u64) -> u64 {
        slot / self.slots_per_epoch
    }

    pub(crate) fn slot_start(&self, slot: u64) -> SystemTime {
        let offset = self
            .clock
            .start_of(Slot::new(slot))
            .unwrap_or_else(|| self.genesis + self.slot_duration * slot as u32);
        UNIX_EPOCH + offset
    }

    pub(crate) fn slot_end(&self, slot: u64) -> SystemTime {
        self.slot_start(slot.saturating_add(1))
    }

    pub(crate) fn epoch_start(&self, epoch: u64) -> SystemTime {
        self.slot_start(epoch.saturating_mul(self.slots_per_epoch))
    }

    pub(crate) fn duration_to_next_slot(&self) -> Duration {
        self.clock.duration_to_next_slot().unwrap_or(self.slot_duration)
    }

    pub(crate) fn slot_v2(&self, slot: u64) -> SlotV2 {
        SlotV2 {
            number: Some(slot.into()),
            start_date_time: Some(Timestamp::from(self.slot_start(slot))),
        }
    }

    pub(crate) fn epoch_v2(&self, epoch: u64) -> EpochV2 {
        EpochV2 {
            number: Some(epoch.into()),
            start_date_time: Some(Timestamp::from(self.epoch_start(epoch))),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_times_to_slots_and_epochs() {
        let w = Wallclock::new(1_000, Duration::from_secs(12), 32);
        let t = UNIX_EPOCH + Duration::from_secs(1_000 + 12 * 70 + 5);
        assert_eq!(w.slot_at(t), 70);
        assert_eq!(w.epoch_at(t), 2);
        assert_eq!(w.slot_start(70), UNIX_EPOCH + Duration::from_secs(1_000 + 840));
        assert_eq!(
            w.epoch_start(2),
            UNIX_EPOCH + Duration::from_secs(1_000 + 12 * 64)
        );
        assert_eq!(w.slot_at(UNIX_EPOCH), 0);
    }
}
