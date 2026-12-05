use std::time::Duration;

use rsntp::{AsyncSntpClient, SntpDuration, SynchronizationError};
use tokio_util::sync::CancellationToken;

/// rsntp's own reply timeout, for callers that keep its default.
pub const DEFAULT_TIMEOUT: Duration = Duration::from_secs(3);

/// Asks the SNTP `server` for the time once, waiting up to `timeout` for the
/// reply, and returns the clock offset: the server clock minus the local
/// clock, negative when the local clock is ahead.
pub async fn offset(server: &str, timeout: Duration) -> Result<SntpDuration, SynchronizationError> {
    let mut client = AsyncSntpClient::new();
    client.set_timeout(timeout);
    Ok(client.synchronize(server).await?.clock_offset())
}

/// `offset` in milliseconds, rounded to the nearest one, halves away from zero.
pub fn round_millis(offset: SntpDuration) -> i64 {
    (offset.as_secs_f64() * 1000.0).round() as i64
}

/// Runs `sync` every `period`, the first time at once, until `cancel` is
/// cancelled. A `sync` already running when `cancel` is cancelled finishes.
pub async fn every<F, Fut>(period: Duration, cancel: &CancellationToken, mut sync: F)
where
    F: FnMut() -> Fut,
    Fut: Future<Output = ()>,
{
    let mut ticker = tokio::time::interval(period);
    while cancel.run_until_cancelled(ticker.tick()).await.is_some() {
        sync().await;
    }
}
