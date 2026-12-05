use crate::route::blocks::{Exec, view};
use crate::route::generated::beacon_api_eth_v2_beacon_block::Batch;
use crate::route::prelude::*;

pub(crate) fn route() -> Box<dyn Route> {
    StaticRoute::<Batch>::boxed(&[Name::BeaconApiEthV2BeaconBlockV2])
}

impl Batch {
    fn null_inline_payload(&mut self) {
        self.execution_payload_block_hash.push_null();
        self.execution_payload_block_number.push_null();
        self.execution_payload_fee_recipient.push_null();
        self.execution_payload_base_fee_per_gas.push_null();
        self.execution_payload_blob_gas_used.push_null();
        self.execution_payload_excess_blob_gas.push_null();
        self.execution_payload_slot_number.push_null();
        self.execution_payload_gas_limit.push_null();
        self.execution_payload_gas_used.push_null();
        self.execution_payload_state_root.push_default();
        self.execution_payload_parent_hash.push_default();
    }

    fn null_epbs(&mut self) {
        self.builder_index.push_null();
        self.bid_value.push_null();
        self.execution_payment.push_null();
        self.payload_present.push_null();
    }

    fn graffiti(&mut self, graffiti: &str) {
        if let Some((_, text)) = decode_graffiti(graffiti) {
            self.graffiti.push(Some(graffiti));
            self.graffiti_text.push(Some(text));
        } else {
            self.graffiti.push_null();
            self.graffiti_text.push_null();
        }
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
        let Some(block) = view(p.message.as_ref()) else {
            return Err(invalid("nil Message"));
        };
        self.updated_date_time.push(now_secs());
        self.event_date_time.push(event_ts(event));
        self.append_metadata(event);
        self.slot.push(u64v(block.slot) as u32);
        self.parent_root.push(block.parent_root);
        self.state_root.push(block.state_root);
        self.proposer_index.push(u64v(block.proposer_index) as u32);
        if let Some(e) = block.eth1_data {
            self.eth1_data_block_hash.push(&e.block_hash);
            self.eth1_data_deposit_root.push(&e.deposit_root);
        } else {
            self.eth1_data_block_hash.push_default();
            self.eth1_data_deposit_root.push_default();
        }
        self.graffiti(block.graffiti);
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
                self.execution_payload_state_root.push(x.state_root);
                self.execution_payload_parent_hash.push(x.parent_hash);
                self.execution_payload_block_number
                    .push(x.block_number.map(|v| v.value as u32));
                if x.has_blob_gas {
                    self.execution_payload_blob_gas_used
                        .push(x.blob_gas_used.map(|v| v.value));
                    self.execution_payload_excess_blob_gas
                        .push(x.excess_blob_gas.map(|v| v.value));
                }
                self.execution_payload_gas_limit
                    .push(x.gas_limit.map(|v| v.value));
                self.execution_payload_gas_used.push(x.gas_used.map(|v| v.value));
                if !x.has_blob_gas {
                    self.execution_payload_blob_gas_used.push_null();
                    self.execution_payload_excess_blob_gas.push_null();
                }
                self.execution_payload_slot_number.push_null();
                self.null_epbs();
            }
            Exec::Bid(bid) => {
                self.null_inline_payload();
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
                        self.payload_present.push_null();
                    }
                }
            }
        }
        let a = match additional(event) {
            Some(AdditionalData::EthV2BeaconBlockV2(a)) => Some(a),
            _ => None,
        };
        let epoch = a.and_then(|a| a.epoch.as_ref());
        self.epoch
            .push(u64v(epoch.and_then(|e| e.number.as_ref())) as u32);
        self.slot_start_date_time.push(
            a.and_then(|a| a.slot.as_ref())
                .and_then(|s| s.start_date_time.as_ref()),
        );
        self.epoch_start_date_time
            .push(epoch.and_then(|e| e.start_date_time.as_ref()));
        self.block_root.push(a.map_or("", |a| a.block_root.as_str()));
        self.block_version.push(a.map_or("", |a| a.version.as_str()));
        let u32_opt = |v: Option<&pbjson_types::UInt64Value>| v.map(|v| v.value as u32);
        self.block_total_bytes
            .push(u32_opt(a.and_then(|a| a.total_bytes.as_ref())));
        self.block_total_bytes_compressed
            .push(u32_opt(a.and_then(|a| a.total_bytes_compressed.as_ref())));
        self.execution_payload_transactions_count
            .push(u32_opt(a.and_then(|a| a.transactions_count.as_ref())));
        self.execution_payload_transactions_total_bytes
            .push(u32_opt(a.and_then(|a| a.transactions_total_bytes.as_ref())));
        self.execution_payload_transactions_total_bytes_compressed
            .push(u32_opt(
                a.and_then(|a| a.transactions_total_bytes_compressed.as_ref()),
            ));
        self.rows += 1;
        Ok(())
    }
}
