use std::{collections::HashMap, time::Duration};

use anyhow::{Result, anyhow, bail};
use serde::{Deserialize, Serialize};
use xatu_common::output;

use crate::derivers::DERIVERS;

pub(crate) const MAX_EPOCHS_PER_BATCH: u64 = 64;
pub(crate) const MAX_REWARD_WORKERS: i64 = 16;
const LOOK_AHEAD_SLOTS_PER_EPOCH: u64 = 32;
const MAINNET_SLOTS_PER_ERA: u64 = 8192;

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Config {
    #[serde(rename = "logging")]
    pub logging_level: String,
    pub metrics_addr: String,
    pub pprof_addr: Option<String>,
    pub name: String,
    pub ethereum: EthereumConfig,
    pub outputs: Vec<output::Config>,
    pub labels: HashMap<String, String>,
    #[serde(rename = "ntpServer")]
    pub ntp_server: String,
    pub derivers: DeriversConfig,
    pub cryo: CryoConfig,
    pub coordinator: CoordinatorConfig,
    pub tracing: xatu_common::observability::TracingConfig,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            logging_level: "info".into(),
            metrics_addr: ":9090".into(),
            pprof_addr: None,
            name: String::new(),
            ethereum: EthereumConfig::default(),
            outputs: Vec::new(),
            labels: HashMap::new(),
            ntp_server: "time.google.com".into(),
            derivers: DeriversConfig::default(),
            cryo: CryoConfig::default(),
            coordinator: CoordinatorConfig::default(),
            tracing: xatu_common::observability::TracingConfig::default(),
        }
    }
}

#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", default)]
pub struct EthereumConfig {
    pub override_network_name: String,
    pub beacon: BeaconConfig,
    pub execution: ExecutionConfig,
    pub block_archive: BlockArchiveConfig,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", default)]
pub struct BeaconConfig {
    pub address: String,
    pub headers: HashMap<String, String>,
    pub block_cache_size: u64,
    #[serde(with = "xatu_common::duration")]
    pub block_cache_ttl: Duration,
    pub block_preload_workers: u64,
    pub block_preload_queue_size: u64,
}

impl Default for BeaconConfig {
    fn default() -> Self {
        Self {
            address: String::new(),
            headers: HashMap::new(),
            block_cache_size: 1000,
            block_cache_ttl: Duration::from_secs(3600),
            block_preload_workers: 5,
            block_preload_queue_size: 5000,
        }
    }
}

#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ExecutionConfig {
    pub address: String,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", default)]
pub struct BlockArchiveConfig {
    pub enabled: bool,
    pub url: String,
    pub listing_url: String,
    pub network: String,
    pub headers: HashMap<String, String>,
    #[serde(with = "xatu_common::duration")]
    pub timeout: Duration,
    #[serde(with = "xatu_common::duration")]
    pub listing_ttl: Duration,
    pub max_concurrent_fetches: i64,
    pub range_slots: u64,
}

impl Default for BlockArchiveConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            url: String::new(),
            listing_url: String::new(),
            network: String::new(),
            headers: HashMap::new(),
            timeout: Duration::from_secs(300),
            listing_ttl: Duration::from_secs(300),
            max_concurrent_fetches: 2,
            range_slots: 256,
        }
    }
}

