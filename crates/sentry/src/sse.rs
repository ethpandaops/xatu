use std::{
    borrow::Cow,
    time::{Duration, Instant},
};

const BOM: &[u8] = b"\xEF\xBB\xBF";

/// The most bytes of one event the decoder holds before the stream counts as broken.
pub(crate) const MAX_MESSAGE: usize = 16 << 20;

/// The event stream reconnect policy: a failed or dropped stream is retried with exponential backoff
/// (0.5 s growing by 1.5x to 60 s, each delay randomised by ±50%) until 15 minutes after the first
/// attempt; then the error is logged and the stream starts over a second later. A stream that ends
/// cleanly also starts over.
pub(crate) struct Backoff {
    interval: Duration,
    started: Instant,
}

impl Backoff {
    const INITIAL: Duration = Duration::from_millis(500);
    const MAX: Duration = Duration::from_secs(60);
    const MAX_ELAPSED: Duration = Duration::from_mins(15);
    const MULTIPLIER: f64 = 1.5;

    pub(crate) const fn new(now: Instant) -> Self {
        Self {
            interval: Self::INITIAL,
            started: now,
        }
    }

    pub(crate) fn next(&mut self, now: Instant) -> Option<Duration> {
        if now.saturating_duration_since(self.started) > Self::MAX_ELAPSED {
            return None;
        }
        let current = self.interval;
        self.interval = current.mul_f64(Self::MULTIPLIER).min(Self::MAX);
        Some(current.mul_f64(0.5 + rand::random::<f64>()))
    }
}

pub(crate) struct Message {
    pub(crate) event: String,
    pub(crate) data: String,
}

#[derive(Default)]
pub(crate) struct Decoder {
    buf: Vec<u8>,
    pos: usize,
    started: bool,
    event: String,
    data: String,
}

impl Decoder {
    pub(crate) fn push(&mut self, chunk: &[u8]) {
        self.buf.drain(..self.pos);
        self.pos = 0;
        self.buf.extend_from_slice(chunk);
        if !self.started && self.buf.len() >= BOM.len() {
            self.started = true;
            if self.buf.starts_with(BOM) {
                self.pos = BOM.len();
            }
        }
    }

    /// Whether the event being decoded has outgrown [`MAX_MESSAGE`].
    pub(crate) fn overflowed(&self) -> bool {
        self.buf.len() - self.pos + self.data.len() > MAX_MESSAGE
    }

    pub(crate) fn next_message(&mut self) -> Option<Message> {
        loop {
            let rest = &self.buf[self.pos..];
            let end = memchr::memchr2(b'\n', b'\r', rest)?;
            let next = match (rest[end], rest.get(end + 1)) {
                (b'\r', None) => return None,
                (b'\r', Some(b'\n')) => end + 2,
                _ => end + 1,
            };
            let start = self.pos;
            self.pos += next;
            let bytes = &self.buf[start..start + end];
            let line =
                std::str::from_utf8(bytes).map_or_else(|_| String::from_utf8_lossy(bytes), Cow::Borrowed);
            if line.is_empty() {
                if self.data.is_empty() {
                    self.event.clear();
                    continue;
                }
                self.data.pop();
                let event = match std::mem::take(&mut self.event) {
                    e if e.is_empty() => "message".to_string(),
                    e => e,
                };
                return Some(Message {
                    event,
                    data: std::mem::take(&mut self.data),
                });
            }
            let (name, value) = match line.find(':') {
                Some(0) => continue,
                Some(i) => (
                    &line[..i],
                    line[i + 1..].strip_prefix(' ').unwrap_or(&line[i + 1..]),
                ),
                None => (&*line, ""),
            };
            match name {
                "event" => value.clone_into(&mut self.event),
                "data" => {
                    self.data.reserve(value.len() + 1);
                    self.data.push_str(value);
                    self.data.push('\n');
                }
                _ => {}
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn backoff_grows_and_gives_up_after_fifteen_minutes() {
        let start = Instant::now();
        let mut now = start;
        let mut backoff = Backoff::new(start);
        let mut delays = Vec::new();
        while let Some(delay) = backoff.next(now) {
            delays.push(delay);
            now += delay;
        }
        let elapsed = now - start;
        assert!(delays[0] >= Duration::from_millis(250) && delays[0] <= Duration::from_millis(750));
        assert!(delays.iter().all(|d| *d <= Duration::from_secs(90)));
        assert!(
            elapsed > Duration::from_mins(15) && elapsed <= Duration::from_mins(15) + Duration::from_secs(90)
        );
        assert!((15..=45).contains(&delays.len()), "{} attempts", delays.len());
    }

    const STREAM: &[u8] = b"\xEF\xBB\xBF: keepalive\r\n\r\nevent: attestation\r\ndata: {\"a\":1}\r\n\r\nevent:head\rdata:x\rdata: y\r\rid: 7\nevent: ignored\n\ndata: plain\n\n";

    fn decode(chunks: &[&[u8]]) -> Vec<(String, String)> {
        let mut d = Decoder::default();
        let mut out = Vec::new();
        for c in chunks {
            d.push(c);
            while let Some(m) = d.next_message() {
                out.push((m.event, m.data));
            }
        }
        out
    }

    #[test]
    fn an_event_without_an_end_overflows() {
        let mut d = Decoder::default();
        d.push(b"event: head\ndata: ");
        d.push(&vec![b'x'; MAX_MESSAGE - b"data: ".len()]);
        assert!(d.next_message().is_none());
        assert!(!d.overflowed());
        d.push(b"x");
        assert!(d.overflowed());

        let mut d = Decoder::default();
        let line = vec![b'x'; 1 << 20];
        for _ in 0..32 {
            d.push(&line);
            d.push(b"\ndata: ");
            assert!(d.next_message().is_none());
        }
        assert!(d.overflowed());
    }

    #[test]
    fn decodes_events_split_at_any_byte() {
        let expected = vec![
            ("attestation".to_string(), "{\"a\":1}".to_string()),
            ("head".to_string(), "x\ny".to_string()),
            ("message".to_string(), "plain".to_string()),
        ];
        assert_eq!(decode(&[STREAM]), expected);
        let bytes: Vec<&[u8]> = STREAM.chunks(1).collect();
        assert_eq!(decode(&bytes), expected);
        for split in 1..STREAM.len() {
            let (a, b) = STREAM.split_at(split);
            assert_eq!(decode(&[a, b]), expected, "split at {split}");
        }
    }
}
