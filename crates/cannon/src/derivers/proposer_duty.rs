use anyhow::{Context, Result};
use bls::PublicKeyBytes;
use types::Epoch;
use xatu_ethereum::beacon::error;
use xatu_proto::xatu::{
    DecoratedEvent,
    client_meta::{self as cm, AdditionalData as AD},
    decorated_event::Data as D,
    eth::v1,
    event::Name,
};

use crate::{
    events::Ctx,
    util::{hex0x, u64v},
};

// Lighthouse widens a 32-byte XMSS duty key to the BLS width with 16 leading zero bytes, which a compressed BLS
// key never has (its first byte sets the compression flag); the event reports the key as the beacon node does.
fn duty_pubkey(key: &PublicKeyBytes) -> String {
    let bytes = key.as_serialized();
    match bytes.strip_prefix(&[0u8; 16][..]) {
        Some(xmss) => hex0x(xmss),
        None => hex0x(bytes),
    }
}

pub(super) async fn proposer_duty_events(ctx: &Ctx, epoch: u64) -> Result<Vec<DecoratedEvent>> {
    let beacon = &ctx.beacon;
    let spe = ctx.slots_per_epoch();
    let duties = beacon
        .client
        .get_validator_duties_proposer(Epoch::new(epoch))
        .await
        .map_err(error)
        .context("failed to fetch proposer duties")?
        .data;
    Ok(duties
        .into_iter()
        .map(|d| {
            let slot = d.slot.as_u64();
            ctx.event(
                Name::BeaconApiEthV1ProposerDuty,
                D::EthV1ProposerDuty(v1::ProposerDuty {
                    slot: u64v(slot),
                    pubkey: duty_pubkey(&d.pubkey),
                    validator_index: u64v(d.validator_index),
                }),
                AD::EthV1ProposerDuty(cm::AdditionalEthV1ProposerDutyData {
                    state_id: "finalized".into(),
                    slot: ctx.slot_v2(slot),
                    epoch: ctx.epoch_v2(slot / spe),
                }),
            )
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use eth2::types::ProposerData;

    use super::*;

    #[test]
    fn duty_keys_are_reported_as_the_beacon_node_serves_them() {
        let xmss = "0x6f5e0b2396b55bb3c308645d71cbea93ed1ad008fa667a6a473364342ae5ed03";
        let bls = "0xa99a76ed7796f7be22d5b7e85deeb7c5677e88e511e0b337618f8c4eb61349b4bf2d153f649f7b53359fe8b94a38e44c";
        for key in [xmss, bls] {
            let duty: ProposerData = serde_json::from_value(serde_json::json!({
                "pubkey": key,
                "validator_index": "1857",
                "slot": "46848",
            }))
            .unwrap();
            assert_eq!(duty_pubkey(&duty.pubkey), key);
        }
    }
}
