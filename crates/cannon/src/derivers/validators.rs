use anyhow::{Context, Result};
use xatu_proto::xatu::{
    self as x, DecoratedEvent,
    client_meta::{self as cm, AdditionalData as AD},
    decorated_event::Data as D,
    eth::v1,
    event::Name,
};

use super::Deriver;
use crate::{
    convert::{root, ssz_hex},
    iterator::Position,
    output::Output,
    util::{boolv, u64v},
};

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
        let chunk = self.cfg.chunk_size.max(1);
        let events: Vec<DecoratedEvent> = validators
            .chunks(chunk)
            .map(|chunk| {
                let data = x::Validators {
                    validators: chunk
                        .iter()
                        .map(|v| v1::Validator {
                            index: u64v(v.index),
                            balance: u64v(v.balance),
                            status: crate::util::strv(v.status.to_string()),
                            data: Some(v1::ValidatorData {
                                pubkey: crate::util::strv(ssz_hex(&v.validator.pubkey)),
                                withdrawal_credentials: crate::util::strv(root(
                                    &v.validator.withdrawal_credentials,
                                )),
                                effective_balance: u64v(v.validator.effective_balance),
                                slashed: boolv(v.validator.slashed),
                                activation_epoch: u64v(v.validator.activation_epoch.as_u64()),
                                activation_eligibility_epoch: u64v(
                                    v.validator.activation_eligibility_epoch.as_u64(),
                                ),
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
            })
            .collect();
        drop(validators);
        for e in &position.look_aheads {
            ctx.beacon.lazy_load_validators((e * spe).to_string()).await;
        }
        ctx.beacon.delete_validators(&boundary).await;
        output.send(events).await.context("failed to send events")?;
        self.iterator
            .update_location(position.next, position.direction)
            .await
    }
}