impl BlockArchiveConfig {
    fn validate(&self) -> Result<()> {
        if !self.enabled {
            return Ok(());
        }
        if self.url.is_empty() {
            bail!("blockArchive.url is required when blockArchive is enabled");
        }
        for (name, raw) in [("url", &self.url), ("listingUrl", &self.listing_url)] {
            if raw.is_empty() {
                continue;
            }
            let ok = reqwest::Url::parse(raw).is_ok_and(|u| {
                matches!(u.scheme(), "http" | "https") && u.host_str().is_some_and(|h| !h.is_empty())
            });
            if !ok {
                bail!("blockArchive.{name} must be an http(s) URL");
            }
        }
        if self.max_concurrent_fetches < 1 {
            bail!("blockArchive.maxConcurrentFetches must be at least 1");
        }
        if self.range_slots > MAINNET_SLOTS_PER_ERA {
            bail!(
                "blockArchive.rangeSlots must be at most {MAINNET_SLOTS_PER_ERA}, the slots of a mainnet-preset era"
            );
        }
        if self.timeout.is_zero() || self.listing_ttl.is_zero() {
            bail!("blockArchive.timeout and blockArchive.listingTtl must be positive");
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", default)]
pub struct CryoConfig {
    /// Requests per second across every execution deriver, which share one connection to the
    /// execution node; 0 means no limit.
    pub requests_per_second: u64,
    /// In-flight requests per execution deriver (the six block access list derivers share one
    /// budget), so a deriver with slow responses cannot hold another's; 0 means cryo's default of
    /// 100.
    pub max_concurrent_requests: u64,
    /// How many collections all execution derivers run at once; 0 means no limit.
    pub max_concurrent_runs: u64,
    /// The most response bytes one collection may receive from the execution node; 0 means no
    /// limit. A range that needs more is collected in halves, and a block whose answer is larger
    /// on its own is skipped. Over HTTP a response is counted as it arrives and this also caps a
    /// single response; over WebSocket and IPC a response is counted once it has arrived whole.
    /// Every execution deriver collects on a budget of its own, so the most a process holds is
    /// about this times the collections it runs at once (`maxConcurrentRuns`), and twice that
    /// while turning responses into rows.
    pub max_collection_bytes: u64,
    /// How long one collection may take before it is abandoned and its range retried.
    #[serde(with = "xatu_common::duration")]
    pub timeout: Duration,
}

impl Default for CryoConfig {
    fn default() -> Self {
        Self {
            requests_per_second: 0,
            max_concurrent_requests: 0,
            max_concurrent_runs: 0,
            max_collection_bytes: 1 << 30,
            timeout: Duration::from_mins(30),
        }
    }
}

/// 16 MiB, the smallest `maxCollectionBytes`: a busy mainnet block's traces run to tens of
/// megabytes, so a smaller budget would skip ordinary blocks.
const MIN_COLLECTION_BYTES: u64 = 16 << 20;

impl CryoConfig {
    fn validate(&self) -> Result<()> {
        if self.timeout.is_zero() {
            bail!("cryo timeout must be positive");
        }
        if self.max_collection_bytes != 0 && self.max_collection_bytes < MIN_COLLECTION_BYTES {
            bail!(
                "cryo maxCollectionBytes must be 0 (no limit) or at least {MIN_COLLECTION_BYTES}, \
                 since a smaller budget skips blocks a node serves without trouble"
            );
        }
        Ok(())
    }
}

pub(crate) const COORDINATOR_TYPE_GRPC: &str = "grpc";
pub(crate) const COORDINATOR_TYPE_CLICKHOUSE: &str = "clickhouse";

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", default)]
pub struct CoordinatorConfig {
    /// Where cannon locations are kept: `grpc` (a xatu server coordinator) or
    /// `clickhouse` (a `cannon_location` table in `ClickHouse`).
    #[serde(rename = "type")]
    pub r#type: String,
    pub address: String,
    pub headers: HashMap<String, String>,
    pub tls: bool,
    pub clickhouse: CoordinatorClickHouseConfig,
}

impl Default for CoordinatorConfig {
    fn default() -> Self {
        Self {
            r#type: COORDINATOR_TYPE_GRPC.into(),
            address: String::new(),
            headers: HashMap::new(),
            tls: false,
            clickhouse: CoordinatorClickHouseConfig::default(),
        }
    }
}

#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", default)]
pub struct CoordinatorClickHouseConfig {
    /// DSN of the database that holds the `cannon_location` table, such as
    /// `clickhouse://default:password@localhost:9000/mainnet`.
    pub dsn: String,
    pub tls: xatu_clickhouse::config::TlsConfig,
}

impl CoordinatorConfig {
    fn validate(&self) -> Result<()> {
        match self.r#type.as_str() {
            COORDINATOR_TYPE_GRPC | "" => {
                if self.address.is_empty() {
                    bail!("address is required");
                }
            }
            COORDINATOR_TYPE_CLICKHOUSE => {
                if self.clickhouse.dsn.is_empty() {
                    bail!("clickhouse.dsn is required");
                }
            }
            other => bail!("unknown coordinator type {other:?}"),
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", default)]
pub struct BackfillConfig {
    pub enabled: bool,
    pub to_epoch: u64,
    pub epochs_per_batch: u64,
}

impl Default for BackfillConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            to_epoch: 0,
            epochs_per_batch: 1,
        }
    }
}

#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", default)]
pub struct IteratorConfig {
    pub backfill: BackfillConfig,
}

impl IteratorConfig {
    pub fn epochs_per_batch(&self) -> u64 {
        self.backfill.epochs_per_batch.max(1)
    }

    fn validate(&self) -> Result<()> {
        let per_batch = self.backfill.epochs_per_batch;
        if per_batch > MAX_EPOCHS_PER_BATCH {
            bail!("iterator.backfill.epochsPerBatch must be at most {MAX_EPOCHS_PER_BATCH}, got {per_batch}");
        }
        Ok(())
    }
}

/// What a consensus deriver runs with, whichever config shape it was read from.
#[derive(Debug, Clone)]
pub struct DeriverConfig {
    pub enabled: bool,
    pub workers: usize,
    pub chunk_size: usize,
    /// The most events blockAccessList hands to the outputs in one call.
    pub max_rows_per_batch: usize,
    pub iterator: IteratorConfig,
}

fn positive(v: i64, fallback: usize) -> usize {
    usize::try_from(v).ok().filter(|v| *v > 0).unwrap_or(fallback)
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", default)]
pub struct BlockDeriverConfig {
    pub enabled: bool,
    pub iterator: IteratorConfig,
}

impl Default for BlockDeriverConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            iterator: IteratorConfig::default(),
        }
    }
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", default)]
pub struct RewardDeriverConfig {
    pub enabled: bool,
    pub workers: i64,
    pub iterator: IteratorConfig,
}

impl Default for RewardDeriverConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            workers: 1,
            iterator: IteratorConfig::default(),
        }
    }
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(transparent)]
pub struct Phase0RewardDeriverConfig(pub RewardDeriverConfig);

