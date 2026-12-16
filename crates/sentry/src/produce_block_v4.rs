use std::time::Duration;

use alloy_primitives::U256;
use anyhow::{Result, anyhow, bail};
use serde::{Deserialize, de::DeserializeOwned};
use serde_json::value::RawValue;
use types::{BeaconBlockGloas, ExecutionPayloadEnvelopeGloas};
use xatu_ethereum::heze;

use crate::beacon::{BeaconNode, Spec};

// A zero `builder_boost_factor` makes a p2p bid win only when the local payload is unviable.
const BODY: &str = r#"{"min_bid":"0","builder_boost_factor":"0","builders":[]}"#;

const TIMEOUT: Duration = Duration::from_secs(30);

const MAX_BODY: usize = 64 << 20;

pub(crate) enum ProposedBlock {
    Gloas(BeaconBlockGloas<Spec>),
    Heze(heze::BeaconBlock<Spec>),
}

pub(crate) struct Proposal {
    pub(crate) block: ProposedBlock,
    pub(crate) transactions: Vec<Vec<u8>>,
    pub(crate) consensus_value: U256,
    pub(crate) execution_value: U256,
}

#[derive(Deserialize)]
struct Response {
    #[serde(default)]
    version: String,
    #[serde(default)]
    consensus_block_value: String,
    #[serde(default)]
    execution_payload_value: String,
    #[serde(default)]
    execution_payload_included: bool,
    #[serde(default)]
    data: Option<Box<RawValue>>,
}

#[derive(Deserialize)]
#[serde(bound = "B: DeserializeOwned, V: DeserializeOwned")]
struct Contents<B, V> {
    #[serde(default)]
    block: Option<B>,
    #[serde(default)]
    execution_payload_envelope: Option<V>,
}

fn contents<B: DeserializeOwned, V: DeserializeOwned>(data: &str, included: bool) -> Result<(B, Option<V>)> {
    let (block, envelope) = if included {
        let contents: Contents<B, V> =
            serde_json::from_str(data).map_err(|e| anyhow!("failed to decode beacon block contents: {e}"))?;
        (contents.block, contents.execution_payload_envelope)
    } else {
        let block: Option<B> =
            serde_json::from_str(data).map_err(|e| anyhow!("failed to decode beacon block: {e}"))?;
        (block, None)
    };
    let block = block.ok_or_else(|| anyhow!("beacon block proposal v4 has no block"))?;
    Ok((block, envelope))
}

fn wei(s: &str) -> Option<U256> {
    if s.is_empty() {
        return None;
    }
    U256::from_str_radix(s, 10).ok()
}

pub(crate) fn decode(body: &[u8]) -> Result<Proposal> {
    let rsp: Response = serde_json::from_slice(body)
        .map_err(|e| anyhow!("failed to decode beacon block proposal v4: {e}"))?;
    if rsp.version != "gloas" && rsp.version != "heze" {
        bail!("unsupported beacon block proposal v4 version {:?}", rsp.version);
    }
    let consensus_value = wei(&rsp.consensus_block_value)
        .ok_or_else(|| anyhow!("invalid consensus block value {:?}", rsp.consensus_block_value))?;
    let execution_value = wei(&rsp.execution_payload_value).ok_or_else(|| {
        anyhow!(
            "invalid execution payload value {:?}",
            rsp.execution_payload_value
        )
    })?;
    let data = rsp.data.as_deref().map_or("", RawValue::get);
    let included = rsp.execution_payload_included;
    let transactions =
        |p: &types::ExecutionPayloadGloas<Spec>| p.transactions.iter().map(|t| t.to_vec()).collect();
    let (block, transactions) = if rsp.version == "heze" {
        let (block, envelope) =
            contents::<heze::BeaconBlock<Spec>, heze::ExecutionPayloadEnvelope<Spec>>(data, included)?;
        (
            ProposedBlock::Heze(block),
            envelope.map_or_else(Vec::new, |e| transactions(&e.payload)),
        )
    } else {
        let (block, envelope) =
            contents::<BeaconBlockGloas<Spec>, ExecutionPayloadEnvelopeGloas<Spec>>(data, included)?;
        (
            ProposedBlock::Gloas(block),
            envelope.map_or_else(Vec::new, |e| transactions(&e.payload)),
        )
    };
    Ok(Proposal {
        block,
        transactions,
        consensus_value,
        execution_value,
    })
}

