use std::collections::HashSet;

use alloy_eips::eip7928::AccountChanges;
use alloy_primitives::{U256, keccak256};
use alloy_rlp::Decodable;
use anyhow::{Result, anyhow, bail};
use ssz::Encode;
use types::{
    Address, BeaconState, BeaconStateError, BuilderPendingPayment, BuilderPendingWithdrawal,
    ExecutionBlockHash, PayloadAttestation, SignedBeaconBlock,
};
use xatu_ethereum::{
    beacon_block::{
        SignedBlock, SignedEnvelope, builder_deposit, builder_exit, builder_pq_registration,
        payload_attestation_data, signed_bid, signed_bid_pq, validator_pq_registration,
    },
    heze,
};
use xatu_proto::xatu::{
    self as x, BlockIdentifier, DecoratedEvent,
    client_meta::{self as cm, AdditionalData as AD},
    decorated_event::Data as D,
    eth::v1,
    event::Name,
};

use crate::{
    beacon::{Block, E},
    convert::{root, ssz_hex},
    events::Ctx,
    util::{boolv, hex0x, strv, u32v, u64v},
};

const FAR_FUTURE_EPOCH: u64 = u64::MAX;
const AVAILABILITY_EPOCH_LAG: u64 = 2;

struct StateBuilder {
    pubkey: Vec<u8>,
    version: u8,
    execution_address: Address,
    balance: u64,
    deposit_epoch: u64,
    withdrawable_epoch: u64,
}

impl From<&types::Builder> for StateBuilder {
    fn from(b: &types::Builder) -> Self {
        Self {
            // A builder's XMSS key is widened to the 48 bytes the builders table holds with 16 leading zero
            // bytes, the deposit key form of the PQ beacon API.
            pubkey: [&[0u8; 16][..], b.pubkey.as_bytes()].concat(),
            version: b.version,
            execution_address: b.execution_address,
            balance: b.balance,
            deposit_epoch: b.deposit_epoch.as_u64(),
            withdrawable_epoch: b.withdrawable_epoch.as_u64(),
        }
    }
}

impl From<&heze::Builder> for StateBuilder {
    fn from(b: &heze::Builder) -> Self {
        Self {
            pubkey: b.pubkey.serialize().to_vec(),
            version: b.version,
            execution_address: b.execution_address,
            balance: b.balance,
            deposit_epoch: b.deposit_epoch.as_u64(),
            withdrawable_epoch: b.withdrawable_epoch.as_u64(),
        }
    }
}

pub(crate) struct GloasEpochState {
    pub(crate) slot: u64,
    latest_block_header_slot: u64,
    finalized_epoch: u64,
    ptc_window: Vec<Vec<u64>>,
    builders: Vec<StateBuilder>,
    builder_pending_payments: Vec<BuilderPendingPayment>,
    builder_pending_withdrawals: Vec<BuilderPendingWithdrawal>,
    execution_payload_availability: Vec<u8>,
}

macro_rules! epoch_state {
    ($s:expr) => {
        GloasEpochState {
            slot: $s.slot.as_u64(),
            latest_block_header_slot: $s.latest_block_header.slot.as_u64(),
            finalized_epoch: $s.finalized_checkpoint.epoch.as_u64(),
            ptc_window: $s.ptc_window.iter().map(|c| c.to_vec()).collect(),
            builders: $s.builders.iter().map(StateBuilder::from).collect(),
            builder_pending_payments: $s.builder_pending_payments.iter().cloned().collect(),
            builder_pending_withdrawals: $s.builder_pending_withdrawals.iter().cloned().collect(),
            execution_payload_availability: $s.execution_payload_availability.as_ssz_bytes(),
        }
    };
}

impl GloasEpochState {
    pub(crate) fn new(state: &BeaconState<E>) -> Result<Self> {
        match state {
            BeaconState::Gloas(s) => Ok(epoch_state!(s)),
            BeaconState::Pq(s) => Ok(epoch_state!(s)),
            _ => bail!(
                "beacon state is {}, expected gloas or pq",
                state.fork_name_unchecked()
            ),
        }
    }

    pub(crate) fn from_heze(s: &heze::BeaconState<E>) -> Self {
        epoch_state!(s)
    }

