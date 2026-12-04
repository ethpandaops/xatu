use std::{
    sync::LazyLock,
    time::{Duration, SystemTime},
};

use alloy_consensus::{
    EthereumTxEnvelope, Transaction, TxEip4844, TxEip4844WithSidecar, transaction::SignerRecoverable,
};
use alloy_eips::{eip2718::Encodable2718, eip7594::BlobTransactionSidecarVariant};
use alloy_primitives::{B256, Bytes, hex};
use anyhow::{Result, anyhow, bail};
use regex::Regex;
use xatu_frametx::FrameTransaction;
use xatu_proto::{
    Timestamp,
    pbjson_types::{Int64Value, StringValue, UInt32Value, UInt64Value},
    xatu::{
        ClientMeta, DecoratedEvent, Event, ExecutionNodeStatus, MempoolBlobTransactionAnnouncement, Meta,
        client_meta::{AdditionalData, AdditionalMempoolTransactionV2Data},
        decorated_event::Data,
        event::Name,
        noderecord,
    },
};

pub(crate) type BroadcastTransaction = EthereumTxEnvelope<TxEip4844>;
pub(crate) type PooledTransaction = EthereumTxEnvelope<TxEip4844WithSidecar<BlobTransactionSidecarVariant>>;

const BLOB_GAS_PER_BLOB: u64 = 131_072;
const BLOB_TX_TYPE: u8 = 3;

pub(crate) trait MempoolTransaction: Transaction + Encodable2718 + SignerRecoverable {
    fn mempool_hash(&self) -> B256;
    fn blobs(&self) -> Option<Vec<&[u8]>>;
}

impl MempoolTransaction for BroadcastTransaction {
    fn mempool_hash(&self) -> B256 {
        *self.tx_hash()
    }

    fn blobs(&self) -> Option<Vec<&[u8]>> {
        None
    }
}

impl MempoolTransaction for PooledTransaction {
    fn mempool_hash(&self) -> B256 {
        *self.tx_hash()
    }

    fn blobs(&self) -> Option<Vec<&[u8]>> {
        let Self::Eip4844(signed) = self else {
            return None;
        };
        let blobs = match &signed.tx().sidecar {
            BlobTransactionSidecarVariant::Eip4844(s) => &s.blobs,
            BlobTransactionSidecarVariant::Eip7594(s) => &s.blobs,
        };
        Some(blobs.iter().map(alloy_primitives::FixedBytes::as_slice).collect())
    }
}

pub(crate) enum Received<T> {
    Transaction(T),
    Frame { tx: Box<FrameTransaction>, raw: Bytes },
}

impl<T: MempoolTransaction> Received<T> {
    pub(crate) fn hash(&self) -> B256 {
        match self {
            Self::Transaction(tx) => tx.mempool_hash(),
            Self::Frame { tx, .. } => tx.hash,
        }
    }
}

pub(crate) fn shift(time: SystemTime, drift_ms: i64) -> SystemTime {
    let delta = Duration::from_millis(drift_ms.unsigned_abs());
    if drift_ms >= 0 { time + delta } else { time - delta }
}

pub(crate) fn decorated(name: Name, time: SystemTime, meta: ClientMeta, data: Data) -> DecoratedEvent {
    DecoratedEvent {
        event: Some(Event {
            name: name as i32,
            date_time: Some(Timestamp::from(time)),
            id: uuid::Uuid::new_v4().to_string(),
        }),
        meta: Some(Meta {
            client: Some(meta),
            ..Meta::default()
        }),
        data: Some(data),
    }
}

fn drift_ms(meta: &ClientMeta) -> i64 {
    meta.clock_drift_ms.as_ref().map_or(0, |d| d.value)
}

pub(crate) fn transaction_event<T: MempoolTransaction>(
    tx: &Received<T>,
    mut meta: ClientMeta,
    chain_id: u64,
) -> (DecoratedEvent, Option<anyhow::Error>) {
    let now = shift(SystemTime::now(), drift_ms(&meta));
    let (raw, extra) = match tx {
        Received::Transaction(tx) => (
            format!("0x{}", hex::encode(tx.encoded_2718())),
            transaction_data(tx, chain_id),
        ),
        Received::Frame { tx, raw } => (
            format!("0x{}", hex::encode(raw)),
            Ok(frame_transaction_data(tx, raw)),
        ),
    };
    let err = match extra {
        Ok(extra) => {
            meta.additional_data = Some(AdditionalData::MempoolTransactionV2(extra));
            None
        }
        Err(e) => Some(e),
    };
    (
        decorated(
            Name::MempoolTransactionV2,
            now,
            meta,
            Data::MempoolTransactionV2(raw),
        ),
        err,
    )
}

