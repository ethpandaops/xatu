use anyhow::{Context, Result};
use eth2::types::ValidatorStatus;
use types::Epoch;
use xatu_proto::xatu::{
    self as x, DecoratedEvent,
    client_meta::{self as cm, AdditionalData as AD},
    decorated_event::Data as D,
    eth::v1,
    event::Name,
};

use super::Deriver;
use crate::{
    beacon::ValidatorData,
    convert::root,
    iterator::Position,
    output::Output,
    util::{boolv, u64v},
};

const VALIDATORS_PER_SEND: usize = 200_000;

impl Deriver {
    pub(super) async fn step_validators(&self, output: &Output, position: &Position) -> Result<()> {
        let ctx = &*self.ctx;
        let spe = ctx.slots_per_epoch();
        let epoch = position.next;
        let boundary = (epoch * spe).to_string();
        let validators = ctx
            .beacon
            .get_validators(&boundary)
            .await
            .context("failed to fetch validator states")?;
        for e in &position.look_aheads {
            ctx.beacon.lazy_load_validators((e * spe).to_string()).await;
        }
        let chunk = self.cfg.chunk_size.max(1);
        let per_send = (VALIDATORS_PER_SEND / chunk).max(1) * chunk;
        for part in validators.chunks(per_send) {
            let events = part
                .chunks(chunk)
                .map(|chunk| self.validators_event(epoch, chunk))
                .collect();
            output.send(events).await.context("failed to send events")?;
        }
        ctx.beacon.delete_validators(&boundary).await;
        self.iterator
            .update_location(position.next, position.direction)
            .await
    }

    fn validators_event(&self, epoch: u64, chunk: &[ValidatorData]) -> DecoratedEvent {
        let ctx = &*self.ctx;
        let data = x::Validators {
            validators: chunk
                .iter()
                .map(|v| v1::Validator {
                    index: u64v(v.index),
                    balance: u64v(v.balance),
                    status: crate::util::strv(spec_status(v, Epoch::new(epoch)).to_string()),
                    data: Some(v1::ValidatorData {
                        pubkey: crate::util::strv(v.validator.pubkey.to_lowercase()),
                        withdrawal_credentials: crate::util::strv(
                            v.validator.withdrawal_credentials.as_ref().map_or_default(root),
                        ),
                        effective_balance: u64v(v.validator.effective_balance),
                        slashed: boolv(v.validator.slashed),
                        activation_epoch: u64v(v.validator.activation_epoch.as_u64()),
                        activation_eligibility_epoch: u64v(v.validator.activation_eligibility_epoch.as_u64()),
                        exit_epoch: u64v(v.validator.exit_epoch.as_u64()),
                        withdrawable_epoch: u64v(v.validator.withdrawable_epoch.as_u64()),
                    }),
                })
                .collect(),
        };
        ctx.event(
            Name::BeaconApiEthV1BeaconValidators,
            D::EthV1Validators(data),
            AD::EthV1Validators(cm::AdditionalEthV1ValidatorsData {
                epoch: ctx.epoch_v2(epoch),
            }),
        )
    }
}

// https://github.com/ethereum/beacon-APIs/blob/master/validator-flow.md: withdrawal_done means a zero balance,
// where some beacon nodes test the effective balance instead.
fn spec_status(v: &ValidatorData, epoch: Epoch) -> ValidatorStatus {
    let validator = &v.validator;
    let far_future = Epoch::max_value();
    if validator.withdrawable_epoch <= epoch {
        if v.balance == 0 {
            ValidatorStatus::WithdrawalDone
        } else {
            ValidatorStatus::WithdrawalPossible
        }
    } else if validator.exit_epoch <= epoch {
        if validator.slashed {
            ValidatorStatus::ExitedSlashed
        } else {
            ValidatorStatus::ExitedUnslashed
        }
    } else if validator.activation_epoch <= epoch {
        if validator.exit_epoch == far_future {
            ValidatorStatus::ActiveOngoing
        } else if validator.slashed {
            ValidatorStatus::ActiveSlashed
        } else {
            ValidatorStatus::ActiveExiting
        }
    } else if validator.activation_eligibility_epoch == far_future {
        ValidatorStatus::PendingInitialized
    } else {
        ValidatorStatus::PendingQueued
    }
}

