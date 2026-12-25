use std::sync::{Arc, Mutex};

use anyhow::Result;
use async_trait::async_trait;
use axum::Router;
use xatu_common::output::{Event, Sink};
use xatu_proto::xatu::{decorated_event::Data, event::Name};

use crate::{config::RelayConfig, relay::RelayClient};

#[derive(Default)]
pub(crate) struct Recorder(Mutex<Vec<Event>>);

impl Recorder {
    pub(crate) fn names(&self) -> Vec<Name> {
        self.0
            .lock()
            .unwrap()
            .iter()
            .filter_map(|e| e.event.as_ref().and_then(|e| Name::try_from(e.name).ok()))
            .collect()
    }

    pub(crate) fn payload_slots(&self) -> Vec<u64> {
        self.0
            .lock()
            .unwrap()
            .iter()
            .filter_map(|e| match &e.data {
                Some(Data::MevRelayPayloadDelivered(p)) => p.slot.map(|s| s.value),
                _ => None,
            })
            .collect()
    }

    pub(crate) fn registration_signatures(&self) -> Vec<Option<String>> {
        self.0
            .lock()
            .unwrap()
            .iter()
            .filter_map(|e| match &e.data {
                Some(Data::MevRelayValidatorRegistration(r)) => {
                    Some(r.signature.as_ref().map(|s| s.value.clone()))
                }
                _ => None,
            })
            .collect()
    }
}

#[async_trait]
impl Sink for Recorder {
    async fn start(&self) -> Result<()> {
        Ok(())
    }

    async fn stop(&self) -> Result<()> {
        Ok(())
    }

    fn sink_type(&self) -> &'static str {
        "recorder"
    }

    fn name(&self) -> &'static str {
        "recorder"
    }

    async fn handle_new_decorated_events(&self, events: Vec<Event>) -> Result<()> {
        self.0.lock().unwrap().extend(events);
        Ok(())
    }
}

pub(crate) async fn serve(app: Router) -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    format!("http://{address}")
}

pub(crate) fn relay(url: &str) -> Arc<RelayClient> {
    let config = RelayConfig {
        url: url.to_string(),
        name: "relay".into(),
        batch: None,
    };
    Arc::new(RelayClient::new(&config, "mainnet", RelayClient::http_client().unwrap()).unwrap())
}

pub(crate) fn bid(slot: u64, block_hash: &str) -> serde_json::Value {
    serde_json::json!({
        "slot": slot.to_string(),
        "parent_hash": format!("0x{}", "11".repeat(32)),
        "block_hash": block_hash,
        "builder_pubkey": "0x01",
        "proposer_pubkey": "0x02",
        "proposer_fee_recipient": "0x03",
        "gas_limit": "30000000",
        "gas_used": "1",
        "value": "1",
        "num_tx": "1",
        "block_number": "1",
        "timestamp": "1",
        "timestamp_ms": "1000",
    })
}

pub(crate) fn active_validators(count: u64) -> serde_json::Value {
    let validators: Vec<serde_json::Value> = (0..count)
        .map(|index| {
            serde_json::json!({
                "index": index.to_string(),
                "balance": "32000000000",
                "status": "active_ongoing",
                "validator": {
                    "pubkey": format!("0x{index:096x}"),
                    "withdrawal_credentials": format!("0x{}", "00".repeat(32)),
                    "effective_balance": "32000000000",
                    "slashed": false,
                    "activation_eligibility_epoch": "0",
                    "activation_epoch": "0",
                    "exit_epoch": "18446744073709551615",
                    "withdrawable_epoch": "18446744073709551615",
                },
            })
        })
        .collect();
    serde_json::json!({ "data": validators })
}
