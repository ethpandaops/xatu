use crate::route::blocks::{Exec, view};
use crate::route::generated::canonical_beacon_block::Batch;
use crate::route::prelude::*;
use xatu_proto::xatu::eth::v1::ExecutionPayloadGloasSummary;

fn predicate(event: &DecoratedEvent) -> bool {
    has_client(event)
        && match additional(event) {
            Some(AdditionalData::EthV2BeaconBlockV2(a)) => a.finalized_when_requested,
            _ => false,
        }
}

pub(crate) fn route() -> Box<dyn Route> {
    StaticRoute::<Batch>::boxed_with(&[Name::BeaconApiEthV2BeaconBlockV2], predicate)
}

impl Batch {
    fn null_inline_payload(&mut self) {
        self.execution_payload_block_hash.push_null();
        self.execution_payload_block_number.push_null();
        self.execution_payload_fee_recipient.push_null();
        self.execution_payload_base_fee_per_gas.push_null();
        self.execution_payload_blob_gas_used.push_null();
        self.execution_payload_slot_number.push_null();
        self.execution_payload_block_access_list_root.push_null();
        self.execution_payload_excess_blob_gas.push_null();
        self.execution_payload_gas_limit.push_null();
        self.execution_payload_gas_used.push_null();
        self.execution_payload_state_root.push_null();
        self.execution_payload_parent_hash.push_null();
    }

    fn applied_payload(&mut self, x: &ExecutionPayloadGloasSummary) {
        self.execution_payload_block_hash
            .push(Some(x.block_hash.as_str()));
        self.execution_payload_block_number
            .push(x.block_number.map(|v| v.value as u32));
        self.execution_payload_fee_recipient
            .push(Some(x.fee_recipient.as_str()));
        self.execution_payload_base_fee_per_gas
            .push(parse_u128(&x.base_fee_per_gas).ok());
        self.execution_payload_blob_gas_used
            .push(x.blob_gas_used.map(|v| v.value));
        self.execution_payload_slot_number
            .push(x.slot_number.map(|v| v.value));
        self.execution_payload_block_access_list_root.push_null();
        self.execution_payload_excess_blob_gas
            .push(x.excess_blob_gas.map(|v| v.value));
        self.execution_payload_gas_limit
            .push(x.gas_limit.map(|v| v.value));
        self.execution_payload_gas_used.push(x.gas_used.map(|v| v.value));
        self.execution_payload_state_root
            .push(Some(x.state_root.as_str()));
        self.execution_payload_parent_hash
            .push(Some(x.parent_hash.as_str()));
    }

    fn null_epbs(&mut self) {
        self.builder_index.push_null();
        self.bid_value.push_null();
        self.execution_payment.push_null();
        self.payload_present.push_null();
    }
}

