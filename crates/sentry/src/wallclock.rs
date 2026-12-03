use std::time::{Duration, SystemTime, UNIX_EPOCH};

use slot_clock::{SlotClock, SystemTimeSlotClock};
use tokio::sync::broadcast;
use types::Slot;
use xatu_proto::{
    Timestamp,
    pbjson_types::UInt64Value,
    xatu::{EpochV2, PropagationV2, SlotV2},
};

pub(crate) struct Wallclock {
    clock: SystemTimeSlotClock,
    slots_per_epoch: u64,
    slot_tx: broadcast::Sender<u64>,
}

impl Wallclock {
    pub(crate) fn new(genesis_time: u64, slot_duration: Duration, slots_per_epoch: u64) -> Self {
        let clock = SystemTimeSlotClock::new(Slot::new(0), Duration::from_secs(genesis_time), slot_duration);
        let (slot_tx, _) = broadcast::channel(64);
        Self {
            clock,
            slots_per_epoch: slots_per_epoch.max(1),
            slot_tx,
        }
    }

    pub(crate) fn slots_per_epoch(&self) -> u64 {
        self.slots_per_epoch
    }

    pub(crate) fn slot_start(&self, slot: u64) -> SystemTime {
        UNIX_EPOCH + self.clock.start_of(Slot::new(slot)).unwrap_or_default()
    }

    pub(crate) fn epoch_start(&self, epoch: u64) -> SystemTime {
        self.slot_start(epoch.saturating_mul(self.slots_per_epoch))
    }

    pub(crate) fn epoch_of_slot(&self, slot: u64) -> u64 {
        slot / self.slots_per_epoch
    }

    pub(crate) fn current_slot(&self) -> u64 {
        self.clock.now().map_or(0, |s| s.as_u64())
    }

    pub(crate) fn current_epoch(&self) -> u64 {
        self.epoch_of_slot(self.current_slot())
    }

    pub(crate) fn slot_v2(&self, slot: u64, with_number: bool) -> SlotV2 {
        SlotV2 {
            number: with_number.then_some(UInt64Value { value: slot }),
            start_date_time: Some(Timestamp::from(self.slot_start(slot))),
        }
    }

    pub(crate) fn epoch_v2(&self, epoch: u64) -> EpochV2 {
        EpochV2 {
            number: Some(UInt64Value { value: epoch }),
            start_date_time: Some(Timestamp::from(self.epoch_start(epoch))),
        }
    }

    pub(crate) fn propagation(&self, now: SystemTime, slot: u64) -> PropagationV2 {
        PropagationV2 {
            slot_start_diff: Some(UInt64Value {
                value: millis_since(now, self.slot_start(slot)),
            }),
        }
    }

    pub(crate) fn subscribe(&self) -> broadcast::Receiver<u64> {
        self.slot_tx.subscribe()
    }

    pub(crate) async fn run(&self) {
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

// Go's `uint64(a.Sub(b).Milliseconds())`: negative differences wrap.
pub(crate) fn millis_since(a: SystemTime, b: SystemTime) -> u64 {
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
    fn negative_millis_wrap_like_go() {
        let t = UNIX_EPOCH + Duration::from_secs(10);
        assert_eq!(millis_since(t, t + Duration::from_millis(5)), u64::MAX - 4);
    }
}