#[cfg(test)]
mod tests {
    use types::Hash256;
    use xatu_proto::xatu::{CannonType, decorated_event::Data};

    use super::*;
    use crate::{beacon::Validator, derivers::tests::deriver};

    const EPOCH: u64 = 300;

    fn validator(
        index: u64,
        balance: u64,
        effective_balance: u64,
        epochs: [u64; 4],
        slashed: bool,
    ) -> ValidatorData {
        let [
            activation_eligibility_epoch,
            activation_epoch,
            exit_epoch,
            withdrawable_epoch,
        ] = epochs.map(Epoch::new);
        ValidatorData {
            index,
            balance,
            status: ValidatorStatus::WithdrawalDone,
            validator: Validator {
                pubkey: format!("0x{}", "00".repeat(48)),
                withdrawal_credentials: Some(Hash256::ZERO),
                effective_balance,
                slashed,
                activation_eligibility_epoch,
                activation_epoch,
                exit_epoch,
                withdrawable_epoch,
            },
        }
    }

    #[tokio::test(start_paused = true)]
    async fn statuses_follow_the_beacon_api_spec_rather_than_the_node() {
        const FAR: u64 = u64::MAX;
        let validators = [
            validator(0, 4_959_579, 0, [1, 2, 100, 200], false),
            validator(1, 0, 0, [1, 2, 100, 200], false),
            validator(2, 32_000_000_000, 32_000_000_000, [1, 2, 290, 400], true),
            validator(3, 32_000_000_000, 32_000_000_000, [1, 2, 290, 400], false),
            validator(4, 32_000_000_000, 32_000_000_000, [1, 2, FAR, FAR], false),
            validator(5, 32_000_000_000, 32_000_000_000, [1, 2, 310, 400], false),
            validator(6, 32_000_000_000, 32_000_000_000, [1, 2, 310, 400], true),
            validator(7, 32_000_000_000, 32_000_000_000, [1, 310, FAR, FAR], false),
            validator(8, 32_000_000_000, 32_000_000_000, [FAR, FAR, FAR, FAR], false),
        ];
        let deriver = deriver(CannonType::BeaconApiEthV1BeaconValidators).await;

        let event = deriver.validators_event(EPOCH, &validators);

        let Some(Data::EthV1Validators(data)) = event.data else {
            unreachable!("validators event");
        };
        let statuses: Vec<_> = data
            .validators
            .iter()
            .map(|v| v.status.as_ref().map(|s| s.value.as_str()))
            .collect();
        assert_eq!(
            statuses,
            [
                Some("withdrawal_possible"),
                Some("withdrawal_done"),
                Some("exited_slashed"),
                Some("exited_unslashed"),
                Some("active_ongoing"),
                Some("active_exiting"),
                Some("active_slashed"),
                Some("pending_queued"),
                Some("pending_initialized"),
            ]
        );
    }

    #[tokio::test]
    async fn izar_validators_have_no_withdrawal_credentials() {
        let izar: ValidatorData = serde_json::from_value(serde_json::json!({
            "index": "7",
            "balance": "8192000000000",
            "status": "active_ongoing",
            "validator": {
                "version": "0",
                "pubkey": format!("0x{}", "AB".repeat(40)),
                "vrf_root": format!("0x{}", "cd".repeat(40)),
                "execution_address": format!("0x{}", "11".repeat(20)),
                "max_effective_balance": "8192000000000",
                "effective_balance": "8192000000000",
                "slashed": false,
                "activation_eligibility_epoch": "0",
                "activation_epoch": "0",
                "exit_epoch": "18446744073709551615",
                "withdrawable_epoch": "18446744073709551615"
            }
        }))
        .unwrap();

        let deriver = deriver(CannonType::BeaconApiEthV1BeaconValidators).await;
        let Some(Data::EthV1Validators(data)) = deriver.validators_event(EPOCH, &[izar]).data else {
            unreachable!("validators event");
        };

        let validator = data.validators[0].data.as_ref().unwrap();
        assert_eq!(validator.withdrawal_credentials.as_ref().unwrap().value, "");
        assert_eq!(
            validator.pubkey.as_ref().unwrap().value,
            format!("0x{}", "ab".repeat(40))
        );
        assert_eq!(validator.effective_balance.unwrap().value, 8_192_000_000_000);
    }
}
