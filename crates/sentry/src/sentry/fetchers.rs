use std::{
    hash::{Hash, Hasher},
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicI64, Ordering},
    },
    time::{Duration, SystemTime},
};

use anyhow::Result;
use eth2::types::BlockId;
use tokio::sync::mpsc;
use types::{ForkName, Hash256, SignedBeaconBlock};
use xatu_proto::{
    pbjson_types::UInt64Value,
    xatu::{
        client_meta::{
            AdditionalData, AdditionalEthV1BeaconBlobData, AdditionalEthV1BeaconCommitteeData,
            AdditionalEthV1ProposerDutyData, AdditionalEthV2BeaconBlockV2Data,
        },
        decorated_event::Data,
        eth::v1 as ev1,
        event::Name,
    },
};

use super::Sentry;
use crate::{
    beacon::{DutyUpdate, EpochCommittees, Spec},
    block,
    cache::{Duplicates, hash_bytes},
    events::{Converted, Stamp, root},
};
use xatu_common::{bytes::hex0x, ntp};

const BLOCK_FETCH_ATTEMPTS: u32 = 3;

#[derive(Default)]
pub(super) struct Fetchers {
    clock_drift_ms: AtomicI64,
    beacon_block: Duplicates,
    beacon_blob: Duplicates,
    beacon_committee: Duplicates,
}

impl Sentry {
    pub(crate) fn stamp(&self) -> Stamp {
        Stamp::corrected(SystemTime::now(), self.drift_ms())
    }

    pub(crate) fn drift_ms(&self) -> i64 {
        self.fetchers.clock_drift_ms.load(Ordering::Relaxed)
    }

    pub(super) async fn fetch_and_emit_block(&self, block_root: Hash256, stamp: Stamp) {
        let mut attempts = 0;
        let rsp = loop {
            match self
                .beacon
                .client
                .get_beacon_blocks::<Spec>(BlockId::Root(block_root))
                .await
            {
                Ok(Some(r)) => break r,
                Ok(None) => return,
                Err(e) => {
                    tracing::error!(module = "sentry", error = %e, "Failed to fetch block");
                    attempts += 1;
                    if attempts == BLOCK_FETCH_ATTEMPTS {
                        return;
                    }
                    tokio::time::sleep(Duration::from_secs(1)).await;
                }
            }
        };
        let signed = rsp.data();
        let data = match block::convert(signed) {
            Ok(d) => d,
            Err(e) => {
                tracing::error!(module = "sentry", error = %e, "Failed to decorate event");
                return;
            }
        };
        if let Err(e) = self.beacon.synced() {
            tracing::error!(module = "sentry", error = %e, event = "BEACON_API_ETH_V2_BEACON_BLOCK_V2", "Failed to check if event should be ignored");
            return;
        }
        if self.fetchers.beacon_block.seen(hash_bytes(&data.message_ssz)) {
            return;
        }
        let Some(w) = self.beacon.wallclock() else {
            return;
        };
        if data.slot < w.current_slot().saturating_sub(16) {
            return;
        }
        if let Ok(payload) = signed.message().body().execution_payload() {
            self.execution
                .on_execution_block(types::ExecPayload::block_hash(&payload).into_root());
        } else if let SignedBeaconBlock::Gloas(b) = signed {
            self.execution.on_execution_block(
                b.message
                    .body
                    .signed_execution_payload_bid
                    .message
                    .parent_block_hash
                    .into_root(),
            );
        }
        if matches!(data.version, ForkName::Base | ForkName::Altair) {
            tracing::warn!(
                module = "sentry",
                event = "BEACON_API_ETH_V2_BEACON_BLOCK_V2",
                error = format!("{} block does not have execution transactions", data.version),
                "Failed to get execution transactions"
            );
        }
        let transactions = (!data.version.gloas_enabled()).then_some(&data.transactions);
        let tx_bytes = transactions.map(|t| t.concat());
        let extra = AdditionalEthV2BeaconBlockV2Data {
            slot: Some(w.slot_v2(data.slot, true)),
            epoch: Some(w.epoch_v2(w.epoch_of_slot(data.slot))),
            version: data.version.to_string(),
            block_root: root(&block_root),
            finalized_when_requested: false,
            total_bytes: Some(UInt64Value {
                value: data.message_ssz.len() as u64,
            }),
            total_bytes_compressed: Some(UInt64Value {
                value: block::snappy_len(&data.message_ssz),
            }),
            transactions_count: transactions.map(|t| UInt64Value {
                value: t.len() as u64,
            }),
            transactions_total_bytes: tx_bytes.as_ref().map(|b| UInt64Value {
                value: b.len() as u64,
            }),
            transactions_total_bytes_compressed: tx_bytes.as_ref().map(|b| UInt64Value {
                value: block::snappy_len(b),
            }),
            payload_present: None,
            execution_payload: None,
        };
        let c = Converted {
            name: Name::BeaconApiEthV2BeaconBlockV2,
            data: Data::EthV2BeaconBlockV2(data.event),
            extra: Some(AdditionalData::EthV2BeaconBlockV2(extra)),
        };
        if let Err(e) = self.emit(c, stamp).await {
            tracing::error!(module = "sentry", error = %e, "Failed to handle new decorated event");
        }
    }