pub(crate) async fn produce(
    beacon: &BeaconNode,
    slot: u64,
    randao_reveal: &str,
    fork: &str,
) -> Result<Proposal> {
    let url = beacon.url(&format!("/eth/v4/validator/blocks/{slot}"));
    let rsp = beacon
        .http
        .post(url)
        .query(&[
            ("include_payload", "true"),
            ("randao_reveal", randao_reveal),
            ("skip_randao_verification", ""),
        ])
        .header("Content-Type", "application/json")
        .header("Accept", "application/json")
        .header("Eth-Consensus-Version", fork)
        .body(BODY)
        .timeout(TIMEOUT)
        .send()
        .await
        .map_err(|e| anyhow!("failed to request beacon block proposal v4: {}", e.without_url()))?;
    let status = rsp.status();
    let (body, complete) = read_limited(rsp, MAX_BODY).await?;
    if status != reqwest::StatusCode::OK {
        bail!(
            "beacon block proposal v4 failed with status {}: {}",
            status.as_u16(),
            String::from_utf8_lossy(&body).trim()
        );
    }
    if !complete {
        bail!("beacon block proposal v4 is larger than {MAX_BODY} bytes");
    }
    decode(&body)
}

async fn read_limited(mut rsp: reqwest::Response, limit: usize) -> Result<(Vec<u8>, bool)> {
    let mut body = Vec::new();
    if rsp.content_length().is_some_and(|n| n > limit as u64) {
        return Ok((body, false));
    }
    while let Some(chunk) = rsp
        .chunk()
        .await
        .map_err(|e| anyhow!("failed to read beacon block proposal v4: {e}"))?
    {
        if body.len() + chunk.len() > limit {
            return Ok((body, false));
        }
        body.extend_from_slice(&chunk);
    }
    Ok((body, true))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn oversized_proposals_are_refused_before_reading_them() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.unwrap();
            let _ = stream.read(&mut [0u8; 4096]).await;
            let header = format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n", MAX_BODY + 1);
            stream.write_all(header.as_bytes()).await.unwrap();
            std::future::pending::<()>().await;
        });
        let config = crate::config::EthereumConfig {
            beacon_node_address: format!("http://127.0.0.1:{port}"),
            ..Default::default()
        };
        let (beacon, _) = BeaconNode::new(&config, false, false).unwrap();

        let err = produce(&beacon, 1, "0x00", "gloas")
            .await
            .err()
            .map(|e| e.to_string());

        assert_eq!(
            err,
            Some(format!(
                "beacon block proposal v4 is larger than {MAX_BODY} bytes"
            ))
        );
    }

    #[test]
    fn values_above_u64_are_kept_whole() {
        let block = <BeaconBlockGloas<Spec> as types::EmptyBlock>::empty(&types::ChainSpec::mainnet());
        let body = serde_json::json!({
            "version": "gloas",
            "consensus_block_value": "18446744073709551617",
            "execution_payload_value": "340282366920938463463374607431768211456",
            "execution_payload_included": false,
            "data": block,
        });

        let proposal = decode(body.to_string().as_bytes()).unwrap();

        assert_eq!(proposal.consensus_value.to_string(), "18446744073709551617");
        assert_eq!(
            proposal.execution_value.to_string(),
            "340282366920938463463374607431768211456"
        );
    }

    fn heze_fixture(name: &str) -> serde_json::Value {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../ethereum/tests/fixtures/heze")
            .join(format!("{name}.api.json"));
        let doc: serde_json::Value = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
        doc["data"]["message"].clone()
    }

    #[test]
    fn heze_proposals_decode_with_their_envelope_transactions() {
        let block = heze_fixture("signed_beacon_block");
        let envelope = heze_fixture("signed_execution_payload_envelope");
        let body = serde_json::json!({
            "version": "heze",
            "consensus_block_value": "1",
            "execution_payload_value": "2",
            "execution_payload_included": true,
            "data": {"block": block, "execution_payload_envelope": envelope},
        });

        let proposal = decode(body.to_string().as_bytes()).unwrap();

        let ProposedBlock::Heze(decoded) = proposal.block else {
            panic!("a heze proposal decodes as heze");
        };
        assert_eq!(decoded.slot.as_u64().to_string(), block["slot"].as_str().unwrap());
        let want: Vec<Vec<u8>> = envelope["payload"]["transactions"]
            .as_array()
            .unwrap()
            .iter()
            .map(|t| alloy_primitives::hex::decode(t.as_str().unwrap()).unwrap())
            .collect();
        assert_ne!(want.len(), 0);
        assert_eq!(proposal.transactions, want);
    }

    #[test]
    fn rejects_other_versions_and_missing_blocks() {
        let err = decode(
            br#"{"version":"fulu","consensus_block_value":"1","execution_payload_value":"1","data":{}}"#,
        )
        .err()
        .map(|e| e.to_string());
        assert_eq!(
            err.as_deref(),
            Some(r#"unsupported beacon block proposal v4 version "fulu""#)
        );
        let err = decode(br#"{"version":"gloas","consensus_block_value":"1","execution_payload_value":"2","execution_payload_included":true,"data":{"block":null}}"#)
            .err()
            .map(|e| e.to_string());
        assert_eq!(err.as_deref(), Some("beacon block proposal v4 has no block"));
        let err = decode(
            br#"{"version":"gloas","consensus_block_value":"x","execution_payload_value":"2","data":{}}"#,
        )
        .err()
        .map(|e| e.to_string());
        assert_eq!(err.as_deref(), Some(r#"invalid consensus block value "x""#));
    }
}
