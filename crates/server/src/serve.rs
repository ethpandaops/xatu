use std::{
    future::Future,
    pin::pin,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};

use futures::StreamExt;
use http_body_util::BodyExt;
use hyper::{Request, body::Incoming, server::conn::http2};
use hyper_util::rt::{TokioExecutor, TokioIo, TokioTimer};
use rand::Rng;
use tokio::{net::TcpStream, sync::Notify};
use tonic::{
    body::Body,
    codegen::Service,
    service::Routes,
    transport::server::{Connected, TcpIncoming},
};

use crate::config::KeepaliveParams;

const DEFAULT_KEEPALIVE_TIMEOUT: Duration = Duration::from_secs(20);

// The heads-up GOAWAY is followed by the final one after the client acks its ping or after 5 seconds, and
// the connection closes once its last RPC ends. h2 waits for the ack indefinitely, so a client that has
// stopped reading would otherwise hold the connection, and the server's shutdown, open forever.
const GOAWAY_PING_TIMEOUT: Duration = Duration::from_secs(5);

// hyper drops a response body, which ends its RPC, after queueing its last frames and before the
// connection writes them, so a connection closed as soon as its last RPC ends is first driven for up to
// this long to write them.
const FINAL_FRAMES_TIMEOUT: Duration = Duration::from_secs(1);

#[derive(Default)]
struct Activity {
    active: AtomicUsize,
    changed: Notify,
}

struct Active(Arc<Activity>);

impl Active {
    fn start(activity: &Arc<Activity>) -> Self {
        activity.active.fetch_add(1, Ordering::SeqCst);
        activity.changed.notify_waiters();
        Self(activity.clone())
    }
}

impl Drop for Active {
    fn drop(&mut self) {
        self.0.active.fetch_sub(1, Ordering::SeqCst);
        self.0.changed.notify_waiters();
    }
}

async fn idle_for(activity: &Activity, limit: Duration) {
    loop {
        let mut changed = pin!(activity.changed.notified());
        changed.as_mut().enable();
        if activity.active.load(Ordering::SeqCst) == 0 {
            tokio::select! {
                () = tokio::time::sleep(limit) => return,
                () = changed => {}
            }
        } else {
            changed.await;
        }
    }
}

fn with_jitter(age: Duration) -> Duration {
    let r = age.as_nanos() / 10;
    if r == 0 {
        return age;
    }
    let r = i128::try_from(r).unwrap_or(i128::MAX / 4);
    let j = rand::rng().random_range(-r..r);
    let nanos = i128::try_from(age.as_nanos()).unwrap_or(i128::MAX / 2) + j;
    Duration::from_nanos(u64::try_from(nanos).unwrap_or(u64::MAX))
}

async fn close_when_drained(after: Option<Duration>, activity: &Activity) {
    match after {
        Some(after) => {
            tokio::time::sleep(after).await;
            idle_for(activity, Duration::ZERO).await;
        }
        None => std::future::pending().await,
    }
}

async fn sleep_or_pending(d: Option<Duration>) {
    match d {
        Some(d) => tokio::time::sleep(d).await,
        None => std::future::pending().await,
    }
}

fn serve_connection(
    io: TcpStream,
    routes: Routes,
    builder: http2::Builder<TokioExecutor>,
    limits: KeepaliveParams,
    mut stop: tokio::sync::watch::Receiver<()>,
) {
    let info = io.connect_info();
    let activity = Arc::new(Activity::default());
    let svc_activity = activity.clone();
    let svc = hyper::service::service_fn(move |mut req: Request<Incoming>| {
        let active = Active::start(&svc_activity);
        req.extensions_mut().insert(info.clone());
        let mut routes = routes.clone();
        xatu_common::logging::in_task_context(async move {
            let res = routes.call(req.map(Body::new)).await?;
            Ok::<_, std::convert::Infallible>(res.map(|body| {
                Body::new(body.map_err(move |e| {
                    let _active = &active;
                    e
                }))
            }))
        })
    });
    tokio::spawn(xatu_common::logging::in_task_context(async move {
        let mut conn = pin!(builder.serve_connection(TokioIo::new(io), svc));
        let mut age = pin!(sleep_or_pending(limits.max_connection_age.map(with_jitter)));
        let mut grace = pin!(sleep_or_pending(None));
        let mut idle = pin!(async {
            match limits.max_connection_idle {
                Some(limit) => idle_for(&activity, limit).await,
                None => std::future::pending().await,
            }
        });
        let mut drained = pin!(close_when_drained(None, &activity));
        let mut draining = false;
        let mut idle_done = false;
        let mut stopping = false;
        loop {
            tokio::select! {
                rv = &mut conn => {
                    if let Err(e) = rv {
                        tracing::debug!(component = "server", error = %e, "failed serving connection");
                    }
                    break;
                }
                () = &mut age => {
                    age.set(sleep_or_pending(None));
                    grace.set(sleep_or_pending(limits.max_connection_age_grace));
                }
                () = &mut grace => break,
                () = &mut drained => {
                    let _ = tokio::time::timeout(FINAL_FRAMES_TIMEOUT, &mut conn).await;
                    break;
                }
                () = &mut idle, if !idle_done => {
                    idle_done = true;
                }
                _ = stop.changed(), if !stopping => {
                    stopping = true;
                }
            }
            conn.as_mut().graceful_shutdown();
            if !draining {
                draining = true;
                drained.set(close_when_drained(Some(GOAWAY_PING_TIMEOUT), &activity));
            }
        }
    }));
}

/// Serves `routes` over HTTP/2 like tonic's server, adding
/// `MaxConnectionIdle`, which tonic does not implement: a connection with no
/// active RPC for that long is sent a GOAWAY and closed.
pub async fn serve(
    routes: Routes,
    incoming: TcpIncoming,
    limits: KeepaliveParams,
    shutdown: impl Future<Output = ()>,
) {
    let mut builder = http2::Builder::new(TokioExecutor::new());
    builder
        .timer(TokioTimer::new())
        .initial_connection_window_size(None)
        .initial_stream_window_size(None)
        .max_concurrent_streams(None)
        .keep_alive_interval(limits.time)
        .keep_alive_timeout(limits.timeout.unwrap_or(DEFAULT_KEEPALIVE_TIMEOUT))
        .adaptive_window(false)
        .max_pending_accept_reset_streams(None)
        .max_local_error_reset_streams(None)
        .max_frame_size(None);
    let (stop_tx, stop_rx) = tokio::sync::watch::channel(());
    {
        let mut shutdown = pin!(shutdown);
        let mut incoming = pin!(incoming);
        loop {
            tokio::select! {
                () = &mut shutdown => break,
                io = incoming.next() => match io {
                    Some(Ok(io)) => serve_connection(io, routes.clone(), builder.clone(), limits, stop_rx.clone()),
                    Some(Err(e)) => tracing::trace!(component = "server", error = %e, "error accepting connection"),
                    None => break,
                },
            }
        }
    }
    let _ = stop_tx.send(());
    drop(stop_rx);
    stop_tx.closed().await;
}
