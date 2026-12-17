use std::{
    collections::{BTreeSet, HashMap},
    future::Future,
    str::FromStr,
    sync::Arc,
    sync::LazyLock,
    time::Duration,
};

use alloy_provider::Provider;
use anyhow::{Context, Result, anyhow, bail};
use cryo_freeze::{
    BlockChunk, ColumnEncoding, Datatype, Dim, MetaDatatype, MultiDatatype, Partition, Query, QueryLabels,
    ResponseBudget, Source, SourceOptions, Table, TimeDimension, U256Type, collect_partition,
    polars::prelude::DataFrame,
};
use tokio::sync::{OnceCell, Semaphore};
use tokio_util::task::AbortOnDropHandle;

use xatu_common::metrics;

use crate::{
    config::CryoConfig,
    execution::datasets::{Collect, Dataset},
};

/// How much of a block access list collection is kept for the other derivers over it, and for how
/// long. The six derivers advance independently, so a range is shared only while they are on it.
/// The bound is bytes rather than ranges: one 100-block range of a busy chain is well over a
/// hundred megabytes of dataframes, so counting ranges bounds nothing that matters. The time is
/// since the last read, not since the collection, so a range is dropped once the derivers have
/// moved past it rather than held for a fixed spell afterwards.
const SHARED_BYTES: u64 = 256 * 1024 * 1024;
const SHARED_FOR: Duration = Duration::from_secs(120);

/// How often a collection that is still running says so. A range that never finishes, because the
/// process runs out of memory or the step times out, otherwise leaves no trace of which it was.
const STILL_COLLECTING: Duration = Duration::from_secs(60);

/// One per block access list collection, labelled by whether it read a collection another deriver
/// had already made. The six derivers only share one while they are on the same range, so a
/// deployment that enables one of them later, or one that lets a deriver fall behind, pays six
/// `eth_getBlockAccessList` per block instead of one, and this is where that shows.
static BLOCK_ACCESS_LIST_COLLECTIONS: LazyLock<prometheus::CounterVec> = LazyLock::new(|| {
    metrics::counter_vec(
        "xatu_cannon_block_access_list_collections_total",
        "Block access list collections, by whether the range was already collected",
        &["shared"],
    )
});

pub(crate) struct Runner {
    cfg: CryoConfig,
    rpc: String,
    source: OnceCell<Arc<Source>>,
    /// Each collector's own budget of in-flight requests, by [`share_of`].
    shares: OnceCell<HashMap<&'static str, Arc<Source>>>,
    runs: Option<Semaphore>,
    runtime: Runtime,
    block_access_lists: moka::future::Cache<(u64, u64), Arc<Frames>>,
    /// The block access list datasets this process collects, so a query asks for no more than the
    /// enabled derivers need.
    collected: Vec<&'static Dataset>,
}

/// cryo's own runtime. A collection fetches a block range and then builds and sorts a dataframe
/// out of it, and keeping that off the runtime the derivers share leaves the beacon client and
/// the coordinator responsive while a large range of traces or logs is being collected.
struct Runtime(Option<tokio::runtime::Runtime>);

impl Runtime {
    fn new() -> Result<Self> {
        tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .thread_name("cryo")
            .build()
            .map(|runtime| Self(Some(runtime)))
            .context("failed to start the cryo runtime")
    }

    fn spawn<T: Send + 'static>(
        &self,
        task: impl Future<Output = T> + Send + 'static,
    ) -> AbortOnDropHandle<T> {
        #[expect(
            clippy::expect_used,
            reason = "only taken in Drop, which is the end of the runtime's life"
        )]
        let runtime = self.0.as_ref().expect("runtime outlives every spawn");
        AbortOnDropHandle::new(runtime.spawn(task))
    }
}

impl Drop for Runtime {
    // Dropping a runtime blocks on its threads, which panics when a deriver's own runtime is
    // shutting xatu down and drops the last Runner.
    fn drop(&mut self) {
        if let Some(runtime) = self.0.take() {
            runtime.shutdown_background();
        }
    }
}

/// A range the node will never serve: a block it never had, one it has pruned, or a method it
/// does not implement. The deriver skips such a range rather than retrying it forever.
#[derive(Debug, thiserror::Error)]
#[error("{0}")]
pub(crate) struct Unavailable(String);

/// A range whose answers are larger than the node or `maxCollectionBytes` allow. Asking for the
/// same blocks again gets the same answer, so only a smaller range can be collected.
#[derive(Debug, thiserror::Error)]
#[error("{0}")]
pub(crate) struct TooLarge(String);

/// What one collection returned, as the dataframe of each dataset it covers. A dataset cryo
/// returned nothing for is absent, which reads as no rows.
pub(crate) struct Frames {
    frames: HashMap<&'static str, Frame>,
}

impl Frames {
    pub(crate) fn get(&self, dataset: &str) -> Option<&Frame> {
        self.frames.get(dataset)
    }

    fn bytes(&self) -> u32 {
        let bytes: usize = self
            .frames
            .values()
            .map(|frame| frame.frame.estimated_size())
            .sum();
        u32::try_from(bytes).unwrap_or(u32::MAX)
    }
}

/// One dataset's rows, as cryo's dataframe. [`super::rows`] reads the columns a dataset asked for
/// out of it.
pub(crate) struct Frame {
    frame: DataFrame,
}

impl Frame {
    #[cfg(test)]
    pub(super) fn new(frame: DataFrame) -> Self {
        Self { frame }
    }

    pub(super) fn dataframe(&self) -> &DataFrame {
        &self.frame
    }
}

impl Runner {
    pub(crate) fn new(cfg: CryoConfig, rpc: String, collected: Vec<&'static Dataset>) -> Result<Self> {
        let runs = (cfg.max_concurrent_runs > 0).then(|| {
            Semaphore::new(
                usize::try_from(cfg.max_concurrent_runs)
                    .unwrap_or(usize::MAX)
                    .min(Semaphore::MAX_PERMITS),
            )
        });
        Ok(Self {
            block_access_lists: moka::future::Cache::builder()
                .max_capacity(SHARED_BYTES)
                .weigher(|_, frames: &Arc<Frames>| frames.bytes())
                .time_to_idle(SHARED_FOR)
                .build(),
            cfg,
            rpc,
            source: OnceCell::new(),
            shares: OnceCell::new(),
            runs,
            runtime: Runtime::new()?,
            collected,
        })
    }