impl Default for Phase0RewardDeriverConfig {
    fn default() -> Self {
        Self(RewardDeriverConfig {
            enabled: false,
            ..RewardDeriverConfig::default()
        })
    }
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ValidatorsDeriverConfig {
    pub enabled: bool,
    pub chunk_size: i64,
    pub iterator: IteratorConfig,
}

impl Default for ValidatorsDeriverConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            chunk_size: 100,
            iterator: IteratorConfig::default(),
        }
    }
}

const DEFAULT_MAX_ROWS_PER_BATCH: usize = 50_000;

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", default)]
pub struct BlockAccessListDeriverConfig {
    pub enabled: bool,
    pub iterator: IteratorConfig,
    pub max_rows_per_batch: i64,
}

impl Default for BlockAccessListDeriverConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            iterator: IteratorConfig::default(),
            max_rows_per_batch: DEFAULT_MAX_ROWS_PER_BATCH as i64,
        }
    }
}

impl BlockAccessListDeriverConfig {
    fn validate(&self) -> Result<()> {
        if self.enabled && self.max_rows_per_batch < 1 {
            bail!("maxRowsPerBatch must be greater than zero");
        }
        Ok(())
    }
}

trait ConsensusDeriver {
    fn runtime(&self) -> DeriverConfig;
}

impl ConsensusDeriver for BlockDeriverConfig {
    fn runtime(&self) -> DeriverConfig {
        DeriverConfig {
            enabled: self.enabled,
            workers: 1,
            chunk_size: 100,
            max_rows_per_batch: DEFAULT_MAX_ROWS_PER_BATCH,
            iterator: self.iterator.clone(),
        }
    }
}

impl ConsensusDeriver for RewardDeriverConfig {
    fn runtime(&self) -> DeriverConfig {
        DeriverConfig {
            workers: positive(self.workers, 1),
            ..BlockDeriverConfig {
                enabled: self.enabled,
                iterator: self.iterator.clone(),
            }
            .runtime()
        }
    }
}

