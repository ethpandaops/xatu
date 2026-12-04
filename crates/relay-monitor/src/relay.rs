use std::{
    borrow::Cow,
    collections::BTreeMap,
    sync::LazyLock,
    time::{Duration, Instant},
};

use anyhow::{Context, Result, anyhow};
use prometheus::{CounterVec, HistogramVec};
use reqwest::{StatusCode, Url};
use serde::Deserialize;
use xatu_common::metrics::{counter_vec, histogram_vec};
use xatu_proto::xatu::mevrelay::{
    BidTrace, ProposerPayloadDelivered, ValidatorRegistration, ValidatorRegistrationMessage,
};

use crate::{
    NAMESPACE,
    config::{BatchConfig, RelayConfig},
};

pub(crate) const GET_BIDS_ENDPOINT: &str = "get_bids";
pub(crate) const GET_PROPOSER_PAYLOAD_ENDPOINT: &str = "get_proposer_payload";
pub(crate) const GET_VALIDATOR_REGISTRATION_ENDPOINT: &str = "get_validator_registration";

pub(crate) type Params = BTreeMap<&'static str, String>;

struct Metrics {
    api_requests: CounterVec,
    bids_received: CounterVec,
    api_failures: CounterVec,
    proposer_payload_delivered: CounterVec,
    validator_registrations_received: CounterVec,
    response_time: HistogramVec,
}

static METRICS: LazyLock<Metrics> = LazyLock::new(|| {
    let n = |name: &str| format!("{NAMESPACE}_{name}");
    Metrics {
        api_requests: counter_vec(
            &n("api_requests_total"),
            "Total number of API requests made to the relay",
            &["relay", "endpoint", "network"],
        ),
        bids_received: counter_vec(
            &n("bids_received_total"),
            "Total number of bids received from the relay",
            &["relay", "network"],
        ),
        api_failures: counter_vec(
            &n("api_failures_total"),
            "Total number of API failures",
            &["relay", "endpoint", "network"],
        ),
        proposer_payload_delivered: counter_vec(
            &n("proposer_payload_delivered_total"),
            "Total number of proposer payload delivered from the relay",
            &["relay", "network"],
        ),
        validator_registrations_received: counter_vec(
            &n("validator_registrations_received_total"),
            "Total number of validator registrations received from the relay",
            &["relay", "network"],
        ),
        response_time: histogram_vec(
            &n("response_time_milliseconds"),
            "Response time in milliseconds for requests to the relay",
            vec![
                50.0, 100.0, 250.0, 500.0, 1000.0, 2500.0, 5000.0, 10000.0, 20000.0, 30000.0,
            ],
            &["relay", "endpoint", "network"],
        ),
    }
});

#[derive(Debug, thiserror::Error)]
pub(crate) enum RelayError {
    #[error("relay API error on {endpoint}: {message} (status: {status})")]
    Api {
        status: u16,
        message: String,
        endpoint: &'static str,
    },
    #[error("validator not registered")]
    ValidatorNotRegistered,
    #[error("rate limited")]
    RateLimited,
    #[error(transparent)]
    Other(#[from] anyhow::Error),
}

pub(crate) struct RelayClient {
    name: String,
    url: String,
    network: String,
    batch: Option<BatchConfig>,
    http: reqwest::Client,
}

#[derive(Deserialize)]
struct RawBid<'a> {
    #[serde(default, borrow)]
    slot: Cow<'a, str>,
    #[serde(default)]
    parent_hash: String,
    #[serde(default)]
    block_hash: String,
    #[serde(default)]
    builder_pubkey: String,
    #[serde(default)]
    proposer_pubkey: String,
    #[serde(default)]
    proposer_fee_recipient: String,
    #[serde(default, borrow)]
    gas_limit: Cow<'a, str>,
    #[serde(default, borrow)]
    gas_used: Cow<'a, str>,
    #[serde(default)]
    value: String,
    #[serde(default, borrow)]
    num_tx: Cow<'a, str>,
    #[serde(default, borrow)]
    block_number: Cow<'a, str>,
    #[serde(default)]
    optimistic_submission: bool,
    #[serde(default, borrow)]
    timestamp: Cow<'a, str>,
    #[serde(default, borrow)]
    timestamp_ms: Cow<'a, str>,
}