    pub(crate) async fn collect(&self, dataset: &'static Dataset, from: u64, to: u64) -> Result<Arc<Frames>> {
        if to < from {
            bail!("invalid range: to ({to}) < from ({from})");
        }
        match dataset.collect {
            Collect::Scalar => self.collect_dataset(dataset, from, to).await.map(Arc::new),
            // One eth_getBlockAccessList per block answers every block access list dataset, so
            // the first deriver to reach a range collects it and the others read that.
            Collect::BlockAccessList => {
                let entry = self
                    .block_access_lists
                    .entry((from, to))
                    .or_try_insert_with(self.collect_block_access_lists(from, to))
                    .await
                    .map_err(|e| {
                        if e.downcast_ref::<Unavailable>().is_some() {
                            anyhow::Error::new(Unavailable(format!("{e:#}")))
                        } else if e.downcast_ref::<TooLarge>().is_some() {
                            anyhow::Error::new(TooLarge(format!("{e:#}")))
                        } else {
                            anyhow!("{e:#}")
                        }
                    })?;
                // Derivers that arrive together wait on the one collection, and only the deriver
                // that made it gets a fresh entry.
                BLOCK_ACCESS_LIST_COLLECTIONS
                    .with_label_values(&[if entry.is_fresh() { "false" } else { "true" }])
                    .inc();
                Ok(entry.into_value())
            }
        }
    }

    async fn collect_dataset(&self, dataset: &'static Dataset, from: u64, to: u64) -> Result<Frames> {
        let query = query(dataset.cryo_name, &dataset.columns(), from, to)?;
        let label = format!("cryo {} [{from}:{to}]", dataset.cryo_name);
        let source = self.source_for(share_of(dataset)).await?;
        let _run = self.run().await?;

        let budget = self.budget();
        let collection = Arc::clone(&budget).scope(cryo_freeze::collect(Arc::new(query), source));
        let frame = reporting(
            dataset.cryo_name,
            from,
            to,
            &budget,
            guarded(&label, self.cfg.timeout, self.runtime.spawn(collection)),
        )
        .await?
        .map_err(|e| failure(&e, &self.rpc))
        .with_context(|| format!("{label} failed"))?;
        Ok(Frames {
            frames: HashMap::from([(dataset.cryo_name, Frame { frame })]),
        })
    }

    async fn collect_block_access_lists(&self, from: u64, to: u64) -> Result<Arc<Frames>> {
        let (datatype, partition, query) = block_access_list_query(&self.collected, from, to)?;
        let label = format!("cryo block_access_lists [{from}:{to}]");
        let source = self.source_for(BLOCK_ACCESS_LIST_SHARE).await?;
        let _run = self.run().await?;

        let budget = self.budget();
        let collect =
            Arc::clone(&budget).scope(collect_partition(datatype, partition, Arc::new(query), source));
        let collected = reporting(
            "block_access_lists",
            from,
            to,
            &budget,
            guarded(&label, self.cfg.timeout, self.runtime.spawn(collect)),
        )
        .await?
        .map_err(|e| failure(&e, &self.rpc))
        .with_context(|| format!("{label} failed"))?;
        let mut frames = HashMap::with_capacity(collected.len());
        for dataset in block_access_list_datasets(&self.collected) {
            let datatype = datatype_of(dataset.cryo_name)?;
            if let Some(frame) = collected.get(&datatype) {
                frames.insert(dataset.cryo_name, Frame { frame: frame.clone() });
            }
        }
        Ok(Arc::new(Frames { frames }))
    }

    fn budget(&self) -> Arc<ResponseBudget> {
        ResponseBudget::new(nonzero(self.cfg.max_collection_bytes).unwrap_or(u64::MAX))
    }

    async fn run(&self) -> Result<Option<tokio::sync::SemaphorePermit<'_>>> {
        match &self.runs {
            Some(runs) => Ok(Some(runs.acquire().await?)),
            None => Ok(None),
        }
    }

    /// The block number the execution node reports as its head. A range above it is one the node
    /// has not reached yet, which is not the same as one it will never serve, and some datasets
    /// answer a block they do not have with an empty result rather than an error.
    pub(crate) async fn head_block(&self) -> Result<u64> {
        let source = Arc::clone(self.source().await?);
        let label = "reading the execution node's head block";
        guarded(
            label,
            self.cfg.timeout,
            self.runtime
                .spawn(async move { source.provider.get_block_number().await }),
        )
        .await?
        .map_err(|e| anyhow!("{}", rpc_message(&e, &self.rpc)))
        .context(label)
    }

    /// The chain id the execution node reported when cryo connected to it.
    pub(crate) async fn chain_id(&self) -> Result<u64> {
        Ok(self.source().await?.chain_id)
    }

    /// cryo's source holds the RPC connection, the chain id it reports and the concurrency and
    /// rate limits every collection shares, so it is built once and reused. The first collection
    /// after a failed connection tries again.
    async fn source(&self) -> Result<&Arc<Source>> {
        self.source
            .get_or_try_init(|| async {
                let defaults = SourceOptions::default();
                let options = SourceOptions {
                    rpc_url: self.rpc.clone(),
                    // One block per log request, as the cryo CLI asks for; cryo's own default of
                    // 100 would widen every eth_getLogs range.
                    inner_request_size: 1,
                    requests_per_second: nonzero(self.cfg.requests_per_second)
                        .map(|rate| u32::try_from(rate).unwrap_or(u32::MAX)),
                    // None is unlimited, so a configured 0 keeps cryo's own limit.
                    max_concurrent_requests: nonzero(self.cfg.max_concurrent_requests)
                        .or(defaults.max_concurrent_requests),
                    max_response_bytes: nonzero(self.cfg.max_collection_bytes)
                        .filter(|_| takes_response_cap(&self.rpc))
                        .map(|max| usize::try_from(max).unwrap_or(usize::MAX)),
                    ..defaults
                };
                let label = format!(
                    "connecting to the execution node at {}",
                    xatu_common::redact::origin(&self.rpc)
                );
                // The connection asks the node for its chain id, which can hang on a node that
                // accepts the connection and then stalls, with every deriver waiting behind it.
                guarded(
                    &label,
                    self.cfg.timeout,
                    self.runtime.spawn(Source::connect(options)),
                )
                .await?
                .map(Arc::new)
                .map_err(|e| anyhow!("{}", rpc_message(&e, &self.rpc)))
                .with_context(|| format!("{label} failed"))
            })
            .await
    }

    /// The source a collector makes its requests through: the shared connection and rate limit,
    /// with a semaphore of its own holding `maxConcurrentRequests` permits. cryo holds a request's
    /// permit until its whole response body has arrived, and tokio's semaphore hands permits out in
    /// arrival order, so on one semaphore the state read derivers, whose responses run to
    /// megabytes, hold nearly every permit and a deriver with small responses waits behind each
    /// of their ranges.
    async fn source_for(&self, share: &'static str) -> Result<Arc<Source>> {
        let source = self.source().await?;
        let shares = self
            .shares
            .get_or_init(|| async {
                let collectors: BTreeSet<&'static str> = self.collected.iter().map(|d| share_of(d)).collect();
                let in_flight = nonzero(self.cfg.max_concurrent_requests)
                    .or(SourceOptions::default().max_concurrent_requests);
                collectors
                    .into_iter()
                    .map(|share| {
                        let semaphore = in_flight.map(|permits| {
                            Semaphore::new(
                                usize::try_from(permits)
                                    .unwrap_or(usize::MAX)
                                    .min(Semaphore::MAX_PERMITS),
                            )
                        });
                        let source = Source {
                            semaphore: Arc::new(semaphore),
                            ..Source::clone(source)
                        };
                        (share, Arc::new(source))
                    })
                    .collect()
            })
            .await;
        Ok(shares.get(share).map_or_else(|| Arc::clone(source), Arc::clone))
    }
}

