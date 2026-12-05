use std::{
    collections::{HashMap, HashSet},
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    time::{Duration, Instant},
};

use anyhow::{Result, anyhow};
use futures::StreamExt;
use regex::bytes::Regex;
use serde::Deserialize;

use super::{
    MODULE,
    fetch::{Group, Remote},
};
use crate::config::BlockArchiveConfig;

const ERA_SUFFIX: &str = ".era";
const SIDECAR_SUFFIX: &str = ".envelopes.e2s";
const LISTING_TIMEOUT: Duration = Duration::from_secs(30);
const MAX_LISTING_SIZE: usize = 64 << 20;
const MAX_LISTING_PAGES: usize = 1000;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct EraFile {
    pub(super) name: String,
    pub(super) envelopes: Option<String>,
}

pub(super) struct Listing {
    re: Regex,
    eras: HashMap<u64, String>,
    sidecars: HashSet<String>,
}

impl Listing {
    pub(super) fn new(network: &str) -> Result<Self> {
        let re = Regex::new(&format!(
            r"(?:^|[^A-Za-z0-9_-])({}-(\d{{5,}})-[0-9a-f]{{8}})({}|{})",
            regex::escape(network),
            regex::escape(SIDECAR_SUFFIX),
            regex::escape(ERA_SUFFIX)
        ))
        .map_err(|e| anyhow!("invalid era listing pattern: {e}"))?;
        Ok(Self {
            re,
            eras: HashMap::new(),
            sidecars: HashSet::new(),
        })
    }

    pub(super) fn add(&mut self, body: &[u8]) {
        for caps in self.re.captures_iter(body) {
            let (Some(whole), Some(basename), Some(era), Some(suffix)) =
                (caps.get(0), caps.get(1), caps.get(2), caps.get(3))
            else {
                continue;
            };
            if body.get(whole.end()).copied().is_some_and(is_name_byte) {
                continue;
            }
            let basename = String::from_utf8_lossy(basename.as_bytes()).into_owned();
            if suffix.as_bytes() == SIDECAR_SUFFIX.as_bytes() {
                self.sidecars.insert(basename);
                continue;
            }
            let Some(era) = std::str::from_utf8(era.as_bytes())
                .ok()
                .and_then(|e| e.parse::<u64>().ok())
            else {
                continue;
            };
            self.eras.entry(era).or_insert(basename);
        }
    }

    pub(super) fn files(self) -> HashMap<u64, EraFile> {
        self.eras
            .into_iter()
            .map(|(era, basename)| {
                let envelopes = self
                    .sidecars
                    .contains(&basename)
                    .then(|| format!("{basename}{SIDECAR_SUFFIX}"));
                (
                    era,
                    EraFile {
                        name: format!("{basename}{ERA_SUFFIX}"),
                        envelopes,
                    },
                )
            })
            .collect()
    }
}

const fn is_name_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-')
}

#[derive(Deserialize)]
struct PagedListing {
    eras: Vec<serde::de::IgnoredAny>,
    limit: Option<i64>,
    offset: Option<i64>,
}

/// The listing page after `body`, fetched from `target`; `None` when `body` is not a full page of a
/// paged JSON listing such as block-archiver's `/api/v1/era?network=`.
pub(super) fn next_page(target: &str, body: &[u8]) -> Result<Option<String>> {
    let Ok(PagedListing {
        eras,
        limit: Some(limit),
        offset: Some(offset),
    }) = serde_json::from_slice::<PagedListing>(body)
    else {
        return Ok(None);
    };
    let count = i64::try_from(eras.len()).unwrap_or(i64::MAX);
    if limit < 1 || count < limit {
        return Ok(None);
    }
    let mut url = reqwest::Url::parse(target).map_err(|e| anyhow!("invalid listing url: {e}"))?;
    let mut query: Vec<(String, String)> = url
        .query_pairs()
        .filter(|(k, _)| k != "offset" && k != "limit")
        .map(|(k, v)| (k.into_owned(), v.into_owned()))
        .collect();
    query.push(("offset".into(), (offset + count).to_string()));
    query.push(("limit".into(), limit.to_string()));
    query.sort_by(|a, b| a.0.cmp(&b.0));
    url.query_pairs_mut().clear().extend_pairs(query);
    Ok(Some(url.to_string()))
}

#[derive(Default)]
struct Listed {
    eras: HashMap<u64, EraFile>,
    at: Option<Instant>,
}

pub(super) struct Eras {
    remote: Arc<Remote>,
    url: String,
    ttl: Duration,
    listed: Mutex<Listed>,
    refreshes: Arc<Group<std::result::Result<(), String>>>,
}

impl Eras {
    pub(super) fn new(remote: Arc<Remote>, cfg: &BlockArchiveConfig) -> Self {
        let url = if cfg.listing_url.is_empty() {
            remote.file_url("")
        } else {
            cfg.listing_url.clone()
        };
        Self {
            remote,
            url,
            ttl: cfg.listing_ttl,
            listed: Mutex::default(),
            refreshes: Arc::new(Group::new()),
        }
    }

