use std::time::{Duration, SystemTime, UNIX_EPOCH};

use slot_clock::{ManualSlotClock, Slot, SlotClock};
use tokio::sync::broadcast;
use xatu_proto::{
    Timestamp,
    pbjson_types::UInt64Value,
    xatu::{EpochV2, PropagationV2, SlotV2},
};

/// Where a [`Wallclock`] reads the current time.
#[derive(Clone, Copy, Debug)]
pub enum Clock {
    System,
    /// `start` at the tokio instant `anchor`, advancing with `tokio::time`, so
    /// a paused tokio test clock also pauses this clock.
    Tokio {
        start: SystemTime,
        anchor: tokio::time::Instant,
    },
}

impl Clock {
    /// A [`Clock::Tokio`] that reads `start` now.
    pub fn tokio_from(start: SystemTime) -> Self {
        Self::Tokio {
            start,
            anchor: tokio::time::Instant::now(),
        }
    }

    pub fn now(&self) -> SystemTime {
        match self {
            Self::System => SystemTime::now(),
            Self::Tokio { start, anchor } => *start + anchor.elapsed(),
        }
    }
}

pub struct Wallclock {
    clock: ManualSlotClock,
    now: Clock,
    genesis: Duration,
    slot_duration: Duration,
    slots_per_epoch: u64,
    slot_starts: SlotStarts,
    slot_tx: broadcast::Sender<u64>,
}

#[derive(Clone, Copy)]
enum SlotStarts {
    SlotClockOrUnixEpoch,
    SlotClockOrWrapped,
    SaturatingMillis,
}

impl Wallclock {
    /// A `slots_per_epoch` of 0 counts as 1. A slot whose start the slot
    /// clock cannot represent starts at the Unix epoch.
    pub fn new(genesis_time: u64, slot_duration: Duration, slots_per_epoch: u64) -> Self {
        Self::with_clock(genesis_time, slot_duration, slots_per_epoch, Clock::System)
    }

    /// A [`Wallclock::new`] that reads the current time from `now`.
    pub fn with_clock(genesis_time: u64, slot_duration: Duration, slots_per_epoch: u64, now: Clock) -> Self {
        let genesis = Duration::from_secs(genesis_time);
        let (slot_tx, _) = broadcast::channel(64);
        Self {
            clock: ManualSlotClock::new(Slot::new(0), genesis, slot_duration),
            now,
            genesis,
            slot_duration,
            slots_per_epoch: slots_per_epoch.max(1),
            slot_starts: SlotStarts::SlotClockOrUnixEpoch,
            slot_tx,
        }
    }

    /// A slot whose start the slot clock cannot represent starts at
    /// `genesis + slot_duration * (slot as u32)` instead of the Unix epoch.
    #[must_use]
    pub fn wrap_overflowing_slots(mut self) -> Self {
        self.slot_starts = SlotStarts::SlotClockOrWrapped;
        self
    }

    /// Slot starts count whole milliseconds since the Unix epoch and saturate
    /// at `u64::MAX` milliseconds instead of following the slot clock.
    #[must_use]
    pub fn saturate_slot_starts(mut self) -> Self {
        self.slot_starts = SlotStarts::SaturatingMillis;
        self
    }

    pub fn slots_per_epoch(&self) -> u64 {
        self.slots_per_epoch
    }

    pub fn slot_at(&self, t: SystemTime) -> u64 {
        let since_unix = t.duration_since(UNIX_EPOCH).unwrap_or_default();
        self.clock.slot_of(since_unix).map_or(0, |s| s.as_u64())
    }

    pub fn now(&self) -> SystemTime {
        self.now.now()
    }

    pub fn current_slot(&self) -> u64 {
        self.slot_at(self.now())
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
        UNIX_EPOCH + self.slot_offset(slot)
    }

    /// The start of `slot` as the time since the Unix epoch.
    pub fn slot_offset(&self, slot: u64) -> Duration {
        match self.slot_starts {
            SlotStarts::SlotClockOrUnixEpoch => {
                self.clock.start_of(Slot::new(slot)).unwrap_or(Duration::ZERO)
            }
            SlotStarts::SlotClockOrWrapped => self
                .clock
                .start_of(Slot::new(slot))
                .unwrap_or_else(|| self.genesis + self.slot_duration * slot as u32),
            SlotStarts::SaturatingMillis => {
                let slot_ms = u64::try_from(self.slot_duration.as_millis()).unwrap_or(u64::MAX);
                Duration::from_millis(
                    self.genesis
                        .as_secs()
                        .saturating_mul(1000)
                        .saturating_add(slot.saturating_mul(slot_ms)),
                )
            }
        }
    }

    pub fn slot_end(&self, slot: u64) -> SystemTime {
        self.slot_start(slot.saturating_add(1))
    }

    pub fn epoch_start(&self, epoch: u64) -> SystemTime {
        UNIX_EPOCH + self.epoch_offset(epoch)
    }

    /// The start of `epoch` as the time since the Unix epoch.
    pub fn epoch_offset(&self, epoch: u64) -> Duration {
        self.slot_offset(epoch.saturating_mul(self.slots_per_epoch))
    }

    fn since_unix_epoch(&self) -> Option<Duration> {
        self.now().duration_since(UNIX_EPOCH).ok()
    }

    fn next_slot_in(&self) -> Option<Duration> {
        self.since_unix_epoch()
            .and_then(|now| self.clock.duration_to_next_slot_from(now))
    }

    pub fn duration_to_next_slot(&self) -> Duration {
        self.next_slot_in().unwrap_or(self.slot_duration)
    }

    /// `None` when the slot clock cannot tell the time to the next epoch.
    pub fn duration_to_next_epoch(&self) -> Option<Duration> {
        self.since_unix_epoch()
            .and_then(|now| self.clock.duration_to_next_epoch_from(now, self.slots_per_epoch))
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
            let wait = self.next_slot_in().unwrap_or(Duration::from_secs(1));
            tokio::time::sleep(wait).await;
            if let Some(slot) = self.since_unix_epoch().and_then(|now| self.clock.slot_of(now)) {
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

    #[tokio::test(start_paused = true)]
    async fn next_epoch_is_counted_from_the_current_time() {
        let start = UNIX_EPOCH + Duration::from_secs(1_000 + 2 * 384 + 100);
        let w = Wallclock::with_clock(1_000, Duration::from_secs(12), 32, Clock::tokio_from(start));
        assert_eq!(w.duration_to_next_epoch(), Some(Duration::from_secs(284)));
        tokio::time::advance(Duration::from_secs(300)).await;
        assert_eq!(w.duration_to_next_epoch(), Some(Duration::from_secs(368)));
    }

    #[test]
    fn saturated_slot_starts_count_milliseconds() {
        let w = Wallclock::new(1_000, Duration::from_millis(6_000), 32).saturate_slot_starts();
        assert_eq!(w.slot_offset(3), Duration::from_secs(1_018));
        assert_eq!(w.epoch_offset(1), Duration::from_secs(1_000 + 32 * 6));
        assert_eq!(w.slot_offset(1 << 40), Duration::from_secs(1_000 + (1 << 40) * 6));
        assert_eq!(w.epoch_offset(u64::MAX), Duration::from_millis(u64::MAX));
    }

    #[test]
    fn negative_millis_wrap() {
        let t = UNIX_EPOCH + Duration::from_secs(10);
        assert_eq!(millis_since(t, t + Duration::from_millis(5)), u64::MAX - 4);
    }
}