    pub(super) async fn fetch_and_emit_beacon_blobs(&self, block_root: Hash256, slot: u64) {
        let rsp = match self
            .beacon
            .client
            .get_beacon_blocks::<Spec>(BlockId::Root(block_root))
            .await
        {
            Ok(Some(r)) => r,
            Ok(None) => {
                tracing::debug!(module = "sentry", block_root = %root(&block_root), slot, "Block not found for beacon blob extraction");
                return;
            }
            Err(e) => {
                tracing::error!(module = "sentry", error = %e, block_root = %root(&block_root), slot, "Failed to fetch block for beacon blob extraction");
                return;
            }
        };
        let signed = rsp.data();
        let commitments: &[types::KzgCommitment] = if let SignedBeaconBlock::Gloas(b) = signed {
            &b.message
                .body
                .signed_execution_payload_bid
                .message
                .blob_kzg_commitments
        } else if let Ok(c) = signed.message().body().blob_kzg_commitments() {
            c
        } else {
            tracing::debug!(
                module = "sentry",
                slot,
                "Block version does not support KZG commitments"
            );
            return;
        };
        if commitments.is_empty() {
            return;
        }
        let proposer = signed.message().proposer_index();
        let parent = signed.message().parent_root();
        let stamp = self.stamp();
        let Some(w) = self.beacon.wallclock() else {
            return;
        };
        for (i, commitment) in commitments.iter().enumerate() {
            let versioned = commitment.calculate_versioned_hash();
            let blob = ev1::Blob {
                slot: Some(UInt64Value { value: slot }),
                index: Some(UInt64Value { value: i as u64 }),
                block_root: root(&block_root),
                block_parent_root: root(&parent),
                proposer_index: Some(UInt64Value { value: proposer }),
                kzg_commitment: hex0x(&commitment.0),
                versioned_hash: root(&versioned),
            };
            if self.beacon.synced().is_err() {
                continue;
            }
            let key = format!("{slot}-{i}-{}-{}", root(&block_root), blob.kzg_commitment);
            if self.fetchers.beacon_blob.seen_bytes(key.as_bytes()) {
                continue;
            }
            let c = Converted {
                name: Name::BeaconApiEthV1BeaconBlob,
                data: Data::EthV1BeaconBlob(blob),
                extra: Some(AdditionalData::EthV1BeaconBlob(AdditionalEthV1BeaconBlobData {
                    slot: Some(w.slot_v2(slot, true)),
                    epoch: Some(w.epoch_v2(w.epoch_of_slot(slot))),
                })),
            };
            if let Err(e) = self.emit(c, stamp).await {
                tracing::error!(module = "sentry", error = %e, slot, index = i, "Failed to handle beacon blob event");
            }
        }
    }

