use xatu_proto::xatu::eth::v1::ExecutionPayloadGloasSummary;
use xatu_proto::xatu::eth::v2::BlockVersion;

use crate::route::blocks::{Exec, view};
use crate::route::generated::beacon_api_eth_v3_validator_block::Batch;
use crate::route::prelude::*;

pub(crate) fn route() -> Box<dyn Route> {
    StaticRoute::<Batch>::boxed(&[Name::BeaconApiEthV3ValidatorBlock])
}

impl Batch {
    fn no_payload(&mut self) {
        self.execution_payload_block_number.push(0);
        self.execution_payload_base_fee_per_gas.push_null();
        self.execution_payload_blob_gas_used.push_null();
        self.execution_payload_excess_blob_gas.push_null();
        self.execution_payload_gas_limit.push_null();
        self.execution_payload_gas_used.push_null();
    }

    fn built_payload(&mut self, x: &ExecutionPayloadGloasSummary) {
        self.execution_payload_block_number
            .push(u64v(x.block_number.as_ref()) as u32);
        self.execution_payload_base_fee_per_gas
            .push(parse_u128(&x.base_fee_per_gas).ok());
        self.execution_payload_blob_gas_used
            .push(x.blob_gas_used.map(|v| v.value));
        self.execution_payload_excess_blob_gas
            .push(x.excess_blob_gas.map(|v| v.value));
        self.execution_payload_gas_limit
            .push(x.gas_limit.map(|v| v.value));
        self.execution_payload_gas_used.push(x.gas_used.map(|v| v.value));
    }
}

impl Flatten for Batch {
    fn flatten_to(&mut self, event: &DecoratedEvent) -> Result<(), FlattenError> {
        if event.event.is_none() {
            return Ok(());
        }
        let Some(Data::EthV3ValidatorBlock(p)) = &event.data else {
            return Err(invalid("nil eth_v3_validator_block payload"));
        };
        let Some(block) = view(p.message.as_ref()) else {
            return Err(invalid("nil Message"));
        };
        let a = match additional(event) {
            Some(AdditionalData::EthV3ValidatorBlock(a)) => Some(a),
            _ => None,
        };
        self.updated_date_time.push(now_secs());
        self.event_date_time.push(event_ts(event));
        self.append_metadata(event);
        self.slot.push(u64v(block.slot) as u32);
        match block.exec {
            Exec::Inline(x) => {
                self.execution_payload_base_fee_per_gas
                    .push(if x.base_fee_per_gas.is_empty() {
                        None
                    } else {
                        parse_u128(x.base_fee_per_gas).ok()
                    });
                self.execution_payload_block_number
                    .push(u64v(x.block_number) as u32);
                self.execution_payload_blob_gas_used
                    .push(x.blob_gas_used.map(|v| v.value));
                self.execution_payload_excess_blob_gas
                    .push(x.excess_blob_gas.map(|v| v.value));
                self.execution_payload_gas_limit
                    .push(x.gas_limit.map(|v| v.value));
                self.execution_payload_gas_used.push(x.gas_used.map(|v| v.value));
            }
            Exec::Bid(_) => match a.and_then(|a| a.execution_payload.as_ref()) {
                Some(x) => self.built_payload(x),
                None => self.no_payload(),
            },
            Exec::None | Exec::Missing => self.no_payload(),
        }
        match BlockVersion::try_from(p.version) {
            Ok(BlockVersion::Unknown) => self.block_version.push(""),
            Ok(v) => self.block_version.push(v.as_str_name().to_lowercase()),
            Err(_) => self.block_version.push(p.version.to_string()),
        }
        let epoch = a.and_then(|a| a.epoch.as_ref());
        self.epoch
            .push(u64v(epoch.and_then(|e| e.number.as_ref())) as u32);
        self.slot_start_date_time.push(
            a.and_then(|a| a.slot.as_ref())
                .and_then(|s| s.start_date_time.as_ref()),
        );
        self.epoch_start_date_time
            .push(epoch.and_then(|e| e.start_date_time.as_ref()));
        let u32_opt = |v: Option<&pbjson_types::UInt64Value>| v.map(|v| v.value as u32);
        self.block_total_bytes
            .push(u32_opt(a.and_then(|a| a.total_bytes.as_ref())));
        self.block_total_bytes_compressed
            .push(u32_opt(a.and_then(|a| a.total_bytes_compressed.as_ref())));
        if a.is_some() {
            self.consensus_payload_value
                .push(parse_u64_strict(a.map_or("", |a| a.consensus_value.as_str())));
            self.execution_payload_value
                .push(parse_u64_strict(a.map_or("", |a| a.execution_value.as_str())));
        } else {
            self.consensus_payload_value.push_null();
            self.execution_payload_value.push_null();
        }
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