    fn ptc(&self, slot: u64, slots_per_epoch: u64) -> Result<&[u64]> {
        let len = self.ptc_window.len() as u64;
        if slots_per_epoch == 0 || len < 2 * slots_per_epoch || !len.is_multiple_of(slots_per_epoch) {
            bail!("unexpected ptc window of {len} committees for {slots_per_epoch} slots per epoch");
        }
        let epoch = slot / slots_per_epoch;
        let state_epoch = self.slot / slots_per_epoch;
        let lookahead = len / slots_per_epoch - 2;
        let index = if epoch < state_epoch {
            if epoch + 1 != state_epoch {
                bail!(
                    "slot {slot} is more than one epoch behind state slot {}",
                    self.slot
                );
            }
            slot % slots_per_epoch
        } else if epoch <= state_epoch + lookahead {
            (epoch - state_epoch + 1) * slots_per_epoch + slot % slots_per_epoch
        } else {
            bail!(
                "slot {slot} is beyond the ptc lookahead of state slot {}",
                self.slot
            );
        };
        Ok(&self.ptc_window[index as usize])
    }

    fn payload_available(&self, slot: u64) -> Result<bool> {
        let bits = self.execution_payload_availability.len() as u64 * 8;
        if bits == 0 {
            bail!("state has no execution payload availability bits");
        }
        if slot > self.slot || self.slot - slot >= bits {
            bail!(
                "slot {slot} is outside the availability window of state slot {}",
                self.slot
            );
        }
        let bit = slot % bits;
        Ok(self.execution_payload_availability[(bit / 8) as usize] >> (bit % 8) & 1 == 1)
    }

    // A slot's payload is applied, and its availability bit set, only by a later block.
    fn payload_availability_settled(&self, slot: u64) -> bool {
        slot < self.latest_block_header_slot
    }
}

pub(crate) struct StateInput<'a> {
    pub(crate) epoch: u64,
    pub(crate) state_id: &'a str,
    pub(crate) state: &'a GloasEpochState,
    pub(crate) slots_per_epoch: u64,
    pub(crate) fork_epoch: u64,
}

pub(crate) fn ptc_members(ctx: &Ctx, input: &StateInput<'_>) -> Result<Vec<DecoratedEvent>> {
    let spe = input.slots_per_epoch;
    let first = input.epoch * spe;
    let mut events = Vec::new();
    for slot in first..first + spe {
        let committee = input
            .state
            .ptc(slot, spe)
            .map_err(|e| anyhow!("failed to read payload timeliness committee of slot {slot}: {e}"))?;
        if committee.is_empty() {
            bail!("payload timeliness committee of slot {slot} is empty");
        }
        for (position, validator) in committee.iter().enumerate() {
            events.push(ctx.event(
                Name::BeaconApiEthV1BeaconStatePtcMember,
                D::EthV1BeaconStatePtcMember(x::PtcMemberData {
                    position: u64v(position as u64),
                    validator_index: u64v(*validator),
                }),
                AD::EthV1BeaconStatePtcMember(cm::AdditionalEthV1BeaconStatePtcMemberData {
                    slot: ctx.slot_v2(slot),
                    epoch: ctx.epoch_v2(input.epoch),
                    state_id: input.state_id.to_string(),
                }),
            ));
        }
    }
    Ok(events)
}

fn builder_status(builder: &StateBuilder, finalized_epoch: u64) -> &'static str {
    if builder.withdrawable_epoch != FAR_FUTURE_EPOCH {
        "exited"
    } else if builder.deposit_epoch < finalized_epoch {
        "active"
    } else {
        "pending"
    }
}

pub(crate) fn builders(ctx: &Ctx, input: &StateInput<'_>) -> Vec<DecoratedEvent> {
    input
        .state
        .builders
        .iter()
        .enumerate()
        .map(|(index, b)| {
            ctx.event(
                Name::BeaconApiEthV1BeaconStateBuilder,
                D::EthV1BeaconStateBuilder(x::BuilderData {
                    index: u64v(index as u64),
                    pubkey: hex0x(&b.pubkey),
                    version: u32v(u32::from(b.version)),
                    execution_address: hex0x(b.execution_address.as_slice()),
                    balance: u64v(b.balance),
                    deposit_epoch: u64v(b.deposit_epoch),
                    withdrawable_epoch: u64v(b.withdrawable_epoch),
                    status: builder_status(b, input.state.finalized_epoch).to_string(),
                }),
                AD::EthV1BeaconStateBuilder(cm::AdditionalEthV1BeaconStateBuilderData {
                    epoch: ctx.epoch_v2(input.epoch),
                    state_id: input.state_id.to_string(),
                }),
            )
        })
        .collect()
}

