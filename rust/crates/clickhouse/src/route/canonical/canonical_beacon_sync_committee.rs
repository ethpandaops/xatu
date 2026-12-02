use crate::route::generated::canonical_beacon_sync_committee::Batch;
use crate::route::prelude::*;

pub(crate) fn route() -> Box<dyn Route> {
    StaticRoute::<Batch>::boxed(&[Name::BeaconApiEthV1BeaconSyncCommittee])
}

impl Flatten for Batch {
    fn flatten_to(&mut self, event: &DecoratedEvent) -> Result<(), FlattenError> {
        if event.event.is_none() {
            return Ok(());
        }
        let Some(p) = payload!(event, EthV1BeaconSyncCommittee) else {
            return Err(invalid("nil eth_v1_beacon_sync_committee payload"));
        };
        runtime!(self, event);
        self.append_metadata(event);
        let aggregates = p.sync_committee.as_ref().map_or_else(Vec::new, |sc| {
            sc.validator_aggregates
                .iter()
                .map(|a| wrapped_u32s(&a.validators))
                .collect()
        });
        self.validator_aggregates.push(aggregates);
        let a = additional_data!(event, EthV1BeaconSyncCommittee);
        let (epoch, start) = epoch_v2(a.and_then(|a| a.epoch.as_ref()));
        self.epoch.push(epoch as u32);
        self.epoch_start_date_time.push(start);
        self.sync_committee_period
            .push(u64v(a.and_then(|a| a.sync_committee_period.as_ref())));
        self.rows += 1;
        Ok(())
    }
}
