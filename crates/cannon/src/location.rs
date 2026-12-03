use anyhow::{Result, bail};
use xatu_proto::xatu::{
    self as x, BackfillingCheckpointMarker, CannonLocation, CannonType, cannon_location::Data,
};

macro_rules! locations {
    ($($ct:ident => $dv:ident / $msg:ident),* $(,)?) => {
        pub(crate) fn marker(location: &CannonLocation) -> Result<BackfillingCheckpointMarker> {
            let typ = CannonType::try_from(location.r#type)?;
            let marker = match typ {
                $(CannonType::$ct => match &location.data {
                    Some(Data::$dv(d)) => d.backfilling_checkpoint_marker,
                    _ => None,
                },)*
                other => bail!("unknown cannon type {}", other.as_str_name()),
            };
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
            let marker = Some(BackfillingCheckpointMarker {
                finalized_epoch: finalized,
                backfill_epoch: backfill,
            });
            let data = match typ {
                $(CannonType::$ct => Data::$dv(x::$msg {
                    backfilling_checkpoint_marker: marker,
                }),)*
                other => bail!("unknown cannon type {}", other.as_str_name()),
            };
            Ok(CannonLocation {
                network_id: network_id.to_string(),
                r#type: typ as i32,
                data: Some(data),
            })
        }
    };
}

locations! {
    BeaconApiEthV1ProposerDuty => EthV1BeaconProposerDuty / CannonLocationEthV1BeaconProposerDuty,
    BeaconApiEthV2BeaconBlockElaboratedAttestation => EthV2BeaconBlockElaboratedAttestation / CannonLocationEthV2BeaconBlockElaboratedAttestation,
    BeaconApiEthV1BeaconValidators => EthV1BeaconValidators / CannonLocationEthV1BeaconValidators,
    BeaconApiEthV2BeaconBlockAttesterSlashing => EthV2BeaconBlockAttesterSlashing / CannonLocationEthV2BeaconBlockAttesterSlashing,
    BeaconApiEthV2BeaconBlockProposerSlashing => EthV2BeaconBlockProposerSlashing / CannonLocationEthV2BeaconBlockProposerSlashing,
    BeaconApiEthV2BeaconBlockBlsToExecutionChange => EthV2BeaconBlockBlsToExecutionChange / CannonLocationEthV2BeaconBlockBlsToExecutionChange,
    BeaconApiEthV2BeaconBlockExecutionTransaction => EthV2BeaconBlockExecutionTransaction / CannonLocationEthV2BeaconBlockExecutionTransaction,
    BeaconApiEthV2BeaconBlockVoluntaryExit => EthV2BeaconBlockVoluntaryExit / CannonLocationEthV2BeaconBlockVoluntaryExit,
    BeaconApiEthV2BeaconBlockDeposit => EthV2BeaconBlockDeposit / CannonLocationEthV2BeaconBlockDeposit,
    BeaconApiEthV2BeaconBlockWithdrawal => EthV2BeaconBlockWithdrawal / CannonLocationEthV2BeaconBlockWithdrawal,
    BeaconApiEthV2BeaconBlock => EthV2BeaconBlock / CannonLocationEthV2BeaconBlock,
    BeaconApiEthV1BeaconBlobSidecar => EthV1BeaconBlobSidecar / CannonLocationEthV1BeaconBlobSidecar,
    BeaconApiEthV1BeaconCommittee => EthV1BeaconCommittee / CannonLocationEthV1BeaconCommittee,
    BeaconApiEthV1BeaconSyncCommittee => EthV1BeaconSyncCommittee / CannonLocationEthV1BeaconSyncCommittee,
    BeaconApiEthV2BeaconBlockSyncAggregate => EthV2BeaconBlockSyncAggregate / CannonLocationEthV2BeaconBlockSyncAggregate,
    BeaconApiEthV2BeaconBlockExecutionRequestDeposit => EthV2BeaconBlockExecutionRequestDeposit / CannonLocationEthV2BeaconBlockExecutionRequestDeposit,
    BeaconApiEthV2BeaconBlockExecutionRequestWithdrawal => EthV2BeaconBlockExecutionRequestWithdrawal / CannonLocationEthV2BeaconBlockExecutionRequestWithdrawal,
    BeaconApiEthV2BeaconBlockExecutionRequestConsolidation => EthV2BeaconBlockExecutionRequestConsolidation / CannonLocationEthV2BeaconBlockExecutionRequestConsolidation,
    BeaconApiEthV1BeaconBlockReward => EthV1BeaconBlockReward / CannonLocationEthV1BeaconBlockReward,
    BeaconApiEthV1BeaconAttestationReward => EthV1BeaconAttestationReward / CannonLocationEthV1BeaconAttestationReward,
    BeaconApiEthV1BeaconPhase0Reward => EthV1BeaconPhase0Reward / CannonLocationEthV1BeaconPhase0Reward,
    BeaconApiEthV1BeaconSyncCommitteeReward => EthV1BeaconSyncCommitteeReward / CannonLocationEthV1BeaconSyncCommitteeReward,
    BeaconApiEthV1BeaconStateRandao => EthV1BeaconStateRandao / CannonLocationEthV1BeaconStateRandao,
    BeaconApiEthV1BeaconStateFinalityCheckpoint => EthV1BeaconStateFinalityCheckpoint / CannonLocationEthV1BeaconStateFinalityCheckpoint,
    BeaconApiEthV1BeaconStatePendingDeposit => EthV1BeaconStatePendingDeposit / CannonLocationEthV1BeaconStatePendingDeposit,
    BeaconApiEthV1BeaconStatePendingPartialWithdrawal => EthV1BeaconStatePendingPartialWithdrawal / CannonLocationEthV1BeaconStatePendingPartialWithdrawal,
    BeaconApiEthV1BeaconStatePendingConsolidation => EthV1BeaconStatePendingConsolidation / CannonLocationEthV1BeaconStatePendingConsolidation,
    BeaconApiEthV1BeaconStatePtcMember => EthV1BeaconStatePtcMember / CannonLocationEthV1BeaconStatePtcMember,
    BeaconApiEthV1BeaconStateBuilder => EthV1BeaconStateBuilder / CannonLocationEthV1BeaconStateBuilder,
    BeaconApiEthV1BeaconStateBuilderPendingPayment => EthV1BeaconStateBuilderPendingPayment / CannonLocationEthV1BeaconStateBuilderPendingPayment,
    BeaconApiEthV1BeaconStateBuilderPendingWithdrawal => EthV1BeaconStateBuilderPendingWithdrawal / CannonLocationEthV1BeaconStateBuilderPendingWithdrawal,
    BeaconApiEthV1BeaconStateExecutionPayloadAvailability => EthV1BeaconStateExecutionPayloadAvailability / CannonLocationEthV1BeaconStateExecutionPayloadAvailability,
    BeaconApiEthV2BeaconBlockGraffiti => EthV2BeaconBlockGraffiti / CannonLocationEthV2BeaconBlockGraffiti,
    BeaconApiEthV2BeaconBlockAccessList => EthV2BeaconBlockAccessList / CannonLocationEthV2BeaconBlockAccessList,
    BeaconApiEthV2BeaconBlockPayloadAttestation => EthV2BeaconBlockPayloadAttestation / CannonLocationEthV2BeaconBlockPayloadAttestation,
    BeaconApiEthV2BeaconBlockExecutionPayloadBid => EthV2BeaconBlockExecutionPayloadBid / CannonLocationEthV2BeaconBlockExecutionPayloadBid,
    BeaconApiEthV2BeaconBlockExecutionRequestBuilderDeposit => EthV2BeaconBlockExecutionRequestBuilderDeposit / CannonLocationEthV2BeaconBlockExecutionRequestBuilderDeposit,
    BeaconApiEthV2BeaconBlockExecutionRequestBuilderExit => EthV2BeaconBlockExecutionRequestBuilderExit / CannonLocationEthV2BeaconBlockExecutionRequestBuilderExit,
    BeaconApiEthV2BeaconBlockAccessListSummary => EthV2BeaconBlockAccessListSummary / CannonLocationEthV2BeaconBlockAccessListSummary,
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