fn is_empty_payment(p: &BuilderPendingPayment) -> bool {
    p.weight == 0
        && p.proposer_index == 0
        && p.withdrawal.amount == 0
        && p.withdrawal.builder_index == 0
        && p.withdrawal.fee_recipient.is_zero()
}

pub(crate) fn builder_pending_payments(ctx: &Ctx, input: &StateInput<'_>) -> Result<Vec<DecoratedEvent>> {
    let spe = input.slots_per_epoch;
    let payments = &input.state.builder_pending_payments;
    if payments.len() as u64 != 2 * spe {
        bail!(
            "state has {} builder pending payments, expected {}",
            payments.len(),
            2 * spe
        );
    }
    let mut events = Vec::new();
    for (index, payment) in payments.iter().enumerate() {
        if is_empty_payment(payment) {
            continue;
        }
        let index = index as u64;
        let slot = if index >= spe {
            input.epoch * spe + index - spe
        } else if input.epoch == 0 {
            bail!("builder pending payment {index} precedes the first epoch");
        } else {
            (input.epoch - 1) * spe + index
        };
        events.push(ctx.event(
            Name::BeaconApiEthV1BeaconStateBuilderPendingPayment,
            D::EthV1BeaconStateBuilderPendingPayment(x::BuilderPendingPaymentData {
                payment_index: u64v(index),
                weight: u64v(payment.weight),
                fee_recipient: hex0x(payment.withdrawal.fee_recipient.as_slice()),
                amount: u64v(payment.withdrawal.amount),
                builder_index: u64v(payment.withdrawal.builder_index),
                proposer_index: u64v(payment.proposer_index),
            }),
            AD::EthV1BeaconStateBuilderPendingPayment(
                cm::AdditionalEthV1BeaconStateBuilderPendingPaymentData {
                    epoch: ctx.epoch_v2(input.epoch),
                    slot: ctx.slot_v2(slot),
                    state_id: input.state_id.to_string(),
                },
            ),
        ));
    }
    Ok(events)
}

pub(crate) fn builder_pending_withdrawals(ctx: &Ctx, input: &StateInput<'_>) -> Vec<DecoratedEvent> {
    input
        .state
        .builder_pending_withdrawals
        .iter()
        .enumerate()
        .map(|(position, w)| {
            ctx.event(
                Name::BeaconApiEthV1BeaconStateBuilderPendingWithdrawal,
                D::EthV1BeaconStateBuilderPendingWithdrawal(x::BuilderPendingWithdrawalData {
                    fee_recipient: hex0x(w.fee_recipient.as_slice()),
                    amount: u64v(w.amount),
                    builder_index: u64v(w.builder_index),
                }),
                AD::EthV1BeaconStateBuilderPendingWithdrawal(
                    cm::AdditionalEthV1BeaconStateBuilderPendingWithdrawalData {
                        epoch: ctx.epoch_v2(input.epoch),
                        state_id: input.state_id.to_string(),
                        position_in_queue: u64v(position as u64),
                    },
                ),
            )
        })
        .collect()
}

pub(crate) fn payload_availability(ctx: &Ctx, input: &StateInput<'_>) -> Result<Vec<DecoratedEvent>> {
    let Some(slot_epoch) = input.epoch.checked_sub(AVAILABILITY_EPOCH_LAG) else {
        return Ok(Vec::new());
    };
    if slot_epoch < input.fork_epoch {
        return Ok(Vec::new());
    }
    let spe = input.slots_per_epoch;
    let first_gloas_slot = input.fork_epoch * spe;
    let first = slot_epoch * spe;
    let mut events = Vec::new();
    for slot in first..first + spe {
        if slot <= first_gloas_slot {
            continue;
        }
        if !input.state.payload_availability_settled(slot) {
            bail!(
                "execution payload availability of slot {slot} is not settled in the state at slot {}",
                input.state.slot
            );
        }
        let available = input.state.payload_available(slot)?;
        events.push(ctx.event(
            Name::BeaconApiEthV1BeaconStateExecutionPayloadAvailability,
            D::EthV1BeaconStateExecutionPayloadAvailability(x::ExecutionPayloadAvailabilityData {
                available: boolv(available),
            }),
            AD::EthV1BeaconStateExecutionPayloadAvailability(
                cm::AdditionalEthV1BeaconStateExecutionPayloadAvailabilityData {
                    slot: ctx.slot_v2(slot),
                    epoch: ctx.epoch_v2(slot_epoch),
                    state_id: input.state_id.to_string(),
                },
            ),
        ));
    }
    Ok(events)
}

