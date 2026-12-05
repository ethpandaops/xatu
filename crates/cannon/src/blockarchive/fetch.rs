use std::{
    collections::HashMap,
    fmt,
    future::Future,
    sync::{Arc, Mutex},
    time::Instant,
};

use anyhow::Result;
use futures::{
    FutureExt, StreamExt,
    future::{BoxFuture, Shared},
};
use moka::{future::Cache, policy::EvictionPolicy};
use tokio::time::timeout_at;

use super::e2store::{FileIndex, indexed_entries};
use crate::config::BlockArchiveConfig;

const INDEX_CACHE_SIZE: u64 = 16;

#[derive(Clone, Debug)]
pub(super) enum FetchError {
    Corrupt(String),
    Missing(String),
    Unreachable(String),
    NotCanonical(String),
    Beacon(String),
    BeaconMissing(u64),
    Other(String),
}

impl fmt::Display for FetchError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Corrupt(e) => write!(f, "corrupt archive file: {e}"),
            Self::Missing(e) => write!(f, "archive file not found: {e}"),
            Self::Unreachable(e) => write!(f, "archive unreachable: {e}"),
            Self::NotCanonical(e) => write!(f, "era window is not the beacon node's canonical chain: {e}"),
            Self::Beacon(e) => write!(f, "beacon node lookup failed: {e}"),
            Self::BeaconMissing(slot) => write!(f, "beacon node has no block at slot {slot}"),
            Self::Other(e) => f.write_str(e),
        }
    }
}

impl FetchError {
    pub(super) fn context(self, prefix: &str) -> Self {
        let wrap = |e: String| format!("{prefix}: {e}");
        match self {
            Self::Corrupt(e) => Self::Corrupt(wrap(e)),
            Self::Missing(e) => Self::Missing(wrap(e)),
            Self::Unreachable(e) => Self::Unreachable(wrap(e)),
            Self::NotCanonical(e) => Self::NotCanonical(wrap(e)),
            Self::Beacon(e) => Self::Beacon(wrap(e)),
            Self::Other(e) => Self::Other(wrap(e)),
            missing @ Self::BeaconMissing(_) => missing,
        }
    }
}

pub(super) struct Group<T: Clone + Send + Sync + 'static> {
    inflight: Mutex<HashMap<String, Shared<BoxFuture<'static, T>>>>,
}

impl<T: Clone + Send + Sync + 'static> Group<T> {
    pub(super) fn new() -> Self {
        Self {
            inflight: Mutex::new(HashMap::new()),
        }
    }

    pub(super) fn run<F>(
        self: &Arc<Self>,
        key: &str,
        failed: T,
        make: impl FnOnce() -> F,
    ) -> Shared<BoxFuture<'static, T>>
    where
        F: Future<Output = T> + Send + 'static,
    {
        let mut inflight = self
            .inflight
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(running) = inflight.get(key) {
            return running.clone();
        }
        let group = Arc::clone(self);
        let owned = key.to_string();
        let flight = make();
        let task = tokio::spawn(xatu_common::logging::in_task_context(async move {
            let out = flight.await;
            group
                .inflight
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .remove(&owned);
            out
        }));
        let shared = async move { task.await.unwrap_or(failed) }.boxed().shared();
        inflight.insert(key.to_string(), shared.clone());
        shared
    }
}

pub(super) struct Remote {
    client: reqwest::Client,
    base: String,
    indexes: Cache<String, Arc<FileIndex>>,
}

impl Remote {
    pub(super) fn new(cfg: &BlockArchiveConfig) -> Result<Self> {
        let mut headers = reqwest::header::HeaderMap::new();
        headers.insert(
            reqwest::header::USER_AGENT,
            reqwest::header::HeaderValue::from_static("xatu-cannon"),
        );
        for (k, v) in &cfg.headers {
            headers.insert(
                reqwest::header::HeaderName::from_bytes(k.as_bytes())?,
                reqwest::header::HeaderValue::from_str(v)?,
            );
        }
        Ok(Self {
            client: reqwest::Client::builder().default_headers(headers).build()?,
            base: cfg.url.trim_end_matches('/').to_string(),
            indexes: Cache::builder()
                .max_capacity(INDEX_CACHE_SIZE)
                .eviction_policy(EvictionPolicy::lru())
                .build(),
        })
    }

    pub(super) fn file_url(&self, name: &str) -> String {
        format!("{}/{name}", self.base)
    }

    pub(super) async fn forget_index(&self, name: &str) {
        self.indexes.invalidate(name).await;
    }

    pub(super) async fn entries(
        &self,
        name: &str,
        idx: &FileIndex,
        typ: u16,
        first: u64,
        last: u64,
        deadline: Instant,
    ) -> (std::result::Result<HashMap<u64, Vec<u8>>, FetchError>, u64) {
        let Some((lo, hi)) = idx.slots.span(first, last, idx.end) else {
            return (Ok(HashMap::new()), 0);
        };
        let buf = match self.get_range(&self.file_url(name), lo, hi - 1, deadline).await {
            Ok(buf) => buf,
            Err(e) => return (Err(e), 0),
        };
        let size = buf.len() as u64;
        let raw = indexed_entries(&idx.slots, typ, first, last, &buf, lo)
            .map_err(|e| FetchError::Corrupt(format!("{name}: {e:#}")));
        (raw, size)
    }

    pub(super) async fn index(
        &self,
        name: &str,
        tail_size: u64,
        deadline: Instant,
        parse: impl FnOnce(&[u8], u64) -> Result<FileIndex> + Send,
    ) -> std::result::Result<Arc<FileIndex>, FetchError> {
        self.indexes
            .try_get_with(name.to_string(), async {
                let (tail, size) = self.get_tail(&self.file_url(name), tail_size, deadline).await?;
                parse(&tail, size)
                    .map(Arc::new)
                    .map_err(|e| FetchError::Corrupt(format!("{name}: {e:#}")))
            })
            .await
            .map_err(|e| (*e).clone())
    }

