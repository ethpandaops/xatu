use ssz::Encode;
use types::Withdrawal;
pub(crate) use xatu_ethereum::beacon_block::{
    event_block_v2, execution_requests, gloas_execution_requests, gloas_payload_summary, withdrawals,
};
use xatu_proto::xatu::eth::v1;

use crate::util::hex0x;

pub(crate) fn ssz_hex<T: Encode>(v: &T) -> String {
    hex0x(&v.as_ssz_bytes())
}

pub(crate) fn root(h: &types::Hash256) -> String {
    hex0x(h.as_slice())
}

pub(crate) fn address(a: &alloy_primitives::Address) -> String {
    a.to_checksum(None)
}

// EIP-7732: validator indexes from this bit up are builder withdrawals.
const BUILDER_WITHDRAWAL_INDEX_FLAG: u64 = 1 << 40;

pub(crate) fn gloas_withdrawals(ws: &[Withdrawal]) -> Vec<v1::WithdrawalV2> {
    let mut out = withdrawals(ws);
    for w in &mut out {
        let builder = w
            .validator_index
            .as_ref()
            .is_some_and(|i| i.value >= BUILDER_WITHDRAWAL_INDEX_FLAG);
        w.withdrawal_type = if builder { "builder" } else { "validator" }.to_string();
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gloas_withdrawals_flag_builder_indexes() {
        let withdrawal = |validator_index| Withdrawal {
            index: 1,
            validator_index,
            address: alloy_primitives::Address::ZERO,
            amount: 2,
        };
        let out = gloas_withdrawals(&[withdrawal(7), withdrawal((1 << 40) + 7)]);
        assert_eq!(out[0].withdrawal_type, "validator");
        assert_eq!(out[1].withdrawal_type, "builder");
        assert_eq!(withdrawals(&[withdrawal(7)])[0].withdrawal_type, "");
    }
}