pub(crate) fn payload_attestation(a: &PayloadAttestation<E>) -> v1::PayloadAttestation {
    v1::PayloadAttestation {
        aggregation_bits: hex0x(&a.aggregation_bits.as_ssz_bytes()),
        data: payload_attestation_data(&a.data),
        signature: ssz_hex(&a.signature),
    }
}

pub(crate) fn payload_attestations(ctx: &Ctx, block: &Block) -> Vec<DecoratedEvent> {
    let attestations = block.block.payload_attestations();
    if attestations.is_empty() {
        return Vec::new();
    }
    let id = ctx.block_identifier(block);
    attestations
        .iter()
        .enumerate()
        .map(|(position, a)| {
            ctx.event(
                Name::BeaconApiEthV2BeaconBlockPayloadAttestation,
                D::EthV2BeaconBlockPayloadAttestation(payload_attestation(a)),
                AD::EthV2BeaconBlockPayloadAttestation(
                    cm::AdditionalEthV2BeaconBlockPayloadAttestationData {
                        block: Some(id.clone()),
                        position: u32v(position as u32),
                    },
                ),
            )
        })
        .collect()
}

pub(crate) fn bid_hashes(
    block: &SignedBlock<E>,
) -> Result<(ExecutionBlockHash, ExecutionBlockHash), BeaconStateError> {
    let bid = block
        .execution_payload_bid()
        .ok_or(BeaconStateError::IncorrectStateVariant)?;
    Ok((bid.parent_block_hash, bid.block_hash))
}

pub(crate) fn execution_payload_bid(ctx: &Ctx, block: &Block) -> Vec<DecoratedEvent> {
    let bid = match &block.block {
        SignedBlock::Lighthouse(SignedBeaconBlock::Pq(b)) => {
            signed_bid_pq(&b.message.body.signed_execution_payload_bid)
        }
        other => match other.signed_execution_payload_bid() {
            Some(bid) => signed_bid(bid),
            None => return Vec::new(),
        },
    };
    vec![ctx.event(
        Name::BeaconApiEthV2BeaconBlockExecutionPayloadBid,
        D::EthV2BeaconBlockExecutionPayloadBid(bid),
        AD::EthV2BeaconBlockExecutionPayloadBid(cm::AdditionalEthV2BeaconBlockExecutionPayloadBidData {
            block: Some(ctx.block_identifier(block)),
        }),
    )]
}

fn payload_identity(envelope: &SignedEnvelope<E>) -> (u64, String) {
    let payload = envelope.payload();
    (payload.block_number, root(&payload.block_hash.into_root()))
}

pub(crate) fn builder_deposits(
    ctx: &Ctx,
    id: &BlockIdentifier,
    envelope: &SignedEnvelope<E>,
) -> Vec<DecoratedEvent> {
    let (number, hash) = payload_identity(envelope);
    envelope
        .builder_deposits()
        .iter()
        .enumerate()
        .map(|(position, d)| {
            ctx.event(
                Name::BeaconApiEthV2BeaconBlockExecutionRequestBuilderDeposit,
                D::EthV2BeaconBlockExecutionRequestBuilderDeposit(builder_deposit(d)),
                AD::EthV2BeaconBlockExecutionRequestBuilderDeposit(
                    cm::AdditionalEthV2BeaconBlockExecutionRequestBuilderDepositData {
                        block: Some(id.clone()),
                        position_in_block: u64v(position as u64),
                        block_number: u64v(number),
                        block_hash: hash.clone(),
                    },
                ),
            )
        })
        .collect()
}

pub(crate) fn builder_exits(
    ctx: &Ctx,
    id: &BlockIdentifier,
    envelope: &SignedEnvelope<E>,
) -> Vec<DecoratedEvent> {
    let (number, hash) = payload_identity(envelope);
    envelope
        .builder_exits()
        .iter()
        .enumerate()
        .map(|(position, e)| {
            ctx.event(
                Name::BeaconApiEthV2BeaconBlockExecutionRequestBuilderExit,
                D::EthV2BeaconBlockExecutionRequestBuilderExit(builder_exit(e)),
                AD::EthV2BeaconBlockExecutionRequestBuilderExit(
                    cm::AdditionalEthV2BeaconBlockExecutionRequestBuilderExitData {
                        block: Some(id.clone()),
                        position_in_block: u64v(position as u64),
                        block_number: u64v(number),
                        block_hash: hash.clone(),
                    },
                ),
            )
        })
        .collect()
}

