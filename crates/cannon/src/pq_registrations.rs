use std::collections::HashMap;

use anyhow::Result;
use xatu_ethereum::heze;
use xatu_proto::xatu::{
    self as x, DecoratedEvent,
    client_meta::{self as cm, AdditionalData as AD},
    decorated_event::Data as D,
    event::Name,
};

use crate::{
    beacon::E,
    events::Ctx,
    gloas::StateInput,
    util::{hex0x, u64v},
};

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Registrant {
    Validator(u64),
    Builder(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct PqRegistration {
    registrant: Registrant,
    pq_data: String,
    target_index: Option<u64>,
    sweep_threshold: Option<u16>,
    slot: u64,
    position: u64,
}

impl PqRegistration {
    fn same_registration(&self, other: &Self) -> bool {
        self.slot == other.slot
            && self.pq_data == other.pq_data
            && self.target_index == other.target_index
            && self.sweep_threshold == other.sweep_threshold
    }

    fn change(&self, change: &str) -> x::PqRegistrationChange {
        let (kind, validator_index, builder_pubkey) = match &self.registrant {
            Registrant::Validator(index) => ("validator", u64v(*index), String::new()),
            Registrant::Builder(pubkey) => ("builder", None, pubkey.clone()),
        };
        x::PqRegistrationChange {
            kind: kind.to_string(),
            change: change.to_string(),
            position: u64v(self.position),
            validator_index,
            builder_pubkey,
            pq_data: self.pq_data.clone(),
            target_index: self.target_index.and_then(u64v),
            sweep_threshold: self.sweep_threshold.and_then(|t| u64v(u64::from(t))),
            registration_slot: u64v(self.slot),
        }
    }
}

pub(crate) fn read(state: &heze::BeaconState<E>) -> Vec<PqRegistration> {
    let validators = state
        .validator_pq_registrations
        .iter()
        .zip(0..)
        .map(|(r, position)| PqRegistration {
            registrant: Registrant::Validator(r.validator_index),
            pq_data: hex0x(&r.pq_data[..]),
            target_index: Some(r.target_index),
            sweep_threshold: Some(r.sweep_threshold),
            slot: r.slot.as_u64(),
            position,
        });
    let builders = state
        .builder_pq_registrations
        .iter()
        .zip(0..)
        .map(|(r, position)| PqRegistration {
            registrant: Registrant::Builder(hex0x(r.builder_pubkey.as_serialized())),
            pq_data: hex0x(&r.pq_data[..]),
            target_index: None,
            sweep_threshold: None,
            slot: r.slot.as_u64(),
            position,
        });
    validators.chain(builders).collect()
}

fn diff(current: &[PqRegistration], previous: &[PqRegistration]) -> Vec<x::PqRegistrationChange> {
    let mut before: HashMap<&Registrant, &PqRegistration> =
        previous.iter().map(|r| (&r.registrant, r)).collect();
    let mut changes: Vec<_> = current
        .iter()
        .filter_map(|r| match before.remove(&r.registrant) {
            None => Some(r.change("added")),
            Some(old) if !r.same_registration(old) => Some(r.change("updated")),
            Some(_) => None,
        })
        .collect();
    changes.extend(
        previous
            .iter()
            .filter(|r| before.contains_key(&r.registrant))
            .map(|r| r.change("removed")),
    );
    changes
}

pub(crate) fn changes(ctx: &Ctx, input: &StateInput<'_>) -> Result<Vec<DecoratedEvent>> {
    if input.state.pq.is_some() {
        return Ok(Vec::new());
    }
    let previous = input
        .previous
        .map_or(&[][..], |(_, previous)| &previous.pq_registrations[..]);
    let changes = diff(&input.state.pq_registrations, previous);
    if changes.is_empty() {
        return Ok(Vec::new());
    }
    Ok(vec![ctx.event(
        Name::BeaconApiEthV1BeaconStatePqRegistration,
        D::EthV1BeaconStatePqRegistration(x::PqRegistrationsData { changes }),
        AD::EthV1BeaconStatePqRegistration(cm::AdditionalEthV1BeaconStatePqRegistrationsData {
            epoch: ctx.epoch_v2(input.epoch),
            state_id: input.state_id.to_string(),
        }),
    )])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn validator(index: u64, slot: u64, position: u64) -> PqRegistration {
        PqRegistration {
            registrant: Registrant::Validator(index),
            pq_data: format!("0x{index:0160x}"),
            target_index: Some(index),
            sweep_threshold: Some(64),
            slot,
            position,
        }
    }

    #[test]
    fn registrations_are_read_from_a_heze_state() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../ethereum/tests/fixtures/heze/beacon_state.ssz_snappy");
        let ssz = snap::raw::Decoder::new()
            .decompress_vec(&std::fs::read(path).unwrap())
            .unwrap();
        let state = <heze::BeaconState<E> as ssz::Decode>::from_ssz_bytes(&ssz).unwrap();
        let validator = state.validator_pq_registrations.get(0).unwrap();
        let builder = state.builder_pq_registrations.get(0).unwrap();

        let added = diff(&read(&state), &[]);

        assert_eq!(
            added.len(),
            state.validator_pq_registrations.len() + state.builder_pq_registrations.len()
        );
        assert_eq!(
            added[0],
            x::PqRegistrationChange {
                kind: "validator".to_string(),
                change: "added".to_string(),
                position: u64v(0),
                validator_index: u64v(validator.validator_index),
                builder_pubkey: String::new(),
                pq_data: hex0x(&validator.pq_data[..]),
                target_index: u64v(validator.target_index),
                sweep_threshold: u64v(u64::from(validator.sweep_threshold)),
                registration_slot: u64v(validator.slot.as_u64()),
            }
        );
        let first_builder = &added[state.validator_pq_registrations.len()];
        assert_eq!(first_builder.kind, "builder");
        assert_eq!(first_builder.position, u64v(0));
        assert_eq!(
            first_builder.builder_pubkey,
            hex0x(builder.builder_pubkey.as_serialized())
        );
    }

    #[test]
    fn a_registration_that_only_moved_in_its_list_is_not_a_change() {
        let previous = [validator(4, 10, 0), validator(7, 10, 1), validator(9, 11, 2)];
        let replaced = PqRegistration {
            sweep_threshold: Some(2048),
            ..validator(9, 40, 1)
        };
        let current = [validator(7, 10, 0), replaced, validator(2, 41, 2)];

        let got: Vec<_> = diff(&current, &previous)
            .into_iter()
            .map(|c| (c.change, c.validator_index, c.position, c.sweep_threshold))
            .collect();

        assert_eq!(
            got,
            [
                ("updated".to_string(), u64v(9), u64v(1), u64v(2048)),
                ("added".to_string(), u64v(2), u64v(2), u64v(64)),
                ("removed".to_string(), u64v(4), u64v(0), u64v(64)),
            ]
        );
    }
}
