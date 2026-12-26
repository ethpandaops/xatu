use std::{str::FromStr, sync::Arc};

use anyhow::{Context, Result, anyhow};
use eth2::{
    mixin::{RequestAccept, ResponseOptional},
    types::{Accept, CommitteeData, GenericResponse, StateId, ValidatorStatus},
};
use futures::TryStreamExt;
use tokio_util::io::{StreamReader, SyncIoBridge};
use types::{Epoch, Hash256, Slot};
use xatu_ethereum::beacon::{self as eth_beacon, error};

use super::BeaconNode;

// Validators are read with the beacon API's own fields and the key kept as the beacon node serves it, since PQ
// nodes serve XMSS keys in more than one form.
#[derive(serde::Serialize, serde::Deserialize)]
pub(crate) struct ValidatorData {
    #[serde(with = "serde_utils::quoted_u64")]
    pub(crate) index: u64,
    #[serde(with = "serde_utils::quoted_u64")]
    pub(crate) balance: u64,
    pub(crate) status: ValidatorStatus,
    pub(crate) validator: Validator,
}

#[derive(serde::Serialize, serde::Deserialize)]
pub(crate) struct Validator {
    pub(crate) pubkey: String,
    /// `None` from PQ on, whose validators have an execution address instead.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) withdrawal_credentials: Option<Hash256>,
    #[serde(with = "serde_utils::quoted_u64")]
    pub(crate) effective_balance: u64,
    pub(crate) slashed: bool,
    pub(crate) activation_eligibility_epoch: Epoch,
    pub(crate) activation_epoch: Epoch,
    pub(crate) exit_epoch: Epoch,
    pub(crate) withdrawable_epoch: Epoch,
}

pub(super) const COMMITTEE_CACHE_BYTES: u64 = 512 << 20;
const COMMITTEE_CACHE_EPOCHS: u64 = 256;

impl BeaconNode {
    pub(crate) async fn fetch_beacon_committee(&self, epoch: u64) -> Result<Arc<Vec<CommitteeData>>> {
        if let Some(c) = self.committees.get(&epoch).await {
            return Ok(c);
        }
        let _guard = self.committee_lock.lock().await;
        if let Some(c) = self.committees.get(&epoch).await {
            return Ok(c);
        }
        let spe = self.meta()?.slots_per_epoch;
        let fetch = |state: u64| {
            self.client.get_beacon_states_committees(
                StateId::Slot(Slot::new(state)),
                None,
                None,
                Some(Epoch::new(epoch)),
            )
        };
        let mut committees = match fetch(epoch * spe).await {
            Ok(Some(r)) => r.data,
            _ => {
                fetch((epoch + 1) * spe)
                    .await
                    .map_err(error)?
                    .ok_or_else(|| anyhow!("beacon committees for epoch {epoch} not found"))?
                    .data
            }
        };
        for c in &mut committees {
            c.validators.shrink_to_fit();
        }
        committees.shrink_to_fit();
        let committees = Arc::new(committees);
        self.committees.insert(epoch, Arc::clone(&committees)).await;
        Ok(committees)
    }

    pub(crate) async fn get_validators(&self, state: &str) -> Result<Arc<Vec<ValidatorData>>> {
        if let Some(v) = self.validators.get(state).await {
            return Ok(v);
        }
        let res = self
            .validators
            .try_get_with(state.to_string(), async {
                let _permit = self.validators_sem.acquire().await?;
                Ok::<_, anyhow::Error>(Arc::new(self.fetch_validators(state).await?))
            })
            .await;
        res.map_err(|e| anyhow!("{e:#}"))
    }

    async fn fetch_validators(&self, state: &str) -> Result<Vec<ValidatorData>> {
        let id = StateId::from_str(state).map_err(|e| anyhow!(e))?;
        let url = eth_beacon::endpoint(
            &self.client,
            &["eth", "v1", "beacon", "states", &id.to_string(), "validators"],
        )
        .ok_or_else(|| anyhow!("invalid beacon node url"))?;
        let response = self
            .client
            .get_response(url, |b| b.accept(Accept::Json))
            .await
            .optional()
            .map_err(error)?
            .ok_or_else(|| anyhow!("validators for state {state} not found"))?;
        let body = SyncIoBridge::new(StreamReader::new(
            response.bytes_stream().map_err(std::io::Error::other),
        ));
        let decoded =
            tokio::task::spawn_blocking(xatu_common::logging::in_task_context_blocking(move || {
                serde_json::from_reader::<_, GenericResponse<Vec<ValidatorData>>>(std::io::BufReader::new(
                    body,
                ))
            }))
            .await?;
        Ok(decoded
            .with_context(|| format!("failed to decode validators for state {state}"))?
            .data)
    }

    pub(crate) async fn lazy_load_validators(&self, state: String) {
        if self.validators.contains_key(&state) {
            return;
        }
        let _ = self.validators_tx.send(state).await;
    }

    pub(crate) async fn delete_validators(&self, state: &str) {
        self.validators.invalidate(state).await;
    }

    pub(crate) fn sync_committee_state_epoch(&self, epoch: u64) -> Result<u64> {
        let meta = self.meta()?;
        let altair = meta
            .fork_epoch("altair")
            .ok_or_else(|| anyhow!("failed to get altair fork epoch"))?;
        let per = meta.epochs_per_sync_committee_period;
        let start = epoch / per * per;
        Ok(if start < altair { altair } else { start })
    }
}

pub(super) fn committee_weight(committees: &[CommitteeData]) -> u32 {
    let bytes = size_of_val(committees)
        + committees
            .iter()
            .map(|c| c.validators.capacity() * size_of::<u64>())
            .sum::<usize>();
    let floor = COMMITTEE_CACHE_BYTES / COMMITTEE_CACHE_EPOCHS;
    u32::try_from((bytes as u64).max(floor)).unwrap_or(u32::MAX)
}