pub(crate) fn validator_pq_registrations(
    ctx: &Ctx,
    id: &BlockIdentifier,
    envelope: &SignedEnvelope<E>,
) -> Vec<DecoratedEvent> {
    let (number, hash) = payload_identity(envelope);
    envelope
        .validator_pq_registrations()
        .iter()
        .enumerate()
        .map(|(position, r)| {
            ctx.event(
                Name::BeaconApiEthV2BeaconBlockExecutionRequestValidatorPqRegistration,
                D::EthV2BeaconBlockExecutionRequestValidatorPqRegistration(validator_pq_registration(r)),
                AD::EthV2BeaconBlockExecutionRequestValidatorPqRegistration(
                    cm::AdditionalEthV2BeaconBlockExecutionRequestValidatorPqRegistrationData {
                        block: Some(id.clone()),
                        position_in_block: u64v(position as u64),
                        block_number: u64v(number),
                        block_hash: hash.clone(),
                    },
                ),
            )
        })
        .collect()
}

pub(crate) fn builder_pq_registrations(
    ctx: &Ctx,
    id: &BlockIdentifier,
    envelope: &SignedEnvelope<E>,
) -> Vec<DecoratedEvent> {
    let (number, hash) = payload_identity(envelope);
    envelope
        .builder_pq_registrations()
        .iter()
        .enumerate()
        .map(|(position, r)| {
            ctx.event(
                Name::BeaconApiEthV2BeaconBlockExecutionRequestBuilderPqRegistration,
                D::EthV2BeaconBlockExecutionRequestBuilderPqRegistration(builder_pq_registration(r)),
                AD::EthV2BeaconBlockExecutionRequestBuilderPqRegistration(
                    cm::AdditionalEthV2BeaconBlockExecutionRequestBuilderPqRegistrationData {
                        block: Some(id.clone()),
                        position_in_block: u64v(position as u64),
                        block_number: u64v(number),
                        block_hash: hash.clone(),
                    },
                ),
            )
        })
        .collect()
}

fn decode_bal(raw: &[u8]) -> Result<Vec<AccountChanges>> {
    let mut buf = raw;
    let accounts = Vec::<AccountChanges>::decode(&mut buf).map_err(|e| anyhow!("rlp: {e}"))?;
    if !buf.is_empty() {
        bail!("rlp: input contains more than one value");
    }
    Ok(accounts)
}

fn word(v: &U256) -> String {
    hex0x(&v.to_be_bytes::<32>())
}

fn count(n: usize) -> Option<xatu_proto::pbjson_types::UInt32Value> {
    u32v(u32::try_from(n).unwrap_or(u32::MAX))
}

pub(crate) fn access_list_summary(
    ctx: &Ctx,
    id: &BlockIdentifier,
    slot: u64,
    envelope: &SignedEnvelope<E>,
) -> Result<Vec<DecoratedEvent>> {
    let raw = &envelope.payload().block_access_list[..];
    if raw.is_empty() {
        return Ok(Vec::new());
    }
    let accounts_list = decode_bal(raw).map_err(|e| {
        anyhow!(
            "failed to summarise block access list for slot {slot}: failed to decode block access list: {e}"
        )
    })?;
    let mut accounts = HashSet::new();
    let mut slots_changed = HashSet::new();
    let mut slots_read = HashSet::new();
    let (mut storage, mut balance, mut nonce, mut code) = (0usize, 0usize, 0usize, 0usize);
    for a in &accounts_list {
        accounts.insert(a.address);
        for s in &a.storage_changes {
            slots_changed.insert((a.address, s.slot));
            storage += s.changes.len();
        }
        for s in &a.storage_reads {
            slots_read.insert((a.address, *s));
        }
        balance += a.balance_changes.len();
        nonce += a.nonce_changes.len();
        code += a.code_changes.len();
    }
    let (number, hash) = payload_identity(envelope);
    Ok(vec![ctx.event(
        Name::BeaconApiEthV2BeaconBlockAccessListSummary,
        D::EthV2BeaconBlockAccessListSummary(v1::BlockAccessListSummary {
            accounts_touched: count(accounts.len()),
            storage_slots_changed: count(slots_changed.len()),
            storage_changes: count(storage),
            storage_reads: count(slots_read.len()),
            balance_changes: count(balance),
            nonce_changes: count(nonce),
            code_changes: count(code),
            total_changes: count(storage + balance + nonce + code),
            bal_size_bytes: count(raw.len()),
            bal_hash: strv(hex0x(keccak256(raw).as_slice())),
        }),
        AD::EthV2BeaconBlockAccessListSummary(cm::AdditionalEthV2BeaconBlockAccessListSummaryData {
            block: Some(id.clone()),
            block_number: u64v(number),
            block_hash: hash,
        }),
    )])
}