/// The six block access list datasets come from one collection, so they draw on one budget.
const BLOCK_ACCESS_LIST_SHARE: &str = "block_access_lists";

fn share_of(dataset: &Dataset) -> &'static str {
    match dataset.collect {
        Collect::Scalar => dataset.cryo_name,
        Collect::BlockAccessList => BLOCK_ACCESS_LIST_SHARE,
    }
}

/// Awaits a collection, logging the range at debug as it starts and finishes and at info every
/// [`STILL_COLLECTING`] it runs, with the response bytes the node has sent it so far.
async fn reporting<T>(
    dataset: &str,
    from: u64,
    to: u64,
    budget: &ResponseBudget,
    collection: impl Future<Output = T>,
) -> T {
    let started = tokio::time::Instant::now();
    tracing::debug!(module = "cryo", dataset, from, to, "Collecting block range");
    let mut still = tokio::time::interval_at(started + STILL_COLLECTING, STILL_COLLECTING);
    still.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let mut collection = std::pin::pin!(collection);
    let out = loop {
        tokio::select! {
            out = &mut collection => break out,
            _ = still.tick() => tracing::info!(
                module = "cryo",
                dataset,
                from,
                to,
                elapsed = xatu_common::duration::format(started.elapsed()),
                received_bytes = budget.received(),
                "Still collecting block range"
            ),
        }
    };
    tracing::debug!(
        module = "cryo",
        dataset,
        from,
        to,
        elapsed = xatu_common::duration::format(started.elapsed()),
        received_bytes = budget.received(),
        "Finished collecting block range"
    );
    out
}

/// Awaits one piece of cryo's work, so that work which hangs or panics fails the range that asked
/// for it and leaves the deriver to retry. Dropping the returned future cancels the work with it.
async fn guarded<T>(label: &str, timeout: Duration, task: AbortOnDropHandle<T>) -> Result<T> {
    tokio::time::timeout(timeout, task)
        .await
        .map_err(|_| {
            anyhow!(
                "{label} did not finish within {}",
                xatu_common::duration::format(timeout)
            )
        })?
        .map_err(|e| match e.try_into_panic() {
            Ok(payload) => anyhow!("{label} panicked: {}", panicked(&*payload)),
            Err(e) => anyhow!("{label} was cancelled: {e}"),
        })
}

/// One block range of one dataset, with the columns the dataset maps. Binary columns come back
/// hex-encoded and u256 columns as their decimal string, which is what the events carry.
///
/// The datatype's own sort columns are what the cryo CLI passed, and without them `collect` hands
/// back the blocks of a range in the order their requests finished. `internal_index` counts the
/// rows of one block and transaction, so arrival order would decide which row got which index and
/// re-deriving a range could stamp a different one.
fn query(dataset: &str, columns: &[&str], from: u64, to: u64) -> Result<Query> {
    let datatype = datatype_of(dataset)?;
    Ok(Query {
        datatypes: vec![MetaDatatype::Scalar(datatype)],
        schemas: HashMap::from([(datatype, schema(datatype, dataset, columns)?)]),
        ..base_query(from, to)
    })
}

/// The enabled block access list datasets in one query, so cryo answers them from one
/// `eth_getBlockAccessList` per block instead of one per dataset. Only the enabled ones, because
/// cryo fetches the block itself as well when a schema asks for a transaction index or hash.
fn block_access_list_query(
    collected: &[&'static Dataset],
    from: u64,
    to: u64,
) -> Result<(MetaDatatype, Partition, Query)> {
    let mut schemas = HashMap::new();
    for dataset in block_access_list_datasets(collected) {
        let datatype = datatype_of(dataset.cryo_name)?;
        schemas.insert(datatype, schema(datatype, dataset.cryo_name, &dataset.columns())?);
    }
    let query = Query {
        datatypes: vec![MetaDatatype::Multi(MultiDatatype::BlockAccessLists)],
        schemas,
        ..base_query(from, to)
    };
    let partition = partition(from, to);
    Ok((
        MetaDatatype::Multi(MultiDatatype::BlockAccessLists),
        partition,
        query,
    ))
}

fn block_access_list_datasets<'a>(
    collected: &'a [&'static Dataset],
) -> impl Iterator<Item = &'static Dataset> + 'a {
    collected
        .iter()
        .copied()
        .filter(|d| matches!(d.collect, Collect::BlockAccessList))
}

fn datatype_of(dataset: &str) -> Result<Datatype> {
    Datatype::from_str(dataset).map_err(|e| anyhow!("unknown cryo dataset {dataset}: {e}"))
}

fn schema(datatype: Datatype, dataset: &str, columns: &[&str]) -> Result<Table> {
    datatype
        .table_schema(
            &[U256Type::String],
            &ColumnEncoding::Hex,
            &None,
            &None,
            &Some(columns.iter().map(|c| (*c).to_string()).collect()),
            Some(datatype.default_sort()),
            None,
        )
        .map_err(|e| anyhow!("cryo dataset {dataset} rejected its columns: {e}"))
}

fn partition(from: u64, to: u64) -> Partition {
    Partition {
        block_numbers: Some(vec![BlockChunk::Range(from, to)]),
        ..Partition::default()
    }
}

fn base_query(from: u64, to: u64) -> Query {
    Query {
        datatypes: Vec::new(),
        schemas: HashMap::new(),
        time_dimension: TimeDimension::Blocks,
        partitions: vec![partition(from, to)],
        partitioned_by: vec![Dim::BlockNumber],
        exclude_failed: false,
        js_tracer: None,
        labels: QueryLabels {
            align: false,
            reorg_buffer: 0,
        },
    }
}

/// cryo tells a range it will never serve, and one whose answers will never fit, apart from one
/// that failed, so the deriver can skip or split the first two and retry the third.
fn failure(e: &cryo_freeze::CollectError, rpc: &str) -> anyhow::Error {
    let message = rpc_message(e, rpc);
    match e {
        cryo_freeze::CollectError::DataUnavailable(_) => anyhow::Error::new(Unavailable(message)),
        cryo_freeze::CollectError::TooLarge(_) => anyhow::Error::new(TooLarge(message)),
        _ => anyhow!("{message}"),
    }
}

