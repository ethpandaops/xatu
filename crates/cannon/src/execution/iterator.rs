use std::{
    sync::{
        Arc, LazyLock,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, SystemTime},
};

use anyhow::{Context, Result, anyhow, bail};
use eth2::types::BlockId;
use prometheus::GaugeVec;
use tokio::sync::OnceCell;
use types::{ExecPayload, Hash256, SignedBeaconBlock, Slot};
use xatu_common::metrics;
use xatu_proto::xatu::{
    self as x, BackfillingBlockMarker, CannonLocation, CannonType, cannon_location::Data,
};

use crate::{
    beacon::{BeaconNode, E},
    config::BlockIteratorConfig,
    coordinator::Coordinator,
    gloas,
    iterator::Direction,
};
use xatu_common::duration;
use xatu_ethereum::beacon::error;

struct BlockMetrics {
    backfill_block: GaugeVec,
    finalized_block: GaugeVec,
    ceiling_block: GaugeVec,
    lag: GaugeVec,
    backfill_parked: GaugeVec,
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
    backfill_parked: metrics::gauge_vec(
        "xatu_cannon_block_iterator_backfill_parked",
        "1 when the backfill stopped above its floor because the node ran out of history",
        &["cannon_type", "network"],
    ),
});

const MODULE: &str = "cannon/iterator/backfilling_block_iterator";
const MAX_PAYLOAD_PARENT_HOPS: usize = 64;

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

    async fn fetch(&self, root: Hash256) -> Result<u64> {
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
            .map_err(error)?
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
        let (target, _) = gloas::bid_hashes(block)
            .map_err(|e| anyhow!("{e:?}"))
            .context("failed to read execution payload bid from finalized beacon block")?;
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
                gloas::bid_hashes(&ancestor)
                    .map(|(_, hash)| hash)
                    .map_err(|e| anyhow!("{e:?}"))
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

pub(crate) struct BackfillingBlock {
    cannon_type: CannonType,
    chain_key: String,
    adopted: OnceCell<()>,
    network_name: String,
    coordinator: Coordinator,
    beacon: Arc<BeaconNode>,
    ceiling: Arc<Ceiling>,
    config: BlockIteratorConfig,
    /// Whether this run has already tried the backfill below where the node ran out.
    retried_backfill: AtomicBool,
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
            retried_backfill: AtomicBool::new(false),
            cannon_type,
            chain_key: beacon.network().chain.key().to_string(),
            adopted: OnceCell::new(),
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

    async fn adopt_shared_location(&self, ceiling: u64) -> Result<()> {
        self.adopted
            .get_or_try_init(|| {
                self.coordinator.adopt_shared_location(
                    self.cannon_type,
                    &self.beacon.network().chain,
                    |location, written| {
                        let block = marker(location)?.finalized_block;
                        // Block numbers only bound slots when both start at genesis, which they do
                        // not on a chain whose execution layer is older than its beacon chain.
                        let numbered_from_genesis = ceiling <= self.beacon.slot_at(SystemTime::now())?;
                        Ok(!numbered_from_genesis || block <= self.beacon.slot_at(written)?)
                    },
                )
            })
            .await
            .context("failed to carry over the location stored under the chain ID")?;
        Ok(())
    }

    pub(crate) async fn next(&self) -> Result<Position> {
        let typ = self.type_name();
        let network = self.network_name.as_str();
        loop {
            let checkpoint = self.beacon.finalized().context("failed to fetch finality")?;
            let ceiling = self.ceiling.fetch(checkpoint.root).await?;
            METRICS
                .ceiling_block
                .with_label_values(&[network])
                .set(ceiling as f64);
            self.adopt_shared_location(ceiling).await?;

            let Some(cursor) = self.stored_cursor().await? else {
                let floor = first_traceable_block(self.cannon_type);
                if ceiling < floor {
                    self.update_location(Position {
                        from: floor - 1,
                        to: floor - 1,
                        direction: Direction::Head,
                    })
                    .await?;
                    continue;
                }
                return Ok(Position {
                    from: ceiling,
                    to: ceiling,
                    direction: Direction::Head,
                });
            };
            let finalized = cursor.finalized;
            METRICS
                .finalized_block
                .with_label_values(&[typ, network])
                .set(finalized as f64);
            METRICS
                .backfill_block
                .with_label_values(&[typ, network])
                .set(cursor.backfill_block() as f64);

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

            let floor = self
                .config
                .backfill
                .to_block
                .max(first_traceable_block(self.cannon_type));
            if self.config.backfill.enabled
                && let Some(backfill) = cursor.backfilled_to
                && backfill > floor
                && !self.backfill_stopped(&cursor, floor).await?
            {
                let to = backfill - 1;
                let from = if to + 1 > self.max_range() {
                    to + 1 - self.max_range()
                } else {
                    0
                }
                .max(floor);
                METRICS
                    .lag
                    .with_label_values(&[typ, network, Direction::Backfill.as_str()])
                    .set((backfill - floor) as f64);
                return Ok(Position {
                    from,
                    to,
                    direction: Direction::Backfill,
                });
            }

            // Nothing left to do in either direction: the lag gauge would otherwise hold
            // whatever it last reported for as long as the deriver runs. The backfill is parked
            // rather than finished when the flag says the node ran out above the floor.
            self.park_backfill_lag(
                self.config.backfill.enabled
                    && cursor.backfill_complete
                    && cursor.backfilled_to.is_some_and(|backfill| backfill > floor),
            );
            let sleep = self.beacon.duration_to_next_epoch() + Duration::from_secs(5);
            tracing::info!(
                module = MODULE,
                cannon_type = typ,
                finalized_block = finalized,
                backfill_block = cursor.backfill_block(),
                ceiling_block = ceiling,
                sleep_for = duration::format(sleep),
                "Caught up to CL-finalized ceiling, sleeping until next epoch"
            );
            self.beacon.wait_for_finality_change(checkpoint, sleep).await;
        }
    }

    /// Whether the backfill is parked below its lowest reachable block.
    ///
    /// It is tried once more each time the deriver starts, because a node that was re-synced with
    /// deeper history is indistinguishable from one that was not until a range is asked for. That
    /// costs one range per restart when the history is still missing, and is what keeps an
    /// operator from having to edit the coordinator by hand after re-syncing.
    async fn backfill_stopped(&self, cursor: &Cursor, floor: u64) -> Result<bool> {
        if !cursor.backfill_complete {
            return Ok(false);
        }
        if self.retried_backfill.swap(true, Ordering::SeqCst) {
            self.park_backfill_lag(true);
            return Ok(true);
        }
        tracing::info!(
            module = MODULE,
            cannon_type = self.type_name(),
            backfill_block = cursor.backfill_block(),
            floor,
            "Trying the backfill again below where the node ran out"
        );
        self.set_backfill_complete(*cursor, false).await?;
        Ok(false)
    }

    /// Records that the node has nothing below the range that just failed, so the backfill stops
    /// there instead of asking for every block beneath it in turn.
    pub(crate) async fn stop_backfill(&self, position: Position, error: &str) -> Result<()> {
        let Some(cursor) = self.stored_cursor().await? else {
            tracing::warn!(
                module = MODULE,
                cannon_type = self.type_name(),
                from = position.from,
                to = position.to,
                error,
                "The node has no data below this range, but the backfill has no stored position to \
                 stop at"
            );
            self.retried_backfill.store(true, Ordering::SeqCst);
            return self.update_location(position).await;
        };
        tracing::warn!(
            module = MODULE,
            cannon_type = self.type_name(),
            from = position.from,
            to = position.to,
            backfill_block = cursor.backfill_block(),
            error,
            "The node has no data below this range, stopping the backfill here"
        );
        // This run has had its try; the next one gets another, in case the node gains history.
        self.retried_backfill.store(true, Ordering::SeqCst);
        self.set_backfill_complete(cursor, true).await?;
        // A coordinator that predates the flag stores the rest of the marker and drops it, so the
        // write can report success and leave the backfill running. Moving the position below the
        // range instead would be the walk down to genesis this exists to prevent, one range per
        // attempt, so the range is failed and retried until the flag sticks: a deriver stuck on
        // one range says so, and loses nothing.
        if !self.stored_cursor().await?.is_some_and(|c| c.backfill_complete) {
            bail!(
                "the coordinator did not store backfill_complete for {}, so the backfill cannot \
                 stop at block {}",
                self.type_name(),
                cursor.backfill_block()
            );
        }
        self.park_backfill_lag(true);
        Ok(())
    }

    /// Zeroes the backfill lag of a backfill with nothing left to do, so an alert on the lag does
    /// not fire for one that reached its floor or has all the history its node keeps. The two
    /// look the same in the lag, so `backfill_parked` says which it is: a deriver parked above
    /// its floor has a hole below it.
    fn park_backfill_lag(&self, parked: bool) {
        let labels = [self.type_name(), self.network_name.as_str()];
        METRICS
            .lag
            .with_label_values(&[labels[0], labels[1], Direction::Backfill.as_str()])
            .set(0.0);
        METRICS
            .backfill_parked
            .with_label_values(&labels)
            .set(f64::from(u8::from(parked)));
    }

    async fn set_backfill_complete(&self, cursor: Cursor, complete: bool) -> Result<()> {
        let location = new_location(
            self.cannon_type,
            &self.chain_key,
            cursor.finalized,
            cursor.backfill_block(),
            complete,
        )?;
        self.coordinator
            .upsert_cannon_location(location)
            .await
            .context("failed to update cannon location")
    }

    pub(crate) async fn update_location(&self, position: Position) -> Result<()> {
        let Position { from, to, direction } = position;
        let cursor = match (self.stored_cursor().await?, direction) {
            (None, _) => Cursor {
                finalized: to,
                backfilled_to: Some(from),
                backfill_complete: false,
            },
            (Some(stored), Direction::Head) => Cursor {
                finalized: to,
                backfilled_to: stored.backfilled_to.or(Some(from)),
                ..stored
            },
            (Some(stored), Direction::Backfill) => Cursor {
                backfilled_to: Some(from),
                ..stored
            },
        };
        let location = new_location(
            self.cannon_type,
            &self.chain_key,
            cursor.finalized,
            cursor.backfill_block(),
            cursor.backfill_complete,
        )?;
        self.coordinator
            .upsert_cannon_location(location)
            .await
            .context("failed to update cannon location")?;
        let labels = [self.type_name(), self.network_name.as_str()];
        METRICS
            .finalized_block
            .with_label_values(&labels)
            .set(cursor.finalized as f64);
        METRICS
            .backfill_block
            .with_label_values(&labels)
            .set(cursor.backfill_block() as f64);
        Ok(())
    }

    async fn stored_cursor(&self) -> Result<Option<Cursor>> {
        let location = self
            .coordinator
            .get_cannon_location(self.cannon_type, &self.chain_key)
            .await
            .context("failed to get cannon location")?;
        location.as_ref().map_or(Ok(None), Cursor::read)
    }
}

#[derive(Clone, Copy)]
struct Cursor {
    finalized: u64,
    backfilled_to: Option<u64>,
    backfill_complete: bool,
}

impl Cursor {
    fn read(location: &CannonLocation) -> Result<Option<Self>> {
        let marker = marker(location)?;
        if marker.finalized_block == 0 && marker.backfill_block < 0 {
            return Ok(None);
        }
        Ok(Some(Self {
            finalized: marker.finalized_block,
            backfilled_to: u64::try_from(marker.backfill_block).ok(),
            backfill_complete: marker.backfill_complete,
        }))
    }

    fn backfill_block(self) -> i64 {
        self.backfilled_to.map_or(-1, |block| block as i64)
    }
}

fn marker(location: &CannonLocation) -> Result<BackfillingBlockMarker> {
    use CannonType as T;
    let typ = T::try_from(location.r#type)?;
    let marker = match (typ, &location.data) {
        (T::ExecutionCanonicalBlock, Some(Data::ExecutionCanonicalBlock(d))) => d.backfilling_block_marker,
        (T::ExecutionCanonicalTransaction, Some(Data::ExecutionCanonicalTransaction(d))) => {
            d.backfilling_block_marker
        }
        (T::ExecutionCanonicalLogs, Some(Data::ExecutionCanonicalLogs(d))) => d.backfilling_block_marker,
        (T::ExecutionCanonicalTraces, Some(Data::ExecutionCanonicalTraces(d))) => d.backfilling_block_marker,
        (T::ExecutionCanonicalNativeTransfers, Some(Data::ExecutionCanonicalNativeTransfers(d))) => {
            d.backfilling_block_marker
        }
        (T::ExecutionCanonicalErc20Transfers, Some(Data::ExecutionCanonicalErc20Transfers(d))) => {
            d.backfilling_block_marker
        }
        (T::ExecutionCanonicalErc721Transfers, Some(Data::ExecutionCanonicalErc721Transfers(d))) => {
            d.backfilling_block_marker
        }
        (T::ExecutionCanonicalContracts, Some(Data::ExecutionCanonicalContracts(d))) => {
            d.backfilling_block_marker
        }
        (T::ExecutionCanonicalBalanceDiffs, Some(Data::ExecutionCanonicalBalanceDiffs(d))) => {
            d.backfilling_block_marker
        }
        (T::ExecutionCanonicalStorageDiffs, Some(Data::ExecutionCanonicalStorageDiffs(d))) => {
            d.backfilling_block_marker
        }
        (T::ExecutionCanonicalNonceDiffs, Some(Data::ExecutionCanonicalNonceDiffs(d))) => {
            d.backfilling_block_marker
        }
        (T::ExecutionCanonicalBalanceReads, Some(Data::ExecutionCanonicalBalanceReads(d))) => {
            d.backfilling_block_marker
        }
        (T::ExecutionCanonicalStorageReads, Some(Data::ExecutionCanonicalStorageReads(d))) => {
            d.backfilling_block_marker
        }
        (T::ExecutionCanonicalNonceReads, Some(Data::ExecutionCanonicalNonceReads(d))) => {
            d.backfilling_block_marker
        }
        (T::ExecutionCanonicalFourByteCounts, Some(Data::ExecutionCanonicalFourByteCounts(d))) => {
            d.backfilling_block_marker
        }
        (T::ExecutionCanonicalAddressAppearances, Some(Data::ExecutionCanonicalAddressAppearances(d))) => {
            d.backfilling_block_marker
        }
        (T::ExecutionCanonicalReceipts, Some(Data::ExecutionCanonicalReceipts(d))) => {
            d.backfilling_block_marker
        }
        (T::ExecutionCanonicalWithdrawals, Some(Data::ExecutionCanonicalWithdrawals(d))) => {
            d.backfilling_block_marker
        }
        (T::ExecutionCanonicalCodeDiffs, Some(Data::ExecutionCanonicalCodeDiffs(d))) => {
            d.backfilling_block_marker
        }
        (T::ExecutionCanonicalTransactionGas, Some(Data::ExecutionCanonicalTransactionGas(d))) => {
            d.backfilling_block_marker
        }
        (T::ExecutionCanonicalBalAccounts, Some(Data::ExecutionCanonicalBalAccounts(d))) => {
            d.backfilling_block_marker
        }
        (T::ExecutionCanonicalBalStorageChanges, Some(Data::ExecutionCanonicalBalStorageChanges(d))) => {
            d.backfilling_block_marker
        }
        (T::ExecutionCanonicalBalStorageReads, Some(Data::ExecutionCanonicalBalStorageReads(d))) => {
            d.backfilling_block_marker
        }
        (T::ExecutionCanonicalBalBalanceChanges, Some(Data::ExecutionCanonicalBalBalanceChanges(d))) => {
            d.backfilling_block_marker
        }
        (T::ExecutionCanonicalBalNonceChanges, Some(Data::ExecutionCanonicalBalNonceChanges(d))) => {
            d.backfilling_block_marker
        }
        (T::ExecutionCanonicalBalCodeChanges, Some(Data::ExecutionCanonicalBalCodeChanges(d))) => {
            d.backfilling_block_marker
        }
        (
            T::ExecutionCanonicalBlock
            | T::ExecutionCanonicalTransaction
            | T::ExecutionCanonicalLogs
            | T::ExecutionCanonicalTraces
            | T::ExecutionCanonicalNativeTransfers
            | T::ExecutionCanonicalErc20Transfers
            | T::ExecutionCanonicalErc721Transfers
            | T::ExecutionCanonicalContracts
            | T::ExecutionCanonicalBalanceDiffs
            | T::ExecutionCanonicalStorageDiffs
            | T::ExecutionCanonicalNonceDiffs
            | T::ExecutionCanonicalBalanceReads
            | T::ExecutionCanonicalStorageReads
            | T::ExecutionCanonicalNonceReads
            | T::ExecutionCanonicalFourByteCounts
            | T::ExecutionCanonicalAddressAppearances
            | T::ExecutionCanonicalBalAccounts
            | T::ExecutionCanonicalBalStorageChanges
            | T::ExecutionCanonicalBalStorageReads
            | T::ExecutionCanonicalBalBalanceChanges
            | T::ExecutionCanonicalBalNonceChanges
            | T::ExecutionCanonicalBalCodeChanges
            | T::ExecutionCanonicalCodeDiffs
            | T::ExecutionCanonicalReceipts
            | T::ExecutionCanonicalWithdrawals
            | T::ExecutionCanonicalTransactionGas,
            _,
        ) => None,
        (other, _) => bail!("unknown cannon type {}", other.as_str_name()),
    };
    Ok(marker.unwrap_or(BackfillingBlockMarker {
        finalized_block: 0,
        backfill_block: -1,
        backfill_complete: false,
    }))
}

// Genesis has no parent state, so neither `debug_traceBlockByNumber` nor `trace_` can replay it:
// every dataset read from a trace starts at block 1. Genesis has no transactions, so none of them
// has a row there to lose.
fn first_traceable_block(cannon_type: CannonType) -> u64 {
    use CannonType as T;
    match cannon_type {
        T::ExecutionCanonicalBalanceReads
        | T::ExecutionCanonicalStorageReads
        | T::ExecutionCanonicalNonceReads
        | T::ExecutionCanonicalFourByteCounts
        | T::ExecutionCanonicalTransactionGas
        | T::ExecutionCanonicalTraces
        | T::ExecutionCanonicalNativeTransfers
        | T::ExecutionCanonicalAddressAppearances
        | T::ExecutionCanonicalContracts
        | T::ExecutionCanonicalBalanceDiffs
        | T::ExecutionCanonicalStorageDiffs
        | T::ExecutionCanonicalNonceDiffs
        | T::ExecutionCanonicalCodeDiffs => 1,
        _ => 0,
    }
}

pub(crate) fn new_location(
    typ: CannonType,
    network_id: &str,
    finalized: u64,
    backfill: i64,
    backfill_complete: bool,
) -> Result<CannonLocation> {
    use CannonType as T;
    let backfilling_block_marker = Some(BackfillingBlockMarker {
        finalized_block: finalized,
        backfill_block: backfill,
        backfill_complete,
    });
    let data = match typ {
        T::ExecutionCanonicalBlock => {
            Data::ExecutionCanonicalBlock(x::CannonLocationExecutionCanonicalBlock {
                backfilling_block_marker,
            })
        }
        T::ExecutionCanonicalTransaction => {
            Data::ExecutionCanonicalTransaction(x::CannonLocationExecutionCanonicalTransaction {
                backfilling_block_marker,
            })
        }
        T::ExecutionCanonicalLogs => Data::ExecutionCanonicalLogs(x::CannonLocationExecutionCanonicalLogs {
            backfilling_block_marker,
        }),
        T::ExecutionCanonicalTraces => {
            Data::ExecutionCanonicalTraces(x::CannonLocationExecutionCanonicalTraces {
                backfilling_block_marker,
            })
        }
        T::ExecutionCanonicalNativeTransfers => {
            Data::ExecutionCanonicalNativeTransfers(x::CannonLocationExecutionCanonicalNativeTransfers {
                backfilling_block_marker,
            })
        }
        T::ExecutionCanonicalErc20Transfers => {
            Data::ExecutionCanonicalErc20Transfers(x::CannonLocationExecutionCanonicalErc20Transfers {
                backfilling_block_marker,
            })
        }
        T::ExecutionCanonicalErc721Transfers => {
            Data::ExecutionCanonicalErc721Transfers(x::CannonLocationExecutionCanonicalErc721Transfers {
                backfilling_block_marker,
            })
        }
        T::ExecutionCanonicalContracts => {
            Data::ExecutionCanonicalContracts(x::CannonLocationExecutionCanonicalContracts {
                backfilling_block_marker,
            })
        }
        T::ExecutionCanonicalBalanceDiffs => {
            Data::ExecutionCanonicalBalanceDiffs(x::CannonLocationExecutionCanonicalBalanceDiffs {
                backfilling_block_marker,
            })
        }
        T::ExecutionCanonicalStorageDiffs => {
            Data::ExecutionCanonicalStorageDiffs(x::CannonLocationExecutionCanonicalStorageDiffs {
                backfilling_block_marker,
            })
        }
        T::ExecutionCanonicalNonceDiffs => {
            Data::ExecutionCanonicalNonceDiffs(x::CannonLocationExecutionCanonicalNonceDiffs {
                backfilling_block_marker,
            })
        }
        T::ExecutionCanonicalBalanceReads => {
            Data::ExecutionCanonicalBalanceReads(x::CannonLocationExecutionCanonicalBalanceReads {
                backfilling_block_marker,
            })
        }
        T::ExecutionCanonicalStorageReads => {
            Data::ExecutionCanonicalStorageReads(x::CannonLocationExecutionCanonicalStorageReads {
                backfilling_block_marker,
            })
        }
        T::ExecutionCanonicalNonceReads => {
            Data::ExecutionCanonicalNonceReads(x::CannonLocationExecutionCanonicalNonceReads {
                backfilling_block_marker,
            })
        }
        T::ExecutionCanonicalFourByteCounts => {
            Data::ExecutionCanonicalFourByteCounts(x::CannonLocationExecutionCanonicalFourByteCounts {
                backfilling_block_marker,
            })
        }
        T::ExecutionCanonicalAddressAppearances => Data::ExecutionCanonicalAddressAppearances(
            x::CannonLocationExecutionCanonicalAddressAppearances {
                backfilling_block_marker,
            },
        ),
        T::ExecutionCanonicalReceipts => {
            Data::ExecutionCanonicalReceipts(x::CannonLocationExecutionCanonicalReceipts {
                backfilling_block_marker,
            })
        }
        T::ExecutionCanonicalWithdrawals => {
            Data::ExecutionCanonicalWithdrawals(x::CannonLocationExecutionCanonicalWithdrawals {
                backfilling_block_marker,
            })
        }
        T::ExecutionCanonicalCodeDiffs => {
            Data::ExecutionCanonicalCodeDiffs(x::CannonLocationExecutionCanonicalCodeDiffs {
                backfilling_block_marker,
            })
        }
        T::ExecutionCanonicalTransactionGas => {
            Data::ExecutionCanonicalTransactionGas(x::CannonLocationExecutionCanonicalTransactionGas {
                backfilling_block_marker,
            })
        }
        T::ExecutionCanonicalBalAccounts => {
            Data::ExecutionCanonicalBalAccounts(x::CannonLocationExecutionCanonicalBalAccounts {
                backfilling_block_marker,
            })
        }
        T::ExecutionCanonicalBalStorageChanges => {
            Data::ExecutionCanonicalBalStorageChanges(x::CannonLocationExecutionCanonicalBalStorageChanges {
                backfilling_block_marker,
            })
        }
        T::ExecutionCanonicalBalStorageReads => {
            Data::ExecutionCanonicalBalStorageReads(x::CannonLocationExecutionCanonicalBalStorageReads {
                backfilling_block_marker,
            })
        }
        T::ExecutionCanonicalBalBalanceChanges => {
            Data::ExecutionCanonicalBalBalanceChanges(x::CannonLocationExecutionCanonicalBalBalanceChanges {
                backfilling_block_marker,
            })
        }
        T::ExecutionCanonicalBalNonceChanges => {
            Data::ExecutionCanonicalBalNonceChanges(x::CannonLocationExecutionCanonicalBalNonceChanges {
                backfilling_block_marker,
            })
        }
        T::ExecutionCanonicalBalCodeChanges => {
            Data::ExecutionCanonicalBalCodeChanges(x::CannonLocationExecutionCanonicalBalCodeChanges {
                backfilling_block_marker,
            })
        }
        other => bail!("unknown cannon type {}", other.as_str_name()),
    };
    Ok(CannonLocation {
        network_id: network_id.to_string(),
        r#type: typ as i32,
        data: Some(data),
    })
}

#[cfg(test)]
pub(crate) mod tests {
    use std::sync::{
        Mutex,
        atomic::{AtomicU64, Ordering},
    };

    use axum::{Json, Router, routing::get};
    use bls::Signature;
    use serde_json::json;
    use ssz::Encode;
    use tonic::{
        Request, Response, Status,
        codec::CompressionEncoding,
        transport::{Server, server::TcpIncoming},
    };
    use types::{BeaconBlock, ChainSpec, ForkName};
    use xatu_proto::xatu::coordinator_server::{self, CoordinatorServer};

    use super::*;
    use crate::config::{BeaconConfig, BlockArchiveConfig, BlockIteratorBackfillConfig, CoordinatorConfig};

    #[derive(Clone)]
    pub(crate) struct Store {
        /// Every stored location and when it was written, the last written one at the end.
        rows: Arc<Mutex<Vec<(CannonLocation, SystemTime)>>>,
        /// A coordinator that predates `backfill_complete`: it stores the marker and drops the
        /// flag, reporting success either way.
        drops_backfill_complete: bool,
        /// A coordinator that predates `update_time`.
        drops_update_time: bool,
    }

    impl Store {
        pub(crate) fn new(location: Option<CannonLocation>) -> Self {
            Self::written_at(location, SystemTime::now())
        }

        pub(crate) fn written_at(location: Option<CannonLocation>, written: SystemTime) -> Self {
            Self {
                rows: Arc::new(Mutex::new(location.map(|l| (l, written)).into_iter().collect())),
                drops_backfill_complete: false,
                drops_update_time: false,
            }
        }

        pub(crate) fn older(location: Option<CannonLocation>) -> Self {
            Self {
                drops_backfill_complete: true,
                ..Self::new(location)
            }
        }

        pub(crate) fn without_update_time(self) -> Self {
            Self {
                drops_update_time: true,
                ..self
            }
        }

        pub(crate) fn put(&self, location: CannonLocation, written: SystemTime) {
            let mut rows = self.rows.lock().unwrap();
            rows.retain(|(l, _)| (&l.network_id, l.r#type) != (&location.network_id, location.r#type));
            rows.push((location, written));
        }

        pub(crate) fn get(&self, network_id: &str) -> Option<CannonLocation> {
            let rows = self.rows.lock().unwrap();
            rows.iter()
                .find(|(l, _)| l.network_id == network_id)
                .map(|(l, _)| l.clone())
        }

        pub(crate) fn marker(&self) -> (u64, i64) {
            let m = marker(&self.location().unwrap()).unwrap();
            (m.finalized_block, m.backfill_block)
        }

        pub(crate) fn location(&self) -> Option<CannonLocation> {
            self.rows.lock().unwrap().last().map(|(l, _)| l.clone())
        }

        pub(crate) fn backfill_complete(&self) -> bool {
            marker(&self.location().unwrap()).unwrap().backfill_complete
        }
    }

    macro_rules! coordinator {
        ($($rpc:ident($req:ident) -> $res:ident),* $(,)?) => {
            #[tonic::async_trait]
            impl coordinator_server::Coordinator for Store {
                $(async fn $rpc(&self, _: Request<x::$req>) -> std::result::Result<Response<x::$res>, Status> {
                    Err(Status::unimplemented(stringify!($rpc)))
                })*

                async fn get_cannon_location(
                    &self,
                    request: Request<x::GetCannonLocationRequest>,
                ) -> std::result::Result<Response<x::GetCannonLocationResponse>, Status> {
                    let req = request.into_inner();
                    let rows = self.rows.lock().unwrap();
                    let row = rows
                        .iter()
                        .find(|(l, _)| (&l.network_id, l.r#type) == (&req.network_id, req.r#type));
                    Ok(Response::new(x::GetCannonLocationResponse {
                        location: row.map(|(l, _)| l.clone()),
                        update_time: row
                            .filter(|_| !self.drops_update_time)
                            .map(|(_, written)| (*written).into()),
                    }))
                }

                async fn upsert_cannon_location(
                    &self,
                    request: Request<x::UpsertCannonLocationRequest>,
                ) -> std::result::Result<Response<x::UpsertCannonLocationResponse>, Status> {
                    let mut location = request.into_inner().location;
                    if self.drops_backfill_complete
                        && let Some(stored) = location.as_mut()
                        && let Ok(m) = marker(stored)
                        && let Ok(typ) = CannonType::try_from(stored.r#type)
                        && let Ok(without) = new_location(
                            typ,
                            &stored.network_id,
                            m.finalized_block,
                            m.backfill_block,
                            false,
                        )
                    {
                        *stored = without;
                    }
                    if let Some(location) = location {
                        self.put(location, SystemTime::now());
                    }
                    Ok(Response::new(x::UpsertCannonLocationResponse {}))
                }
            }
        };
    }

    coordinator! {
        create_node_records(CreateNodeRecordsRequest) -> CreateNodeRecordsResponse,
        list_stalled_execution_node_records(ListStalledExecutionNodeRecordsRequest) -> ListStalledExecutionNodeRecordsResponse,
        create_execution_node_record_status(CreateExecutionNodeRecordStatusRequest) -> CreateExecutionNodeRecordStatusResponse,
        coordinate_execution_node_records(CoordinateExecutionNodeRecordsRequest) -> CoordinateExecutionNodeRecordsResponse,
        list_stalled_consensus_node_records(ListStalledConsensusNodeRecordsRequest) -> ListStalledConsensusNodeRecordsResponse,
        create_consensus_node_record_status(CreateConsensusNodeRecordStatusRequest) -> CreateConsensusNodeRecordStatusResponse,
        create_consensus_node_record_statuses(CreateConsensusNodeRecordStatusesRequest) -> CreateConsensusNodeRecordStatusesResponse,
        coordinate_consensus_node_records(CoordinateConsensusNodeRecordsRequest) -> CoordinateConsensusNodeRecordsResponse,
        get_discovery_node_record(GetDiscoveryNodeRecordRequest) -> GetDiscoveryNodeRecordResponse,
        get_discovery_execution_node_record(GetDiscoveryExecutionNodeRecordRequest) -> GetDiscoveryExecutionNodeRecordResponse,
        get_discovery_consensus_node_record(GetDiscoveryConsensusNodeRecordRequest) -> GetDiscoveryConsensusNodeRecordResponse,
        get_relay_monitor_location(GetRelayMonitorLocationRequest) -> GetRelayMonitorLocationResponse,
        upsert_relay_monitor_location(UpsertRelayMonitorLocationRequest) -> UpsertRelayMonitorLocationResponse,
    }

    // Two things that cost time in a test over these helpers. Build the coordinator with `.await`
    // and clone it for a second iterator: `futures::executor::block_on` inside a `#[tokio::test]`
    // deadlocks the runtime. And set a location with `update_location` rather than stepping
    // through `next()` when the step itself is not what is under test: `next()` parks on
    // `duration_to_next_epoch` once it has caught up to a ceiling it has already fetched, which
    // turns a test into a several-minute one that still passes.
    pub(crate) async fn coordinator(store: &Store) -> Coordinator {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap().to_string();
        let service = CoordinatorServer::new(store.clone())
            .accept_compressed(CompressionEncoding::Gzip)
            .send_compressed(CompressionEncoding::Gzip);
        tokio::spawn(
            Server::builder()
                .add_service(service)
                .serve_with_incoming(TcpIncoming::from(listener)),
        );
        Coordinator::new(&CoordinatorConfig {
            address,
            ..CoordinatorConfig::default()
        })
        .await
        .unwrap()
    }

    fn root(execution_block: u64) -> Hash256 {
        Hash256::left_padding_from(&execution_block.to_be_bytes())
    }

    fn finalized_block_ssz(execution_block: u64) -> Vec<u8> {
        let spec = ForkName::Bellatrix.make_genesis_spec(ChainSpec::mainnet());
        let mut block = BeaconBlock::<E>::empty(&spec);
        let BeaconBlock::Bellatrix(bellatrix) = &mut block else {
            panic!("expected a bellatrix block");
        };
        bellatrix.body.execution_payload.execution_payload.block_number = execution_block;
        SignedBeaconBlock::from_block(block, Signature::empty()).as_ssz_bytes()
    }

    pub(crate) async fn beacon(finalized_execution_block: Arc<AtomicU64>) -> Arc<BeaconNode> {
        beacon_at(Arc::clone(&finalized_execution_block), finalized_execution_block).await
    }

    pub(crate) async fn beacon_at(
        finalized_epoch: Arc<AtomicU64>,
        finalized_execution_block: Arc<AtomicU64>,
    ) -> Arc<BeaconNode> {
        beacon_since(0, Hash256::ZERO, finalized_epoch, finalized_execution_block).await
    }

    pub(crate) fn unix(t: SystemTime) -> u64 {
        t.duration_since(SystemTime::UNIX_EPOCH).unwrap().as_secs()
    }

    pub(crate) async fn beacon_since(
        genesis_time: u64,
        genesis_validators_root: Hash256,
        finalized_epoch: Arc<AtomicU64>,
        finalized_execution_block: Arc<AtomicU64>,
    ) -> Arc<BeaconNode> {
        let finalized = Arc::clone(&finalized_execution_block);
        let app =
            Router::new()
                .route(
                    "/eth/v1/config/spec",
                    get(|| async {
                        Json(json!({ "data": {
                            "SECONDS_PER_SLOT": "12",
                            "SLOTS_PER_EPOCH": "32",
                            "ALTAIR_FORK_EPOCH": "0",
                            "BELLATRIX_FORK_EPOCH": "0",
                            "DEPOSIT_CHAIN_ID": "7",
                        }}))
                    }),
                )
                .route(
                    "/eth/v1/beacon/genesis",
                    get(move || async move {
                        Json(json!({ "data": {
                            "genesis_time": genesis_time.to_string(),
                            "genesis_validators_root": format!("{genesis_validators_root:?}"),
                            "genesis_fork_version": "0x00000000",
                        }}))
                    }),
                )
                .route(
                    "/eth/v1/node/version",
                    get(|| async { Json(json!({ "data": { "version": "mock" } })) }),
                )
                .route(
                    "/eth/v1/beacon/states/head/finality_checkpoints",
                    get(move || async move {
                        let checkpoint = json!({
                            "epoch": finalized_epoch.load(Ordering::SeqCst).to_string(),
                            "root": format!("{:?}", root(finalized.load(Ordering::SeqCst))),
                        });
                        Json(json!({ "data": {
                            "previous_justified": checkpoint,
                            "current_justified": checkpoint,
                            "finalized": checkpoint,
                        }}))
                    }),
                )
                .route(
                    "/eth/v2/beacon/blocks/{block_id}",
                    get(move || async move {
                        finalized_block_ssz(finalized_execution_block.load(Ordering::SeqCst))
                    }),
                );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let beacon = BeaconNode::new(
            "mock",
            &BeaconConfig {
                address,
                ..BeaconConfig::default()
            },
            &BlockArchiveConfig::default(),
            "mocknet",
        )
        .unwrap();
        beacon.start().await.unwrap();
        beacon
    }

    #[tokio::test(start_paused = true)]
    async fn a_backfill_finished_at_block_zero_stays_finished_when_the_head_advances() {
        let typ = CannonType::ExecutionCanonicalBlock;
        let finalized_execution_block = Arc::new(AtomicU64::new(100));
        let beacon = beacon(Arc::clone(&finalized_execution_block)).await;
        let store = Store::new(Some(new_location(typ, "7", 100, 12, false).unwrap()));
        let iterator = BackfillingBlock::new(
            typ,
            coordinator(&store).await,
            Arc::clone(&beacon),
            Arc::new(Ceiling::new(beacon)),
            BlockIteratorConfig {
                max_range_size: 10,
                backfill: BlockIteratorBackfillConfig {
                    enabled: true,
                    to_block: 0,
                },
            },
        );

        for (from, to) in [(2, 11), (0, 1)] {
            let position = iterator.next().await.unwrap();
            assert_eq!(
                position,
                Position {
                    from,
                    to,
                    direction: Direction::Backfill
                }
            );
            iterator.update_location(position).await.unwrap();
        }
        assert_eq!(store.marker(), (100, 0));

        finalized_execution_block.store(110, Ordering::SeqCst);
        let head = iterator.next().await.unwrap();
        assert_eq!(
            head,
            Position {
                from: 101,
                to: 110,
                direction: Direction::Head
            }
        );
        iterator.update_location(head).await.unwrap();

        assert_eq!(store.marker(), (110, 0));
        let idle = tokio::time::timeout(Duration::from_secs(600), iterator.next()).await;
        assert!(idle.is_err(), "expected no more work, got {idle:?}");
    }

    #[tokio::test]
    async fn a_caught_up_iterator_moves_on_when_the_head_state_finalizes_a_new_epoch() {
        let typ = CannonType::ExecutionCanonicalLogs;
        let finalized_epoch = Arc::new(AtomicU64::new(1));
        let finalized_execution_block = Arc::new(AtomicU64::new(100));
        let beacon = beacon_at(
            Arc::clone(&finalized_epoch),
            Arc::clone(&finalized_execution_block),
        )
        .await;
        let store = Store::new(Some(new_location(typ, "7", 100, 0, false).unwrap()));
        let iterator = BackfillingBlock::new(
            typ,
            coordinator(&store).await,
            Arc::clone(&beacon),
            Arc::new(Ceiling::new(Arc::clone(&beacon))),
            BlockIteratorConfig {
                max_range_size: 50,
                backfill: BlockIteratorBackfillConfig::default(),
            },
        );
        let next_epoch = beacon.duration_to_next_epoch() + Duration::from_secs(5);
        let started = tokio::time::Instant::now();

        let finalize = async {
            tokio::time::sleep(Duration::from_millis(500)).await;
            finalized_execution_block.store(132, Ordering::SeqCst);
            finalized_epoch.store(2, Ordering::SeqCst);
        };
        let (next, ()) = tokio::join!(
            tokio::time::timeout(Duration::from_secs(10), iterator.next()),
            finalize
        );

        assert_eq!(
            next.unwrap().unwrap(),
            Position {
                from: 101,
                to: 132,
                direction: Direction::Head
            }
        );
        assert!(
            started.elapsed() + Duration::from_secs(1) < next_epoch,
            "moved on after {:?}, the epoch timer fires after {next_epoch:?}",
            started.elapsed()
        );
    }

    #[tokio::test(start_paused = true)]
    async fn a_genesis_start_collects_the_blocks_before_the_first_finality() {
        let typ = CannonType::ExecutionCanonicalBlock;
        let finalized_execution_block = Arc::new(AtomicU64::new(0));
        let beacon = beacon(Arc::clone(&finalized_execution_block)).await;
        let store = Store::new(None);
        let iterator = BackfillingBlock::new(
            typ,
            coordinator(&store).await,
            Arc::clone(&beacon),
            Arc::new(Ceiling::new(beacon)),
            BlockIteratorConfig {
                max_range_size: 50,
                backfill: BlockIteratorBackfillConfig {
                    enabled: true,
                    to_block: 0,
                },
            },
        );

        let genesis = iterator.next().await.unwrap();
        assert_eq!(
            genesis,
            Position {
                from: 0,
                to: 0,
                direction: Direction::Head
            }
        );
        iterator.update_location(genesis).await.unwrap();

        finalized_execution_block.store(61, Ordering::SeqCst);
        tokio::time::sleep(Duration::from_secs(400)).await;
        let head = iterator.next().await.unwrap();
        assert_eq!(
            head,
            Position {
                from: 1,
                to: 50,
                direction: Direction::Head
            }
        );
        iterator.update_location(head).await.unwrap();

        assert_eq!(store.marker(), (50, 0));
    }

    #[tokio::test(start_paused = true)]
    async fn a_genesis_start_of_a_state_read_dataset_waits_for_block_one() {
        let typ = CannonType::ExecutionCanonicalBalanceReads;
        let finalized_execution_block = Arc::new(AtomicU64::new(0));
        let beacon = beacon(Arc::clone(&finalized_execution_block)).await;
        let store = Store::new(None);
        let iterator = BackfillingBlock::new(
            typ,
            coordinator(&store).await,
            Arc::clone(&beacon),
            Arc::new(Ceiling::new(beacon)),
            BlockIteratorConfig {
                max_range_size: 50,
                backfill: BlockIteratorBackfillConfig::default(),
            },
        );

        let finalize = {
            let finalized_execution_block = Arc::clone(&finalized_execution_block);
            async move {
                tokio::time::sleep(Duration::from_secs(10)).await;
                finalized_execution_block.store(61, Ordering::SeqCst);
            }
        };
        let (first, ()) = tokio::join!(iterator.next(), finalize);

        assert_eq!(
            first.unwrap(),
            Position {
                from: 1,
                to: 50,
                direction: Direction::Head
            }
        );
        assert_eq!(store.marker(), (0, 0));
    }

    // A node that has nothing below a block answers the same way for every block below it, so the
    // backfill has to stop rather than ask for each in turn. The operator asking for more history
    // reopens it.
    #[tokio::test]
    async fn a_backfill_stops_where_the_node_runs_out_and_resumes_when_asked_for_more() {
        let typ = CannonType::ExecutionCanonicalBalAccounts;
        let finalized_execution_block = Arc::new(AtomicU64::new(100));
        let beacon = beacon(Arc::clone(&finalized_execution_block)).await;
        let store = Store::new(Some(new_location(typ, "7", 100, 60, false).unwrap()));
        let coordinator = coordinator(&store).await;
        let build = |to_block| {
            BackfillingBlock::new(
                typ,
                coordinator.clone(),
                Arc::clone(&beacon),
                Arc::new(Ceiling::new(Arc::clone(&beacon))),
                BlockIteratorConfig {
                    max_range_size: 10,
                    backfill: BlockIteratorBackfillConfig {
                        enabled: true,
                        to_block,
                    },
                },
            )
        };

        let iterator = build(0);
        let position = iterator.next().await.unwrap();
        assert_eq!(position.direction, Direction::Backfill);
        iterator.stop_backfill(position, "unavailable").await.unwrap();

        // The block it reached is kept, and it does not walk down from there.
        assert_eq!(store.marker(), (100, 60));
        assert!(store.backfill_complete());
        finalized_execution_block.store(110, Ordering::SeqCst);
        iterator
            .update_location(Position {
                from: 101,
                to: 110,
                direction: Direction::Head,
            })
            .await
            .unwrap();
        assert!(store.backfill_complete(), "a head step cleared the flag");

        // A deriver that starts again tries once more, in case the node has been re-synced with
        // the history it was missing, and stops again when it has not.
        let restarted = build(0);
        let position = restarted.next().await.unwrap();
        assert_eq!(position.direction, Direction::Backfill);
        assert_eq!(position.to, 59);
        assert!(!store.backfill_complete());
        restarted.stop_backfill(position, "unavailable").await.unwrap();

        // Still where it got to, and still stopped: one try per run, not one per pass.
        assert_eq!(store.marker(), (110, 60));
        assert!(store.backfill_complete());
    }

    // Every dataset cryo collects from `trace_` or `debug_trace*` asks for a block's parent state,
    // which genesis does not have, so a backfill to block 0 would retry genesis until it parked.
    #[test]
    fn no_dataset_read_from_a_trace_backfills_to_genesis() {
        let traced = [
            "traces",
            "native_transfers",
            "contracts",
            "balance_diffs",
            "storage_diffs",
            "nonce_diffs",
            "code_diffs",
            "gas_dimensions",
            "balance_reads",
            "storage_reads",
            "nonce_reads",
            "four_byte_counts",
            "address_appearances",
        ];
        for dataset in &crate::execution::datasets::ALL {
            let expected = u64::from(traced.contains(&dataset.cryo_name));
            assert_eq!(
                first_traceable_block(dataset.cannon_type),
                expected,
                "{}",
                dataset.cryo_name
            );
        }
    }

    // An operator who accepts the gap moves toBlock up to where the backfill parked, as the
    // example config advises, and the backfill is then finished rather than parked above it.
    #[tokio::test(start_paused = true)]
    async fn a_backfill_parked_at_its_floor_is_not_reported_parked() {
        let typ = CannonType::ExecutionCanonicalBalCodeChanges;
        let beacon = beacon(Arc::new(AtomicU64::new(100))).await;
        let network = beacon.network_name().to_string();
        let store = Store::new(Some(new_location(typ, "7", 100, 60, true).unwrap()));
        let iterator = BackfillingBlock::new(
            typ,
            coordinator(&store).await,
            Arc::clone(&beacon),
            Arc::new(Ceiling::new(beacon)),
            BlockIteratorConfig {
                max_range_size: 10,
                backfill: BlockIteratorBackfillConfig {
                    enabled: true,
                    to_block: 60,
                },
            },
        );

        let idle = tokio::time::timeout(Duration::from_secs(600), iterator.next()).await;

        assert!(idle.is_err(), "{idle:?}");
        let parked = METRICS
            .backfill_parked
            .with_label_values(&[typ.as_str_name(), network.as_str()])
            .get();
        assert_eq!(parked, 0.0);
    }

    // A coordinator that predates backfill_complete stores the rest of the marker and drops the
    // flag, so the write reports success and the backfill is not parked. Moving the position
    // below the range instead would walk down to genesis a range at a time, which is what parking
    // exists to prevent, so the range fails and is retried until the flag sticks.
    #[tokio::test]
    async fn a_backfill_that_cannot_be_parked_fails_rather_than_walking_down() {
        let typ = CannonType::ExecutionCanonicalBalAccounts;
        let beacon = beacon(Arc::new(AtomicU64::new(100))).await;
        let store = Store::older(None);
        let iterator = BackfillingBlock::new(
            typ,
            coordinator(&store).await,
            Arc::clone(&beacon),
            Arc::new(Ceiling::new(Arc::clone(&beacon))),
            BlockIteratorConfig {
                max_range_size: 10,
                backfill: BlockIteratorBackfillConfig {
                    enabled: true,
                    to_block: 0,
                },
            },
        );
        iterator
            .update_location(Position {
                from: 60,
                to: 100,
                direction: Direction::Head,
            })
            .await
            .unwrap();

        let err = iterator
            .stop_backfill(
                Position {
                    from: 50,
                    to: 59,
                    direction: Direction::Backfill,
                },
                "unavailable",
            )
            .await
            .unwrap_err()
            .to_string();

        assert!(err.contains("did not store backfill_complete"), "{err}");
        // The backfill is where it was, not one range further down.
        assert_eq!(store.marker(), (100, 60));
        assert!(!store.backfill_complete());
    }

    // Nothing to park, because nothing has been written yet. The range is recorded as covered
    // anyway, so the deriver moves below it rather than asking for it again.
    #[tokio::test]
    async fn a_backfill_with_no_stored_position_moves_below_the_unavailable_range() {
        let typ = CannonType::ExecutionCanonicalBalAccounts;
        let beacon = beacon(Arc::new(AtomicU64::new(100))).await;
        let store = Store::new(None);
        let iterator = BackfillingBlock::new(
            typ,
            coordinator(&store).await,
            Arc::clone(&beacon),
            Arc::new(Ceiling::new(Arc::clone(&beacon))),
            BlockIteratorConfig {
                max_range_size: 10,
                backfill: BlockIteratorBackfillConfig {
                    enabled: true,
                    to_block: 0,
                },
            },
        );

        iterator
            .stop_backfill(
                Position {
                    from: 40,
                    to: 49,
                    direction: Direction::Backfill,
                },
                "unavailable",
            )
            .await
            .unwrap();

        assert_eq!(store.marker(), (49, 40));
        assert!(!store.backfill_complete());
    }

    // This loops over `datasets::ALL` rather than naming cannon types, and that is the whole
    // point of it. `marker` and `new_location` enumerate every execution cannon type by hand and
    // end in a catch-all `bail!`, so adding a dataset and forgetting them compiles, passes every
    // other test, and fails only in production: the deriver collects a range, sends its events,
    // and then cannot write its cursor, so it re-derives the same range forever. ClickHouse
    // collapses the repeats, so there is no corruption to notice either -- just a deriver that
    // never advances. Anything that walks the datasets by hand here would miss the next one.
    #[test]
    fn every_dataset_round_trips_its_block_marker() {
        for dataset in &crate::execution::datasets::ALL {
            let name = dataset.cannon_type.as_str_name();
            let location = new_location(dataset.cannon_type, "1", 20, 7, true)
                .unwrap_or_else(|e| panic!("{name}: {e:#}"));
            let stored = marker(&location).unwrap_or_else(|e| panic!("{name}: {e:#}"));

            assert_eq!(
                (
                    stored.finalized_block,
                    stored.backfill_block,
                    stored.backfill_complete
                ),
                (20, 7, true),
                "{name}"
            );
            let empty = CannonLocation {
                network_id: "1".into(),
                r#type: dataset.cannon_type as i32,
                data: None,
            };
            assert_eq!(marker(&empty).unwrap().backfill_block, -1, "{name}");
        }
    }

    #[test]
    fn a_location_of_another_cannon_type_is_rejected() {
        assert!(new_location(CannonType::BeaconApiEthV2BeaconBlock, "1", 0, 0, false).is_err());
    }

    #[tokio::test]
    async fn a_block_position_is_carried_over_only_when_this_chain_could_have_reached_it() {
        const HOUR: Duration = Duration::from_secs(3600);
        let typ = CannonType::ExecutionCanonicalBlock;
        let now = SystemTime::now();
        // A chain two hours old has had 600 slots.
        let genesis = now - 2 * HOUR;
        for (case, stored, written, ceiling, from) in [
            ("this chain's own", 100, now, 150, 101),
            ("written before this genesis", 100, genesis - HOUR, 150, 150),
            ("of an older chain that still runs", 5000, now, 150, 150),
            (
                "of a chain whose blocks predate its beacon chain",
                1_000_100,
                now,
                1_000_150,
                1_000_101,
            ),
        ] {
            let store = Store::written_at(Some(new_location(typ, "7", stored, 0, false).unwrap()), written);
            let beacon = beacon_since(
                unix(genesis),
                Hash256::repeat_byte(0x22),
                Arc::new(AtomicU64::new(3)),
                Arc::new(AtomicU64::new(ceiling)),
            )
            .await;
            let iterator = BackfillingBlock::new(
                typ,
                coordinator(&store).await,
                Arc::clone(&beacon),
                Arc::new(Ceiling::new(beacon)),
                BlockIteratorConfig {
                    max_range_size: 1000,
                    ..BlockIteratorConfig::default()
                },
            );

            assert_eq!(iterator.next().await.unwrap().from, from, "a position {case}");
        }
    }
}
