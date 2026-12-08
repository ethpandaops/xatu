use std::{str::FromStr, sync::Arc, time::Instant};

use anyhow::{Context, Result, anyhow, bail};
use eth2::{
    mixin::RequestAccept,
    types::{Accept, StateId},
};
use types::BeaconState;
use xatu_ethereum::beacon::{self as eth_beacon, error};

use crate::gloas::GloasEpochState;

use super::{BeaconNode, E};

pub(super) const MAX_BEACON_STATE_SSZ_SIZE: usize = 1 << 30;

impl BeaconNode {
    async fn fetch_state(&self, state_id: &str, fork: &str) -> Result<BeaconState<E>> {
        let spec = Arc::clone(&self.meta()?.spec);
        let id = StateId::from_str(state_id).map_err(|e| anyhow!(e))?;
        let path = self.client.get_debug_beacon_states_path(id).map_err(error)?;
        let mut response = self
            .client
            .get_response(path, |b| b.accept(Accept::Ssz))
            .await
            .map_err(error)
            .with_context(|| format!("failed to open beacon state {state_id}"))?;
        let version = eth_beacon::consensus_version(&response);
        if version != fork {
            bail!("beacon state {state_id} has consensus version {version:?}, expected {fork}");
        }
        let too_large =
            || anyhow!("beacon state {state_id} is larger than {MAX_BEACON_STATE_SSZ_SIZE} bytes");
        let size = response.content_length().unwrap_or(0);
        if size > MAX_BEACON_STATE_SSZ_SIZE as u64 {
            return Err(too_large());
        }
        let mut bytes = Vec::with_capacity(usize::try_from(size).unwrap_or(0));
        while let Some(chunk) = response
            .chunk()
            .await
            .with_context(|| format!("failed to read beacon state {state_id}"))?
        {
            if bytes.len() + chunk.len() > MAX_BEACON_STATE_SSZ_SIZE {
                return Err(too_large());
            }
            bytes.extend_from_slice(&chunk);
        }
        BeaconState::from_ssz_bytes(&bytes, &spec)
            .map_err(|e| anyhow!("failed to decode beacon state {state_id}: {e:?}"))
    }

    pub(crate) async fn gloas_epoch_state(&self, state_id: &str) -> Result<Arc<GloasEpochState>> {
        if let Some(s) = self.gloas_states.get(state_id).await {
            self.metrics.state_hit.with_label_values(&self.labels()).inc();
            return Ok(s);
        }
        self.gloas_states
            .try_get_with(state_id.to_string(), async {
                let _permit = self.state_sem.acquire().await?;
                let start = Instant::now();
                let state = self.fetch_state(state_id, "gloas").await?;
                let reduced = GloasEpochState::new(&state)
                    .with_context(|| format!("failed to decode beacon state {state_id}"))?;
                self.metrics
                    .state_fetch
                    .with_label_values(&self.labels())
                    .observe(start.elapsed().as_secs_f64());
                Ok::<_, anyhow::Error>(Arc::new(reduced))
            })
            .await
            .map_err(|e| anyhow!("{e:#}"))
    }

    pub(crate) async fn phase0_state(&self, state_id: &str) -> Result<BeaconState<E>> {
        let start = Instant::now();
        let state = self.fetch_state(state_id, "phase0").await?;
        self.metrics
            .state_fetch
            .with_label_values(&self.labels())
            .observe(start.elapsed().as_secs_f64());
        Ok(state)
    }
}
