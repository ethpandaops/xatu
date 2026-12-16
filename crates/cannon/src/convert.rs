use ssz::Encode;
use types::Withdrawal;
pub(crate) use xatu_ethereum::beacon_block::{
    event_block_v2, execution_requests, gloas_payload_summary, withdrawals,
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
    use types::{SignedBeaconBlock, SignedBeaconBlockPq};
    use xatu_ethereum::beacon_block::SignedBlock;
    use xatu_proto::xatu::eth::v2::{self, event_block_v2::Message};

    use super::*;
    use crate::beacon::E;

    #[test]
    fn pq_block_converts_like_the_beacon_api_reports_it() {
        let raw = include_str!("../../../pkg/proto/eth/testdata/pq_signed_beacon_block.json");
        let json: serde_json::Value = serde_json::from_str(raw).unwrap();
        let block = SignedBlock::Lighthouse(SignedBeaconBlock::Pq(
            serde_json::from_str::<SignedBeaconBlockPq<E>>(raw).unwrap(),
        ));
        let event = event_block_v2(&block).unwrap();
        assert_eq!(event.version, v2::BlockVersion::Pq as i32);
        assert_eq!(event.signature, json["signature"].as_str().unwrap());
        assert_eq!(event.signature.len(), 2 + 2 * 2264);
        let Some(Message::PqBlock(m)) = event.message else {
            panic!("not a pq block");
        };
        assert_eq!(m.slot.unwrap().value, 10617);
        assert_eq!(m.proposer_index.unwrap().value, 6961);
        assert_eq!(m.state_root, format!("0x{}", "38".repeat(32)));
        let body = m.body.unwrap();
        let want = &json["message"]["body"];
        assert_eq!(
            body.graffiti,
            "0x6e696d6275732d676574682d3200000000000000000000000000000000000000"
        );
        let reveal: String = want["randao_reveal"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| r.as_str().unwrap().trim_start_matches("0x"))
            .collect();
        assert_eq!(body.randao_reveal, format!("0x{reveal}"));
        assert_eq!(body.attestations.len(), 1);
        let attestation = &body.attestations[0];
        let want_attestation = &want["attestations"][0];
        assert_eq!(
            attestation.aggregation_bits,
            want_attestation["aggregation_bits"].as_str().unwrap()
        );
        assert_eq!(
            attestation.committee_bits,
            want_attestation["committee_bits"].as_str().unwrap()
        );
        let strings = |v: &serde_json::Value| -> Vec<String> {
            v.as_array()
                .unwrap()
                .iter()
                .map(|s| s.as_str().unwrap().to_string())
                .collect()
        };
        assert_eq!(attestation.signature, strings(&want_attestation["signature"]));
        assert_eq!(attestation.signature.len(), 2);
        assert_eq!(attestation.data.as_ref().unwrap().slot, 10615);
        let header = body.proposer_slashings[0].signed_header_2.as_ref().unwrap();
        let want_header = &want["proposer_slashings"][0]["signed_header_2"];
        assert_eq!(
            header.message.as_ref().unwrap().body_root,
            want_header["message"]["body_root"].as_str().unwrap()
        );
        assert_eq!(header.signature, want_header["signature"].as_str().unwrap());
        let slashing = &body.attester_slashings[0];
        assert_eq!(slashing.attestation_1.as_ref().unwrap().attesting_indices, [3, 9]);
        assert_eq!(
            slashing.attestation_2.as_ref().unwrap().signature,
            strings(&want["attester_slashings"][0]["attestation_2"]["signature"])
        );
        let bid = body.signed_execution_payload_bid.unwrap();
        let want_bid = &want["signed_execution_payload_bid"];
        assert_eq!(
            bid.message.as_ref().unwrap().block_hash,
            want_bid["message"]["block_hash"].as_str().unwrap()
        );
        assert_eq!(bid.message.unwrap().builder_index.unwrap().value, u64::MAX);
        assert_eq!(bid.signature, want_bid["signature"].as_str().unwrap());
        let requests = body.parent_execution_requests.unwrap();
        let value = |v: &Option<xatu_proto::pbjson_types::StringValue>| v.as_ref().unwrap().value.clone();
        assert_eq!(
            value(&requests.validator_preregistrations[0].pubkey),
            format!("0x{}", "11".repeat(40))
        );
        assert_eq!(
            value(&requests.validator_preregistrations[0].vrf_root),
            format!("0x{}", "33".repeat(40))
        );
        assert_eq!(
            value(&requests.builder_preregistrations[0].withdrawal_credentials),
            format!("0x{}", "55".repeat(32))
        );
        assert_eq!(
            value(&requests.voluntary_exits[0].pubkey),
            format!("0x{}", "66".repeat(40))
        );
        assert_eq!(
            value(&requests.validator_pq_registrations[0].pq_data),
            format!("0x{}", "99".repeat(80))
        );
        assert_eq!(
            value(&requests.builder_pq_registrations[0].pq_data),
            format!("0x{}", "cc".repeat(40))
        );
    }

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