/// Whether cryo connects to `rpc` over HTTP, the only transport it caps a single response on. It
/// refuses a cap for a WebSocket or IPC endpoint, and reads an address it does not recognise as
/// HTTP.
#[expect(
    clippy::case_sensitive_file_extension_comparisons,
    reason = "cryo tells an IPC path by this exact suffix"
)]
fn takes_response_cap(rpc: &str) -> bool {
    !(rpc.starts_with("ws") || rpc.ends_with(".ipc"))
}

fn nonzero(value: u64) -> Option<u64> {
    (value > 0).then_some(value)
}

fn panicked(payload: &(dyn std::any::Any + Send)) -> &str {
    payload
        .downcast_ref::<&str>()
        .copied()
        .or_else(|| payload.downcast_ref::<String>().map(String::as_str))
        .unwrap_or("no message")
}

/// The longest node error that is logged. alloy quotes the whole body of a response it could not
/// read, which is as long as the node makes it.
const MAX_RPC_MESSAGE: usize = 4096;

// The RPC address can carry credentials in its userinfo, path or query, and the transport errors
// cryo passes through quote the URL they failed on.
fn rpc_message(e: &dyn std::fmt::Display, rpc: &str) -> String {
    let mut out = e.to_string().replace(rpc, &xatu_common::redact::origin(rpc));
    if let Ok(url) = reqwest::Url::parse(rpc) {
        let secrets = [
            url.username().to_string(),
            percent_decode(url.username()),
            url.password().unwrap_or_default().to_string(),
            url.password().map_or_else(String::new, percent_decode),
            url.path().trim_start_matches('/').to_string(),
            url.query().unwrap_or_default().to_string(),
        ];
        for secret in secrets.iter().filter(|s| !s.is_empty()) {
            out = out.replace(secret.as_str(), "xxxxx");
        }
    }
    if out.len() > MAX_RPC_MESSAGE {
        let end = out.floor_char_boundary(MAX_RPC_MESSAGE);
        out.truncate(end);
        out.push('…');
    }
    out
}

fn percent_decode(s: &str) -> String {
    percent_encoding::percent_decode_str(s)
        .decode_utf8_lossy()
        .into_owned()
}

#[cfg(test)]
pub(crate) mod tests {
    use std::collections::HashSet;

    use super::*;
    use crate::execution::{datasets::ALL, rows::Kind};
    use cryo_freeze::ColumnType;
    use xatu_proto::xatu as x;

