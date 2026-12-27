use pbjson_types::StringValue;
use sha2::{Digest, Sha256};
use xatu_proto::xatu::eth::v1::Attestation;
use xatu_proto::xatu::{AttestingValidatorV2, EpochV2, SlotV2};

use crate::route::convert::decode_hex;
use crate::route::generated::libp2p_gossipsub_message_payload::Batch;
use crate::route::prelude::*;

const MESSAGE_DOMAIN_VALID_SNAPPY: [u8; 4] = [1, 0, 0, 0];
const MESSAGE_ID_LENGTH: usize = 20;

pub(crate) fn route() -> Box<dyn Route> {
    StaticRoute::<Batch>::boxed_with(
        &[
            Name::Libp2pTraceGossipsubMessagePayload,
            Name::Libp2pTraceGossipsubBeaconAttestation,
        ],
        |event| match &event.data {
            Some(Data::Libp2pTraceGossipsubBeaconAttestation(vote)) => !vote.signature.is_empty(),
            _ => true,
        },
    )
}

struct Received<'a> {
    topic: &'a str,
    message_id: &'a str,
    wallclock_slot: &'a SlotV2,
    wallclock_epoch: &'a EpochV2,
}

impl Flatten for Batch {
    fn flatten_to(&mut self, event: &DecoratedEvent) -> Result<(), FlattenError> {
        if event.event.is_none() {
            return Ok(());
        }
        match &event.data {
            Some(Data::Libp2pTraceGossipsubMessagePayload(payload)) => {
                let a = match additional(event) {
                    Some(AdditionalData::Libp2pTraceGossipsubMessagePayload(a)) => Some(a),
                    _ => None,
                };
                let received = received(
                    a.and_then(|a| a.topic.as_ref()),
                    a.and_then(|a| a.message_id.as_ref()),
                    a.and_then(|a| a.wallclock_slot.as_ref()),
                    a.and_then(|a| a.wallclock_epoch.as_ref()),
                )?;
                let size = u32v(a.and_then(|a| a.message_size.as_ref()));
                self.push_message(event, &received, size, &payload.data, now_secs());
            }
            Some(Data::Libp2pTraceGossipsubBeaconAttestation(vote)) => {
                let a = match additional(event) {
                    Some(AdditionalData::Libp2pTraceGossipsubBeaconAttestation(a)) => Some(a),
                    _ => None,
                };
                let received = received(
                    a.and_then(|a| a.topic.as_ref()),
                    a.and_then(|a| a.message_id.as_ref()),
                    a.and_then(|a| a.wallclock_slot.as_ref()),
                    a.and_then(|a| a.wallclock_epoch.as_ref()),
                )?;
                let ssz = a
                    .and_then(|a| a.attesting_validator.as_ref())
                    .and_then(|validator| rebuild_vote(vote, validator, &received))
                    .ok_or_else(|| invalid("vote does not hash to its message_id"))?;
                let data = snap::raw::Encoder::new()
                    .compress_vec(&ssz)
                    .map_err(|e| FlattenError::Other(format!("compressing vote: {e}")))?;
                let (_, older_than_any_captured_row) = slot_v2(Some(received.wallclock_slot));
                self.push_message(
                    event,
                    &received,
                    data.len() as u32,
                    &data,
                    older_than_any_captured_row,
                );
            }
            _ => return Err(invalid("nil libp2p_trace_gossipsub_message_payload payload")),
        }
        Ok(())
    }
}

impl Batch {
    fn push_message(
        &mut self,
        event: &DecoratedEvent,
        received: &Received<'_>,
        size: u32,
        data: &[u8],
        updated: i64,
    ) {
        let topic = parse_topic(received.topic);
        let (slot, slot_start) = slot_v2(Some(received.wallclock_slot));
        let (epoch, epoch_start) = epoch_v2(Some(received.wallclock_epoch));
        self.updated_date_time.push(updated);
        self.event_date_time.push(event_ts(event));
        self.wallclock_slot.push(slot as u32);
        self.wallclock_slot_start_date_time.push(slot_start);
        self.wallclock_epoch.push(epoch as u32);
        self.wallclock_epoch_start_date_time.push(epoch_start);
        self.topic_layer.push(topic.layer);
        self.topic_fork_digest_value.push(topic.fork_digest_value);
        self.topic_name.push(topic.name);
        self.topic_encoding.push(topic.encoding);
        self.message_id.push(received.message_id);
        self.message_size.push(size);
        self.message_data.push(data);
        self.append_metadata(event);
        self.rows += 1;
    }
}

fn received<'a>(
    topic: Option<&'a StringValue>,
    message_id: Option<&'a StringValue>,
    wallclock_slot: Option<&'a SlotV2>,
    wallclock_epoch: Option<&'a EpochV2>,
) -> Result<Received<'a>, FlattenError> {
    Ok(Received {
        topic: strv(topic),
        message_id: message_id
            .map(|v| v.value.as_str())
            .ok_or_else(|| invalid("nil additional.message_id"))?,
        wallclock_epoch: wallclock_epoch.ok_or_else(|| invalid("nil additional.wallclock_epoch"))?,
        wallclock_slot: wallclock_slot.ok_or_else(|| invalid("nil additional.wallclock_slot"))?,
    })
}

/// The SSZ `SingleAttestation` a vote was gossiped as, or `None` when no rebuild of it has the message's ID.
///
/// Clients do not report `data.index`. It is 0 or 1 from Gloas, where it says whether the payload was present,
/// and 0 before.
fn rebuild_vote(
    vote: &Attestation,
    validator: &AttestingValidatorV2,
    received: &Received<'_>,
) -> Option<Vec<u8>> {
    let message_id = decode_hex(received.message_id)?;
    let data = vote.data.as_ref()?;
    let (source, target) = (data.source.as_ref()?, data.target.as_ref()?);
    let block_root = decode_hex(&data.beacon_block_root)?;
    let source_root = decode_hex(&source.root)?;
    let target_root = decode_hex(&target.root)?;
    let signature = decode_hex(&vote.signature)?;
    (0..=1_u64)
        .map(|index| {
            [
                &u64v(validator.committee_index.as_ref()).to_le_bytes()[..],
                &u64v(validator.index.as_ref()).to_le_bytes(),
                &data.slot.to_le_bytes(),
                &index.to_le_bytes(),
                &block_root,
                &source.epoch.to_le_bytes(),
                &source_root,
                &target.epoch.to_le_bytes(),
                &target_root,
                &signature,
            ]
            .concat()
        })
        .find(|ssz| gossip_message_id(received.topic, ssz) == message_id)
}

/// The Altair `message-id` of a message that decompressed:
/// <https://github.com/ethereum/consensus-specs/blob/master/specs/altair/p2p-interface.md#topics-and-messages>
fn gossip_message_id(topic: &str, data: &[u8]) -> Vec<u8> {
    let hash = Sha256::new()
        .chain_update(MESSAGE_DOMAIN_VALID_SNAPPY)
        .chain_update((topic.len() as u64).to_le_bytes())
        .chain_update(topic)
        .chain_update(data)
        .finalize();
    hash[..MESSAGE_ID_LENGTH].to_vec()
}