#[derive(Deserialize)]
struct RawPayload {
    #[serde(default)]
    slot: String,
    #[serde(default)]
    parent_hash: String,
    #[serde(default)]
    block_hash: String,
    #[serde(default)]
    builder_pubkey: String,
    #[serde(default)]
    proposer_pubkey: String,
    #[serde(default)]
    proposer_fee_recipient: String,
    #[serde(default)]
    gas_limit: String,
    #[serde(default)]
    gas_used: String,
    #[serde(default)]
    value: String,
    #[serde(default)]
    block_number: String,
    #[serde(default)]
    num_tx: String,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct RawRegistrationMessage {
    fee_recipient: String,
    gas_limit: String,
    timestamp: String,
    pubkey: String,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct RawRegistration {
    message: RawRegistrationMessage,
    signature: String,
}

fn parse_u64(field: &str, v: &str) -> Result<u64> {
    v.parse()
        .map_err(|e| anyhow!("failed to parse {field} {v:?}: {e}"))
}

fn parse_i64(field: &str, v: &str) -> Result<i64> {
    v.parse()
        .map_err(|e| anyhow!("failed to parse {field} {v:?}: {e}"))
}

fn os_error_text(e: &std::io::Error) -> String {
    let text = e.to_string();
    let text = text.split(" (os error").next().unwrap_or(&text);
    let mut chars = text.chars();
    chars
        .next()
        .map_or_else(String::new, |c| c.to_lowercase().chain(chars).collect())
}

fn request_error_text(base: &str, e: &reqwest::Error) -> String {
    let url = e.url();
    let mut innermost: &dyn std::error::Error = e;
    let mut io = None;
    while let Some(next) = innermost.source() {
        if io.is_none() {
            io = next.downcast_ref::<std::io::Error>();
        }
        innermost = next;
    }
    let cause = if e.is_timeout() {
        "context deadline exceeded (Client.Timeout exceeded while awaiting headers)".to_string()
    } else if let (true, Some(io), Some(u)) = (e.is_connect(), io, url) {
        format!(
            "dial tcp {}:{}: connect: {}",
            u.host_str().unwrap_or_default(),
            u.port_or_known_default().unwrap_or_default(),
            os_error_text(io)
        )
    } else {
        innermost.to_string()
    };
    format!(
        "Get \"{}\": {cause}",
        url.map_or_else(String::new, |u| request_display(base, u))
    )
}

fn request_display(base: &str, url: &Url) -> String {
    let base_path =
        Url::parse(base).map_or_else(|_| String::new(), |b| b.path().trim_end_matches('/').to_string());
    let path = url.path().strip_prefix(base_path.as_str()).unwrap_or(url.path());
    let query = url.query().map_or_else(String::new, |q| format!("?{q}"));
    format!("{}{path}{query}", xatu_common::redact::origin(base))
}

fn status_message(status: StatusCode, body: &[u8]) -> String {
    let message = String::from_utf8_lossy(body).into_owned();
    if message.is_empty() {
        status.canonical_reason().unwrap_or_default().to_string()
    } else {
        message
    }
}

impl RelayClient {
    pub(crate) fn new(config: &RelayConfig, network: &str, http: reqwest::Client) -> Result<Self> {
        Url::parse(&config.url).map_err(|e| anyhow!("invalid base URL: {e}"))?;
        Ok(Self {
            name: config.name.clone(),
            url: config.url.clone(),
            network: network.to_string(),
            batch: config.batch.clone(),
            http,
        })
    }

    pub(crate) fn http_client() -> Result<reqwest::Client> {
        Ok(reqwest::Client::builder()
            .timeout(Duration::from_secs(10))
            .build()?)
    }

    pub(crate) fn name(&self) -> &str {
        &self.name
    }

    pub(crate) fn url(&self) -> &str {
        &self.url
    }

    pub(crate) fn max_batch_limit(&self) -> i64 {
        self.batch.as_ref().map_or(0, |b| b.max_limit)
    }

    pub(crate) fn supports_bid_trace_cursor(&self) -> bool {
        self.batch.as_ref().is_none_or(|b| !b.disable_bid_trace_cursor)
    }

    pub(crate) fn supports_payload_cursor(&self) -> bool {
        self.batch.as_ref().is_none_or(|b| !b.disable_payload_cursor)
    }

    async fn request(
        &self,
        url: Url,
        endpoint: &'static str,
    ) -> Result<impl AsRef<[u8]> + use<>, RelayError> {
        let m = &*METRICS;
        let labels = [self.name.as_str(), endpoint, self.network.as_str()];
        let start = Instant::now();
        let resp = self.http.get(url).send().await;
        m.api_requests.with_label_values(&labels).inc();
        m.response_time
            .with_label_values(&labels)
            .observe(start.elapsed().as_millis() as f64);
        let resp = match resp {
            Ok(r) => r,
            Err(e) => {
                m.api_failures.with_label_values(&labels).inc();
                let op = if endpoint == GET_BIDS_ENDPOINT {
                    "make"
                } else {
                    "execute"
                };
                return Err(RelayError::Other(anyhow!(
                    "failed to {op} request: {}",
                    request_error_text(&self.url, &e)
                )));
            }
        };
        let status = resp.status();
        let body = resp.bytes().await;
        if status != StatusCode::OK {
            m.api_failures.with_label_values(&labels).inc();
            let body = body.unwrap_or_default();
            if endpoint == GET_VALIDATOR_REGISTRATION_ENDPOINT {
                if status == StatusCode::TOO_MANY_REQUESTS {
                    return Err(RelayError::RateLimited);
                }
                if String::from_utf8_lossy(&body).contains("no registration found") {
                    return Err(RelayError::ValidatorNotRegistered);
                }
            }
            return Err(RelayError::Api {
                status: status.as_u16(),
                message: status_message(status, &body),
                endpoint,
            });
        }
        body.map_err(|e| {
            m.api_failures.with_label_values(&labels).inc();
            RelayError::Other(anyhow!("failed to decode response: {e}"))
        })
    }

    fn decode<'a, T: Deserialize<'a>>(
        &self,
        body: &'a [u8],
        endpoint: &'static str,
    ) -> Result<T, RelayError> {
        serde_json::from_slice(body).map_err(|e| {
            METRICS
                .api_failures
                .with_label_values(&[self.name.as_str(), endpoint, self.network.as_str()])
                .inc();
            RelayError::Other(anyhow!("failed to decode response: {e}"))
        })
    }

    pub(crate) async fn get_bids(&self, params: &Params) -> Result<Vec<BidTrace>, RelayError> {
        let mut url = Url::parse(&format!(
            "{}/relay/v1/data/bidtraces/builder_blocks_received",
            self.url
        ))
        .map_err(|e| anyhow!("failed to parse base URL: {e}"))?;
        url.query_pairs_mut().clear().extend_pairs(params.iter());
        let body = self.request(url, GET_BIDS_ENDPOINT).await?;
        let raw: Option<Vec<RawBid<'_>>> = self.decode(body.as_ref(), GET_BIDS_ENDPOINT)?;
        let raw = raw.unwrap_or_default();
        let mut out = Vec::with_capacity(raw.len());
        for bid in raw {
            out.push(BidTrace {
                slot: Some(parse_u64("slot", &bid.slot)?.into()),
                block_number: Some(parse_u64("block_number", &bid.block_number)?.into()),
                gas_limit: Some(parse_u64("gas_limit", &bid.gas_limit)?.into()),
                gas_used: Some(parse_u64("gas_used", &bid.gas_used)?.into()),
                num_tx: Some(parse_u64("num_tx", &bid.num_tx)?.into()),
                timestamp: Some(parse_i64("timestamp", &bid.timestamp)?.into()),
                timestamp_ms: Some(parse_i64("timestamp_ms", &bid.timestamp_ms)?.into()),
                parent_hash: Some(bid.parent_hash.into()),
                block_hash: Some(bid.block_hash.into()),
                builder_pubkey: Some(bid.builder_pubkey.into()),
                proposer_pubkey: Some(bid.proposer_pubkey.into()),
                proposer_fee_recipient: Some(bid.proposer_fee_recipient.into()),
                value: Some(bid.value.into()),
                optimistic_submission: Some(bid.optimistic_submission.into()),
            });
        }
        METRICS
            .bids_received
            .with_label_values(&[self.name.as_str(), self.network.as_str()])
            .inc_by(out.len() as f64);
        Ok(out)
    }

    pub(crate) async fn get_proposer_payload_delivered(
        &self,
        params: &Params,
    ) -> Result<Vec<ProposerPayloadDelivered>, RelayError> {
        let mut url = Url::parse(&format!(
            "{}/relay/v1/data/bidtraces/proposer_payload_delivered",
            self.url
        ))
        .map_err(|e| anyhow!("failed to parse base URL: {e}"))?;
        url.query_pairs_mut().clear().extend_pairs(params.iter());
        let body = self.request(url, GET_PROPOSER_PAYLOAD_ENDPOINT).await?;
        let raw: Option<Vec<RawPayload>> = self.decode(body.as_ref(), GET_PROPOSER_PAYLOAD_ENDPOINT)?;
        let raw = raw.unwrap_or_default();
        let counter = METRICS
            .proposer_payload_delivered
            .with_label_values(&[self.name.as_str(), self.network.as_str()]);
        let mut out = Vec::with_capacity(raw.len());
        for p in raw {
            let slot = parse_u64("slot", &p.slot)?;
            let gas_limit = parse_u64("gas_limit", &p.gas_limit)?;
            let gas_used = parse_u64("gas_used", &p.gas_used)?;
            let block_number = parse_u64("block_number", &p.block_number)?;
            let num_tx = parse_u64("num_tx", &p.num_tx)?;
            counter.inc();
            out.push(ProposerPayloadDelivered {
                slot: Some(slot.into()),
                parent_hash: Some(p.parent_hash.into()),
                block_hash: Some(p.block_hash.into()),
                builder_pubkey: Some(p.builder_pubkey.into()),
                proposer_pubkey: Some(p.proposer_pubkey.into()),
                proposer_fee_recipient: Some(p.proposer_fee_recipient.into()),
                gas_limit: Some(gas_limit.into()),
                gas_used: Some(gas_used.into()),
                value: Some(p.value.into()),
                block_number: Some(block_number.into()),
                num_tx: Some(num_tx.into()),
            });
        }
        Ok(out)
    }

    pub(crate) async fn get_validator_registration(
        &self,
        pubkey: &str,
    ) -> Result<ValidatorRegistration, RelayError> {
        let mut url = Url::parse(&format!("{}/relay/v1/data/validator_registration", self.url))
            .map_err(|e| anyhow!("failed to parse base URL: {e}"))?;
        url.query_pairs_mut().clear().append_pair("pubkey", pubkey);
        let body = self.request(url, GET_VALIDATOR_REGISTRATION_ENDPOINT).await?;
        let raw: RawRegistration = self.decode(body.as_ref(), GET_VALIDATOR_REGISTRATION_ENDPOINT)?;
        let gas_limit = raw
            .message
            .gas_limit
            .parse::<u64>()
            .context("failed to parse gas limit")?;
        let timestamp = raw
            .message
            .timestamp
            .parse::<u64>()
            .context("failed to parse timestamp")?;
        METRICS
            .validator_registrations_received
            .with_label_values(&[self.name.as_str(), self.network.as_str()])
            .inc();
        Ok(ValidatorRegistration {
            message: Some(ValidatorRegistrationMessage {
                fee_recipient: Some(raw.message.fee_recipient.into()),
                gas_limit: Some(gas_limit.into()),
                timestamp: Some(timestamp.into()),
                pubkey: Some(raw.message.pubkey.into()),
            }),
            signature: Some(raw.signature.into()),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn serve(reply: &'static [u8]) -> u16 {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        tokio::spawn(async move {
            while let Ok((mut stream, _)) = listener.accept().await {
                let _ = stream.read(&mut [0u8; 4096]).await;
                let _ = stream.write_all(reply).await;
            }
        });
        port
    }

    fn client(port: u16) -> RelayClient {
        let config = RelayConfig {
            url: format!("http://USERSECRET:PASSSECRET@127.0.0.1:{port}/PATHSECRET"),
            name: "relay".into(),
            batch: None,
        };
        RelayClient::new(&config, "mainnet", RelayClient::http_client().unwrap()).unwrap()
    }

    fn rendered(e: RelayError) -> String {
        let err = format!("{:#}", anyhow!(e));
        for secret in ["USERSECRET", "PASSSECRET", "PATHSECRET"] {
            assert!(!err.contains(secret), "{secret} in {err}");
        }
        err
    }

    #[tokio::test]
    async fn request_errors_leave_out_the_relay_credentials() {
        let closed = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let refused = closed.local_addr().unwrap().port();
        drop(closed);
        let params = Params::from([("slot", "1".to_string())]);
        let err = client(refused)
            .get_proposer_payload_delivered(&params)
            .await
            .err()
            .unwrap();
        assert_eq!(
            rendered(err),
            format!(
                "failed to execute request: Get \"http://127.0.0.1:{refused}/relay/v1/data/bidtraces/proposer_payload_delivered?slot=1\": dial tcp 127.0.0.1:{refused}: connect: connection refused"
            )
        );
        let err = client(refused).get_bids(&params).await.err().unwrap();
        assert_eq!(
            rendered(err),
            format!(
                "failed to make request: Get \"http://127.0.0.1:{refused}/relay/v1/data/bidtraces/builder_blocks_received?slot=1\": dial tcp 127.0.0.1:{refused}: connect: connection refused"
            )
        );
        let truncated = serve(b"HTTP/1.1 200 OK\r\nContent-Length: 100\r\n\r\n[").await;
        let err = client(truncated).get_bids(&params).await.err().unwrap();
        assert!(rendered(err).starts_with("failed to decode response: "));
    }

    #[tokio::test]
    async fn bids_are_requested_under_the_relay_base_path() {
        use axum::{Json, Router, routing::get};

        use crate::testutil::{bid, relay, serve};

        let hash = format!("0x{}", "ab".repeat(32));
        let url = serve(Router::new().route(
            "/base/relay/v1/data/bidtraces/builder_blocks_received",
            get(move || async move { Json(serde_json::json!([bid(5, &hash)])) }),
        ))
        .await;
        let params = Params::from([("slot", "5".to_string())]);
        let bids = relay(&format!("{url}/base")).get_bids(&params).await.unwrap();
        assert_eq!(bids.len(), 1);
    }
}
