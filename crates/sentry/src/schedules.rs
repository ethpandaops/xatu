use std::{
    future::Future,
    sync::Arc,
    time::{Duration, Instant, SystemTime},
};

use anyhow::{Result, anyhow};
use bls::SignatureBytes;
use eth2::types::{FullBlockContents, ProduceBlockV3Response, SkipRandaoVerification};
use futures::future::join_all;
use types::{Graffiti, Slot};
use xatu_proto::{
    Timestamp,
    pbjson_types::UInt64Value,
    xatu::{
        client_meta::{
            AdditionalData, AdditionalEthV1AttestationSourceV2Data, AdditionalEthV1AttestationTargetV2Data,
            AdditionalEthV1ValidatorAttestationDataData, AdditionalEthV3ValidatorBlockData,
            AttestationDataSnapshot,
        },
        decorated_event::Data,
        eth::v1 as ev1,
        event::Name,
    },
};

use crate::{
    beacon::lh,
    events::{ChainReorg, Converted, Stamp, decorate, root},
    forkchoice::{Snapshot, reorg_converted},
    hexfmt::prefixed,
    produce_block_daisugi, produce_block_v4,
    sentry::Sentry,
    wallclock::millis_since,
};
use xatu_common::duration;

fn spawn_interval<F, Fut>(sentry: &Arc<Sentry>, every: Duration, what: &'static str, f: F)
where
    F: Fn(Arc<Sentry>) -> Fut + Send + Sync + 'static,
    Fut: Future<Output = Result<()>> + Send + 'static,
{
    let me = sentry.clone();
    sentry.spawn_producer(async move {
        let mut t = tokio::time::interval(every.max(Duration::from_millis(1)));
        loop {
            t.tick().await;
            let me = me.clone();
            let fut = f(me);
            tokio::spawn(async move {
                if let Err(e) = fut.await {
                    tracing::error!(
                        module = "sentry",
                        proccer = "interval",
                        interval = %duration::format(every),
                        error = %e,
                        "Failed to fetch {what}"
                    );
                }
            });
        }
    });
}

fn spawn_at_slot_times<F, Fut>(sentry: &Arc<Sentry>, offsets: Vec<Duration>, what: &'static str, f: F)
where
    F: Fn(Arc<Sentry>, u64) -> Fut + Send + Sync + 'static,
    Fut: Future<Output = Result<()>> + Send + 'static,
{
    let Some(w) = sentry.beacon.wallclock().cloned() else {
        return;
    };
    let f = Arc::new(f);
    for offset in offsets {
        let me = sentry.clone();
        let f = f.clone();
        let mut rx = w.subscribe();
        sentry.spawn_producer(async move {
            loop {
                let slot = match rx.recv().await {
                    Ok(s) => s,
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => return,
                };
                let me = me.clone();
                let f = f.clone();
                tokio::spawn(async move {
                    tokio::time::sleep(offset).await;
                    if let Err(e) = f(me, slot).await {
                        tracing::error!(
                            module = "sentry",
                            proccer = "at_slot_time",
                            slot_time = %duration::format(offset),
                            error = %e,
                            "Failed to fetch {what}"
                        );
                    }
                });
            }
        });
    }
}

pub(crate) fn start(sentry: &Arc<Sentry>) {
    let fc = sentry.config.fork_choice();
    if fc.enabled {
        if fc.interval.enabled {
            spawn_interval(sentry, fc.interval.every, "debug fork choice", |s| async move {
                s.fetch_decorated_fork_choice().await
            });
        }
        if fc.at.enabled {
            spawn_at_slot_times(
                sentry,
                fc.at.slot_times.clone(),
                "debug fork choice",
                |s, _| async move { s.fetch_decorated_fork_choice().await },
            );
        }
    }
    let ad = sentry.config.attestation_data();
    if ad.enabled {
        if ad.interval.enabled {
            spawn_interval(
                sentry,
                ad.interval.every,
                "validator attestation data",
                |s| async move { s.fetch_decorated_attestation_data().await },
            );
        }
        if ad.at.enabled {
            spawn_at_slot_times(
                sentry,
                ad.at.slot_times.clone(),
                "validator attestation data",
                |s, _| async move { s.fetch_decorated_attestation_data().await },
            );
        }
    }
    let vb = sentry.config.validator_block();
    if vb.enabled {
        if vb.interval.enabled {
            spawn_interval(
                sentry,
                vb.interval.every,
                "validator beacon block",
                |s| async move {
                    let slot = s
                        .beacon
                        .wallclock()
                        .ok_or_else(|| anyhow!("Failed to get current slot"))?
                        .current_slot();
                    s.fetch_decorated_validator_block(slot).await
                },
            );
        }
        if vb.at.enabled {
            spawn_at_slot_times(
                sentry,
                vb.at.slot_times.clone(),
                "validator beacon block",
                |s, slot| async move { s.fetch_decorated_validator_block(slot).await },
            );
        }
    }
}

// The BLS point at infinity, the randao reveal beacon nodes expect when randao verification is skipped.
const INFINITY_RANDAO_REVEAL: [u8; 96] = {
    let mut b = [0u8; 96];
    b[0] = 0xc0;
    b
};

impl Sentry {
    pub(crate) async fn fetch_decorated_validator_block(self: Arc<Self>, slot: u64) -> Result<()> {
        let request_at = SystemTime::now();
        let started = Instant::now();
        let w = self
            .beacon
            .wallclock()
            .ok_or_else(|| anyhow!("wallclock is not available"))?
            .clone();
        let spec = self.beacon.spec().ok_or_else(|| anyhow!("failed to get spec"))?;
        let gloas = spec
            .gloas_active_at(w.epoch_of_slot(slot))
            .map_err(|e| anyhow!("failed to get fork at slot {slot}: {e}"))?;
        let (data, execution_value, consensus_value) = if spec.daisugi_active_at(w.epoch_of_slot(slot)) {
            let randao =
                SignatureBytes::deserialize(&INFINITY_RANDAO_REVEAL).map_err(|e| anyhow!("{e:?}"))?;
            let p = produce_block_daisugi::produce(&self.beacon, slot, &randao)
                .await
                .inspect_err(|e| tracing::error!(module = "sentry", error = %e, "Failed to get proposal"))?;
            (p.data, p.execution_value, p.consensus_value)
        } else if gloas {
            let p = produce_block_v4::produce(&self.beacon, slot, &prefixed(&INFINITY_RANDAO_REVEAL))
                .await
                .inspect_err(|e| tracing::error!(module = "sentry", error = %e, "Failed to get proposal"))?;
            let mut data = crate::block::convert_gloas_proposal(&p.block)?;
            data.transactions = p.envelope.map_or_else(Vec::new, |e| {
                e.payload.transactions.iter().map(|t| t.to_vec()).collect()
            });
            (data, p.execution_value, p.consensus_value)
        } else {
            let randao =
                SignatureBytes::deserialize(&INFINITY_RANDAO_REVEAL).map_err(|e| anyhow!("{e:?}"))?;
            let (rsp, meta) = self
                .beacon
                .client
                .get_validator_blocks_v3_modular::<crate::beacon::Spec>(
                    Slot::new(slot),
                    &randao,
                    Some(&Graffiti::default()),
                    SkipRandaoVerification::Yes,
                    Some(0),
                    None,
                )
                .await
                .map_err(|e| {
                    tracing::error!(module = "sentry", error = %e, "Failed to get proposal");
                    lh(e)
                })?;
            let block = match rsp.data {
                ProduceBlockV3Response::Full(FullBlockContents::BlockContents(c)) => c.block,
                ProduceBlockV3Response::Full(FullBlockContents::Block(b)) => b,
                ProduceBlockV3Response::Blinded(_) => return Err(anyhow!("unexpected blinded proposal")),
            };
            (
                crate::block::convert_proposal(&block)?,
                meta.execution_payload_value.as_limbs()[0],
                meta.consensus_block_value.as_limbs()[0],
            )
        };
        let duration = started.elapsed();
        let mut tx_bytes = Vec::new();
        for t in &data.transactions {
            tx_bytes.extend_from_slice(t);
        }
        let compressed = |b: &[u8]| {
            snap::raw::Encoder::new()
                .compress_vec(b)
                .map_or(0, |c| c.len() as u64)
        };
        let u64v = |value: u64| Some(UInt64Value { value });
        let extra = AdditionalEthV3ValidatorBlockData {
            version: data.version.to_string(),
            requested_at: Some(Timestamp::from(request_at)),
            request_duration_ms: u64v(duration.as_millis() as u64),
            slot: Some(w.slot_v2(data.slot, true)),
            epoch: Some(w.epoch_v2(w.epoch_of_slot(data.slot))),
            total_bytes: u64v(data.body_ssz.len() as u64),
            total_bytes_compressed: u64v(compressed(&data.body_ssz)),
            transactions_count: u64v(data.transactions.len() as u64),
            transactions_total_bytes: u64v(tx_bytes.len() as u64),
            transactions_total_bytes_compressed: u64v(compressed(&tx_bytes)),
            execution_value: execution_value.to_string(),
            consensus_value: consensus_value.to_string(),
        };
        let c = Converted {
            name: Name::BeaconApiEthV3ValidatorBlock,
            data: Data::EthV3ValidatorBlock(data.event),
            extra: Some(AdditionalData::EthV3ValidatorBlock(extra)),
        };
        self.handle(decorate(c, request_at, self.client_meta(0))).await
    }

    async fn fetch_fork_choice_snapshot(&self) -> Result<Arc<Snapshot>> {
        let request_at = SystemTime::now();
        let started = Instant::now();
        let w = self
            .beacon
            .wallclock()
            .ok_or_else(|| anyhow!("wallclock is not available"))?;
        let slot = w.current_slot();
        let epoch = w.epoch_of_slot(slot);
        let data = self.fork_choice.fetch(&self.beacon).await?;
        let snap = Arc::new(Snapshot {
            data,
            request_slot: slot,
            request_epoch: epoch,
            request_at,
            request_duration: started.elapsed(),
        });
        self.fork_choice.set_latest(snap.clone());
        Ok(snap)
    }

    pub(crate) async fn fetch_decorated_fork_choice(self: Arc<Self>) -> Result<()> {
        let snap = self.fetch_fork_choice_snapshot().await?;
        self.beacon.synced()?;
        let w = self
            .beacon
            .wallclock()
            .ok_or_else(|| anyhow!("wallclock is not available"))?;
        let c = snap.converted(w);
        self.handle(decorate(c, snap.request_at, self.client_meta(0)))
            .await
    }

    pub(crate) async fn on_reorg_fork_choice(&self, reorg: &ChainReorg, at: Stamp) -> Result<()> {
        let before = self.fork_choice.latest();
        let after = self.fetch_fork_choice_snapshot().await?;
        self.beacon.synced()?;
        let w = self
            .beacon
            .wallclock()
            .ok_or_else(|| anyhow!("wallclock is not available"))?;
        let c = reorg_converted(w, before.as_deref(), &after, reorg.to_proto_raw());
        self.handle(decorate(c, at.at, self.client_meta(at.drift_ms)))
            .await
    }

    pub(crate) async fn fetch_decorated_attestation_data(self: Arc<Self>) -> Result<()> {
        let request_at = SystemTime::now();
        let started = Instant::now();
        let w = self
            .beacon
            .wallclock()
            .ok_or_else(|| anyhow!("wallclock is not available"))?
            .clone();
        let slot = w.current_slot();
        let committees = if self.config.attestation_data().all_committees {
            self.beacon.last_committee_index(slot).await? + 1
        } else {
            1
        };
        let fetches = (0..committees).map(|index| {
            let client = self.beacon.client.clone();
            async move {
                client
                    .get_validator_attestation_data(Slot::new(slot), index)
                    .await
            }
        });
        let results = tokio::time::timeout(Duration::from_secs(10), join_all(fetches))
            .await
            .map_err(|_| anyhow!("context deadline exceeded"))?;
        let duration = started.elapsed();
        let mut data = Vec::with_capacity(results.len());
        for r in results {
            data.push(r.map_err(|e| anyhow!("{e}"))?.data);
        }
        for d in data {
            self.beacon.synced()?;
            let s = d.slot.as_u64();
            let c = Converted {
                name: Name::BeaconApiEthV1ValidatorAttestationData,
                data: Data::EthV1ValidatorAttestationData(ev1::AttestationDataV2 {
                    slot: Some(UInt64Value { value: s }),
                    index: Some(UInt64Value { value: d.index }),
                    beacon_block_root: root(&d.beacon_block_root),
                    source: Some(ev1::CheckpointV2 {
                        epoch: Some(UInt64Value {
                            value: d.source.epoch.as_u64(),
                        }),
                        root: root(&d.source.root),
                    }),
                    target: Some(ev1::CheckpointV2 {
                        epoch: Some(UInt64Value {
                            value: d.target.epoch.as_u64(),
                        }),
                        root: root(&d.target.root),
                    }),
                }),
                extra: Some(AdditionalData::EthV1ValidatorAttestationData(
                    AdditionalEthV1ValidatorAttestationDataData {
                        slot: Some(w.slot_v2(s, true)),
                        epoch: Some(w.epoch_v2(w.epoch_of_slot(s))),
                        snapshot: Some(AttestationDataSnapshot {
                            requested_at_slot_start_diff_ms: Some(UInt64Value {
                                value: millis_since(request_at, w.slot_start(s)),
                            }),
                            request_duration_ms: Some(UInt64Value {
                                value: duration.as_millis() as u64,
                            }),
                            timestamp: Some(Timestamp::from(request_at)),
                        }),
                        target: Some(AdditionalEthV1AttestationTargetV2Data {
                            epoch: Some(w.epoch_v2(d.target.epoch.as_u64())),
                        }),
                        source: Some(AdditionalEthV1AttestationSourceV2Data {
                            epoch: Some(w.epoch_v2(d.source.epoch.as_u64())),
                        }),
                    },
                )),
            };
            self.handle(decorate(c, request_at, self.client_meta(0))).await?;
        }
        Ok(())
    }
}