fn transaction_data<T: MempoolTransaction>(
    tx: &T,
    chain_id: u64,
) -> Result<AdditionalMempoolTransactionV2Data> {
    if let Some(tx_chain) = tx.chain_id()
        && tx_chain != chain_id
    {
        bail!("invalid chain id for signer: have {tx_chain} want {chain_id}");
    }
    let from = tx
        .recover_signer()
        .map_err(|e| anyhow!("failed to get sender: {e}"))?;
    let fee_cap = tx.max_fee_per_gas();
    let gas_price = tx.gas_price().unwrap_or(fee_cap);
    let tip_cap = tx.max_priority_fee_per_gas().unwrap_or(gas_price);
    let hash = tx.mempool_hash();
    let mut extra = AdditionalMempoolTransactionV2Data {
        hash: format!("{hash:#x}"),
        from: from.to_checksum(None),
        to: tx.to().map_or_else(String::new, |a| a.to_checksum(None)),
        nonce: Some(UInt64Value { value: tx.nonce() }),
        gas_price: gas_price.to_string(),
        gas: Some(UInt64Value {
            value: tx.gas_limit(),
        }),
        value: tx.value().to_string(),
        size: tx.encode_2718_len().to_string(),
        call_data_size: tx.input().len().to_string(),
        r#type: Some(UInt32Value {
            value: u32::from(tx.ty()),
        }),
        gas_tip_cap: tip_cap.to_string(),
        gas_fee_cap: fee_cap.to_string(),
        ..Default::default()
    };
    if tx.ty() == BLOB_TX_TYPE {
        let hashes = tx.blob_versioned_hashes().unwrap_or_default();
        extra.blob_gas = Some(UInt64Value {
            value: BLOB_GAS_PER_BLOB * hashes.len() as u64,
        });
        extra.blob_gas_fee_cap = tx.max_fee_per_blob_gas().unwrap_or_default().to_string();
        extra.blob_hashes = hashes.iter().map(|h| format!("{h:#x}")).collect();
        let Some(blobs) = tx.blobs() else {
            bail!("no sidecars found for a type 3 transaction {hash:#x}");
        };
        let size: usize = blobs.iter().map(|b| b.len()).sum();
        let empty: usize = blobs.iter().map(|b| count_consecutive_empty_bytes(b, 4)).sum();
        extra.blob_sidecars_size = size.to_string();
        extra.blob_sidecars_empty_size = empty.to_string();
    }
    Ok(extra)
}

fn frame_transaction_data(tx: &FrameTransaction, raw: &[u8]) -> AdditionalMempoolTransactionV2Data {
    let mut extra = AdditionalMempoolTransactionV2Data {
        hash: format!("{:#x}", tx.hash),
        from: tx.sender.to_checksum(None),
        nonce: Some(UInt64Value { value: tx.nonce_seq }),
        gas: Some(UInt64Value {
            value: tx.nethermind_gas(),
        }),
        size: raw.len().to_string(),
        r#type: Some(UInt32Value {
            value: u32::from(xatu_frametx::TX_TYPE),
        }),
        gas_tip_cap: tx.fees.max_priority_fee_per_gas.to_string(),
        ..Default::default()
    };
    if tx.blob_versioned_hashes.is_empty() {
        return extra;
    }
    extra.blob_gas = Some(UInt64Value { value: tx.blob_gas() });
    extra.blob_hashes = tx
        .blob_versioned_hashes
        .iter()
        .map(|h| format!("{h:#x}"))
        .collect();
    if let Some(blobs) = &tx.blobs {
        let size: usize = blobs.iter().map(|b| b.len()).sum();
        let empty: usize = blobs.iter().map(|b| count_consecutive_empty_bytes(b, 4)).sum();
        extra.blob_sidecars_size = size.to_string();
        extra.blob_sidecars_empty_size = empty.to_string();
    }
    extra
}

pub(crate) fn count_consecutive_empty_bytes(bytes: &[u8], threshold: usize) -> usize {
    let mut count = 0;
    let mut zeros = 0;
    for b in bytes {
        if *b == 0 {
            zeros += 1;
        } else {
            if zeros > threshold {
                count += zeros;
            }
            zeros = 0;
        }
    }
    if zeros > threshold {
        count += zeros;
    }
    count
}

pub(crate) fn node_record_event(status: &ExecutionNodeStatus, mut meta: ClientMeta) -> DecoratedEvent {
    meta.clock_drift_ms = Some(Int64Value { value: 0 });
    let now = SystemTime::now();
    let s = |v: String| Some(StringValue { value: v });
    let capabilities = status
        .capabilities
        .iter()
        .map(|c| format!("{}/{}", c.name, c.version))
        .collect::<Vec<_>>()
        .join(",");
    let fork_id = status.fork_id.clone().unwrap_or_default();
    let execution = noderecord::Execution {
        enr: s(status.node_record.clone()),
        timestamp: Some(Timestamp::from(now)),
        name: s(status.name.clone()),
        capabilities: s(capabilities),
        protocol_version: s(status.protocol_version.to_string()),
        head: s(format!("0x{}", hex::encode(&status.head))),
        genesis: s(format!("0x{}", hex::encode(&status.genesis))),
        fork_id_hash: s(format!("0x{}", hex::encode(&fork_id.hash))),
        fork_id_next: s(fork_id.next.to_string()),
        ..Default::default()
    };
    decorated(
        Name::NodeRecordExecution,
        now,
        meta,
        Data::NodeRecordExecution(execution),
    )
}

