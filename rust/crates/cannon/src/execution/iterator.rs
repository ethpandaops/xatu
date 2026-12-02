use std::{
    sync::{Arc, LazyLock},
    time::Duration,
};

use anyhow::{Context, Result, anyhow, bail};
use eth2::types::BlockId;
use prometheus::GaugeVec;
use types::{
    ExecPayload, ExecutionBlockHash, Hash256, SignedBeaconBlock, SignedExecutionPayloadBidRef, Slot,
};
use xatu_common::metrics;
use xatu_proto::xatu::{
    self as x, BackfillingBlockMarker, CannonLocation, CannonType, cannon_location::Data,
};

use crate::{
    beacon::{BeaconNode, E, err},
    config::BlockIteratorConfig,
    coordinator::Coordinator,
};

struct BlockMetrics {
    backfill_block: GaugeVec,
    finalized_block: GaugeVec,
    ceiling_block: GaugeVec,
    lag: GaugeVec,
}

static METRICS: LazyLock<BlockMetrics> = LazyLock::new(|| BlockMetrics {
    backfill_block: metrics::gauge_vec(
        "xatu_cannon_block_iterator_backfill_block",
        "The current position of the backfill block",
        &["cannon_type", "network"],
    ),
    finalized_block: metrics::gauge_vec(
        "xatu_cannon_block_iterator_finalized_block",
        "The current position of the finalized (head) block",
        &["cannon_type", "network"],
    ),
    ceiling_block: metrics::gauge_vec(
        "xatu_cannon_block_iterator_ceiling_block",
        "The CL-finalized execution block number ceiling",
        &["network"],
    ),
    lag: metrics::gauge_vec(
        "xatu_cannon_block_iterator_lag_blocks",
        "The lag of the iterator in blocks",
        &["cannon_type", "network", "direction"],
    ),
});

const MODULE: &str = "cannon/iterator/backfilling_block_iterator";
const MAX_PAYLOAD_PARENT_HOPS: usize = 64;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Direction {
    Head,
    Backfill,
}