impl ConsensusDeriver for Phase0RewardDeriverConfig {
    fn runtime(&self) -> DeriverConfig {
        self.0.runtime()
    }
}

impl ConsensusDeriver for ValidatorsDeriverConfig {
    fn runtime(&self) -> DeriverConfig {
        DeriverConfig {
            chunk_size: positive(self.chunk_size, 1),
            ..BlockDeriverConfig {
                enabled: self.enabled,
                iterator: self.iterator.clone(),
            }
            .runtime()
        }
    }
}

impl ConsensusDeriver for BlockAccessListDeriverConfig {
    fn runtime(&self) -> DeriverConfig {
        DeriverConfig {
            max_rows_per_batch: positive(self.max_rows_per_batch, DEFAULT_MAX_ROWS_PER_BATCH),
            ..BlockDeriverConfig {
                enabled: self.enabled,
                iterator: self.iterator.clone(),
            }
            .runtime()
        }
    }
}

#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(default)]
pub struct DeriversConfig {
    pub consensus: ConsensusConfig,
    pub execution: ExecutionDeriversConfig,
}

#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", default)]
pub struct BlockIteratorBackfillConfig {
    pub enabled: bool,
    pub to_block: u64,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", default)]
pub struct BlockIteratorConfig {
    pub max_range_size: u64,
    pub backfill: BlockIteratorBackfillConfig,
}

impl Default for BlockIteratorConfig {
    fn default() -> Self {
        Self {
            max_range_size: 50,
            backfill: BlockIteratorBackfillConfig::default(),
        }
    }
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ExecutionDeriverConfig {
    pub enabled: bool,
    pub chunk_size: i64,
    pub iterator: BlockIteratorConfig,
}

impl ExecutionDeriverConfig {
    /// Rows packed into one event: `chunkSize`, or 100 when it is 0 or negative.
    pub fn rows_per_event(&self) -> usize {
        usize::try_from(self.chunk_size)
            .ok()
            .filter(|size| *size > 0)
            .unwrap_or(100)
    }
}

impl Default for ExecutionDeriverConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            chunk_size: 100,
            iterator: BlockIteratorConfig::default(),
        }
    }
}

#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ExecutionDeriversConfig {
    pub block: ExecutionDeriverConfig,
    pub transaction: ExecutionDeriverConfig,
    pub logs: ExecutionDeriverConfig,
    pub traces: ExecutionDeriverConfig,
    pub native_transfers: ExecutionDeriverConfig,
    pub erc20_transfers: ExecutionDeriverConfig,
    pub erc721_transfers: ExecutionDeriverConfig,
    pub contracts: ExecutionDeriverConfig,
    pub balance_diffs: ExecutionDeriverConfig,
    pub storage_diffs: ExecutionDeriverConfig,
    pub nonce_diffs: ExecutionDeriverConfig,
    pub code_diffs: ExecutionDeriverConfig,
    pub receipts: ExecutionDeriverConfig,
    pub withdrawals: ExecutionDeriverConfig,
    pub transaction_gas: ExecutionDeriverConfig,
    pub balance_reads: ExecutionDeriverConfig,
    pub storage_reads: ExecutionDeriverConfig,
    pub nonce_reads: ExecutionDeriverConfig,
    pub four_byte_counts: ExecutionDeriverConfig,
    pub address_appearances: ExecutionDeriverConfig,
    pub bal_accounts: ExecutionDeriverConfig,
    pub bal_storage_changes: ExecutionDeriverConfig,
    pub bal_storage_reads: ExecutionDeriverConfig,
    pub bal_balance_changes: ExecutionDeriverConfig,
    pub bal_nonce_changes: ExecutionDeriverConfig,
    pub bal_code_changes: ExecutionDeriverConfig,
}