    pub(super) async fn emit_committees(&self, epoch: u64, committees: &EpochCommittees) {
        let stamp = Stamp::uncorrected(SystemTime::now());
        let Some(w) = self.beacon.wallclock() else {
            return;
        };
        for committee in &committees.list {
            let slot = committee.slot.as_u64();
            let mut hasher = std::hash::DefaultHasher::new();
            (epoch, slot, committee.index, &committee.validators).hash(&mut hasher);
            let key = hasher.finish();
            if self.fetchers.beacon_committee.seen(key) {
                continue;
            }
            let c = Converted {
                name: Name::BeaconApiEthV1BeaconCommittee,
                data: Data::EthV1BeaconCommittee(ev1::Committee {
                    slot: Some(UInt64Value { value: slot }),
                    index: Some(UInt64Value {
                        value: committee.index,
                    }),
                    validators: committee
                        .validators
                        .iter()
                        .map(|v| UInt64Value { value: *v })
                        .collect(),
                }),
                extra: Some(AdditionalData::EthV1BeaconCommittee(
                    AdditionalEthV1BeaconCommitteeData {
                        slot: Some(w.slot_v2(slot, true)),
                        epoch: Some(w.epoch_v2(epoch)),
                        state_id: String::new(),
                    },
                )),
            };
            if let Err(e) = self.emit(c, stamp).await {
                self.fetchers.beacon_committee.forget(key);
                tracing::error!(module = "sentry", error = %e, "Failed to handle decorated beacon committee event");
            }
        }
    }

    pub(super) async fn emit_proposer_duties(&self, duties: &[eth2::types::ProposerData]) {
        let stamp = Stamp::uncorrected(SystemTime::now());
        let Some(w) = self.beacon.wallclock() else {
            return;
        };
        for duty in duties {
            let slot = duty.slot.as_u64();
            let c = Converted {
                name: Name::BeaconApiEthV1ProposerDuty,
                data: Data::EthV1ProposerDuty(ev1::ProposerDuty {
                    slot: Some(UInt64Value { value: slot }),
                    pubkey: hex0x(&duty.pubkey.serialize()),
                    validator_index: Some(UInt64Value {
                        value: duty.validator_index,
                    }),
                }),
                extra: Some(AdditionalData::EthV1ProposerDuty(
                    AdditionalEthV1ProposerDutyData {
                        slot: Some(w.slot_v2(slot, true)),
                        epoch: Some(w.epoch_v2(w.epoch_of_slot(slot))),
                        state_id: "head".to_string(),
                    },
                )),
            };
            if let Err(e) = self.emit(c, stamp).await {
                tracing::error!(module = "sentry", error = %e, "Failed to handle decorated beacon committee event");
            }
        }
    }

    pub(crate) fn spawn_duty_watcher(
        self: &Arc<Self>,
        mut rx: mpsc::UnboundedReceiver<DutyUpdate>,
        is_ready: Arc<AtomicBool>,
    ) {
        let me = self.clone();
        self.spawn_producer(async move {
            while let Some(update) = rx.recv().await {
                match update {
                    DutyUpdate::Proposers(duties) => {
                        if me.config.proposer_duty.enabled {
                            me.emit_proposer_duties(&duties).await;
                        }
                    }
                    DutyUpdate::Committees(epoch, committees) => {
                        if !me.config.beacon_committees.enabled || !is_ready.load(Ordering::Relaxed) {
                            continue;
                        }
                        let current = me.beacon.wallclock().map_or(0, |w| w.current_epoch());
                        if epoch != current && epoch != current + 1 {
                            continue;
                        }
                        me.emit_committees(epoch, &committees).await;
                    }
                }
            }
        });
    }

    pub(crate) async fn sync_clock_drift(&self) -> Result<()> {
        let offset = ntp::offset(&self.config.ntp_server, ntp::DEFAULT_TIMEOUT).await?;
        let ms = ntp::round_millis(offset);
        let drift = ms * 1_000_000;
        self.fetchers.clock_drift_ms.store(ms, Ordering::Relaxed);
        tracing::debug!(module = "sentry", drift, "Updated clock drift");
        if ms.abs() > 2000 {
            tracing::warn!(
                module = "sentry",
                drift,
                "Large clock drift detected, consider configuring an NTP server on your instance"
            );
        }
        Ok(())
    }
}