    fn spawn<T: Send + 'static>(task: impl Future<Output = T> + Send + 'static) -> AbortOnDropHandle<T> {
        AbortOnDropHandle::new(tokio::spawn(task))
    }

    fn scopeguard(on_drop: impl FnOnce()) -> impl Drop {
        struct Guard<F: FnOnce()>(Option<F>);
        impl<F: FnOnce()> Drop for Guard<F> {
            fn drop(&mut self) {
                if let Some(f) = self.0.take() {
                    f();
                }
            }
        }
        Guard(Some(on_drop))
    }

    fn dataset(cryo_name: &str) -> &'static Dataset {
        ALL.iter().find(|d| d.cryo_name == cryo_name).unwrap()
    }

    #[test]
    fn every_dataset_asks_cryo_for_columns_it_has() {
        for dataset in &ALL {
            query(dataset.cryo_name, &dataset.columns(), 5, 6)
                .unwrap_or_else(|e| panic!("{}: {e:#}", dataset.cryo_name));
        }
    }

    // A dataset names each column once and `Dataset::columns` asks cryo for exactly that list,
    // so a column it maps but never asked for is no longer representable. What is still
    // representable is naming a u256 column with the wrong `Kind`: cryo renames it to
    // `<column>_string` when it is asked for as a string, and `rows::read` would then look for a
    // column the frame does not have, which is `Col::Missing` and reads as an empty value rather
    // than an error. So the kinds are checked against what cryo says each column holds.
    #[test]
    fn every_dataset_names_its_u256_columns_as_u256() {
        for dataset in &ALL {
            let datatype = datatype_of(dataset.cryo_name).unwrap();
            let schema = schema(datatype, dataset.cryo_name, &dataset.columns()).unwrap();
            for (name, kind) in dataset.fields {
                let column = schema
                    .column_type(name)
                    .unwrap_or_else(|| panic!("{} asked for {name} and got nothing", dataset.cryo_name));
                assert_eq!(
                    column == ColumnType::UInt256,
                    *kind == Kind::U256,
                    "{} declares {name} as {kind:?} while cryo holds it as {column:?}",
                    dataset.cryo_name
                );
            }
        }
    }

    #[test]
    fn an_unknown_dataset_is_rejected() {
        let err = query("not_a_dataset", &[], 5, 6).err().unwrap();
        assert!(err.to_string().starts_with("unknown cryo dataset not_a_dataset"));
    }

    #[test]
    fn a_column_cryo_does_not_have_is_rejected() {
        let err = query("blocks", &["block_number", "nope"], 5, 6).err().unwrap();
        assert!(
            err.to_string()
                .starts_with("cryo dataset blocks rejected its columns")
        );
    }

    #[test]
    fn leaves_out_the_rpc_credentials() {
        let rpc = "https://USERSECRET:P4SS%21SECRET@rpc.example.com/v3/PATHSECRET?key=QUERYSECRET";
        assert_eq!(
            rpc_message(
                &"error sending request for url (https://USERSECRET:P4SS%21SECRET@rpc.example.com/v3/PATHSECRET?key=QUERYSECRET): auth P4SS!SECRET for USERSECRET, then P4SS%21SECRET",
                rpc,
            ),
            "error sending request for url (https://rpc.example.com): auth xxxxx for xxxxx, then xxxxx"
        );
        assert_eq!(rpc_message(&"plain", "http://127.0.0.1:8545"), "plain");
    }

    #[test]
    fn a_node_cannot_make_an_error_line_as_long_as_its_response() {
        let rpc = "https://rpc.example.com/PATHSECRET";
        let body = format!(
            "{}PATHSECRET{}",
            "a".repeat(MAX_RPC_MESSAGE - 6),
            "é".repeat(1 << 20)
        );

        assert_eq!(
            rpc_message(&body, rpc),
            format!("{}xxxxx…", "a".repeat(MAX_RPC_MESSAGE - 6))
        );
    }

    #[tokio::test]
    async fn a_panic_inside_cryo_fails_only_that_range() {
        let err = guarded(
            "cryo blocks [5:6]",
            Duration::from_secs(30),
            spawn(async { panic!("index out of bounds") }),
        )
        .await
        .err()
        .unwrap();

        assert_eq!(err.to_string(), "cryo blocks [5:6] panicked: index out of bounds");
    }

    #[tokio::test]
    async fn a_cancelled_collection_drops_the_work_behind_it() {
        use std::sync::atomic::{AtomicBool, Ordering::SeqCst};

        let collecting = Arc::new(AtomicBool::new(false));
        let dropped = Arc::new(AtomicBool::new(false));
        let (started, ended) = (Arc::clone(&collecting), Arc::clone(&dropped));
        let step = tokio::spawn(async move {
            let collection = spawn(async move {
                let _work = scopeguard(move || ended.store(true, SeqCst));
                started.store(true, SeqCst);
                std::future::pending::<()>().await;
            });
            guarded("cryo blocks [5:6]", Duration::from_secs(3600), collection).await
        });
        while !collecting.load(SeqCst) {
            tokio::task::yield_now().await;
        }

        step.abort();
        assert!(step.await.unwrap_err().is_cancelled());

        tokio::time::timeout(Duration::from_secs(5), async {
            while !dropped.load(SeqCst) {
                tokio::task::yield_now().await;
            }
        })
        .await
        .expect("the collection outlived the step that asked for it");
    }

    #[tokio::test(start_paused = true)]
    async fn a_collection_past_the_timeout_fails_its_range() {
        let err = guarded(
            "cryo blocks [5:6]",
            Duration::from_secs(1),
            spawn(tokio::time::sleep(Duration::from_secs(5))),
        )
        .await
        .err()
        .unwrap();

        assert_eq!(err.to_string(), "cryo blocks [5:6] did not finish within 1s");
    }

    #[tokio::test]
    #[ignore = "needs an execution node at XATU_EL_TEST_RPC"]
    async fn collects_a_real_block_range_into_events() {
        let rpc = std::env::var("XATU_EL_TEST_RPC").unwrap();
        let runner = Runner::new(CryoConfig::default(), rpc, ALL.iter().collect()).unwrap();
        let blocks = dataset("blocks");

        let frame = runner.collect(blocks, 1_000_000, 1_000_001).await.unwrap();

        let frame = frame.get(blocks.cryo_name).unwrap();
        let rows = blocks.read(frame).unwrap();
        let payloads = blocks.payloads(&rows, 100);
        let [xatu_proto::xatu::decorated_event::Data::ExecutionCanonicalBlock(collected)] =
            payloads.as_slice()
        else {
            unreachable!("blocks payload");
        };
        let numbers: Vec<u64> = collected.blocks.iter().map(|b| b.block_number).collect();
        assert_eq!(numbers, vec![1_000_000, 1_000_001]);
        for block in &collected.blocks {
            assert_eq!(block.block_hash.len(), 66, "{}", block.block_hash);
            assert!(block.block_hash.starts_with("0x"), "{}", block.block_hash);
            assert!(block.block_date_time.is_some_and(|t| t.seconds > 0));
            assert!(block.gas_limit.is_some_and(|v| v.value > 0));
        }
    }

    // The columns of a typed transaction are only filled when the dataset asks cryo for them, and
    // a column it maps but never asks for reads as empty rather than failing, so this collects a
    // mainnet block that carries blobs, EIP-7702 authorisations and EIP-2930 access lists and
    // checks they arrived. XATU_EL_MAINNET_TEST_RPC because the block number is a mainnet one.
    #[tokio::test]
    #[ignore = "needs a mainnet execution node at XATU_EL_MAINNET_TEST_RPC"]
    async fn collects_the_typed_fields_of_real_transactions() {
        use xatu_proto::xatu::decorated_event::Data as D;

        let rpc = std::env::var("XATU_EL_MAINNET_TEST_RPC").unwrap();
        let runner = Runner::new(CryoConfig::default(), rpc, ALL.iter().collect()).unwrap();
        let transactions = dataset("transactions");

        let frames = runner
            .collect(transactions, 26_577_800, 26_577_800)
            .await
            .unwrap();
        let rows = transactions.read(frames.get("transactions").unwrap()).unwrap();
        let collected: Vec<x::ExecutionTransaction> = transactions
            .payloads(&rows, 10_000)
            .into_iter()
            .flat_map(|payload| match payload {
                D::ExecutionCanonicalTransaction(payload) => payload.transactions,
                _ => Vec::new(),
            })
            .collect();

        let blobs: Vec<&x::ExecutionTransaction> =
            collected.iter().filter(|t| t.transaction_type == 3).collect();
        assert!(!blobs.is_empty(), "no type 3 transaction in the block");
        for transaction in blobs {
            assert!(transaction.max_fee_per_blob_gas.is_some());
            assert_ne!(transaction.blob_versioned_hashes.len(), 0);
            assert!(
                transaction
                    .blob_versioned_hashes
                    .iter()
                    .all(|hash| hash.len() == 66)
            );
        }

        let authorised: Vec<&x::ExecutionTransaction> =
            collected.iter().filter(|t| t.transaction_type == 4).collect();
        assert!(!authorised.is_empty(), "no type 4 transaction in the block");
        for transaction in authorised {
            assert_ne!(transaction.authorization_list.len(), 0);
            for entry in &transaction.authorization_list {
                assert_eq!(entry.address.len(), 42);
                assert_ne!(entry.chain_id, "");
            }
        }

        let with_access_list: Vec<&x::ExecutionTransaction> = collected
            .iter()
            .filter(|t| t.n_access_list_addresses.is_some_and(|n| n.value > 0))
            .collect();
        assert!(!with_access_list.is_empty(), "no access list in the block");
        for transaction in with_access_list {
            let addresses = transaction.access_list_addresses.len();
            assert_eq!(
                transaction.n_access_list_addresses.map(|n| n.value as usize),
                Some(addresses)
            );
            assert_eq!(transaction.access_list_storage_key_counts.len(), addresses);
            let keys: u32 = transaction.access_list_storage_key_counts.iter().sum();
            assert_eq!(transaction.access_list_storage_keys.len(), keys as usize);
        }
        // A transaction type that signs no access list leaves the count unset, which is not the
        // same as a typed transaction that signs an empty one.
        assert!(
            collected
                .iter()
                .any(|t| t.transaction_type == 0 && t.n_access_list_addresses.is_none())
        );
    }

    #[tokio::test]
    #[ignore = "needs an execution node at XATU_EL_TEST_RPC"]
    async fn collects_real_receipts_and_withdrawals_into_events() {
        use xatu_proto::xatu::decorated_event::Data as D;

        let rpc = std::env::var("XATU_EL_TEST_RPC").unwrap();
        let block = head_block(&rpc).await - 64;
        let runner = Runner::new(CryoConfig::default(), rpc, ALL.iter().collect()).unwrap();

        let receipts = dataset("receipts");
        let frames = runner.collect(receipts, block, block).await.unwrap();
        let rows = receipts.read(frames.get("receipts").unwrap()).unwrap();
        let payloads = receipts.payloads(&rows, 10_000);
        let [D::ExecutionCanonicalReceipts(payload)] = payloads.as_slice() else {
            unreachable!("receipts payload");
        };
        assert!(!payload.receipts.is_empty(), "block {block} has no receipts");
        // cumulative_gas_used accumulates across the block, which is the field the transaction
        // table cannot give, so it rises with the transaction index and ends at the block's gas.
        let cumulative: Vec<u64> = payload.receipts.iter().map(|r| r.cumulative_gas_used).collect();
        assert!(
            cumulative.windows(2).all(|pair| pair[0] <= pair[1]),
            "cumulative gas does not rise with the transaction index: {cumulative:?}"
        );
        let gas: u64 = payload.receipts.iter().map(|r| r.gas_used).sum();
        assert_eq!(cumulative.last().copied(), Some(gas));
        assert!(payload.receipts.iter().all(|r| r.logs_bloom.len() == 514));

        let withdrawals = dataset("withdrawals");
        let frames = runner.collect(withdrawals, block, block).await.unwrap();
        let rows = withdrawals.read(frames.get("withdrawals").unwrap()).unwrap();
        for payload in withdrawals.payloads(&rows, 10_000) {
            let D::ExecutionCanonicalWithdrawals(payload) = payload else {
                unreachable!("withdrawals payload");
            };
            assert!(payload.withdrawals.iter().all(|w| w.block_number == block));
            assert!(payload.withdrawals.iter().all(|w| w.address.len() == 42));
        }
    }

    // After EIP-8037 a block's gas_used is the larger of the two dimension sums while a receipt
    // charges one figure that is neither, so nothing per transaction is asserted and the sums are
    // checked against the header's gas_used. Before the fork a node reports no split at all, and this checks that case too,
    // because that is what a node serves today and an absent dimension must not read as zero.
    #[tokio::test]
    #[ignore = "needs a node serving debug_traceBlockByNumber at XATU_EL_TRACE_TEST_RPC"]
    async fn collects_the_real_gas_split_of_a_block() {
        use xatu_proto::xatu::decorated_event::Data as D;

        let rpc = std::env::var("XATU_EL_TRACE_TEST_RPC").unwrap();
        let block = head_block(&rpc).await - 64;
        let runner = Runner::new(CryoConfig::default(), rpc, ALL.iter().collect()).unwrap();
        let gas = dataset("gas_dimensions");

        let frames = runner.collect(gas, block, block).await.unwrap();
        let rows = gas.read(frames.get("gas_dimensions").unwrap()).unwrap();
        let payloads = gas.payloads(&rows, 10_000);
        let [D::ExecutionCanonicalTransactionGas(payload)] = payloads.as_slice() else {
            unreachable!("transaction gas payload");
        };
        assert_ne!(
            payload.transaction_gas.len(),
            0,
            "block {block} has no transactions"
        );

        let mut execution = 0u128;
        let mut state = 0u128;
        let mut receipts = 0u128;
        let mut split = 0;
        for transaction in &payload.transaction_gas {
            assert_eq!(transaction.block_number, block);
            assert_eq!(transaction.transaction_hash.len(), 66);
            receipts += u128::from(transaction.gas_used);
            let Some(used) = transaction.execution_gas_used.as_ref() else {
                // A node that reports no split reports none of the four, rather than zeros.
                assert!(
                    transaction.state_gas_used.is_none()
                        && transaction.gas_refund.is_none()
                        && transaction.state_gas_refund.is_none()
                );
                continue;
            };
            split += 1;
            execution += u128::from(used.value);
            state += u128::from(transaction.state_gas_used.unwrap().value);
        }
        assert_ne!(receipts, 0, "no transaction charged any gas");

        if split == 0 {
            // A chain before EIP-8037.
            return;
        }
        assert_eq!(
            split,
            payload.transaction_gas.len(),
            "some transactions of a post-fork block reported no split"
        );
        // The block charges the larger of the two sums. Nothing per transaction is asserted: the
        // receipt's gas is the execution dimension less its refund, or the EIP-7623 calldata
        // floor where that binds, and a refund can exceed a dimension, so only the block-level
        // identity holds whatever the transactions did.
        let blocks = dataset("blocks");
        let frames = runner.collect(blocks, block, block).await.unwrap();
        let rows = blocks.read(frames.get("blocks").unwrap()).unwrap();
        let payloads = blocks.payloads(&rows, 10);
        let [D::ExecutionCanonicalBlock(header)] = payloads.as_slice() else {
            unreachable!("blocks payload");
        };
        assert_eq!(
            header.blocks[0].gas_used.map(|v| u128::from(v.value)),
            Some(execution.max(state)),
            "the header's gas_used is not max({execution}, {state})"
        );
    }

    #[tokio::test]
    #[ignore = "needs an execution node serving EIP-7928 block access lists at XATU_EL_TEST_RPC"]
    async fn collects_a_real_block_access_list_into_events() {
        use xatu_proto::xatu::decorated_event::Data as D;

        let rpc = std::env::var("XATU_EL_TEST_RPC").unwrap();
        // A node keeps block access lists for a window of recent blocks only, so the range has to
        // be near the head rather than a fixed height.
        let block = head_block(&rpc).await - 64;
        let runner = Runner::new(CryoConfig::default(), rpc, ALL.iter().collect()).unwrap();

        let mut accounts: Vec<(String, bool)> = Vec::new();
        let mut changed: HashSet<String> = HashSet::new();
        for dataset in block_access_list_datasets(&ALL.iter().collect::<Vec<_>>()) {
            let frames = collect_with_retry(&runner, dataset, block).await;
            let frame = frames.get(dataset.cryo_name).unwrap();
            let rows = dataset.read(frame).unwrap();
            for payload in dataset.payloads(&rows, 1000) {
                match payload {
                    D::ExecutionCanonicalBalAccounts(p) => accounts.extend(p.bal_accounts.iter().map(|a| {
                        let untouched = a.n_storage_changes == 0
                            && a.n_storage_reads == 0
                            && a.n_balance_changes == 0
                            && a.n_nonce_changes == 0
                            && a.n_code_changes == 0;
                        (a.address.clone(), untouched)
                    })),
                    D::ExecutionCanonicalBalStorageChanges(p) => {
                        changed.extend(p.bal_storage_changes.iter().map(|r| r.address.clone()));
                    }
                    D::ExecutionCanonicalBalStorageReads(p) => {
                        changed.extend(p.bal_storage_reads.iter().map(|r| r.address.clone()));
                    }
                    D::ExecutionCanonicalBalBalanceChanges(p) => {
                        changed.extend(p.bal_balance_changes.iter().map(|r| r.address.clone()));
                    }
                    D::ExecutionCanonicalBalNonceChanges(p) => {
                        changed.extend(p.bal_nonce_changes.iter().map(|r| r.address.clone()));
                    }
                    D::ExecutionCanonicalBalCodeChanges(p) => {
                        changed.extend(p.bal_code_changes.iter().map(|r| r.address.clone()));
                    }
                    other => unreachable!("{other:?} is not a block access list payload"),
                }
            }
        }

        // All six read the one eth_getBlockAccessList the first of them collected.
        runner.block_access_lists.run_pending_tasks().await;
        assert_eq!(runner.block_access_lists.entry_count(), 1);
        assert!(!changed.is_empty(), "block {block} changed nothing");
        // Every account the other five name is in the account list, and the account list also
        // holds the accounts the block only touched, which have no row anywhere else.
        let named: HashSet<&String> = accounts.iter().map(|(address, _)| address).collect();
        assert!(changed.iter().all(|address| named.contains(address)));
        let untouched: Vec<&String> = accounts
            .iter()
            .filter(|(_, untouched)| *untouched)
            .map(|(address, _)| address)
            .collect();
        assert!(
            untouched.iter().all(|address| !changed.contains(*address)),
            "an account with no change has a row in another dataset"
        );
        assert!(
            accounts.len() > changed.len(),
            "block {block}: {} accounts, {} of them with a change",
            accounts.len(),
            changed.len()
        );
    }

    // A public endpoint pools several clients and not all of them serve eth_getBlockAccessList,
    // so one request can come back as an unknown method while the next succeeds.
    async fn collect_with_retry(runner: &Runner, dataset: &'static Dataset, block: u64) -> Arc<Frames> {
        let mut last = None;
        for _ in 0..8 {
            match runner.collect(dataset, block, block).await {
                Ok(frames) => return frames,
                Err(e) => {
                    last = Some(e);
                    tokio::time::sleep(Duration::from_millis(250)).await;
                }
            }
        }
        panic!("{:#}", last.unwrap());
    }

    async fn head_block(rpc: &str) -> u64 {
        let body = serde_json::json!({"jsonrpc": "2.0", "id": 1, "method": "eth_blockNumber", "params": []});
        let response: serde_json::Value = reqwest::Client::new()
            .post(rpc)
            .json(&body)
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let hex = response["result"].as_str().unwrap();
        u64::from_str_radix(hex.trim_start_matches("0x"), 16).unwrap()
    }

    #[test]
    fn a_range_the_node_will_never_serve_is_told_apart_from_a_failure() {
        let rpc = "https://USERSECRET@rpc.example.com/PATHSECRET";
        let pruned = cryo_freeze::CollectError::DataUnavailable(
            "eth_getBlockAccessList for block 5 at https://USERSECRET@rpc.example.com/PATHSECRET".into(),
        );
        let failed = cryo_freeze::CollectError::CollectError("the node hung up".into());

        let pruned = failure(&pruned, rpc);
        let failed = failure(&failed, rpc);

        assert!(pruned.downcast_ref::<Unavailable>().is_some());
        assert!(failed.downcast_ref::<Unavailable>().is_none());
        // Whichever it is, the error leaves out the credentials in the address.
        assert!(!pruned.to_string().contains("USERSECRET"), "{pruned}");
        assert!(!pruned.to_string().contains("PATHSECRET"), "{pruned}");
    }

    #[tokio::test]
    #[ignore = "needs a tracing archive node at XATU_EL_TRACE_TEST_RPC"]
    async fn collects_real_code_diffs_into_events() {
        use xatu_proto::xatu::decorated_event::Data as D;

        let rpc = std::env::var("XATU_EL_TRACE_TEST_RPC").unwrap();
        let head = head_block(&rpc).await;
        let runner = Runner::new(CryoConfig::default(), rpc, ALL.iter().collect()).unwrap();
        let dataset = dataset("code_diffs");

        // Not every block changes an account's code, so walk back until one does.
        let mut diffs = Vec::new();
        for block in (head.saturating_sub(24)..=head.saturating_sub(16)).rev() {
            let frames = runner.collect(dataset, block, block).await.unwrap();
            let frame = frames.get(dataset.cryo_name).unwrap();
            let rows = dataset.read(frame).unwrap();
            for payload in dataset.payloads(&rows, 1000) {
                let D::ExecutionCanonicalCodeDiffs(payload) = payload else {
                    unreachable!("code diffs payload");
                };
                assert!(payload.code_diffs.iter().all(|d| d.block_number == block));
                diffs.extend(payload.code_diffs);
            }
            if !diffs.is_empty() {
                break;
            }
        }

        assert!(!diffs.is_empty(), "no block near {head} changed any code");
        for diff in &diffs {
            assert!(diff.to_value.starts_with("0x"), "{:?}", diff.to_value);
            assert!(diff.from_value.starts_with("0x"), "{:?}", diff.from_value);
            assert_eq!(diff.transaction_hash.len(), 66);
            assert!(diff.internal_index > 0);
        }
        // The index counts the code changes of one transaction, from 1.
        let mut seen: HashMap<&str, u32> = HashMap::new();
        for diff in &diffs {
            let n = seen.entry(diff.transaction_hash.as_str()).or_default();
            *n += 1;
            assert_eq!(diff.internal_index, *n);
        }
    }

    #[tokio::test]
    async fn rejects_an_inverted_range() {
        let runner = Runner::new(
            CryoConfig::default(),
            "http://127.0.0.1:1".into(),
            ALL.iter().collect(),
        )
        .unwrap();

        let err = runner.collect(dataset("blocks"), 6, 5).await.err().unwrap();

        assert_eq!(err.to_string(), "invalid range: to (5) < from (6)");
    }

    pub(crate) struct StubNode {
        pub(crate) url: String,
        pub(crate) bal_calls: Arc<std::sync::atomic::AtomicUsize>,
        /// `debug_traceBlockByNumber` calls the node has taken, none of which it ever answers.
        pub(crate) slow_calls: Arc<std::sync::atomic::AtomicUsize>,
        pub(crate) trace_calls: Arc<std::sync::atomic::AtomicUsize>,
    }

    /// A node whose `eth_getBlockAccessList` and `trace_block` answer for a block is what
    /// `answer_for` returns for it, as an error when that has a `code`.
    pub(crate) async fn stub_node(
        head: u64,
        answer_for: impl Fn(u64) -> serde_json::Value + Clone + Send + Sync + 'static,
    ) -> StubNode {
        use axum::{Json, Router, routing::post};
        use serde_json::{Value, json};
        let bal_calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let slow_calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let trace_calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let calls = Arc::clone(&bal_calls);
        let slow = Arc::clone(&slow_calls);
        let traces = Arc::clone(&trace_calls);
        let answer = move |request: Value| {
            let calls = Arc::clone(&calls);
            let slow = Arc::clone(&slow);
            let traces = Arc::clone(&traces);
            let answer_for = answer_for.clone();
            async move {
                let id = request["id"].clone();
                let block = request["params"][0]
                    .as_str()
                    .and_then(|n| u64::from_str_radix(n.trim_start_matches("0x"), 16).ok())
                    .unwrap_or_default();
                let result = match request["method"].as_str().unwrap_or_default() {
                    "eth_chainId" => json!("0x7"),
                    "eth_blockNumber" => json!(format!("{head:#x}")),
                    method @ ("eth_getBlockAccessList" | "trace_block") => {
                        if method == "trace_block" {
                            traces.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                        } else {
                            calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                            tokio::time::sleep(Duration::from_millis(100)).await;
                        }
                        let answer = answer_for(block);
                        if answer.get("code").is_some() {
                            return json!({"jsonrpc": "2.0", "id": id, "error": answer});
                        }
                        answer
                    }
                    "eth_getLogs" => {
                        let from = request["params"][0]["fromBlock"]
                            .as_str()
                            .and_then(|n| u64::from_str_radix(n.trim_start_matches("0x"), 16).ok())
                            .unwrap_or_default();
                        answer_for(from)
                    }
                    "debug_traceBlockByNumber" => {
                        slow.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                        std::future::pending::<()>().await;
                        unreachable!()
                    }
                    "eth_getBlockByNumber" => {
                        let zero = format!("0x{:064x}", 0);
                        json!({
                            "hash": format!("0x{block:064x}"), "parentHash": zero, "sha3Uncles": zero,
                            "miner": format!("0x{:040x}", 0), "stateRoot": zero, "transactionsRoot": zero,
                            "receiptsRoot": zero, "logsBloom": format!("0x{}", "0".repeat(512)),
                            "difficulty": "0x0", "number": format!("{block:#x}"), "gasLimit": "0x1",
                            "gasUsed": "0x0", "timestamp": "0x1", "extraData": "0x", "mixHash": zero,
                            "nonce": "0x0000000000000000", "baseFeePerGas": "0x1", "uncles": [],
                            "transactions": [], "size": "0x1"
                        })
                    }
                    other => {
                        return json!({"jsonrpc": "2.0", "id": id, "error": {"code": -32601, "message": other}});
                    }
                };
                json!({"jsonrpc": "2.0", "id": id, "result": result})
            }
        };
        let app = Router::new().route(
            "/",
            post(move |Json(request): Json<Value>| {
                let answer = answer.clone();
                async move { Json(answer(request).await) }
            }),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, app).await });
        StubNode {
            url,
            bal_calls,
            slow_calls,
            trace_calls,
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_deriver_whose_responses_never_finish_leaves_the_others_their_requests() {
        let node = stub_node(1_000, |_| serde_json::json!([])).await;
        let cfg = CryoConfig {
            max_concurrent_requests: 2,
            ..CryoConfig::default()
        };
        let runner = Arc::new(
            Runner::new(
                cfg,
                node.url.clone(),
                vec![dataset("blocks"), dataset("storage_reads")],
            )
            .unwrap(),
        );
        let stuck = {
            let runner = Arc::clone(&runner);
            tokio::spawn(async move {
                runner
                    .collect(dataset("storage_reads"), 100, 149)
                    .await
                    .map(|_| ())
            })
        };
        let slow_calls = || node.slow_calls.load(std::sync::atomic::Ordering::SeqCst);
        tokio::time::timeout(Duration::from_secs(10), async {
            while slow_calls() < 2 {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .unwrap();
        tokio::time::sleep(Duration::from_millis(200)).await;
        assert_eq!(
            slow_calls(),
            2,
            "the storage reads took more requests than their own budget"
        );

        let blocks = tokio::time::timeout(Duration::from_secs(10), runner.collect(dataset("blocks"), 1, 20))
            .await
            .expect("the blocks waited behind the storage reads' requests")
            .unwrap();
        assert_eq!(blocks.get("blocks").unwrap().dataframe().height(), 20);
        stuck.abort();
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_contract_carries_the_hash_of_its_init_code_and_the_hash_of_its_code() {
        let node = stub_node(1_000, |block| {
            serde_json::json!([{
                "action": {
                    "from": format!("0x{:040x}", 0xfac),
                    "gas": "0x10000",
                    "init": "0x3d602d80600a3d3981f3363d3d373d3d3d363d73fe02a32cbe0cb9ad9a945576a5bb53a3c123a3a35af43d82803e903d91602b57fd5bf3",
                    "value": "0x0",
                    "creationMethod": "create"
                },
                "blockHash": format!("0x{block:064x}"),
                "blockNumber": block,
                "result": {
                    "address": format!("0x{:040x}", 0xc0de),
                    "code": "0x363d3d373d3d3d363d73fe02a32cbe0cb9ad9a945576a5bb53a3c123a3a35af43d82803e903d91602b57fd5bf3",
                    "gasUsed": "0x1"
                },
                "subtraces": 0,
                "traceAddress": [],
                "transactionHash": format!("0x{:064x}", 0x7a),
                "transactionPosition": 0,
                "type": "create"
            }])
        })
        .await;
        let contracts = dataset("contracts");
        let runner = Runner::new(CryoConfig::default(), node.url.clone(), vec![contracts]).unwrap();

        let frames = runner.collect(contracts, 10, 10).await.unwrap();

        let rows = contracts.read(frames.get(contracts.cryo_name).unwrap()).unwrap();
        let payloads = contracts.payloads(&rows, 100);
        let [x::decorated_event::Data::ExecutionCanonicalContracts(payload)] = payloads.as_slice() else {
            unreachable!("contracts payload");
        };
        let [contract] = payload.contracts.as_slice() else {
            unreachable!("one contract");
        };
        assert_eq!(
            contract.init_code_hash,
            "0x269179116bc54c44db2053d1b6076ac2eacd45b921cf397525f967ff87095344"
        );
        assert_eq!(
            contract.code_hash,
            "0xf51217697e54d3e7c4d961223d0ec7a0f4962b08eb43d9e27c22df8e30b6b3e1"
        );
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn derivers_that_collect_a_range_together_count_as_one_collection_and_five_shared() {
        let node = stub_node(1_000, |_| serde_json::json!([])).await;
        let bal: Vec<&'static Dataset> = ALL
            .iter()
            .filter(|d| matches!(d.collect, Collect::BlockAccessList))
            .collect();
        let runner = Arc::new(Runner::new(CryoConfig::default(), node.url.clone(), bal.clone()).unwrap());
        runner.head_block().await.unwrap();
        let shared = || BLOCK_ACCESS_LIST_COLLECTIONS.with_label_values(&["true"]).get();
        let before = shared();

        let tasks: Vec<_> = bal
            .into_iter()
            .map(|dataset| {
                let runner = Arc::clone(&runner);
                tokio::spawn(async move { runner.collect(dataset, 10_010, 10_019).await.map(|_| ()) })
            })
            .collect();
        for task in tasks {
            task.await.unwrap().unwrap();
        }

        assert_eq!(node.bal_calls.load(std::sync::atomic::Ordering::SeqCst), 10);
        assert_eq!(shared() - before, 5.0);
    }
}