    pub(super) async fn get(
        &self,
        target: &str,
        range: Option<String>,
    ) -> std::result::Result<reqwest::Response, FetchError> {
        let mut req = self.client.get(target);
        if let Some(range) = range {
            req = req.header(reqwest::header::RANGE, range);
        }
        req.send()
            .await
            .map_err(|e| FetchError::Unreachable(e.without_url().to_string()))
    }

    pub(super) async fn get_tail(
        &self,
        target: &str,
        n: u64,
        deadline: Instant,
    ) -> std::result::Result<(Vec<u8>, u64), FetchError> {
        let read = async {
            let rsp = self.get(target, Some(format!("bytes=-{n}"))).await?;
            match rsp.status() {
                reqwest::StatusCode::PARTIAL_CONTENT => {
                    let header = content_range(&rsp);
                    let parsed = parse_content_range(&header);
                    let Some((first, last, size)) = parsed.filter(|(_, last, size)| *last + 1 == *size)
                    else {
                        return Err(FetchError::Unreachable(format!(
                            "unexpected Content-Range {header:?} for the last {n} bytes"
                        )));
                    };
                    if last - first + 1 != n {
                        return Err(FetchError::Corrupt(format!(
                            "file of {size} bytes is shorter than its {n} byte index"
                        )));
                    }
                    let tail = read_body(rsp, 0, n)
                        .await
                        .map_err(|e| FetchError::Unreachable(format!("failed to read file tail: {e}")))?;
                    Ok((tail, size))
                }
                reqwest::StatusCode::OK => {
                    let size = rsp.content_length().unwrap_or(0);
                    if size < n {
                        return Err(FetchError::Corrupt(format!(
                            "file of {size} bytes is shorter than its {n} byte index"
                        )));
                    }
                    let tail = read_body(rsp, size - n, n)
                        .await
                        .map_err(|e| FetchError::Unreachable(format!("failed to read file tail: {e}")))?;
                    Ok((tail, size))
                }
                status => Err(status_error(status, target)),
            }
        };
        timeout_at(deadline.into(), read)
            .await
            .unwrap_or_else(|_| Err(FetchError::Unreachable("context deadline exceeded".into())))
    }

    async fn get_range(
        &self,
        target: &str,
        first: u64,
        last: u64,
        deadline: Instant,
    ) -> std::result::Result<Vec<u8>, FetchError> {
        let read = async {
            let rsp = self.get(target, Some(format!("bytes={first}-{last}"))).await?;
            let skip = match rsp.status() {
                reqwest::StatusCode::PARTIAL_CONTENT => {
                    let header = content_range(&rsp);
                    if !header.starts_with(&format!("bytes {first}-{last}/")) {
                        return Err(FetchError::Unreachable(format!(
                            "unexpected Content-Range {header:?} for bytes {first}-{last}"
                        )));
                    }
                    0
                }
                reqwest::StatusCode::OK => first,
                status => return Err(status_error(status, target)),
            };
            read_body(rsp, skip, last - first + 1)
                .await
                .map_err(|e| FetchError::Unreachable(format!("failed to read range: {e}")))
        };
        timeout_at(deadline.into(), read)
            .await
            .unwrap_or_else(|_| Err(FetchError::Unreachable("context deadline exceeded".into())))
    }
}

fn content_range(rsp: &reqwest::Response) -> String {
    rsp.headers()
        .get(reqwest::header::CONTENT_RANGE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default()
        .to_string()
}

fn parse_content_range(header: &str) -> Option<(u64, u64, u64)> {
    let (range, size) = header.strip_prefix("bytes ")?.split_once('/')?;
    let (first, last) = range.split_once('-')?;
    Some((first.parse().ok()?, last.parse().ok()?, size.parse().ok()?))
}

fn status_error(status: reqwest::StatusCode, target: &str) -> FetchError {
    let name = target.rsplit_once('/').map_or("", |(_, name)| name);
    let file = format!("{}/{name}", xatu_common::redact::origin(target));
    if matches!(status, reqwest::StatusCode::NOT_FOUND | reqwest::StatusCode::GONE) {
        return FetchError::Missing(file);
    }
    FetchError::Unreachable(format!("unexpected status {} for {file}", status.as_u16()))
}

async fn read_body(rsp: reqwest::Response, mut skip: u64, len: u64) -> std::result::Result<Vec<u8>, String> {
    let mut out = Vec::with_capacity(usize::try_from(len).unwrap_or(0));
    let mut stream = rsp.bytes_stream();
    while (out.len() as u64) < len {
        let Some(chunk) = stream.next().await else {
            return Err("unexpected EOF".into());
        };
        let chunk = chunk.map_err(|e| e.to_string())?;
        let mut data = chunk.as_ref();
        if skip > 0 {
            let n = skip.min(data.len() as u64);
            skip -= n;
            data = &data[n as usize..];
        }
        let want = (len - out.len() as u64).min(data.len() as u64) as usize;
        out.extend_from_slice(&data[..want]);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_flight_nobody_awaited_is_not_reused() {
        let group = Arc::new(Group::new());
        let (done, finished) = tokio::sync::oneshot::channel();
        drop(group.run("era", 0, || async move {
            let _ = done.send(());
            1
        }));
        finished.await.unwrap();

        let next = group.run("era", 0, || async { 2 });

        assert_eq!(next.await, 2);
        assert!(group.inflight.lock().unwrap().is_empty());
    }
}