impl ExecutionDeriversConfig {
    pub fn any_enabled(&self) -> bool {
        self.block.enabled
            || self.transaction.enabled
            || self.logs.enabled
            || self.traces.enabled
            || self.native_transfers.enabled
            || self.erc20_transfers.enabled
            || self.erc721_transfers.enabled
            || self.contracts.enabled
            || self.balance_diffs.enabled
            || self.storage_diffs.enabled
            || self.nonce_diffs.enabled
            || self.code_diffs.enabled
            || self.receipts.enabled
            || self.withdrawals.enabled
            || self.transaction_gas.enabled
            || self.balance_reads.enabled
            || self.storage_reads.enabled
            || self.nonce_reads.enabled
            || self.four_byte_counts.enabled
            || self.address_appearances.enabled
            || self.bal_accounts.enabled
            || self.bal_storage_changes.enabled
            || self.bal_storage_reads.enabled
            || self.bal_balance_changes.enabled
            || self.bal_nonce_changes.enabled
            || self.bal_code_changes.enabled
    }

    /// The block access list derivers share one collection per block range, and only while they
    /// are on the identical range, so a config that gives them different ranges quietly pays for
    /// a collection each.
    fn validate(&self) -> Result<()> {
        let ranges: Vec<(&str, u64)> = self
            .block_access_list()
            .filter(|(_, cfg)| cfg.enabled)
            .map(|(name, cfg)| (name, cfg.iterator.max_range_size))
            .collect();
        if let Some(((first, range), rest)) = ranges.split_first()
            && let Some((other, different)) = rest.iter().find(|(_, r)| r != range)
        {
            bail!(
                "derivers.execution.{first} and derivers.execution.{other} must have the same \
                 iterator.maxRangeSize ({range} and {different}): they share one block access \
                 list collection per range"
            );
        }
        Ok(())
    }

    fn block_access_list(&self) -> impl Iterator<Item = (&'static str, &ExecutionDeriverConfig)> {
        [
            ("balAccounts", &self.bal_accounts),
            ("balStorageChanges", &self.bal_storage_changes),
            ("balStorageReads", &self.bal_storage_reads),
            ("balBalanceChanges", &self.bal_balance_changes),
            ("balNonceChanges", &self.bal_nonce_changes),
            ("balCodeChanges", &self.bal_code_changes),
        ]
        .into_iter()
    }
}

#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ConsensusConfig {
    pub attester_slashing: BlockDeriverConfig,
    pub bls_to_execution_change: BlockDeriverConfig,
    pub deposit: BlockDeriverConfig,
    pub execution_transaction: BlockDeriverConfig,
    pub proposer_slashing: BlockDeriverConfig,
    pub voluntary_exit: BlockDeriverConfig,
    pub withdrawal: BlockDeriverConfig,
    pub beacon_block: BlockDeriverConfig,
    pub beacon_blob_sidecar: BlockDeriverConfig,
    pub proposer_duty: BlockDeriverConfig,
    pub elaborated_attestation: BlockDeriverConfig,
    pub pq_attestation_summary: BlockDeriverConfig,
    pub beacon_validators: ValidatorsDeriverConfig,
    pub beacon_committee: BlockDeriverConfig,
    pub beacon_sync_committee: BlockDeriverConfig,
    pub beacon_block_sync_aggregate: BlockDeriverConfig,
    pub beacon_block_graffiti: BlockDeriverConfig,
    pub execution_request_deposit: BlockDeriverConfig,
    pub execution_request_withdrawal: BlockDeriverConfig,
    pub execution_request_consolidation: BlockDeriverConfig,
    pub block_reward: RewardDeriverConfig,
    pub attestation_reward: RewardDeriverConfig,
    pub phase0_reward: Phase0RewardDeriverConfig,
    pub sync_committee_reward: RewardDeriverConfig,
    pub randao: BlockDeriverConfig,
    pub finality_checkpoint: BlockDeriverConfig,
    pub beacon_state_pending_deposit: BlockDeriverConfig,
    pub beacon_state_pending_partial_withdrawal: BlockDeriverConfig,
    pub beacon_state_pending_consolidation: BlockDeriverConfig,
    pub beacon_state_ptc_member: BlockDeriverConfig,
    pub beacon_state_attesting_set: BlockDeriverConfig,
    pub beacon_state_preregistration: BlockDeriverConfig,
    pub beacon_state_validator_pq_key: BlockDeriverConfig,
    pub beacon_state_pq_registration: BlockDeriverConfig,
    pub beacon_state_builder: BlockDeriverConfig,
    pub beacon_state_builder_pending_payment: BlockDeriverConfig,
    pub beacon_state_builder_pending_withdrawal: BlockDeriverConfig,
    pub beacon_state_execution_payload_availability: BlockDeriverConfig,
    pub block_access_list: BlockAccessListDeriverConfig,
    pub payload_attestation: BlockDeriverConfig,
    pub execution_payload_bid: BlockDeriverConfig,
    pub execution_request_builder_deposit: BlockDeriverConfig,
    pub execution_request_builder_exit: BlockDeriverConfig,
    pub execution_request_validator_pq_registration: BlockDeriverConfig,
    pub execution_request_builder_pq_registration: BlockDeriverConfig,
    pub execution_request_voluntary_exit: BlockDeriverConfig,
    pub execution_request_validator_preregistration: BlockDeriverConfig,
    pub execution_request_builder_preregistration: BlockDeriverConfig,
    pub block_access_list_summary: BlockDeriverConfig,
}

