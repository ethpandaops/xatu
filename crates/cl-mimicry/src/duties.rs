use std::{
    collections::{HashMap, HashSet},
    path::Path,
};

use anyhow::{Context, Result, anyhow, bail};
use serde::Deserialize;

/// Beacon committee duties, loaded from a beacon API `/eth/v1/beacon/states/{state}/committees`
/// response, standing in for the beacon node backed duties service.
#[derive(Debug, Default)]
pub struct Duties {
    epochs: HashSet<u64>,
    committees: HashMap<(u64, u64), Vec<u64>>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum CommitteesFile {
    Wrapped { data: Vec<Committee> },
    Plain(Vec<Committee>),
}

#[derive(Deserialize)]
struct Committee {
    #[serde(with = "quoted")]
    slot: u64,
    #[serde(with = "quoted")]
    index: u64,
    #[serde(with = "quoted_vec")]
    validators: Vec<u64>,
}

mod quoted {
    use serde::{Deserialize, Deserializer};

    pub(super) fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<u64, D::Error> {
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum V {
            N(u64),
            S(String),
        }
        match V::deserialize(d)? {
            V::N(n) => Ok(n),
            V::S(s) => s.parse().map_err(serde::de::Error::custom),
        }
    }
}

mod quoted_vec {
    use serde::{Deserialize, Deserializer};

    pub(super) fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<u64>, D::Error> {
        let raw: Vec<serde_json::Value> = Deserialize::deserialize(d)?;
        raw.into_iter()
            .map(|v| match v {
                serde_json::Value::Number(n) => {
                    n.as_u64().ok_or_else(|| serde::de::Error::custom("bad index"))
                }
                serde_json::Value::String(s) => s.parse().map_err(serde::de::Error::custom),
                _ => Err(serde::de::Error::custom("bad index")),
            })
            .collect()
    }
}

impl Duties {
    pub fn load(path: &Path, slots_per_epoch: u64) -> Result<Self> {
        let raw =
            std::fs::read(path).with_context(|| format!("reading committees file {}", path.display()))?;
        let file: CommitteesFile = serde_json::from_slice(&raw)?;
        let committees = match file {
            CommitteesFile::Wrapped { data } | CommitteesFile::Plain(data) => data,
        };
        let mut duties = Self::default();
        for c in committees {
            duties.epochs.insert(c.slot / slots_per_epoch.max(1));
            duties.committees.insert((c.slot, c.index), c.validators);
        }
        Ok(duties)
    }

    pub fn validator_index(&self, epoch: u64, slot: u64, committee_index: u64, position: u64) -> Result<u64> {
        if !self.epochs.contains(&epoch) {
            bail!("duties for epoch {epoch} are not known");
        }
        let validators = self
            .committees
            .get(&(slot, committee_index))
            .ok_or_else(|| anyhow!("validator index not found"))?;
        match usize::try_from(position).ok().and_then(|p| validators.get(p)) {
            Some(v) => Ok(*v),
            None => bail!(
                "position {position} is out of range for slot {slot} in epoch {epoch} in committee {committee_index}"
            ),
        }
    }
}
