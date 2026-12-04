use tokio::signal::unix::{SignalKind, signal};

/// Waits for SIGINT or SIGTERM and returns its name for `Caught signal: <name>`
/// lines: `interrupt` or `terminated`. Waits for SIGINT alone when the SIGTERM
/// handler cannot be installed.
pub async fn wait() -> &'static str {
    let Ok(mut term) = signal(SignalKind::terminate()) else {
        let _ = tokio::signal::ctrl_c().await;
        return "interrupt";
    };
    tokio::select! {
        _ = tokio::signal::ctrl_c() => "interrupt",
        _ = term.recv() => "terminated",
    }
}
