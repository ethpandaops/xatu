use crate::route::generated::mempool_transaction::Batch;
use crate::route::prelude::*;

pub(crate) fn route() -> Box<dyn Route> {
    StaticRoute::<Batch>::boxed(&[Name::MempoolTransaction, Name::MempoolTransactionV2])
}

fn u32_or_zero(s: &str) -> u32 {
    parse_u64_strict(s)
        .filter(|v| u32::try_from(*v).is_ok())
        .map_or(0, |v| v as u32)
}

fn opt_u128(s: &str) -> Option<u128> {
    if s.is_empty() { None } else { parse_u128(s).ok() }
}

fn payload_err(e: &str) -> FlattenError {
    FlattenError::Other(format!("appending additional data: {e}"))
}

impl Batch {
    fn zero_payload(&mut self) {
        self.hash.push_default();
        self.from.push_default();
        self.to.push_null();
        self.nonce.push(0);
        self.gas_price.push(0);
        self.gas.push(0);
        self.gas_tip_cap.push_null();
        self.gas_fee_cap.push_null();
        self.value.push(0);
        self.r#type.push_null();
        self.size.push(0);
        self.call_data_size.push(0);
        self.blob_gas.push_null();
        self.blob_gas_fee_cap.push_null();
        self.blob_hashes.push_default();
        self.blob_sidecars_size.push_null();
        self.blob_sidecars_empty_size.push_null();
    }
}

impl Flatten for Batch {
    fn flatten_to(&mut self, event: &DecoratedEvent) -> Result<(), FlattenError> {
        if event.event.is_none() {
            return Ok(());
        }
        let (v2, v1) = match additional(event) {
            Some(AdditionalData::MempoolTransactionV2(a)) => (Some(a), None),
            Some(AdditionalData::MempoolTransaction(a)) => (None, Some(a)),
            _ => (None, None),
        };
        let (gas_price, value) = if let Some(v2) = v2 {
            (
                parse_u128(&v2.gas_price).map_err(|e| payload_err(&format!("parsing gas_price: {e}")))?,
                parse_u128(&v2.value).map_err(|e| payload_err(&format!("parsing value: {e}")))?,
            )
        } else if let Some(v1) = v1 {
            (
                parse_u128(&v1.gas_price).map_err(|e| payload_err(&format!("parsing gas_price: {e}")))?,
                parse_u128(&v1.value).map_err(|e| payload_err(&format!("parsing value: {e}")))?,
            )
        } else {
            (0, 0)
        };
        self.updated_date_time.push(now_secs());
        self.event_date_time.push(event_ts(event));
        self.append_metadata(event);
        if let Some(v2) = v2 {
            self.hash.push(&v2.hash);
            self.from.push(&v2.from);
            self.to.push((!v2.to.is_empty()).then_some(v2.to.as_str()));
            self.nonce.push(u64v(v2.nonce.as_ref()));
            self.gas_price.push(gas_price);
            self.gas.push(u64v(v2.gas.as_ref()));
            self.gas_tip_cap.push(opt_u128(&v2.gas_tip_cap));
            self.gas_fee_cap.push(opt_u128(&v2.gas_fee_cap));
            self.value.push(value);
            self.r#type.push(v2.r#type.as_ref().map(|t| t.value as u8));
            self.size.push(u32_or_zero(&v2.size));
            self.call_data_size.push(u32_or_zero(&v2.call_data_size));
            self.blob_gas.push(v2.blob_gas.as_ref().map(|v| v.value));
            self.blob_gas_fee_cap.push(opt_u128(&v2.blob_gas_fee_cap));
            self.blob_hashes.push(&v2.blob_hashes);
            self.blob_sidecars_size
                .push((!v2.blob_sidecars_size.is_empty()).then(|| u32_or_zero(&v2.blob_sidecars_size)));
            self.blob_sidecars_empty_size.push(
                (!v2.blob_sidecars_empty_size.is_empty()).then(|| u32_or_zero(&v2.blob_sidecars_empty_size)),
            );
        } else if let Some(v1) = v1 {
            self.hash.push(&v1.hash);
            self.from.push(&v1.from);
            self.to.push((!v1.to.is_empty()).then_some(v1.to.as_str()));
            self.nonce.push(v1.nonce);
            self.gas_price.push(gas_price);
            self.gas.push(v1.gas);
            self.gas_tip_cap.push_null();
            self.gas_fee_cap.push_null();
            self.value.push(value);
            self.r#type.push_null();
            self.size.push(u32_or_zero(&v1.size));
            self.call_data_size.push(u32_or_zero(&v1.call_data_size));
            self.blob_gas.push_null();
            self.blob_gas_fee_cap.push_null();
            self.blob_hashes.push_default();
            self.blob_sidecars_size.push_null();
            self.blob_sidecars_empty_size.push_null();
        } else {
            self.zero_payload();
        }
        self.rows += 1;
        Ok(())
    }
}
