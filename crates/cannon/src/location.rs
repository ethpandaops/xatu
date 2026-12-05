use anyhow::{Result, bail};
use xatu_proto::xatu::{BackfillingCheckpointMarker, CannonLocation, CannonType};

use crate::derivers;

pub(crate) fn marker(location: &CannonLocation) -> Result<BackfillingCheckpointMarker> {
    let typ = CannonType::try_from(location.r#type)?;
    let Some(spec) = derivers::spec(typ) else {
        bail!("unknown cannon type {}", typ.as_str_name());
    };
    let marker = location.data.as_ref().and_then(spec.marker);
    Ok(marker.unwrap_or(BackfillingCheckpointMarker {
        finalized_epoch: 0,
        backfill_epoch: -1,
    }))
}

pub(crate) fn new_location(
    typ: CannonType,
    network_id: &str,
    finalized: u64,
    backfill: i64,
) -> Result<CannonLocation> {
    let Some(spec) = derivers::spec(typ) else {
        bail!("unknown cannon type {}", typ.as_str_name());
    };
    let marker = Some(BackfillingCheckpointMarker {
        finalized_epoch: finalized,
        backfill_epoch: backfill,
    });
    Ok(CannonLocation {
        network_id: network_id.to_string(),
        r#type: typ as i32,
        data: Some((spec.location)(marker)),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn location_round_trips_marker() {
        let loc = new_location(CannonType::BeaconApiEthV2BeaconBlock, "1", 10, 5).unwrap();
        let m = marker(&loc).unwrap();
        assert_eq!((m.finalized_epoch, m.backfill_epoch), (10, 5));
        let empty = CannonLocation {
            network_id: "1".into(),
            r#type: CannonType::BeaconApiEthV2BeaconBlock as i32,
            data: None,
        };
        assert_eq!(marker(&empty).unwrap().backfill_epoch, -1);
    }
}
