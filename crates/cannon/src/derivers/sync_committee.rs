use anyhow::{Context, Result};
use eth2::types::StateId;
use types::Slot;
use xatu_ethereum::beacon::error;
use xatu_proto::xatu::{
    self as x,
    client_meta::{self as cm, AdditionalData as AD},
    decorated_event::Data as D,
    eth::v1,
    event::Name,
};

use super::Deriver;
use crate::{
    iterator::{Direction, Position},
    output::Output,
    util::u64v,
};

impl Deriver {
    pub(super) async fn step_sync_committee(&self, output: &Output, position: &Position) -> Result<()> {
        let ctx = &*self.ctx;
        let meta = ctx.beacon.meta()?;
        let per = meta.epochs_per_sync_committee_period;
        let boundary = ctx
            .beacon
            .sync_committee_state_epoch(position.next)
            .context("failed to get sync committee period boundary")?;
        let sync_committees_removed = meta.fork_epoch("pq").is_some_and(|pq| boundary >= pq);
        let process = (position.next == boundary || position.direction == Direction::Backfill)
            && !sync_committees_removed;
        if process {
            let period = boundary / per;
            let committee = ctx
                .beacon
                .client
                .get_beacon_states_sync_committees(
                    StateId::Slot(Slot::new(boundary * meta.slots_per_epoch)),
                    None,
                )
                .await
                .map_err(error)
                .context("failed to get sync committee from beacon node")
                .context("failed to fetch sync committee")?
                .data;
            let event = ctx.event(
                Name::BeaconApiEthV1BeaconSyncCommittee,
                D::EthV1BeaconSyncCommittee(x::SyncCommitteeData {
                    sync_committee: Some(v1::SyncCommittee {
                        validators: committee.validators.iter().copied().filter_map(u64v).collect(),
                        validator_aggregates: committee
                            .validator_aggregates
                            .iter()
                            .map(|a| v1::SyncCommitteeValidatorAggregate {
                                validators: a.indices.iter().copied().filter_map(u64v).collect(),
                            })
                            .collect(),
                    }),
                }),
                AD::EthV1BeaconSyncCommittee(cm::AdditionalEthV1BeaconSyncCommitteeData {
                    epoch: ctx.epoch_v2(boundary),
                    sync_committee_period: u64v(period),
                }),
            );
            output.send(vec![event]).await.context("failed to send events")?;
        }
        let update = if position.direction == Direction::Head {
            position.next
        } else {
            boundary
        };
        self.iterator.update_location(update, position.direction).await
    }
}