static SEMVER: LazyLock<Option<Regex>> = LazyLock::new(|| Regex::new(r"\d+\.\d+\.\d+").ok());

pub(crate) fn peer_semver(version: &str) -> String {
    SEMVER
        .as_ref()
        .and_then(|re| re.find(version))
        .map_or_else(String::new, |m| m.as_str().to_string())
}

pub(crate) struct BlobAnnouncement<'a> {
    pub(crate) hash: B256,
    pub(crate) size: Option<u32>,
    pub(crate) implementation: &'a str,
    pub(crate) version: &'a str,
}

pub(crate) fn blob_announcement_event(
    a: &BlobAnnouncement<'_>,
    received_at: SystemTime,
    meta: ClientMeta,
) -> DecoratedEvent {
    let time = shift(received_at, drift_ms(&meta));
    let data = MempoolBlobTransactionAnnouncement {
        hash: format!("{:#x}", a.hash),
        size: a.size.map(|value| UInt32Value { value }),
        peer_implementation: a.implementation.to_string(),
        peer_version: peer_semver(a.version),
    };
    decorated(
        Name::MempoolBlobTransactionAnnouncement,
        time,
        meta,
        Data::MempoolBlobTransactionAnnouncement(data),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn semver_keeps_release_only() {
        assert_eq!(peer_semver("v1.16.0-stable-abc123/linux-amd64/go1.24"), "1.16.0");
        assert_eq!(peer_semver("nothing"), "");
    }

    #[test]
    fn counts_runs_longer_than_threshold() {
        assert_eq!(count_consecutive_empty_bytes(&[0, 0, 0, 0, 0, 1, 0, 0, 1], 4), 5);
        assert_eq!(count_consecutive_empty_bytes(&[1, 0, 0, 0, 0, 0, 0], 4), 6);
        assert_eq!(count_consecutive_empty_bytes(&[0, 0, 0, 0], 4), 0);
    }

    #[test]
    fn blob_announcement_applies_signed_clock_drift() {
        let received_at = SystemTime::UNIX_EPOCH + Duration::from_secs(1_700_000_000);
        let meta = ClientMeta {
            clock_drift_ms: Some(Int64Value { value: -250 }),
            ..ClientMeta::default()
        };
        let announcement = BlobAnnouncement {
            hash: B256::ZERO,
            size: Some(131_072),
            implementation: "geth",
            version: "v1.16.0",
        };
        let event = blob_announcement_event(&announcement, received_at, meta);
        let date_time = event.event.and_then(|e| e.date_time);
        assert_eq!(
            date_time.map(SystemTime::from),
            Some(received_at - Duration::from_millis(250))
        );
        let drift = event.meta.and_then(|m| m.client).and_then(|c| c.clock_drift_ms);
        assert_eq!(drift, Some(Int64Value { value: -250 }));
    }

    #[test]
    fn node_record_event_records_zero_clock_drift() {
        let meta = ClientMeta {
            clock_drift_ms: Some(Int64Value { value: 40 }),
            ..ClientMeta::default()
        };
        let event = node_record_event(&ExecutionNodeStatus::default(), meta);
        let drift = event.meta.and_then(|m| m.client).and_then(|c| c.clock_drift_ms);
        assert_eq!(drift, Some(Int64Value { value: 0 }));
    }

    #[test]
    fn node_record_event_formats_status() {
        let status = ExecutionNodeStatus {
            node_record: "enr:-test".into(),
            name: "Geth/v1.16.0-stable/linux-amd64/go1.24.0".into(),
            network_id: 1,
            protocol_version: 5,
            capabilities: vec![
                xatu_proto::xatu::execution_node_status::Capability {
                    name: "eth".into(),
                    version: 68,
                },
                xatu_proto::xatu::execution_node_status::Capability {
                    name: "snap".into(),
                    version: 1,
                },
            ],
            head: vec![0xab, 0xcd],
            genesis: vec![0x12, 0x34],
            fork_id: Some(xatu_proto::xatu::execution_node_status::ForkId {
                hash: vec![0xf0, 0xaf, 0xd0, 0xe3],
                next: 0,
            }),
            ..Default::default()
        };
        let event = node_record_event(&status, ClientMeta::default());
        let Some(Data::NodeRecordExecution(data)) = event.data else {
            unreachable!("node record event carries execution data")
        };
        let v = |s: Option<StringValue>| s.map_or_else(String::new, |s| s.value);
        assert_eq!(v(data.capabilities), "eth/68,snap/1");
        assert_eq!(v(data.protocol_version), "5");
        assert_eq!(v(data.head), "0xabcd");
        assert_eq!(v(data.genesis), "0x1234");
        assert_eq!(v(data.fork_id_hash), "0xf0afd0e3");
        assert_eq!(v(data.fork_id_next), "0");
    }
}
