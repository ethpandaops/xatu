use std::sync::Arc;

use anyhow::{Context, Result, anyhow, bail};
use eth2::types::{StateId, SyncCommitteeByValidatorIndices};
use ssz::Encode;
use types::{Epoch, Slot};
use xatu_ethereum::beacon::error;
use xatu_proto::xatu::{
    self as x, DecoratedEvent,
    client_meta::{self as cm, AdditionalData as AD},
    decorated_event::Data as D,
    event::Name,
};

use super::Deriver;
use crate::{
    beacon::Block,
    convert::ssz_hex,
    util::{hex0x, u64v},
};

impl Deriver {
    async fn sync_committee_for_epoch(&self, epoch: u64) -> Result<Arc<SyncCommitteeByValidatorIndices>> {
        let beacon = &self.ctx.beacon;
        let meta = beacon.meta()?;
        let period = epoch / meta.epochs_per_sync_committee_period;
        if let Some(c) = self.sync_committees.lock().await.get(&period) {
            return Ok(Arc::clone(c));
        }
        let boundary = beacon
            .sync_committee_state_epoch(epoch)
            .context("failed to get sync committee period boundary")?;
        let committee = match beacon
            .client
            .get_beacon_states_sync_committees(
                StateId::Slot(Slot::new(boundary * meta.slots_per_epoch)),
                None,
            )
            .await
        {
            Ok(r) => r.data,
            Err(_) => {
                beacon
                    .client
                    .get_beacon_states_sync_committees(StateId::Finalized, Some(Epoch::new(epoch)))
                    .await
                    .map_err(error)
                    .context("failed to get sync committee from beacon node")?
                    .data
            }
        };
        let committee = Arc::new(committee);
        let mut cache = self.sync_committees.lock().await;
        if cache.len() >= 3 {
            cache.retain(|k, _| k.abs_diff(period) <= 1);
        }
        cache.insert(period, Arc::clone(&committee));
        Ok(committee)
    }

    pub(super) async fn sync_aggregate(&self, block: &Block, slot: u64) -> Result<Vec<DecoratedEvent>> {
        let ctx = &*self.ctx;
        let Ok(aggregate) = block.block.message().body().sync_aggregate() else {
            return Ok(Vec::new());
        };
        let meta = ctx.beacon.meta()?;
        let epoch = slot / meta.slots_per_epoch;
        let committee = self
            .sync_committee_for_epoch(epoch)
            .await
            .context("failed to get sync committee for slot")?;
        if committee.validator_aggregates.len() != 4 {
            bail!(
                "expected 4 validator aggregates, got {}",
                committee.validator_aggregates.len()
            );
        }
        let size = meta.sync_committee_size as usize;
        let per = size / 4;
        let bits = aggregate.sync_committee_bits.as_ssz_bytes();
        let mut participated = Vec::with_capacity(size);
        let mut missed = Vec::with_capacity(size);
        for i in 0..size {
            let validator = *committee.validator_aggregates[i / per]
                .indices
                .get(i % per)
                .ok_or_else(|| anyhow!("position {} out of range in aggregate {}", i % per, i / per))?;
            let byte = bits
                .get(i / 8)
                .ok_or_else(|| anyhow!("byte index {} out of range", i / 8))?;
            if byte & (1 << (i % 8)) != 0 {
                participated.push(validator);
            } else {
                missed.push(validator);
            }
        }
        let count = participated.len() as u64;
        Ok(vec![ctx.event(
            Name::BeaconApiEthV2BeaconBlockSyncAggregate,
            D::EthV2BeaconBlockSyncAggregate(x::SyncAggregateData {
                sync_committee_bits: hex0x(&bits),
                sync_committee_signature: ssz_hex(&aggregate.sync_committee_signature),
                validators_participated: participated.into_iter().filter_map(u64v).collect(),
                validators_missed: missed.into_iter().filter_map(u64v).collect(),
                participation_count: u64v(count),
            }),
            AD::EthV2BeaconBlockSyncAggregate(cm::AdditionalEthV2BeaconBlockSyncAggregateData {
                block: Some(ctx.block_identifier(block)),
                sync_committee_period: u64v(epoch / meta.epochs_per_sync_committee_period),
            }),
        )])
    }
}