    fn listed(&self) -> MutexGuard<'_, Listed> {
        self.listed.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(super) async fn file(self: &Arc<Self>, network: &str, era: u64) -> Result<Option<EraFile>> {
        let fresh = self.listed().at.is_some_and(|at| at.elapsed() < self.ttl);
        if !fresh {
            let refresh = self
                .refreshes
                .run("listing", Err("listing task failed".into()), || {
                    let (me, network) = (Arc::clone(self), network.to_string());
                    async move {
                        match tokio::time::timeout(LISTING_TIMEOUT, me.refresh(&network)).await {
                            Ok(r) => r,
                            Err(_) => Err("era listing: deadline exceeded".to_string()),
                        }
                    }
                });
            refresh.await.map_err(|e| anyhow!(e))?;
        }
        Ok(self.listed().eras.get(&era).cloned())
    }

    pub(super) async fn refresh(&self, network: &str) -> std::result::Result<(), String> {
        let mut found = Listing::new(network).map_err(|e| e.to_string())?;
        let mut target = Some(self.url.clone());
        let mut pages = 0;
        while let Some(page) = target {
            if pages == MAX_LISTING_PAGES {
                return Err(format!("era listing: more than {MAX_LISTING_PAGES} pages"));
            }
            let body = self.page(&page).await.map_err(|e| format!("era listing: {e}"))?;
            pages += 1;
            found.add(&body);
            target = next_page(&page, &body).map_err(|e| format!("era listing: {e}"))?;
        }
        let eras = found.files();
        let count = eras.len();
        {
            let mut listed = self.listed();
            listed.eras = eras;
            listed.at = Some(Instant::now());
        }
        if count == 0 {
            tracing::warn!(
                module = MODULE,
                network,
                eras = count,
                pages,
                "Era listing names no era files for the network"
            );
        } else {
            tracing::debug!(
                module = MODULE,
                network,
                eras = count,
                pages,
                "Refreshed era listing"
            );
        }
        Ok(())
    }

    async fn page(&self, target: &str) -> std::result::Result<Vec<u8>, String> {
        let rsp = self.remote.get(target, None).await.map_err(|e| e.to_string())?;
        let origin = xatu_common::redact::origin(target);
        if rsp.status() != reqwest::StatusCode::OK {
            return Err(format!(
                "unexpected status {} from {origin}",
                rsp.status().as_u16()
            ));
        }
        let mut body = Vec::new();
        let mut stream = rsp.bytes_stream();
        while let Some(chunk) = stream.next().await {
            let chunk = chunk.map_err(|e| format!("failed to read {origin}: {e}"))?;
            body.extend_from_slice(&chunk);
            if body.len() > MAX_LISTING_SIZE {
                return Err(format!("{origin} is larger than {MAX_LISTING_SIZE} bytes"));
            }
        }
        Ok(body)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn listing_pairs_era_files_with_sidecars_and_skips_lookalikes() {
        let mut l = Listing::new("hoodi").unwrap();
        l.add(
            br#"<a href="hoodi-00001-0123abcd.era">x</a> <a href="hoodi-00001-0123abcd.envelopes.e2s">
            hoodi-00002-89abcdef.era1 hoodi-00003-89abcdef.era.tmp xhoodi-00004-89abcdef.era
            "/files/hoodi-00005-deadbeef.era" mainnet-00006-deadbeef.era hoodi-07-deadbeef.era"#,
        );
        l.add(br#"{"eras":[{"file":"hoodi-00001-ffffffff.era"},{"file":"hoodi-00007-00000000.era"}]}"#);
        let mut files: Vec<_> = l.files().into_iter().collect();
        files.sort_by_key(|(era, _)| *era);
        assert_eq!(
            files,
            vec![
                (
                    1,
                    EraFile {
                        name: "hoodi-00001-0123abcd.era".into(),
                        envelopes: Some("hoodi-00001-0123abcd.envelopes.e2s".into())
                    }
                ),
                (
                    5,
                    EraFile {
                        name: "hoodi-00005-deadbeef.era".into(),
                        envelopes: None
                    }
                ),
                (
                    7,
                    EraFile {
                        name: "hoodi-00007-00000000.era".into(),
                        envelopes: None
                    }
                ),
            ]
        );
    }

    #[test]
    fn next_page_follows_only_full_pages() {
        let page = br#"{"eras":[1,2],"limit":2,"offset":4}"#;
        assert_eq!(
            next_page("http://archive/api/v1/era?network=hoodi&offset=4&limit=2", page).unwrap(),
            Some("http://archive/api/v1/era?limit=2&network=hoodi&offset=6".into())
        );
        assert_eq!(
            next_page("http://archive/api", br#"{"eras":[1],"limit":2,"offset":4}"#).unwrap(),
            None
        );
        assert_eq!(next_page("http://archive/", b"<html>").unwrap(), None);
    }
}