impl ConsensusConfig {
    pub fn all(&self) -> Vec<(&'static str, DeriverConfig)> {
        vec![
            ("attesterSlashing", self.attester_slashing.runtime()),
            ("blsToExecutionChange", self.bls_to_execution_change.runtime()),
            ("deposit", self.deposit.runtime()),
            ("executionTransaction", self.execution_transaction.runtime()),
            ("proposerSlashing", self.proposer_slashing.runtime()),
            ("voluntaryExit", self.voluntary_exit.runtime()),
            ("withdrawal", self.withdrawal.runtime()),
            ("beaconBlock", self.beacon_block.runtime()),
            ("beaconBlobSidecar", self.beacon_blob_sidecar.runtime()),
            ("proposerDuty", self.proposer_duty.runtime()),
            ("elaboratedAttestation", self.elaborated_attestation.runtime()),
            ("pqAttestationSummary", self.pq_attestation_summary.runtime()),
            ("beaconValidators", self.beacon_validators.runtime()),
            ("beaconCommittee", self.beacon_committee.runtime()),
            ("beaconSyncCommittee", self.beacon_sync_committee.runtime()),
            (
                "beaconBlockSyncAggregate",
                self.beacon_block_sync_aggregate.runtime(),
            ),
            ("beaconBlockGraffiti", self.beacon_block_graffiti.runtime()),
            (
                "executionRequestDeposit",
                self.execution_request_deposit.runtime(),
            ),
            (
                "executionRequestWithdrawal",
                self.execution_request_withdrawal.runtime(),
            ),
            (
                "executionRequestConsolidation",
                self.execution_request_consolidation.runtime(),
            ),
            ("blockReward", self.block_reward.runtime()),
            ("attestationReward", self.attestation_reward.runtime()),
            ("phase0Reward", self.phase0_reward.runtime()),
            ("syncCommitteeReward", self.sync_committee_reward.runtime()),
            ("randao", self.randao.runtime()),
            ("finalityCheckpoint", self.finality_checkpoint.runtime()),
            (
                "beaconStatePendingDeposit",
                self.beacon_state_pending_deposit.runtime(),
            ),
            (
                "beaconStatePendingPartialWithdrawal",
                self.beacon_state_pending_partial_withdrawal.runtime(),
            ),
            (
                "beaconStatePendingConsolidation",
                self.beacon_state_pending_consolidation.runtime(),
            ),
            ("beaconStatePtcMember", self.beacon_state_ptc_member.runtime()),
            (
                "beaconStateAttestingSet",
                self.beacon_state_attesting_set.runtime(),
            ),
            (
                "beaconStatePreregistration",
                self.beacon_state_preregistration.runtime(),
            ),
            (
                "beaconStateValidatorPqKey",
                self.beacon_state_validator_pq_key.runtime(),
            ),
            (
                "beaconStatePqRegistration",
                self.beacon_state_pq_registration.runtime(),
            ),
            ("beaconStateBuilder", self.beacon_state_builder.runtime()),
            (
                "beaconStateBuilderPendingPayment",
                self.beacon_state_builder_pending_payment.runtime(),
            ),
            (
                "beaconStateBuilderPendingWithdrawal",
                self.beacon_state_builder_pending_withdrawal.runtime(),
            ),
            (
                "beaconStateExecutionPayloadAvailability",
                self.beacon_state_execution_payload_availability.runtime(),
            ),
            ("blockAccessList", self.block_access_list.runtime()),
            ("payloadAttestation", self.payload_attestation.runtime()),
            ("executionPayloadBid", self.execution_payload_bid.runtime()),
            (
                "executionRequestBuilderDeposit",
                self.execution_request_builder_deposit.runtime(),
            ),
            (
                "executionRequestBuilderExit",
                self.execution_request_builder_exit.runtime(),
            ),
            (
                "executionRequestValidatorPqRegistration",
                self.execution_request_validator_pq_registration.runtime(),
            ),
            (
                "executionRequestBuilderPqRegistration",
                self.execution_request_builder_pq_registration.runtime(),
            ),
            (
                "executionRequestVoluntaryExit",
                self.execution_request_voluntary_exit.runtime(),
            ),
            (
                "executionRequestValidatorPreregistration",
                self.execution_request_validator_preregistration.runtime(),
            ),
            (
                "executionRequestBuilderPreregistration",
                self.execution_request_builder_preregistration.runtime(),
            ),
            ("blockAccessListSummary", self.block_access_list_summary.runtime()),
        ]
    }
}

