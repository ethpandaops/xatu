use std::io;

use axum::Router;
use tokio::net::TcpListener;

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

/// `listen tcp <addr>: bind: <reason>`, the error for an address that cannot
/// be bound.
pub fn bind_error(addr: &str, e: &io::Error) -> String {
    format!("listen tcp {addr}: bind: {}", os_error_text(e))
}

/// Binds `addr` (`host:port`, or `:port` for every interface), failing with
/// [`bind_error`].
pub async fn bind(addr: &str) -> anyhow::Result<TcpListener> {
    TcpListener::bind(crate::metrics::normalize_addr(addr))
        .await
        .map_err(|e| anyhow::anyhow!(bind_error(addr, &e)))
}

/// Serves `app` on `listener` in a background task.
pub fn serve(listener: TcpListener, app: Router) {
    // axum's serve only resolves on shutdown and never with an error.
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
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

/// [`spawn_server`] that exits the process through [`crate::logging::fatal`]
/// with [`bind_error`] when `addr` cannot be bound.
pub fn spawn_server_or_exit(addr: String, app: Router) {
    spawn_server(addr, app, |addr, e| crate::logging::fatal(&bind_error(addr, &e)));
}