impl Flatten for Batch {
    fn flatten_to(&mut self, event: &DecoratedEvent) -> Result<(), FlattenError> {
        if event.event.is_none() {
            return Ok(());
        }
        let Some(Data::EthV2BeaconBlockV2(p)) = &event.data else {
            return Err(invalid("nil eth_v2_beacon_block_v2 payload"));
        };
        if p.message.is_none() {
            return Err(invalid("nil Message"));
        }
        let Some(block) = view(p.message.as_ref()) else {
            return Err(invalid("unknown block version"));
        };
        let without_eth1 = matches!(
            additional(event),
            Some(AdditionalData::EthV2BeaconBlockV2(a)) if a.version == "heze" || a.version == "pq"
        );
        let eth1 = match block.eth1_data {
            Some(eth1) => Some(eth1),
            None if without_eth1 => None,
            None => return Err(invalid("nil Eth1Data")),
        };
        if block.parent_root.is_empty() {
            return Err(invalid("empty ParentRoot"));
        }
        if block.state_root.is_empty() {
            return Err(invalid("empty StateRoot"));
        }
        if eth1.is_some_and(|e| e.block_hash.is_empty()) {
            return Err(invalid("empty Eth1DataBlockHash"));
        }
        if eth1.is_some_and(|e| e.deposit_root.is_empty()) {
            return Err(invalid("empty Eth1DataDepositRoot"));
        }
        let Some(AdditionalData::EthV2BeaconBlockV2(a)) = additional(event) else {
            return Err(invalid("nil additional EthV2BeaconBlockV2 data"));
        };
        if a.version.is_empty() {
            return Err(invalid("empty BlockVersion"));
        }
        if a.block_root.is_empty() {
            return Err(invalid("empty BlockRoot"));
        }
        if a.slot.as_ref().and_then(|s| s.start_date_time.as_ref()).is_none() {
            return Err(invalid("nil SlotStartDateTime"));
        }
        if a.epoch
            .as_ref()
            .and_then(|s| s.start_date_time.as_ref())
            .is_none()
        {
            return Err(invalid("nil EpochStartDateTime"));
        }
        if network_name(event).is_empty() {
            return Err(invalid("empty meta_network_name"));
        }
        self.updated_date_time.push(now_secs());
        self.append_metadata(event);
        self.slot.push(u64v(block.slot) as u32);
        self.proposer_index.push(u64v(block.proposer_index) as u32);
        self.parent_root.push(block.parent_root);
        self.state_root.push(block.state_root);
        self.eth1_data_block_hash.push(eth1.map_or("", |e| &e.block_hash));
        self.eth1_data_deposit_root
            .push(eth1.map_or("", |e| &e.deposit_root));
        match block.exec {
            Exec::None | Exec::Missing => {
                self.null_inline_payload();
                self.null_epbs();
            }
            Exec::Inline(x) => {
                self.execution_payload_base_fee_per_gas
                    .push(parse_u128(x.base_fee_per_gas).ok());
                self.execution_payload_block_hash.push(Some(x.block_hash));
                self.execution_payload_fee_recipient.push(Some(x.fee_recipient));
                self.execution_payload_state_root.push(Some(x.state_root));
                self.execution_payload_parent_hash.push(Some(x.parent_hash));
                self.execution_payload_block_number
                    .push(x.block_number.map(|v| v.value as u32));
                if x.has_blob_gas {
                    self.execution_payload_blob_gas_used
                        .push(x.blob_gas_used.map(|v| v.value));
                    self.execution_payload_excess_blob_gas
                        .push(x.excess_blob_gas.map(|v| v.value));
                } else {
                    self.execution_payload_blob_gas_used.push_null();
                    self.execution_payload_excess_blob_gas.push_null();
                }
                self.execution_payload_gas_limit
                    .push(x.gas_limit.map(|v| v.value));
                self.execution_payload_gas_used.push(x.gas_used.map(|v| v.value));
                self.execution_payload_slot_number.push_null();
                self.execution_payload_block_access_list_root.push_null();
                self.null_epbs();
            }
            Exec::Bid(bid) => {
                match a.execution_payload.as_ref() {
                    Some(x) => self.applied_payload(x),
                    None => self.null_inline_payload(),
                }
                match bid.and_then(|b| b.message.as_ref()) {
                    None => self.null_epbs(),
                    Some(m) => {
                        self.builder_index.push(
                            m.builder_index
                                .as_ref()
                                .and_then(|v| nullable_builder_index(v.value)),
                        );
                        self.bid_value.push(m.value.as_ref().map(|v| v.value));
                        self.execution_payment
                            .push(m.execution_payment.as_ref().map(|v| v.value));
                        self.payload_present
                            .push(a.payload_present.as_ref().map(|v| v.value));
                    }
                }
            }
        }
        self.block_version.push(&a.version);
        self.block_root.push(&a.block_root);
        let (epoch, epoch_start) = epoch_v2(a.epoch.as_ref());
        let (_, slot_start) = slot_v2(a.slot.as_ref());
        self.epoch.push(epoch as u32);
        self.epoch_start_date_time.push(epoch_start);
        self.slot_start_date_time.push(slot_start);
        let u32_opt = |v: Option<&pbjson_types::UInt64Value>| v.map(|v| v.value as u32);
        self.block_total_bytes.push(u32_opt(a.total_bytes.as_ref()));
        self.block_total_bytes_compressed
            .push(u32_opt(a.total_bytes_compressed.as_ref()));
        self.execution_payload_transactions_count
            .push(u32_opt(a.transactions_count.as_ref()));
        self.execution_payload_transactions_total_bytes
            .push(u32_opt(a.transactions_total_bytes.as_ref()));
        self.execution_payload_transactions_total_bytes_compressed
            .push(u32_opt(a.transactions_total_bytes_compressed.as_ref()));
        self.randao_reveal_size
            .push(u32_opt(a.randao_reveal_size.as_ref()));
        self.vrf_value
            .push((!a.vrf_value.is_empty()).then_some(a.vrf_value.as_str()));
        self.randao_mix
            .push((!a.randao_mix.is_empty()).then_some(a.randao_mix.as_str()));
        self.rows += 1;
        Ok(())
    }
}
