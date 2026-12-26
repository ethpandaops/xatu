use anyhow::Result;
use eth2::{
    BeaconNodeHttpClient, ExecutionOptimisticFinalizedMetadata, ForkVersionedResponse,
    mixin::{RequestAccept, ResponseOptional},
    types::{Accept, BlockId},
};
use serde::Deserialize;
use serde_json::Value;
use ssz::Encode;
use types::{BeaconBlock, BeaconBlockRef, ExecPayload, ForkName, Hash256, SignedBeaconBlock};
pub(crate) use xatu_ethereum::beacon_block::{bid, payload_attestation_data};
use xatu_ethereum::{
    beacon::{consensus_version, versioned_body},
    beacon_block::{SignedBlock, event_block_v2, heze_message, message},
    heze,
};
use xatu_proto::xatu::eth::v2 as ev2;

use crate::beacon::Spec;

pub(crate) fn snappy_len(b: &[u8]) -> u64 {
    snap::raw::Encoder::new()
        .compress_vec(b)
        .map_or(0, |c| c.len() as u64)
}

pub(crate) struct BlockData {
    pub(crate) event: ev2::EventBlockV2,
    pub(crate) version: ForkName,
    pub(crate) slot: u64,
    pub(crate) message_ssz: Vec<u8>,
    pub(crate) body_ssz: Vec<u8>,
    pub(crate) transactions: Vec<Vec<u8>>,
}

fn ssz(message: &impl Encode, body: &impl Encode) -> (Vec<u8>, Vec<u8>) {
    (message.as_ssz_bytes(), body.as_ssz_bytes())
}

fn block_data(block: BeaconBlockRef<'_, Spec>, event: ev2::EventBlockV2) -> BlockData {
    let (message_ssz, body_ssz) = match block {
        BeaconBlockRef::Base(m) => ssz(m, &m.body),
        BeaconBlockRef::Altair(m) => ssz(m, &m.body),
        BeaconBlockRef::Bellatrix(m) => ssz(m, &m.body),
        BeaconBlockRef::Capella(m) => ssz(m, &m.body),
        BeaconBlockRef::Deneb(m) => ssz(m, &m.body),
        BeaconBlockRef::Electra(m) => ssz(m, &m.body),
        BeaconBlockRef::Fulu(m) => ssz(m, &m.body),
        BeaconBlockRef::Gloas(m) => ssz(m, &m.body),
        BeaconBlockRef::Izar(m) => ssz(m, &m.body),
        BeaconBlockRef::Heze(m) => ssz(m, &m.body),
    };
    let transactions = block
        .body()
        .execution_payload()
        .ok()
        .and_then(|p| {
            p.transactions()
                .map(|txs| txs.iter().map(|t| t.to_vec()).collect())
        })
        .unwrap_or_default();
    BlockData {
        event,
        version: block.fork_name_unchecked(),
        slot: block.slot().as_u64(),
        message_ssz,
        body_ssz,
        transactions,
    }
}

fn heze_data(m: &heze::BeaconBlock<Spec>, event: ev2::EventBlockV2) -> BlockData {
    let (message_ssz, body_ssz) = ssz(m, &m.body);
    BlockData {
        event,
        version: ForkName::Heze,
        slot: m.slot.as_u64(),
        message_ssz,
        body_ssz,
        transactions: Vec::new(),
    }
}

pub(crate) fn convert(block: &SignedBlock<Spec>) -> Result<BlockData> {
    let event = event_block_v2(block)?;
    Ok(match block {
        SignedBlock::Lighthouse(b) => block_data(b.message(), event),
        SignedBlock::Heze(b) => heze_data(&b.message, event),
    })
}

fn unsigned(block: BeaconBlockRef<'_, Spec>) -> Result<BlockData> {
    let (version, message) = message(block)?;
    let event = ev2::EventBlockV2 {
        signature: String::new(),
        version: version as i32,
        message: Some(message),
    };
    Ok(block_data(block, event))
}

pub(crate) fn convert_proposal(block: &BeaconBlock<Spec>) -> Result<BlockData> {
    unsigned(block.to_ref())
}

pub(crate) fn convert_gloas_proposal(block: &types::BeaconBlockGloas<Spec>) -> Result<BlockData> {
    unsigned(BeaconBlockRef::Gloas(block))
}

pub(crate) fn convert_heze_proposal(block: &heze::BeaconBlock<Spec>) -> BlockData {
    let (version, message) = heze_message(block);
    let event = ev2::EventBlockV2 {
        signature: String::new(),
        version: version as i32,
        message: Some(message),
    };
    heze_data(block, event)
}

#[derive(Deserialize)]
struct Data<T> {
    data: T,
}