impl Direction {
    fn as_str(self) -> &'static str {
        match self {
            Self::Head => "head",
            Self::Backfill => "backfill",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Position {
    pub(crate) from: u64,
    pub(crate) to: u64,
    pub(crate) direction: Direction,
}

pub(crate) struct Ceiling {
    beacon: Arc<BeaconNode>,
    blocks: moka::future::Cache<String, Arc<SignedBeaconBlock<E>>>,
}

impl Ceiling {
    pub(crate) fn new(beacon: Arc<BeaconNode>) -> Self {
        Self {
            beacon,
            blocks: moka::future::Cache::builder()
                .max_capacity(256)
                .time_to_live(Duration::from_secs(3600))
                .build(),
        }
    }

    async fn fetch(&self) -> Result<u64> {
        let finality = self.beacon.finality().context("failed to fetch finality")?;
        let root = finality.finalized.root;
        let identifier = if root == Hash256::ZERO {
            "0".to_string()
        } else {
            format!("{root:?}")
        };
        let block = self
            .block(&identifier)
            .await
            .with_context(|| format!("failed to fetch finalized beacon block {identifier}"))?
            .ok_or_else(|| anyhow!("finalized beacon block is nil"))?;
        if block.fork_name_unchecked().gloas_enabled() {
            return self.payload_parent_number(&block).await;
        }
        block
            .message()
            .body()
            .execution_payload()
            .map(|p| p.block_number())
            .map_err(|e| anyhow!("failed to read execution block number from finalized beacon block: {e:?}"))
    }

    async fn block(&self, identifier: &str) -> Result<Option<Arc<SignedBeaconBlock<E>>>> {
        if let Some(block) = self.blocks.get(identifier).await {
            return Ok(Some(block));
        }
        let id = match identifier.parse::<Hash256>() {
            Ok(root) => BlockId::Root(root),
            Err(_) => BlockId::Slot(Slot::new(identifier.parse().context("invalid block identifier")?)),
        };
        let spec = Arc::clone(&self.beacon.meta()?.spec);
        let Some(block) = self
            .beacon
            .client
            .get_beacon_blocks_ssz::<E>(id, &spec)
            .await
            .map_err(err)?
        else {
            return Ok(None);
        };
        let block = Arc::new(block);
        self.blocks
            .insert(identifier.to_string(), Arc::clone(&block))
            .await;
        Ok(Some(block))
    }

    // A Gloas block's own payload is not final until a finalized descendant builds on it, and the bid names
    // the payload it builds on only by hash, so the number comes from the ancestor that revealed it.
    async fn payload_parent_number(&self, block: &SignedBeaconBlock<E>) -> Result<u64> {
        let (target, _) =
            bid_hashes(block).context("failed to read execution payload bid from finalized beacon block")?;
        let mut parent_root = block.parent_root();
        for _ in 0..MAX_PAYLOAD_PARENT_HOPS {
            let identifier = format!("{parent_root:?}");
            let ancestor = self
                .block(&identifier)
                .await
                .with_context(|| format!("failed to fetch beacon block {identifier}"))?
                .ok_or_else(|| anyhow!("beacon block {identifier} is nil"))?;
            let gloas = ancestor.fork_name_unchecked().gloas_enabled();
            let hash = if gloas {
                bid_hashes(&ancestor).map(|(_, hash)| hash)
            } else {
                ancestor
                    .message()
                    .body()
                    .execution_payload()
                    .map(|p| p.block_hash())
                    .map_err(|e| anyhow!("{e:?}"))
            }
            .with_context(|| format!("failed to read execution block hash of beacon block {identifier}"))?;
            if hash == target {
                if !gloas {
                    return ancestor
                        .message()
                        .body()
                        .execution_payload()
                        .map(|p| p.block_number())
                        .map_err(|e| {
                            anyhow!(
                                "failed to read execution block number of beacon block {identifier}: {e:?}"
                            )
                        });
                }
                return self.envelope_block_number(&identifier).await;
            }
            if !gloas {
                bail!(
                    "beacon block {identifier} carries execution block {:?}, expected {:?}",
                    hash.into_root(),
                    target.into_root()
                );
            }
            parent_root = ancestor.parent_root();
        }
        bail!(
            "execution block {:?} not found within {MAX_PAYLOAD_PARENT_HOPS} ancestors",
            target.into_root()
        )
    }

    async fn envelope_block_number(&self, identifier: &str) -> Result<u64> {
        self.beacon
            .execution_payload_envelope(identifier)
            .await
            .with_context(|| {
                format!("failed to fetch execution payload envelope for beacon block {identifier}")
            })?
            .map(|e| e.message.payload.block_number)
            .ok_or_else(|| anyhow!("beacon block {identifier} has no execution payload envelope"))
    }
}

fn bid_hashes(block: &SignedBeaconBlock<E>) -> Result<(ExecutionBlockHash, ExecutionBlockHash)> {
    let message = block.message();
    let body = message.body();
    let bid = body
        .signed_execution_payload_bid()
        .map_err(|e| anyhow!("{e:?}"))?;
    Ok(match bid {
        SignedExecutionPayloadBidRef::Gloas(b) => (b.message.parent_block_hash, b.message.block_hash),
        SignedExecutionPayloadBidRef::Heze(b) => (b.message.parent_block_hash, b.message.block_hash),
    })
}

pub(crate) struct BackfillingBlock {
    cannon_type: CannonType,
    network_id: String,
    network_name: String,
    coordinator: Coordinator,
    beacon: Arc<BeaconNode>,
    ceiling: Arc<Ceiling>,
    config: BlockIteratorConfig,
}

impl BackfillingBlock {
    pub(crate) fn new(
        cannon_type: CannonType,
        coordinator: Coordinator,
        beacon: Arc<BeaconNode>,
        ceiling: Arc<Ceiling>,
        config: BlockIteratorConfig,
    ) -> Self {
        Self {
            cannon_type,
            network_id: beacon.network().id.to_string(),
            network_name: beacon.network_name().to_string(),
            coordinator,
            beacon,
            ceiling,
            config,
        }
    }

    fn type_name(&self) -> &'static str {
        self.cannon_type.as_str_name()
    }

    pub(crate) fn start(&self) {
        tracing::info!(
            module = MODULE,
            cannon_type = self.type_name(),
            backfill_enabled = self.config.backfill.enabled,
            backfill_to_block = self.config.backfill.to_block,
            max_range_size = self.config.max_range_size,
            "Starting EL cannon block iterator"
        );
    }

    fn max_range(&self) -> u64 {
        self.config.max_range_size.max(1)
    }

    // `debug_traceBlockByNumber` cannot trace genesis, which has no parent state.
    fn min_backfill_block(&self) -> u64 {
        use CannonType as T;
        match self.cannon_type {
            T::ExecutionCanonicalBalanceReads
            | T::ExecutionCanonicalStorageReads
            | T::ExecutionCanonicalNonceReads
            | T::ExecutionCanonicalFourByteCounts => 1,
            _ => 0,
        }
    }

    pub(crate) async fn next(&self) -> Result<Position> {
        let typ = self.type_name();
        let network = self.network_name.as_str();
        loop {
            let ceiling = self.ceiling.fetch().await?;
            METRICS
                .ceiling_block
                .with_label_values(&[network])
                .set(ceiling as f64);

            let Some(location) = self
                .coordinator
                .get_cannon_location(self.cannon_type, &self.network_id)
                .await
                .context("failed to get cannon location")?
            else {
                return Ok(Position {
                    from: ceiling,
                    to: ceiling,
                    direction: Direction::Head,
                });
            };
            let marker = marker(&location)?;
            let (finalized, backfill) = (marker.finalized_block, marker.backfill_block);
            if finalized == 0 && backfill <= 0 {
                return Ok(Position {
                    from: ceiling,
                    to: ceiling,
                    direction: Direction::Head,
                });
            }
            METRICS
                .finalized_block
                .with_label_values(&[typ, network])
                .set(finalized as f64);
            METRICS
                .backfill_block
                .with_label_values(&[typ, network])
                .set(backfill as f64);

            if finalized < ceiling {
                let from = finalized + 1;
                let to = (from + self.max_range() - 1).min(ceiling);
                METRICS
                    .lag
                    .with_label_values(&[typ, network, Direction::Head.as_str()])
                    .set((ceiling - finalized) as f64);
                return Ok(Position {
                    from,
                    to,
                    direction: Direction::Head,
                });
            }

            let floor = self.config.backfill.to_block.max(self.min_backfill_block());
            if self.config.backfill.enabled && backfill > floor as i64 {
                let to = (backfill - 1) as u64;
                let from = if to + 1 > self.max_range() {
                    to + 1 - self.max_range()
                } else {
                    0
                }
                .max(floor);
                METRICS
                    .lag
                    .with_label_values(&[typ, network, Direction::Backfill.as_str()])
                    .set((backfill - floor as i64) as f64);
                return Ok(Position {
                    from,
                    to,
                    direction: Direction::Backfill,
                });
            }

            let sleep = self.beacon.duration_to_next_epoch() + Duration::from_secs(5);
            tracing::info!(
                module = MODULE,
                cannon_type = typ,
                finalized_block = finalized,
                backfill_block = backfill,
                ceiling_block = ceiling,
                sleep_for = go_duration(sleep),
                "Caught up to CL-finalized ceiling, sleeping until next epoch"
            );
            tokio::time::sleep(sleep).await;
        }
    }

    pub(crate) async fn update_location(&self, position: Position) -> Result<()> {
        let Position { from, to, direction } = position;
        let location = match self
            .coordinator
            .get_cannon_location(self.cannon_type, &self.network_id)
            .await
            .context("failed to get cannon location")?
        {
            Some(location) => location,
            None => new_location(self.cannon_type, &self.network_id, to, from as i64)
                .context("failed to create fresh location")?,
        };
        let mut marker = marker(&location)?;
        match direction {
            Direction::Head => {
                marker.finalized_block = to;
                if marker.backfill_block <= 0 {
                    marker.backfill_block = from as i64;
                }
            }
            Direction::Backfill => marker.backfill_block = from as i64,
        }
        let location = new_location(
            self.cannon_type,
            &self.network_id,
            marker.finalized_block,
            marker.backfill_block,
        )?;
        self.coordinator
            .upsert_cannon_location(location)
            .await
            .context("failed to update cannon location")?;
        let labels = [self.type_name(), self.network_name.as_str()];
        METRICS
            .finalized_block
            .with_label_values(&labels)
            .set(marker.finalized_block as f64);
        METRICS
            .backfill_block
            .with_label_values(&labels)
            .set(marker.backfill_block as f64);
        Ok(())
    }
}

fn go_duration(d: Duration) -> String {
    fn decimal(value: u128, unit: u128) -> String {
        let frac = value % unit;
        if frac == 0 {
            return (value / unit).to_string();
        }
        let width = unit.ilog10() as usize;
        let digits = format!("{frac:0width$}");
        format!("{}.{}", value / unit, digits.trim_end_matches('0'))
    }
    match d.as_nanos() {
        0 => "0s".to_string(),
        n if n < 1_000 => format!("{n}ns"),
        n if n < 1_000_000 => format!("{}µs", decimal(n, 1_000)),
        n if n < 1_000_000_000 => format!("{}ms", decimal(n, 1_000_000)),
        n => {
            let secs = n / 1_000_000_000;
            let seconds = decimal(n % 60_000_000_000, 1_000_000_000);
            match (secs / 3600, secs % 3600 / 60) {
                (0, 0) => format!("{seconds}s"),
                (0, m) => format!("{m}m{seconds}s"),
                (h, m) => format!("{h}h{m}m{seconds}s"),
            }
        }
    }
}

macro_rules! block_locations {
    ($($ct:ident => $msg:ident),* $(,)?) => {
        fn marker(location: &CannonLocation) -> Result<BackfillingBlockMarker> {
            let typ = CannonType::try_from(location.r#type)?;
            let marker = match typ {
                $(CannonType::$ct => match &location.data {
                    Some(Data::$ct(d)) => d.backfilling_block_marker,
                    _ => None,
                },)*
                other => bail!("unknown cannon type {}", other.as_str_name()),
            };
            Ok(marker.unwrap_or(BackfillingBlockMarker {
                finalized_block: 0,
                backfill_block: -1,
            }))
        }

        fn new_location(typ: CannonType, network_id: &str, finalized: u64, backfill: i64) -> Result<CannonLocation> {
            let marker = Some(BackfillingBlockMarker {
                finalized_block: finalized,
                backfill_block: backfill,
            });
            let data = match typ {
                $(CannonType::$ct => Data::$ct(x::$msg {
                    backfilling_block_marker: marker,
                }),)*
                other => bail!("unknown cannon type {}", other.as_str_name()),
            };
            Ok(CannonLocation {
                network_id: network_id.to_string(),
                r#type: typ as i32,
                data: Some(data),
            })
        }
    };
}

block_locations! {
    ExecutionCanonicalBlock => CannonLocationExecutionCanonicalBlock,
    ExecutionCanonicalTransaction => CannonLocationExecutionCanonicalTransaction,
    ExecutionCanonicalLogs => CannonLocationExecutionCanonicalLogs,
    ExecutionCanonicalTraces => CannonLocationExecutionCanonicalTraces,
    ExecutionCanonicalNativeTransfers => CannonLocationExecutionCanonicalNativeTransfers,
    ExecutionCanonicalErc20Transfers => CannonLocationExecutionCanonicalErc20Transfers,
    ExecutionCanonicalErc721Transfers => CannonLocationExecutionCanonicalErc721Transfers,
    ExecutionCanonicalContracts => CannonLocationExecutionCanonicalContracts,
    ExecutionCanonicalBalanceDiffs => CannonLocationExecutionCanonicalBalanceDiffs,
    ExecutionCanonicalStorageDiffs => CannonLocationExecutionCanonicalStorageDiffs,
    ExecutionCanonicalNonceDiffs => CannonLocationExecutionCanonicalNonceDiffs,
    ExecutionCanonicalBalanceReads => CannonLocationExecutionCanonicalBalanceReads,
    ExecutionCanonicalStorageReads => CannonLocationExecutionCanonicalStorageReads,
    ExecutionCanonicalNonceReads => CannonLocationExecutionCanonicalNonceReads,
    ExecutionCanonicalFourByteCounts => CannonLocationExecutionCanonicalFourByteCounts,
    ExecutionCanonicalAddressAppearances => CannonLocationExecutionCanonicalAddressAppearances,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn location_round_trips_block_marker() {
        let loc = new_location(CannonType::ExecutionCanonicalNonceReads, "1", 20, 7).unwrap();
        let m = marker(&loc).unwrap();
        assert_eq!((m.finalized_block, m.backfill_block), (20, 7));
        let empty = CannonLocation {
            network_id: "1".into(),
            r#type: CannonType::ExecutionCanonicalLogs as i32,
            data: None,
        };
        assert_eq!(marker(&empty).unwrap().backfill_block, -1);
        assert!(new_location(CannonType::BeaconApiEthV2BeaconBlock, "1", 0, 0).is_err());
    }

    #[test]
    fn formats_durations_like_go() {
        assert_eq!(go_duration(Duration::from_millis(351_187)), "5m51.187s");
        assert_eq!(go_duration(Duration::from_secs(3605)), "1h0m5s");
        assert_eq!(go_duration(Duration::from_millis(1500)), "1.5s");
        assert_eq!(go_duration(Duration::from_micros(250)), "250µs");
    }
}
