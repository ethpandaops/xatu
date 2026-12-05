use std::time::{Duration, SystemTime, UNIX_EPOCH};

use slot_clock::{Slot, SlotClock, SystemTimeSlotClock};
use tokio::sync::broadcast;
use xatu_proto::{
    Timestamp,
    pbjson_types::UInt64Value,
    xatu::{EpochV2, PropagationV2, SlotV2},
};

pub struct Wallclock {
    clock: SystemTimeSlotClock,
    genesis: Duration,
    slot_duration: Duration,
    slots_per_epoch: u64,
    wrap_overflowing_slots: bool,
    slot_tx: broadcast::Sender<u64>,
}

impl Wallclock {
    /// A `slots_per_epoch` of 0 counts as 1. A slot whose start the slot
    /// clock cannot represent starts at the Unix epoch.
    pub fn new(genesis_time: u64, slot_duration: Duration, slots_per_epoch: u64) -> Self {
        let genesis = Duration::from_secs(genesis_time);
        let (slot_tx, _) = broadcast::channel(64);
        Self {
            clock: SystemTimeSlotClock::new(Slot::new(0), genesis, slot_duration),
            genesis,
            slot_duration,
            slots_per_epoch: slots_per_epoch.max(1),
            wrap_overflowing_slots: false,
            slot_tx,
        }
    }

    /// A slot whose start the slot clock cannot represent starts at
    /// `genesis + slot_duration * (slot as u32)` instead of the Unix epoch.
    #[must_use]
    pub fn wrap_overflowing_slots(mut self) -> Self {
        self.wrap_overflowing_slots = true;
        self
    }

    pub fn slots_per_epoch(&self) -> u64 {
        self.slots_per_epoch
    }

    pub fn slot_at(&self, t: SystemTime) -> u64 {
        let since_unix = t.duration_since(UNIX_EPOCH).unwrap_or_default();
        self.clock.slot_of(since_unix).map_or(0, |s| s.as_u64())
    }

    pub fn current_slot(&self) -> u64 {
        self.slot_at(SystemTime::now())
    }

    pub fn epoch_at(&self, t: SystemTime) -> u64 {
        self.epoch_of_slot(self.slot_at(t))
    }

    pub fn epoch_of_slot(&self, slot: u64) -> u64 {
        slot / self.slots_per_epoch
    }

    pub fn current_epoch(&self) -> u64 {
        self.epoch_of_slot(self.current_slot())
    }

    pub fn slot_start(&self, slot: u64) -> SystemTime {
        let offset = self.clock.start_of(Slot::new(slot)).unwrap_or_else(|| {
            if self.wrap_overflowing_slots {
                self.genesis + self.slot_duration * slot as u32
            } else {
                Duration::ZERO
            }
        });
        UNIX_EPOCH + offset
    }

    pub fn slot_end(&self, slot: u64) -> SystemTime {
        self.slot_start(slot.saturating_add(1))
    }

    pub fn epoch_start(&self, epoch: u64) -> SystemTime {
        self.slot_start(epoch.saturating_mul(self.slots_per_epoch))
    }

    pub fn duration_to_next_slot(&self) -> Duration {
        self.clock.duration_to_next_slot().unwrap_or(self.slot_duration)
    }

    pub fn slot_v2(&self, slot: u64, with_number: bool) -> SlotV2 {
        SlotV2 {
            number: with_number.then_some(UInt64Value { value: slot }),
            start_date_time: Some(Timestamp::from(self.slot_start(slot))),
        }
    }

    pub fn epoch_v2(&self, epoch: u64) -> EpochV2 {
        EpochV2 {
            number: Some(UInt64Value { value: epoch }),
            start_date_time: Some(Timestamp::from(self.epoch_start(epoch))),
        }
    }

    pub fn propagation(&self, now: SystemTime, slot: u64) -> PropagationV2 {
        PropagationV2 {
            slot_start_diff: Some(UInt64Value {
                value: millis_since(now, self.slot_start(slot)),
            }),
        }
    }

    pub fn subscribe(&self) -> broadcast::Receiver<u64> {
        self.slot_tx.subscribe()
    }

    /// Sends each new slot number to the subscribers, forever.
    pub async fn run(&self) {
        loop {
            let wait = self
                .clock
                .duration_to_next_slot()
                .unwrap_or(Duration::from_secs(1));
            tokio::time::sleep(wait).await;
            if let Some(slot) = self.clock.now() {
                let _ = self.slot_tx.send(slot.as_u64());
            }
        }
    }
}

/// Milliseconds from `b` to `a`; a negative difference wraps.
pub fn millis_since(a: SystemTime, b: SystemTime) -> u64 {
    match a.duration_since(b) {
        Ok(d) => d.as_millis() as u64,
        Err(e) => (-(e.duration().as_millis() as i64)) as u64,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slot_and_epoch_times_follow_genesis() {
        let w = Wallclock::new(1_606_824_023, Duration::from_secs(12), 32);
        assert_eq!(w.slot_start(1), UNIX_EPOCH + Duration::from_secs(1_606_824_035));
        assert_eq!(
            w.epoch_start(2),
            UNIX_EPOCH + Duration::from_secs(1_606_824_023 + 64 * 12)
        );
        assert_eq!(w.epoch_of_slot(65), 2);
    }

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

    #[test]
    fn negative_millis_wrap() {
        let t = UNIX_EPOCH + Duration::from_secs(10);
        assert_eq!(millis_since(t, t + Duration::from_millis(5)), u64::MAX - 4);
    }
}