/// `GET beacon/blocks/{block_root}` as JSON, returning `None` on a 404. Lighthouse's
/// [`BeaconNodeHttpClient::get_beacon_blocks`] decodes Heze blocks as an earlier draft of the fork,
/// so they decode as [`heze::SignedBeaconBlock`] instead.
pub(crate) async fn fetch(
    client: &BeaconNodeHttpClient,
    block_root: Hash256,
) -> Result<Option<SignedBlock<Spec>>, eth2::Error> {
    let path = client.get_beacon_blocks_path(BlockId::Root(block_root))?;
    let Some(response) = client
        .get_response(path, |b| b.accept(Accept::Json))
        .await
        .optional()?
    else {
        return Ok(None);
    };
    let header = consensus_version(&response);
    let body = versioned_body(&response.bytes().await?).map_err(eth2::Error::InvalidJson)?;
    let version = if header.is_empty() {
        body.get("version").and_then(Value::as_str).unwrap_or_default()
    } else {
        header.as_str()
    };
    let block = if version == "heze" {
        serde_json::from_value::<Data<heze::SignedBeaconBlock<Spec>>>(body).map(|d| SignedBlock::Heze(d.data))
    } else {
        serde_json::from_value::<
            ForkVersionedResponse<SignedBeaconBlock<Spec>, ExecutionOptimisticFinalizedMetadata>,
        >(body)
        .map(|r| SignedBlock::Lighthouse(r.data))
    };
    block.map(Some).map_err(eth2::Error::InvalidJson)
}

#[cfg(test)]
mod tests {
    use types::SignedBeaconBlockIzar;
    use xatu_proto::xatu::eth::v2::{BlockVersion, event_block_v2::Message};

    use super::*;

    #[tokio::test]
    async fn lodestar_izar_blocks_decode_as_pq_blocks() {
        let block: Value = serde_json::from_str(include_str!(
            "../../../pkg/proto/eth/testdata/pq_signed_beacon_block.json"
        ))
        .unwrap();
        let app = axum::Router::new().route(
            "/eth/v2/beacon/blocks/{block_id}",
            axum::routing::get(move || async move {
                (
                    [("Eth-Consensus-Version", "izar")],
                    axum::Json(serde_json::json!({
                        "version": "izar",
                        "execution_optimistic": false,
                        "finalized": false,
                        "data": block,
                    })),
                )
            }),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, app).await });
        let client = xatu_ethereum::beacon::client(
            xatu_ethereum::beacon::parse_address(&address).unwrap(),
            reqwest::Client::new(),
            std::time::Duration::from_secs(5),
        );

        let block = fetch(&client, Hash256::ZERO).await.unwrap().unwrap();
        assert!(matches!(
            block,
            SignedBlock::Lighthouse(SignedBeaconBlock::Izar(_))
        ));
        let data = convert(&block).unwrap();
        assert_eq!((data.version, data.slot), (ForkName::Izar, 10617));
        assert_eq!(data.event.version, BlockVersion::Pq as i32);
    }

    #[test]
    fn pq_blocks_convert_with_their_xmss_signatures() {
        let raw = include_str!("../../../pkg/proto/eth/testdata/pq_signed_beacon_block.json");
        let json: Value = serde_json::from_str(raw).unwrap();
        let block = SignedBlock::Lighthouse(SignedBeaconBlock::Izar(
            serde_json::from_str::<SignedBeaconBlockIzar<Spec>>(raw).unwrap(),
        ));
        let data = convert(&block).unwrap();
        assert_eq!((data.version, data.slot), (ForkName::Izar, 10617));
        assert_eq!(data.event.version, BlockVersion::Pq as i32);
        assert_eq!(data.event.signature, json["signature"].as_str().unwrap());
        let Some(Message::PqBlock(m)) = data.event.message else {
            panic!("not a pq block");
        };
        let body = m.body.unwrap();
        let want = &json["message"]["body"];
        assert_eq!(
            body.attestations[0].signature[1],
            want["attestations"][0]["signature"][1].as_str().unwrap()
        );
        assert_eq!(
            body.proposer_slashings[0]
                .signed_header_2
                .as_ref()
                .unwrap()
                .signature,
            want["proposer_slashings"][0]["signed_header_2"]["signature"]
                .as_str()
                .unwrap()
        );
        assert_eq!(
            body.attester_slashings[0]
                .attestation_2
                .as_ref()
                .unwrap()
                .signature[0],
            want["attester_slashings"][0]["attestation_2"]["signature"][0]
                .as_str()
                .unwrap()
        );
        assert_eq!(
            body.signed_execution_payload_bid.unwrap().signature,
            want["signed_execution_payload_bid"]["signature"]
                .as_str()
                .unwrap()
        );
        let requests = body.parent_execution_requests.unwrap();
        assert_eq!(
            requests.validator_pq_registrations[0]
                .pq_data
                .as_ref()
                .unwrap()
                .value,
            format!("0x{}", "99".repeat(80))
        );
    }
}
