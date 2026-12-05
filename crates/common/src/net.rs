use std::io;

use axum::Router;
use tokio::net::TcpListener;
use tokio_util::task::AbortOnDropHandle;

/// The text of an OS error without the ` (os error N)` suffix and with its
/// first letter lowercased, as in `address already in use`.
pub fn os_error_text(e: &io::Error) -> String {
    let text = e.to_string();
    let text = text.split(" (os error").next().unwrap_or(&text);
    let mut chars = text.chars();
    chars
        .next()
        .map_or_else(String::new, |c| c.to_lowercase().chain(chars).collect())
}

/// Binds `addr` (`host:port`, or `:port` for every interface), failing with
/// `listen tcp <addr>: bind: <reason>`.
pub async fn bind(addr: &str) -> anyhow::Result<TcpListener> {
    TcpListener::bind(crate::metrics::normalize_addr(addr))
        .await
        .map_err(|e| anyhow::anyhow!("listen tcp {addr}: bind: {}", os_error_text(&e)))
}

/// Serves `app` on `listener` in a background task until the returned handle
/// is dropped.
pub fn serve(listener: TcpListener, app: Router) -> AbortOnDropHandle<()> {
    // axum's serve only resolves on shutdown and never with an error.
    AbortOnDropHandle::new(tokio::spawn(crate::logging::in_task_context(async move {
        let _ = axum::serve(listener, app).await;
    })))
}

/// Binds `addr` (`host:port`, or `:port` for every interface) in a background
/// task and serves `app` on it, or calls `on_bind_error` with `addr` and the
/// error when it cannot be bound.
pub fn spawn_server(addr: String, app: Router, on_bind_error: impl FnOnce(&str, io::Error) + Send + 'static) {
    tokio::spawn(async move {
        match TcpListener::bind(crate::metrics::normalize_addr(&addr)).await {
            Ok(listener) => {
                let _ = axum::serve(listener, app).await;
            }
            Err(e) => on_bind_error(&addr, e),
        }
    });
}
