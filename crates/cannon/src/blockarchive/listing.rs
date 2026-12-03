use std::collections::{HashMap, HashSet};

use anyhow::{Result, anyhow};
use regex::bytes::Regex;
use serde::Deserialize;

const ERA_SUFFIX: &str = ".era";
const SIDECAR_SUFFIX: &str = ".envelopes.e2s";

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