impl DeriversConfig {
    pub fn validate(&self) -> Result<()> {
        let c = &self.consensus;
        c.block_access_list
            .validate()
            .map_err(|e| anyhow!("consensus.blockAccessList: {e}"))?;
        for (name, workers) in [
            ("phase0Reward", c.phase0_reward.0.workers),
            ("attestationReward", c.attestation_reward.workers),
            ("syncCommitteeReward", c.sync_committee_reward.workers),
            ("blockReward", c.block_reward.workers),
        ] {
            if workers > MAX_REWARD_WORKERS {
                bail!("consensus.{name}: workers must be at most {MAX_REWARD_WORKERS}, got {workers}");
            }
        }
        for (name, d) in c.all() {
            d.iterator
                .validate()
                .map_err(|e| anyhow!("consensus.{name}: {e}"))?;
            let per_batch = d.iterator.backfill.epochs_per_batch;
            let single_epoch = DERIVERS
                .iter()
                .any(|spec| spec.config_key == name && spec.single_epoch);
            if single_epoch && per_batch > 1 {
                bail!("consensus.{name}: iterator.backfill.epochsPerBatch is not supported, got {per_batch}");
            }
        }
        Ok(())
    }

    pub fn batch_look_ahead_slots(&self) -> u64 {
        self.consensus
            .all()
            .into_iter()
            .filter(|(_, d)| {
                d.enabled && d.iterator.backfill.enabled && d.iterator.backfill.epochs_per_batch > 1
            })
            .map(|(_, d)| 2 * d.iterator.backfill.epochs_per_batch * LOOK_AHEAD_SLOTS_PER_EPOCH)
            .sum()
    }
}