pub(crate) fn access_list(
    ctx: &Ctx,
    id: &BlockIdentifier,
    envelope: &SignedEnvelope<E>,
) -> Vec<DecoratedEvent> {
    let raw = &envelope.payload().block_access_list[..];
    let Ok(accounts) = decode_bal(raw) else {
        return Vec::new();
    };
    let (number, hash) = payload_identity(envelope);
    let mut events = Vec::new();
    let mut push = |change: v1::BlockAccessListChange| {
        events.push(ctx.event(
            Name::BeaconApiEthV2BeaconBlockAccessList,
            D::EthV2BeaconBlockAccessList(change),
            AD::EthV2BeaconBlockAccessList(cm::AdditionalEthV2BeaconBlockAccessListData {
                block: Some(id.clone()),
                block_number: u64v(number),
                block_hash: hash.clone(),
            }),
        ));
    };
    for a in &accounts {
        let addr = strv(hex0x(a.address.as_slice()));
        let change = |change_type: &str, index: Option<u64>, key: Option<String>, value: Option<String>| {
            v1::BlockAccessListChange {
                address: addr.clone(),
                change_type: change_type.to_string(),
                block_access_index: index.and_then(|i| u32v(i as u32)),
                storage_key: key.and_then(strv),
                new_value: value.and_then(strv),
            }
        };
        let mut writes = 0;
        for s in &a.storage_changes {
            for w in &s.changes {
                writes += 1;
                push(change(
                    "storage",
                    Some(w.block_access_index.get()),
                    Some(word(&s.slot)),
                    Some(word(&w.new_value)),
                ));
            }
        }
        for b in &a.balance_changes {
            push(change(
                "balance",
                Some(b.block_access_index.get()),
                None,
                Some(b.post_balance.to_string()),
            ));
        }
        for n in &a.nonce_changes {
            push(change(
                "nonce",
                Some(n.block_access_index.get()),
                None,
                Some(n.new_nonce.to_string()),
            ));
        }
        for c in &a.code_changes {
            push(change(
                "code",
                Some(c.block_access_index.get()),
                None,
                Some(hex0x(c.new_code())),
            ));
        }
        for r in &a.storage_reads {
            push(change("storage_read", None, Some(word(r)), None));
        }
        if writes == 0
            && a.storage_reads.is_empty()
            && a.balance_changes.is_empty()
            && a.nonce_changes.is_empty()
            && a.code_changes.is_empty()
        {
            push(change("touched", None, None, None));
        }
    }
    events
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_go_ethereum_block_access_lists() {
        let raw = alloy_primitives::hex::decode(
            "f4f3940102030405060708090a0b0c0d0e0f1011121314c6c501c3c20107c20203c8c7028502540be400c3c20209c6c50383aabbcc",
        )
        .unwrap();
        let accounts = decode_bal(&raw).unwrap();
        assert_eq!(accounts.len(), 1);
        let a = &accounts[0];
        assert_eq!(a.storage_changes[0].slot, U256::from(1));
        assert_eq!(a.storage_changes[0].changes[0].new_value, U256::from(7));
        assert_eq!(a.storage_reads, vec![U256::from(2), U256::from(3)]);
        assert_eq!(a.balance_changes[0].post_balance, U256::from(10_000_000_000u64));
        assert_eq!(a.nonce_changes[0].new_nonce, 9);
        assert_eq!(&a.code_changes[0].new_code()[..], &[0xaa, 0xbb, 0xcc]);
        assert!(decode_bal(&[raw.clone(), vec![0x80]].concat()).is_err());
    }
}