impl Config {
    pub fn validate(&self) -> Result<()> {
        if self.name.is_empty() {
            bail!("name is required");
        }
        if self.ethereum.beacon.address.is_empty() {
            bail!("ethereum.beacon.address is required");
        }
        self.ethereum
            .block_archive
            .validate()
            .map_err(|e| anyhow!("ethereum: {e}"))?;
        for out in &self.outputs {
            if out.sink_type == "unknown" {
                bail!("invalid output config {}: sink type is required", out.name);
            }
        }
        self.derivers
            .validate()
            .map_err(|e| anyhow!("invalid derivers config: {e}"))?;
        let slots = self.derivers.batch_look_ahead_slots();
        if slots > self.ethereum.beacon.block_cache_size {
            bail!(
                "invalid derivers config: batched backfills preload {slots} blocks (2 x epochsPerBatch x 32 per deriver), more than ethereum.beacon.blockCacheSize {}",
                self.ethereum.beacon.block_cache_size
            );
        }
        if self.derivers.execution.any_enabled() {
            if self.ethereum.execution.address.is_empty() {
                bail!("ethereum.execution.address is required when any execution deriver is enabled");
            }
            self.cryo
                .validate()
                .map_err(|e| anyhow!("invalid cryo config: {e}"))?;
            self.derivers
                .execution
                .validate()
                .map_err(|e| anyhow!("invalid derivers.execution config: {e}"))?;
        }
        for out in &self.outputs {
            if out.sink_type == "xatu" {
                bail!(
                    "the xatu-server output (type \"xatu\") is no longer supported by cannon: output \"{}\" must use a clickhouse output instead",
                    out.name
                );
            }
        }
        self.coordinator
            .validate()
            .map_err(|e| anyhow!("invalid coordinator config: {e}"))?;
        self.tracing
            .validate()
            .map_err(|e| anyhow!("invalid tracing config: {e}"))?;
        Ok(())
    }
}

#[derive(Debug, Clone, Default)]
pub struct Overrides {
    pub metrics_addr: Option<String>,
    pub beacon_node_url: Option<String>,
    pub beacon_node_authorization_header: Option<String>,
    pub xatu_output_authorization: Option<String>,
    pub xatu_coordinator_authorization: Option<String>,
    pub network_name: Option<String>,
}

impl Config {
    pub fn apply_overrides(&mut self, o: &Overrides) {
        if let Some(v) = &o.beacon_node_url {
            tracing::info!("Overriding beacon node URL");
            self.ethereum.beacon.address.clone_from(v);
        }
        if let Some(v) = &o.beacon_node_authorization_header {
            tracing::info!("Overriding beacon node authorization header");
            self.ethereum
                .beacon
                .headers
                .insert("Authorization".into(), v.clone());
        }
        if o.xatu_output_authorization.is_some() {
            tracing::warn!(
                "Ignoring the xatu output authorization override: cannon only writes to clickhouse outputs"
            );
        }
        if let Some(v) = &o.xatu_coordinator_authorization {
            tracing::info!("Overriding xatu coordinator authorization");
            self.coordinator.headers.insert("Authorization".into(), v.clone());
        }
        if let Some(v) = &o.network_name {
            tracing::info!(network = %v, "Overriding network name");
            self.ethereum.override_network_name.clone_from(v);
        }
        if let Some(v) = &o.metrics_addr {
            tracing::info!(address = %v, "Overriding metrics address");
            self.metrics_addr.clone_from(v);
        }
    }
}

#[cfg(test)]
mod execution_derivers_tests {
    use super::*;

    fn deriver(enabled: bool, max_range_size: u64) -> ExecutionDeriverConfig {
        ExecutionDeriverConfig {
            enabled,
            iterator: BlockIteratorConfig {
                max_range_size,
                ..BlockIteratorConfig::default()
            },
            ..ExecutionDeriverConfig::default()
        }
    }

    #[test]
    fn block_access_list_derivers_must_share_a_range_size() {
        let mut cfg = ExecutionDeriversConfig {
            bal_accounts: deriver(true, 100),
            bal_storage_reads: deriver(true, 100),
            ..ExecutionDeriversConfig::default()
        };
        assert!(cfg.validate().is_ok());

        cfg.bal_storage_reads = deriver(true, 50);

        let err = cfg.validate().err().unwrap().to_string();
        assert!(err.contains("balAccounts"), "{err}");
        assert!(err.contains("balStorageReads"), "{err}");
        assert!(err.contains("100"), "{err}");
        assert!(err.contains("50"), "{err}");
    }

    #[test]
    fn a_disabled_deriver_may_differ() {
        let cfg = ExecutionDeriversConfig {
            bal_accounts: deriver(true, 100),
            bal_code_changes: deriver(false, 7),
            ..ExecutionDeriversConfig::default()
        };

        assert!(cfg.validate().is_ok());
    }
}
