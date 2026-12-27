//! Persistent, validated cache for every bounded historical market-data fetch.
//!
//! Data is stored in bounded time buckets so a later request can reuse an arbitrary
//! prefix/suffix and fetch only genuine coverage gaps. Every value has a schema
//! marker and checksum; decoded records are also validated semantically before
//! they are allowed back into the chart.

use data::chart::{
    gex::{
        GammaVegaMetrics, GexExpiryFilter, GexExpiryStrike, GexGammaProvenance, GexGammaSource,
        GexScenarioPoint, GexSignModel, GexSnapshot, GexStrike, IntrinsicStressMetrics,
    },
    kline::{BubbleCandidate, BubbleVolumeSummary},
};
use exchange::{
    Kline, OpenInterest, TickerInfo, Timeframe, Trade, UnixMs, Volume,
    options::{
        OptionsProvider, OptionsUnderlying, derive::DeriveMakerTrade,
        gex_monitor::GexProxyHistoryPoint,
    },
};
use redb::{Database, ReadableDatabase, ReadableTable, TableDefinition, TableError};
use serde::{Serialize, de::DeserializeOwned};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::{
    Arc, Condvar, Mutex, OnceLock,
    atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering},
    mpsc,
};
use std::time::{Duration, Instant};

// v3 invalidates v2 coverage records that could mark future/empty trade ranges
// and discontinuous kline ranges as complete. Those records can suppress the
// footprint and reconnect backfill even though the underlying data is missing.
const CACHE_SCHEMA: u64 = 3;
const CACHE_MAGIC: &[u8; 8] = b"FSCACHE1";
const HEADER_LEN: usize = 8 + 8 + 8 + 4;
const HOURLY_BUCKET_MS: u64 = 60 * 60 * 1_000;
const TRADE_BUCKET_MS: u64 = 60 * 1_000;
const MAX_BLOB_BYTES: usize = 512 * 1024 * 1024;
const MAX_RECORDS_PER_BUCKET: usize = 5_000_000;
const SCHEMA_KEY: &str = "market-data-cache-schema";
const CACHE_WORKER_QUEUE_CAPACITY: usize = 256;
const CACHE_WORKER_MAX_BYTES: usize = 64 * 1024 * 1024;
const CACHE_CONTROL_WAITERS: usize = 8;
const CACHE_WARN_INTERVAL: Duration = Duration::from_secs(1);
/// Bounded time budget for draining pending cache work at exit or restart.
pub(crate) const CACHE_WORKER_SHUTDOWN_TIMEOUT: Duration = Duration::from_secs(3);

/// Monotonic generation bumped whenever cached data is invalidated.
static CACHE_EPOCH: AtomicU64 = AtomicU64::new(0);

#[cfg(test)]
pub(crate) static CACHE_EPOCH_TEST_LOCK: Mutex<()> = Mutex::new(());

const META_TABLE: TableDefinition<&str, u64> = TableDefinition::new("cache_meta_v1");
const COVERAGE_TABLE: TableDefinition<&str, &[u8]> = TableDefinition::new("cache_coverage_v1");
const KLINE_TABLE: TableDefinition<&str, &[u8]> = TableDefinition::new("klines_v1");
const TRADE_TABLE: TableDefinition<&str, &[u8]> = TableDefinition::new("trades_v1");
const OI_TABLE: TableDefinition<&str, &[u8]> = TableDefinition::new("open_interest_v1");
// V1 stored candle/price bins. V2 stores temporal/spatial smart clusters and must never decode V1.
const BUBBLE_TABLE: TableDefinition<&str, &[u8]> = TableDefinition::new("bubble_summaries_v2");
const GEX_HISTORY_TABLE: TableDefinition<&str, &[u8]> = TableDefinition::new("gex_history_v1");
const GEX_PROXY_HISTORY_TABLE: TableDefinition<&str, &[u8]> =
    TableDefinition::new("gex_proxy_history_v1");
const DERIVE_MAKER_TRADES_TABLE: TableDefinition<&str, &[u8]> =
    TableDefinition::new("derive_maker_trades_v1");

static CACHE: OnceLock<Option<MarketDataCache>> = OnceLock::new();

#[derive(Debug, Clone, Default)]
pub struct GexHistoryCacheRead {
    pub snapshots: Vec<GexSnapshot>,
    pub buckets_requested: usize,
    pub buckets_found: usize,
    pub decoded: usize,
    pub valid: usize,
    pub discarded: usize,
    pub deduplicated: usize,
    pub corrupt_buckets: usize,
}

/// Cached records plus the half-open intervals which still require the network.
#[derive(Debug)]
pub struct CacheSlice<T> {
    pub records: Vec<T>,
    pub gaps: Vec<(UnixMs, UnixMs)>,
}

impl<T> CacheSlice<T> {
    fn miss(from: UnixMs, to_exclusive: UnixMs) -> Self {
        Self {
            records: Vec::new(),
            gaps: if from < to_exclusive {
                vec![(from, to_exclusive)]
            } else {
                Vec::new()
            },
        }
    }

    pub fn is_complete(&self) -> bool {
        self.gaps.is_empty()
    }
}

#[derive(Debug, Clone, Copy)]
enum CacheKind {
    Kline,
    Trade,
    OpenInterest,
    BubbleSummary,
}

impl CacheKind {
    fn label(self) -> &'static str {
        match self {
            Self::Kline => "kline",
            Self::Trade => "trade",
            Self::OpenInterest => "open_interest",
            Self::BubbleSummary => "bubble_summary",
        }
    }

    fn table(self) -> TableDefinition<'static, &'static str, &'static [u8]> {
        match self {
            Self::Kline => KLINE_TABLE,
            Self::Trade => TRADE_TABLE,
            Self::OpenInterest => OI_TABLE,
            Self::BubbleSummary => BUBBLE_TABLE,
        }
    }

    fn bucket_ms(self) -> u64 {
        match self {
            // Raw trades are much denser than every other dataset. Minute
            // buckets avoid repeatedly rewriting a multi-million-record hour.
            Self::Trade => TRADE_BUCKET_MS,
            Self::Kline | Self::OpenInterest | Self::BubbleSummary => HOURLY_BUCKET_MS,
        }
    }
}

#[derive(Debug, Serialize, serde::Deserialize)]
struct StoredBucket<T> {
    schema: u64,
    dataset_key: String,
    bucket_start: u64,
    records: Vec<T>,
}

#[derive(Debug, Serialize, serde::Deserialize)]
struct LegacyGexStrikeV1 {
    strike: f64,
    call_gex_1pct: f64,
    put_gex_1pct: f64,
    net_gex_1pct: f64,
    absolute_gamma_1pct: f64,
    call_open_interest: f64,
    put_open_interest: f64,
    expiration_count: usize,
}

#[derive(Debug, Serialize, serde::Deserialize)]
struct LegacyGexExpiryStrikeV1 {
    expiration: UnixMs,
    strike: f64,
    call_gex_1pct: f64,
    put_gex_1pct: f64,
    net_gex_1pct: f64,
    absolute_gamma_1pct: f64,
    call_open_interest: f64,
    put_open_interest: f64,
}

#[derive(Debug, Serialize, serde::Deserialize)]
struct LegacyGexSnapshotV1 {
    provider: OptionsProvider,
    underlying: OptionsUnderlying,
    model: GexSignModel,
    expiry_filter: GexExpiryFilter,
    source_spot: f64,
    observed_at: UnixMs,
    calculated_at: UnixMs,
    net_gex_1pct: Option<f64>,
    absolute_gex_1pct: f64,
    call_wall: Option<f64>,
    put_wall: Option<f64>,
    gamma_flip: Option<f64>,
    intrinsic_stress: IntrinsicStressMetrics,
    gamma_vega: GammaVegaMetrics,
    strikes: std::sync::Arc<[LegacyGexStrikeV1]>,
    expiry_strikes: std::sync::Arc<[LegacyGexExpiryStrikeV1]>,
    scenario_curve: std::sync::Arc<[GexScenarioPoint]>,
    scale_p95: f64,
}

impl From<LegacyGexSnapshotV1> for GexSnapshot {
    fn from(value: LegacyGexSnapshotV1) -> Self {
        Self {
            provider: value.provider,
            underlying: value.underlying,
            model: value.model,
            expiry_filter: value.expiry_filter,
            gamma_source: GexGammaSource::BlackScholesDerived,
            gamma_provenance: GexGammaProvenance::Derived,
            source_spot: value.source_spot,
            observed_at: value.observed_at,
            calculated_at: value.calculated_at,
            net_gex_1pct: value.net_gex_1pct,
            absolute_gex_1pct: value.absolute_gex_1pct,
            call_wall: value.call_wall,
            put_wall: value.put_wall,
            gamma_flip: value.gamma_flip,
            intrinsic_stress: value.intrinsic_stress,
            gamma_vega: value.gamma_vega,
            strikes: value
                .strikes
                .iter()
                .map(|strike| GexStrike {
                    strike: strike.strike,
                    call_gex_1pct: strike.call_gex_1pct,
                    put_gex_1pct: strike.put_gex_1pct,
                    net_gex_1pct: strike.net_gex_1pct,
                    absolute_gamma_1pct: strike.absolute_gamma_1pct,
                    call_open_interest: strike.call_open_interest,
                    put_open_interest: strike.put_open_interest,
                    expiration_count: strike.expiration_count,
                    gamma_provenance: GexGammaProvenance::Derived,
                })
                .collect::<Vec<_>>()
                .into(),
            expiry_strikes: value
                .expiry_strikes
                .iter()
                .map(|strike| GexExpiryStrike {
                    expiration: strike.expiration,
                    strike: strike.strike,
                    call_gex_1pct: strike.call_gex_1pct,
                    put_gex_1pct: strike.put_gex_1pct,
                    net_gex_1pct: strike.net_gex_1pct,
                    absolute_gamma_1pct: strike.absolute_gamma_1pct,
                    call_open_interest: strike.call_open_interest,
                    put_open_interest: strike.put_open_interest,
                    gamma_provenance: GexGammaProvenance::Derived,
                })
                .collect::<Vec<_>>()
                .into(),
            scenario_curve: value.scenario_curve,
            scale_p95: value.scale_p95,
            proxy: None,
        }
    }
}

#[derive(Debug, Default, Serialize, serde::Deserialize)]
struct StoredCoverage {
    schema: u64,
    dataset_key: String,
    /// Sorted, merged, half-open intervals `[from, to)`.
    intervals: Vec<(u64, u64)>,
}

trait CacheableRecord: Clone + Serialize + DeserializeOwned {
    fn timestamp(&self) -> UnixMs;
    fn is_semantically_valid(&self) -> bool;
    fn normalize(records: Vec<Self>) -> Vec<Self>;
}

impl CacheableRecord for Kline {
    fn timestamp(&self) -> UnixMs {
        self.time
    }

    fn is_semantically_valid(&self) -> bool {
        let prices_are_valid = self.open.units > 0
            && self.high.units > 0
            && self.low.units > 0
            && self.close.units > 0
            && self.high >= self.low
            && self.high >= self.open
            && self.high >= self.close
            && self.low <= self.open
            && self.low <= self.close;
        let volume_is_valid = match self.volume {
            Volume::TotalOnly(total) => total.units >= 0,
            Volume::BuySell(buy, sell) => buy.units >= 0 && sell.units >= 0,
        };
        prices_are_valid && volume_is_valid
    }

    fn normalize(records: Vec<Self>) -> Vec<Self> {
        let mut by_time = BTreeMap::new();
        for record in records {
            by_time.insert(record.time, record);
        }
        by_time.into_values().collect()
    }
}

impl CacheableRecord for Trade {
    fn timestamp(&self) -> UnixMs {
        self.time
    }

    fn is_semantically_valid(&self) -> bool {
        self.price.units > 0 && self.qty.units >= 0
    }

    fn normalize(mut records: Vec<Self>) -> Vec<Self> {
        records.sort_by_key(|trade| (trade.time, trade.id));
        let mut seen_ids = BTreeSet::new();
        records.retain(|trade| {
            // Never collapse id-less trades by value: two real executions can
            // legitimately have identical millisecond/side/price/quantity.
            trade.id.is_none_or(|id| seen_ids.insert(id))
        });
        records
    }
}

impl CacheableRecord for OpenInterest {
    fn timestamp(&self) -> UnixMs {
        self.time
    }

    fn is_semantically_valid(&self) -> bool {
        self.value.is_finite() && self.value >= 0.0
    }

    fn normalize(records: Vec<Self>) -> Vec<Self> {
        let mut by_time = BTreeMap::new();
        for record in records {
            by_time.insert(record.time, record);
        }
        by_time.into_values().collect()
    }
}

impl CacheableRecord for BubbleVolumeSummary {
    fn timestamp(&self) -> UnixMs {
        self.candle_time
    }

    fn is_semantically_valid(&self) -> bool {
        if self.candidates.len() > MAX_RECORDS_PER_BUCKET {
            return false;
        }
        if self.algorithm_version != data::chart::kline::BUBBLE_SUMMARY_ALGORITHM_VERSION {
            return false;
        }
        self.candidates.iter().all(|candidate| {
            candidate.candle_time == self.candle_time
                && candidate.vwap_price.units > 0
                && candidate.total_qty.units >= 0
                && candidate.buy_qty.units >= 0
                && candidate.sell_qty.units >= 0
                && candidate.total_qty == candidate.buy_qty + candidate.sell_qty
                && candidate.delta_qty == candidate.buy_qty - candidate.sell_qty
                && candidate.percentile_rank.is_finite()
                && candidate.importance_score.is_finite()
                && candidate.first_time <= candidate.last_time
        })
    }

    fn normalize(records: Vec<Self>) -> Vec<Self> {
        let mut by_time = BTreeMap::new();
        for record in records {
            // The newest calculation replaces a previous calculation of the
            // same candle. Callers merge partial Bubble ranges before storing.
            by_time.insert(record.candle_time, record);
        }
        by_time.into_values().collect()
    }
}

pub struct MarketDataCache {
    db: Database,
    path: PathBuf,
}

/// Lazily opens the process-wide cache. A cache failure never blocks fetching.
pub fn market_cache() -> Option<&'static MarketDataCache> {
    CACHE
        .get_or_init(|| match MarketDataCache::open() {
            Ok(cache) => {
                log::info!("CACHE Ready | path={}", cache.path.display());
                Some(cache)
            }
            Err(error) => {
                log::error!("CACHE Disabled | error={error}");
                None
            }
        })
        .as_ref()
}

pub(crate) fn current_cache_epoch() -> u64 {
    CACHE_EPOCH.load(Ordering::Acquire)
}

fn bump_cache_epoch() -> u64 {
    CACHE_EPOCH.fetch_add(1, Ordering::AcqRel).saturating_add(1)
}

pub(crate) fn estimate_records_bytes<T>(count: usize) -> usize {
    count.saturating_mul(std::mem::size_of::<T>())
}

pub(crate) fn estimate_bubble_summaries_bytes(records: &[BubbleVolumeSummary]) -> usize {
    records
        .iter()
        .map(|summary| {
            std::mem::size_of::<BubbleVolumeSummary>().saturating_add(estimate_records_bytes::<
                BubbleCandidate,
            >(
                summary.candidates.len()
            ))
        })
        .fold(0usize, usize::saturating_add)
}

pub(crate) fn estimate_proxy_points_bytes(points: &[GexProxyHistoryPoint]) -> usize {
    estimate_records_bytes::<GexProxyHistoryPoint>(points.len())
}

pub(crate) fn estimate_derive_trades_bytes(trades: &[DeriveMakerTrade]) -> usize {
    trades
        .iter()
        .map(|trade| std::mem::size_of::<DeriveMakerTrade>().saturating_add(trade.trade_id.len()))
        .fold(0usize, usize::saturating_add)
}

pub(crate) fn estimate_gex_snapshot_bytes(snapshot: &GexSnapshot) -> usize {
    std::mem::size_of::<GexSnapshot>()
        .saturating_add(estimate_records_bytes::<GexStrike>(snapshot.strikes.len()))
        .saturating_add(estimate_records_bytes::<GexExpiryStrike>(
            snapshot.expiry_strikes.len(),
        ))
        .saturating_add(estimate_records_bytes::<GexScenarioPoint>(
            snapshot.scenario_curve.len(),
        ))
}

type CacheTask = Box<dyn FnOnce() + Send + 'static>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CacheEnqueueError {
    Full,
    BudgetFull,
    Closed,
    StaleEpoch,
}

/// Classification of a stored cache record that exists but cannot be used.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CacheInvalidKind {
    /// Malformed header, checksum mismatch, decode failure, or trailing bytes.
    Corrupt,
    /// Stored payload or record schema does not match `CACHE_SCHEMA`.
    SchemaMismatch { found: u64, expected: u64 },
    /// Stored dataset key does not match the requested key.
    KeyMismatch,
    /// Stored bucket start does not match the requested bucket.
    BucketMismatch { found: u64, expected: u64 },
}

impl CacheInvalidKind {
    pub(crate) const fn label(self) -> &'static str {
        match self {
            Self::Corrupt => "Corrupt",
            Self::SchemaMismatch { .. } => "SchemaMismatch",
            Self::KeyMismatch => "KeyMismatch",
            Self::BucketMismatch { .. } => "BucketMismatch",
        }
    }
}

/// Result of one validated cache record lookup.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum CacheRecord<T> {
    Found(T),
    Missing,
    Invalid { kind: CacheInvalidKind },
}

/// A real redb/storage failure. It is never converted into `Missing` or `Invalid`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct CacheStorageError {
    operation: &'static str,
    message: String,
}

impl CacheStorageError {
    pub(crate) fn new(operation: &'static str, message: impl Into<String>) -> Self {
        Self {
            operation,
            message: message.into(),
        }
    }
}

impl std::fmt::Display for CacheStorageError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "{}: {}", self.operation, self.message)
    }
}

/// Typed failure modes for asynchronous cache reads so callers can tell an
/// empty result from a storage, queue, or worker failure.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum CacheReadError {
    QueueSaturated,
    WorkerUnavailable,
    WorkerFailed,
    CacheUnavailable,
    Storage(CacheStorageError),
}

impl CacheReadError {
    pub(crate) fn label(&self) -> &'static str {
        match self {
            Self::QueueSaturated => "QueueSaturated",
            Self::WorkerUnavailable => "WorkerUnavailable",
            Self::WorkerFailed => "WorkerFailed",
            Self::CacheUnavailable => "CacheUnavailable",
            Self::Storage(_) => "Storage",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CacheShutdownOutcome {
    NotStarted,
    Drained,
    AlreadyShutdown,
    TimedOut,
    WorkerFailed,
    WorkerUnavailable,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CacheFlushOutcome {
    NotStarted,
    Flushed,
    Closed,
    TimedOut,
    WorkerFailed,
    WorkerUnavailable,
}

enum JobCancellation {
    /// Reply jobs skip execution when the caller future is dropped before the job starts.
    Cancellable(Arc<AtomicBool>),
    /// Admitted writes execute even if the caller stops waiting; epoch checks still apply.
    Write,
}

struct ByteReservation {
    shared: Arc<WorkerShared>,
    bytes: usize,
}

impl Drop for ByteReservation {
    fn drop(&mut self) {
        self.shared
            .reserved_bytes
            .fetch_sub(self.bytes, Ordering::AcqRel);
    }
}

struct WorkerShared {
    reserved_bytes: AtomicUsize,
    #[cfg(test)]
    peak_reserved_bytes: AtomicUsize,
    max_bytes: usize,
    queue_capacity: usize,
    last_warnings: Mutex<BTreeMap<&'static str, Instant>>,
    /// Wakes control submissions waiting for a queue slot when the worker pops or finishes a job.
    queue_space: tokio::sync::Notify,
    /// Bounds the number of control submissions that wait for queue space at once.
    control_waiters: tokio::sync::Semaphore,
    /// Set when the worker loop exits, including during unwinding.
    exited: (Mutex<bool>, Condvar),
}

impl WorkerShared {
    fn reserve(self: &Arc<Self>, bytes: usize) -> Option<ByteReservation> {
        loop {
            let current = self.reserved_bytes.load(Ordering::Acquire);
            let next = current.checked_add(bytes)?;
            if next > self.max_bytes {
                return None;
            }
            if self
                .reserved_bytes
                .compare_exchange_weak(current, next, Ordering::AcqRel, Ordering::Acquire)
                .is_ok()
            {
                #[cfg(test)]
                self.peak_reserved_bytes.fetch_max(next, Ordering::AcqRel);
                return Some(ByteReservation {
                    shared: Arc::clone(self),
                    bytes,
                });
            }
        }
    }

    fn warn_limited(&self, event: &'static str, message: impl FnOnce() -> String) {
        let now = Instant::now();
        let mut warnings = self
            .last_warnings
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let allowed = warnings
            .get(event)
            .is_none_or(|last| now.saturating_duration_since(*last) >= CACHE_WARN_INTERVAL);
        if allowed {
            warnings.insert(event, now);
            drop(warnings);
            log::warn!("{}", message());
        }
    }
}

struct CacheJob {
    operation: &'static str,
    epoch: Option<u64>,
    cancellation: JobCancellation,
    task: CacheTask,
    reservation: ByteReservation,
}

struct CacheWorker {
    sender: Mutex<Option<mpsc::SyncSender<CacheJob>>>,
    join: Mutex<Option<std::thread::JoinHandle<()>>>,
    shared: Arc<WorkerShared>,
    closed: AtomicBool,
}

impl CacheWorker {
    #[cfg(test)]
    fn spawn(queue_capacity: usize, thread_name: &'static str) -> Result<Self, String> {
        Self::spawn_with_limits(queue_capacity, CACHE_WORKER_MAX_BYTES, thread_name)
    }

    fn spawn_with_limits(
        queue_capacity: usize,
        max_bytes: usize,
        thread_name: &'static str,
    ) -> Result<Self, String> {
        let capacity = queue_capacity.max(1);
        let (sender, receiver) = mpsc::sync_channel::<CacheJob>(capacity);
        let shared = Arc::new(WorkerShared {
            reserved_bytes: AtomicUsize::new(0),
            #[cfg(test)]
            peak_reserved_bytes: AtomicUsize::new(0),
            max_bytes,
            queue_capacity: capacity,
            last_warnings: Mutex::new(BTreeMap::new()),
            queue_space: tokio::sync::Notify::new(),
            control_waiters: tokio::sync::Semaphore::new(CACHE_CONTROL_WAITERS),
            exited: (Mutex::new(false), Condvar::new()),
        });
        let worker_shared = Arc::clone(&shared);
        let join = std::thread::Builder::new()
            .name(thread_name.to_string())
            .spawn(move || worker_loop(receiver, worker_shared))
            .map_err(|error| {
                log::error!("CACHE WorkerSpawnFailed | error={error}");
                error.to_string()
            })?;
        Ok(Self {
            sender: Mutex::new(Some(sender)),
            join: Mutex::new(Some(join)),
            shared,
            closed: AtomicBool::new(false),
        })
    }

    fn try_enqueue_job(
        &self,
        operation: &'static str,
        payload_bytes: usize,
        epoch: Option<u64>,
        cancellation: JobCancellation,
        task: CacheTask,
    ) -> Result<(), CacheEnqueueError> {
        if self.closed.load(Ordering::Acquire) {
            return Err(CacheEnqueueError::Closed);
        }
        if let Some(epoch) = epoch
            && epoch != current_cache_epoch()
        {
            log::debug!(
                "CACHE WriteRejected | operation={operation} epoch={epoch} current_epoch={} reason=stale_epoch",
                current_cache_epoch()
            );
            return Err(CacheEnqueueError::StaleEpoch);
        }
        let Some(reservation) = self.shared.reserve(payload_bytes) else {
            self.shared.warn_limited("budget_full", || {
                format!(
                    "CACHE WorkerBudgetFull | operation={operation} payload_bytes={payload_bytes} max_bytes={} action=shed",
                    self.shared.max_bytes
                )
            });
            return Err(CacheEnqueueError::BudgetFull);
        };
        let job = CacheJob {
            operation,
            epoch,
            cancellation,
            task,
            reservation,
        };
        let send_result = {
            let sender = self
                .sender
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let Some(sender) = sender.as_ref() else {
                return Err(CacheEnqueueError::Closed);
            };
            sender.try_send(job)
        };
        match send_result {
            Ok(()) => Ok(()),
            Err(mpsc::TrySendError::Full(job)) => {
                self.shared.warn_limited("queue_full", || {
                    format!(
                        "CACHE WorkerQueueFull | operation={operation} capacity={} action=shed",
                        self.shared.queue_capacity
                    )
                });
                drop(job);
                Err(CacheEnqueueError::Full)
            }
            Err(mpsc::TrySendError::Disconnected(job)) => {
                self.closed.store(true, Ordering::Release);
                drop(job);
                Err(CacheEnqueueError::Closed)
            }
        }
    }

    #[cfg(test)]
    fn try_enqueue(&self, task: CacheTask) -> Result<(), CacheEnqueueError> {
        self.try_enqueue_job("test", 0, None, JobCancellation::Write, task)
    }

    /// Submits a control operation, waiting for queue space without shedding.
    async fn enqueue_control_job(
        &self,
        operation: &'static str,
        epoch: Option<u64>,
        task: CacheTask,
    ) -> Result<(), CacheEnqueueError> {
        let _waiter = self
            .shared
            .control_waiters
            .acquire()
            .await
            .map_err(|_| CacheEnqueueError::Closed)?;
        let mut task = Some(task);
        loop {
            if self.closed.load(Ordering::Acquire) {
                return Err(CacheEnqueueError::Closed);
            }
            if let Some(epoch) = epoch
                && epoch != current_cache_epoch()
            {
                return Err(CacheEnqueueError::StaleEpoch);
            }
            let notified = self.shared.queue_space.notified();
            tokio::pin!(notified);
            let _ = notified.as_mut().enable();
            let job_task = task.take().expect("control task retained until accepted");
            let job = CacheJob {
                operation,
                epoch,
                cancellation: JobCancellation::Write,
                task: job_task,
                reservation: ByteReservation {
                    shared: Arc::clone(&self.shared),
                    bytes: 0,
                },
            };
            let send_result = {
                let sender = self
                    .sender
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                match sender.as_ref() {
                    Some(sender) => sender.try_send(job),
                    None => return Err(CacheEnqueueError::Closed),
                }
            };
            match send_result {
                Ok(()) => return Ok(()),
                Err(mpsc::TrySendError::Full(job)) => {
                    let CacheJob { task: job_task, .. } = job;
                    task = Some(job_task);
                    self.shared.warn_limited("control_queue_full", || {
                        format!(
                            "CACHE ControlQueueWaiting | operation={operation} capacity={} action=wait",
                            self.shared.queue_capacity
                        )
                    });
                    notified.await;
                }
                Err(mpsc::TrySendError::Disconnected(_job)) => {
                    self.closed.store(true, Ordering::Release);
                    return Err(CacheEnqueueError::Closed);
                }
            }
        }
    }

    /// Closes submissions, waits up to `timeout` for queued work to drain, and
    /// joins the worker thread when it exits in time.
    fn shutdown_with_timeout(&self, timeout: Duration) -> CacheShutdownOutcome {
        self.closed.store(true, Ordering::Release);
        self.shared.control_waiters.close();
        self.shared.queue_space.notify_waiters();
        let sender = self
            .sender
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take();
        drop(sender);

        let (exited_lock, exited_condvar) = &self.shared.exited;
        let exited = exited_lock
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let (exited, _) = exited_condvar
            .wait_timeout_while(exited, timeout, |exited| !*exited)
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let exited_done = *exited;
        drop(exited);
        if !exited_done {
            log::warn!(
                "CACHE WorkerShutdownTimeout | timeout_ms={}",
                timeout.as_millis()
            );
            return CacheShutdownOutcome::TimedOut;
        }

        let join = self
            .join
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take();
        let Some(join) = join else {
            return CacheShutdownOutcome::AlreadyShutdown;
        };
        match join.join() {
            Ok(()) => CacheShutdownOutcome::Drained,
            Err(_) => {
                log::error!("CACHE WorkerFailed | operation=shutdown");
                CacheShutdownOutcome::WorkerFailed
            }
        }
    }

    /// Drains pending jobs without closing the worker, so an in-process restart
    /// can continue to use the same cache worker.
    pub(crate) fn flush_with_timeout(&self, timeout: Duration) -> CacheFlushOutcome {
        self.flush_with_barrier(timeout, Box::new(|| {}))
    }

    fn flush_with_barrier(&self, timeout: Duration, barrier: CacheTask) -> CacheFlushOutcome {
        let deadline = Instant::now() + timeout;
        let (reply_tx, reply_rx) = mpsc::sync_channel::<()>(1);
        let task: CacheTask = Box::new(move || {
            barrier();
            let _ = reply_tx.send(());
        });
        let mut job = Some(CacheJob {
            operation: "flush",
            epoch: None,
            cancellation: JobCancellation::Write,
            task,
            reservation: ByteReservation {
                shared: Arc::clone(&self.shared),
                bytes: 0,
            },
        });
        loop {
            if self.closed.load(Ordering::Acquire) {
                return CacheFlushOutcome::Closed;
            }
            let send_result = {
                let sender = self
                    .sender
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                match sender.as_ref() {
                    Some(sender) => sender.try_send(job.take().expect("flush job retained")),
                    None => return CacheFlushOutcome::Closed,
                }
            };
            match send_result {
                Ok(()) => break,
                Err(mpsc::TrySendError::Full(rejected)) => {
                    job = Some(rejected);
                    let now = Instant::now();
                    if now >= deadline {
                        log::warn!(
                            "CACHE WorkerFlushTimedOut | timeout_ms={} stage=queue",
                            timeout.as_millis()
                        );
                        return CacheFlushOutcome::TimedOut;
                    }
                    std::thread::sleep((deadline - now).min(Duration::from_millis(1)));
                }
                Err(mpsc::TrySendError::Disconnected(_rejected)) => {
                    self.closed.store(true, Ordering::Release);
                    return CacheFlushOutcome::Closed;
                }
            }
        }
        let remaining = deadline.saturating_duration_since(Instant::now());
        match reply_rx.recv_timeout(remaining) {
            Ok(()) => CacheFlushOutcome::Flushed,
            Err(mpsc::RecvTimeoutError::Timeout) => {
                log::warn!(
                    "CACHE WorkerFlushTimedOut | timeout_ms={} stage=reply",
                    timeout.as_millis()
                );
                CacheFlushOutcome::TimedOut
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                log::error!("CACHE WorkerFailed | operation=flush");
                CacheFlushOutcome::WorkerFailed
            }
        }
    }
}

impl Drop for CacheWorker {
    fn drop(&mut self) {
        let _ = self.shutdown_with_timeout(CACHE_WORKER_SHUTDOWN_TIMEOUT);
    }
}

#[cfg(test)]
impl CacheWorker {
    fn flush_with_barrier_for_test<F>(&self, timeout: Duration, barrier: F) -> CacheFlushOutcome
    where
        F: FnOnce() + Send + 'static,
    {
        self.flush_with_barrier(timeout, Box::new(barrier))
    }

    async fn enqueue_reply_job_result_for_test<T, F>(
        &self,
        operation: &'static str,
        payload_bytes: usize,
        task_body: F,
    ) -> Result<T, CacheReadError>
    where
        T: Send + 'static,
        F: FnOnce() -> T + Send + 'static,
    {
        enqueue_reply_job_result(self, operation, payload_bytes, None, task_body).await
    }
}

#[cfg(test)]
impl WorkerShared {
    fn reserved_bytes_for_test(&self) -> usize {
        self.reserved_bytes.load(Ordering::Acquire)
    }
}

#[cfg(test)]
pub(crate) fn bump_cache_epoch_for_bench() -> u64 {
    bump_cache_epoch()
}

#[cfg(test)]
fn cache_enqueue_error_label(error: CacheEnqueueError) -> &'static str {
    match error {
        CacheEnqueueError::Full => "Full",
        CacheEnqueueError::BudgetFull => "BudgetFull",
        CacheEnqueueError::Closed => "Closed",
        CacheEnqueueError::StaleEpoch => "StaleEpoch",
    }
}

/// Test-only handle around the real production `CacheWorker` for the M9C
/// application replay benchmark. It exposes bounded enqueue, control enqueue
/// and reservation telemetry without changing production visibility.
#[cfg(test)]
pub(crate) struct CacheWorkerBenchHandle {
    worker: CacheWorker,
}

#[cfg(test)]
impl CacheWorkerBenchHandle {
    pub(crate) fn spawn(
        queue_capacity: usize,
        max_bytes: usize,
        thread_name: &'static str,
    ) -> Result<Self, String> {
        CacheWorker::spawn_with_limits(queue_capacity, max_bytes, thread_name)
            .map(|worker| Self { worker })
    }

    pub(crate) fn queue_capacity(&self) -> usize {
        self.worker.shared.queue_capacity
    }

    pub(crate) fn reserved_bytes(&self) -> usize {
        self.worker.shared.reserved_bytes_for_test()
    }

    pub(crate) fn peak_reserved_bytes(&self) -> usize {
        self.worker
            .shared
            .peak_reserved_bytes
            .load(Ordering::Acquire)
    }

    pub(crate) fn try_enqueue_write(
        &self,
        operation: &'static str,
        payload_bytes: usize,
        epoch: Option<u64>,
        task: Box<dyn FnOnce() + Send + 'static>,
    ) -> Result<(), &'static str> {
        self.worker
            .try_enqueue_job(
                operation,
                payload_bytes,
                epoch,
                JobCancellation::Write,
                task,
            )
            .map_err(cache_enqueue_error_label)
    }

    pub(crate) async fn enqueue_control(
        &self,
        operation: &'static str,
        epoch: Option<u64>,
        task: Box<dyn FnOnce() + Send + 'static>,
    ) -> Result<(), &'static str> {
        self.worker
            .enqueue_control_job(operation, epoch, task)
            .await
            .map_err(cache_enqueue_error_label)
    }
}

struct WorkerExitGuard(Arc<WorkerShared>);

impl Drop for WorkerExitGuard {
    fn drop(&mut self) {
        let mut exited = self
            .0
            .exited
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        *exited = true;
        drop(exited);
        self.0.exited.1.notify_all();
        self.0.queue_space.notify_waiters();
    }
}

fn worker_loop(receiver: mpsc::Receiver<CacheJob>, shared: Arc<WorkerShared>) {
    let _exit_guard = WorkerExitGuard(Arc::clone(&shared));
    while let Ok(job) = receiver.recv() {
        shared.queue_space.notify_waiters();
        run_cache_job(job);
        shared.queue_space.notify_waiters();
    }
    shared.queue_space.notify_waiters();
}

fn run_cache_job(job: CacheJob) {
    let CacheJob {
        operation,
        epoch,
        cancellation,
        task,
        reservation,
    } = job;
    if let Some(epoch) = epoch
        && epoch != current_cache_epoch()
    {
        log::info!(
            "CACHE WriteSkipped | operation={operation} epoch={epoch} current_epoch={} reason=stale_epoch",
            current_cache_epoch()
        );
        drop(task);
        drop(reservation);
        return;
    }
    if let JobCancellation::Cancellable(cancelled) = cancellation
        && cancelled.load(Ordering::Acquire)
    {
        log::debug!("CACHE JobSkipped | operation={operation} reason=caller_cancelled");
        drop(task);
        drop(reservation);
        return;
    }
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(task));
    if result.is_err() {
        log::error!("CACHE JobPanicked | operation={operation} action=isolate");
    }
    drop(reservation);
}

static CACHE_WORKER: OnceLock<Result<CacheWorker, String>> = OnceLock::new();

fn cache_worker() -> Result<&'static CacheWorker, &'static str> {
    CACHE_WORKER
        .get_or_init(|| {
            CacheWorker::spawn_with_limits(
                CACHE_WORKER_QUEUE_CAPACITY,
                CACHE_WORKER_MAX_BYTES,
                "flowsurface-cache-worker",
            )
        })
        .as_ref()
        .map_err(String::as_str)
}

/// Drains and shuts down the global cache worker for process exit without
/// initializing a worker that was never started.
pub(crate) fn shutdown_market_cache_worker(timeout: Duration) -> CacheShutdownOutcome {
    let outcome = match CACHE_WORKER.get() {
        None => CacheShutdownOutcome::NotStarted,
        Some(Err(_)) => CacheShutdownOutcome::WorkerUnavailable,
        Some(Ok(worker)) => worker.shutdown_with_timeout(timeout),
    };
    match outcome {
        CacheShutdownOutcome::TimedOut => log::warn!(
            "CACHE WorkerShutdownNotDrained | outcome=TimedOut timeout_ms={}",
            timeout.as_millis()
        ),
        CacheShutdownOutcome::WorkerFailed => {
            log::error!("CACHE WorkerShutdownFailed | outcome=WorkerFailed");
        }
        CacheShutdownOutcome::WorkerUnavailable => {
            log::warn!("CACHE WorkerUnavailable | operation=shutdown");
        }
        CacheShutdownOutcome::NotStarted
        | CacheShutdownOutcome::Drained
        | CacheShutdownOutcome::AlreadyShutdown => {}
    }
    outcome
}

/// Drains pending writes in the global cache worker without closing it, so an
/// in-process restart can keep using the cache.
pub(crate) fn flush_market_cache_worker(timeout: Duration) -> CacheFlushOutcome {
    let outcome = match CACHE_WORKER.get() {
        None => CacheFlushOutcome::NotStarted,
        Some(Err(_)) => CacheFlushOutcome::WorkerUnavailable,
        Some(Ok(worker)) => worker.flush_with_timeout(timeout),
    };
    match outcome {
        CacheFlushOutcome::Closed => {
            log::warn!(
                "CACHE WorkerFlushClosed | timeout_ms={}",
                timeout.as_millis()
            );
        }
        CacheFlushOutcome::TimedOut => {
            log::warn!(
                "CACHE WorkerFlushNotDrained | timeout_ms={}",
                timeout.as_millis()
            );
        }
        CacheFlushOutcome::WorkerFailed => {
            log::error!("CACHE WorkerFailed | operation=flush");
        }
        CacheFlushOutcome::WorkerUnavailable => {
            log::warn!("CACHE WorkerUnavailable | operation=flush");
        }
        CacheFlushOutcome::NotStarted | CacheFlushOutcome::Flushed => {}
    }
    outcome
}

struct CancelOnDrop(Arc<AtomicBool>);

impl Drop for CancelOnDrop {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Release);
    }
}

async fn enqueue_reply_job_result<T, F>(
    worker: &CacheWorker,
    operation: &'static str,
    payload_bytes: usize,
    epoch: Option<u64>,
    task_body: F,
) -> Result<T, CacheReadError>
where
    T: Send + 'static,
    F: FnOnce() -> T + Send + 'static,
{
    let (tx, rx) = tokio::sync::oneshot::channel();
    let cancelled = Arc::new(AtomicBool::new(false));
    let cancel_guard = CancelOnDrop(Arc::clone(&cancelled));
    let task: CacheTask = Box::new(move || {
        let result = task_body();
        let _ = tx.send(result);
    });
    if let Err(error) = worker.try_enqueue_job(
        operation,
        payload_bytes,
        epoch,
        JobCancellation::Cancellable(cancelled),
        task,
    ) {
        let read_error = match error {
            CacheEnqueueError::Full | CacheEnqueueError::BudgetFull => {
                CacheReadError::QueueSaturated
            }
            CacheEnqueueError::Closed | CacheEnqueueError::StaleEpoch => {
                CacheReadError::WorkerUnavailable
            }
        };
        log::debug!(
            "CACHE ReplyEnqueueRejected | operation={operation} error={}",
            read_error.label()
        );
        drop(cancel_guard);
        return Err(read_error);
    }
    let result = rx.await;
    drop(cancel_guard);
    match result {
        Ok(result) => Ok(result),
        Err(_) => {
            log::error!("CACHE WorkerFailed | operation={operation}");
            Err(CacheReadError::WorkerFailed)
        }
    }
}

#[cfg(test)]
async fn enqueue_reply_job<T, F>(
    worker: &CacheWorker,
    operation: &'static str,
    payload_bytes: usize,
    epoch: Option<u64>,
    task_body: F,
) -> Option<T>
where
    T: Send + 'static,
    F: FnOnce() -> T + Send + 'static,
{
    enqueue_reply_job_result(worker, operation, payload_bytes, epoch, task_body)
        .await
        .ok()
}

/// Runs synchronous redb cache work on the dedicated bounded FIFO worker and
/// reports typed failures instead of collapsing them into an empty payload.
pub(crate) async fn run_market_cache_blocking_result<T, F>(
    operation: &'static str,
    f: F,
) -> Result<T, CacheReadError>
where
    T: Send + 'static,
    F: FnOnce(&'static MarketDataCache) -> T + Send + 'static,
{
    let worker = match cache_worker() {
        Ok(worker) => worker,
        Err(error) => {
            log::error!("CACHE WorkerUnavailable | operation={operation} error={error}");
            return Err(CacheReadError::WorkerUnavailable);
        }
    };
    let value =
        enqueue_reply_job_result(worker, operation, 0, None, move || market_cache().map(f)).await?;
    value.ok_or_else(|| {
        log::error!("CACHE CacheUnavailable | operation={operation}");
        CacheReadError::CacheUnavailable
    })
}

/// Runs synchronous redb cache work on the dedicated bounded FIFO worker.
pub(crate) async fn run_market_cache_blocking<T, F>(operation: &'static str, f: F) -> Option<T>
where
    T: Send + 'static,
    F: FnOnce(&'static MarketDataCache) -> T + Send + 'static,
{
    run_market_cache_blocking_result(operation, f).await.ok()
}

/// Admits a fire-and-forget cache write gated by the invalidation epoch.
/// Returns false when the worker is closed, full, over budget, or the epoch is stale.
pub(crate) fn try_enqueue_market_cache_write<F>(
    operation: &'static str,
    epoch: u64,
    payload_bytes: usize,
    f: F,
) -> bool
where
    F: FnOnce(&'static MarketDataCache) + Send + 'static,
{
    let worker = match cache_worker() {
        Ok(worker) => worker,
        Err(error) => {
            log::error!("CACHE WorkerUnavailable | operation={operation} error={error}");
            return false;
        }
    };
    let task: CacheTask = Box::new(move || {
        if let Some(cache) = market_cache() {
            f(cache);
        }
    });
    worker
        .try_enqueue_job(
            operation,
            payload_bytes,
            Some(epoch),
            JobCancellation::Write,
            task,
        )
        .is_ok()
}

/// Runs a cache write on the worker, preserving FIFO order and epoch gating.
/// Admitted writes still execute if the caller stops waiting.
pub(crate) async fn run_market_cache_write<F>(
    operation: &'static str,
    epoch: u64,
    payload_bytes: usize,
    f: F,
) -> bool
where
    F: FnOnce(&'static MarketDataCache) + Send + 'static,
{
    let worker = match cache_worker() {
        Ok(worker) => worker,
        Err(error) => {
            log::error!("CACHE WorkerUnavailable | operation={operation} error={error}");
            return false;
        }
    };
    let (tx, rx) = tokio::sync::oneshot::channel();
    let task: CacheTask = Box::new(move || {
        let result = market_cache().map(f).is_some();
        let _ = tx.send(result);
    });
    if worker
        .try_enqueue_job(
            operation,
            payload_bytes,
            Some(epoch),
            JobCancellation::Write,
            task,
        )
        .is_err()
    {
        return false;
    }
    matches!(rx.await, Ok(true))
}

pub async fn clear_market_cache_async() -> Result<(), String> {
    // Invalidate before waiting for queue space so older queued writes become
    // stale and drain as no-ops instead of writing behind the clear.
    bump_cache_epoch();
    let worker = match cache_worker() {
        Ok(worker) => worker,
        Err(error) => {
            log::error!("CACHE WorkerUnavailable | operation=clear_all error={error}");
            return Err("Market-data cache is unavailable".to_string());
        }
    };
    let (tx, rx) = tokio::sync::oneshot::channel();
    let task: CacheTask = Box::new(move || {
        let result = market_cache().map(|cache| cache.clear_all());
        let _ = tx.send(result);
    });
    if let Err(error) = worker.enqueue_control_job("clear_all", None, task).await {
        log::debug!("CACHE ClearEnqueueRejected | error={error:?}");
        return Err("Market-data cache is unavailable".to_string());
    }
    match rx.await {
        Ok(Some(result)) => result,
        Ok(None) => Err("Market-data cache is unavailable".to_string()),
        Err(_) => {
            log::error!("CACHE WorkerFailed | operation=clear_all");
            Err("Market-data cache is unavailable".to_string())
        }
    }
}

fn normalize_gex_proxy_history(
    records: Vec<GexProxyHistoryPoint>,
    now_ms: i64,
) -> Vec<GexProxyHistoryPoint> {
    const RETENTION_WITH_MARGIN_MS: i64 = 24 * 60 * 60 * 1_000 + 10 * 60 * 1_000;
    const MAX_PROXY_RECORDS: usize = 320;
    let cutoff = now_ms.saturating_sub(RETENTION_WITH_MARGIN_MS);
    let mut by_time = BTreeMap::new();
    for record in records {
        if record.is_semantically_valid() && record.observed_at >= cutoff {
            by_time.insert(record.observed_at, record);
        }
    }
    let mut normalized = by_time.into_values().collect::<Vec<_>>();
    if normalized.len() > MAX_PROXY_RECORDS {
        normalized.drain(..normalized.len() - MAX_PROXY_RECORDS);
    }
    normalized
}

fn normalize_derive_maker_trades(
    records: Vec<DeriveMakerTrade>,
    now: UnixMs,
) -> Vec<DeriveMakerTrade> {
    const RETENTION_WITH_MARGIN_MS: u64 = 24 * 60 * 60 * 1_000 + 10 * 60 * 1_000;
    const MAX_TRADES_PER_UNDERLYING: usize = 50_000;
    let cutoff = now.saturating_sub(RETENTION_WITH_MARGIN_MS);
    let mut by_id = BTreeMap::new();
    for record in records {
        if record.is_semantically_valid() && record.timestamp >= cutoff && record.timestamp <= now {
            by_id.insert(record.trade_id.clone(), record);
        }
    }
    let mut normalized = by_id.into_values().collect::<Vec<_>>();
    normalized.sort_by_key(|trade| trade.timestamp);
    if normalized.len() > MAX_TRADES_PER_UNDERLYING {
        normalized.drain(..normalized.len() - MAX_TRADES_PER_UNDERLYING);
    }
    normalized
}

fn gex_bucket_from_legacy(legacy: StoredBucket<LegacyGexSnapshotV1>) -> StoredBucket<GexSnapshot> {
    StoredBucket {
        schema: legacy.schema,
        dataset_key: legacy.dataset_key,
        bucket_start: legacy.bucket_start,
        records: legacy.records.into_iter().map(GexSnapshot::from).collect(),
    }
}

fn validate_record_identity(
    schema: u64,
    stored_key: &str,
    expected_key: &str,
    bucket_start: u64,
    expected_bucket_start: u64,
) -> Result<(), CacheInvalidKind> {
    if schema != CACHE_SCHEMA {
        return Err(CacheInvalidKind::SchemaMismatch {
            found: schema,
            expected: CACHE_SCHEMA,
        });
    }
    if stored_key != expected_key {
        return Err(CacheInvalidKind::KeyMismatch);
    }
    if bucket_start != expected_bucket_start {
        return Err(CacheInvalidKind::BucketMismatch {
            found: bucket_start,
            expected: expected_bucket_start,
        });
    }
    Ok(())
}

fn compatible_gex_bucket_records(
    bucket: StoredBucket<GexSnapshot>,
    dataset_key: &str,
    bucket_start: u64,
) -> Vec<GexSnapshot> {
    match validate_record_identity(
        bucket.schema,
        &bucket.dataset_key,
        dataset_key,
        bucket.bucket_start,
        bucket_start,
    ) {
        Ok(()) => bucket.records,
        Err(kind) => {
            log::warn!(
                "CACHE GexBucketReset | dataset={dataset_key} bucket={bucket_start} reason={}",
                kind.label()
            );
            Vec::new()
        }
    }
}

/// Merges one snapshot into an existing hourly bucket. A storage failure is
/// returned to the caller before any write so an existing bucket is never
/// overwritten because its read failed.
fn merge_gex_bucket_records(
    dataset_key: &str,
    bucket_start: u64,
    existing: Result<Option<Vec<u8>>, CacheStorageError>,
    snapshot: &GexSnapshot,
) -> Result<Vec<GexSnapshot>, CacheStorageError> {
    let mut records = match existing? {
        None => Vec::new(),
        Some(blob) => match decode_checked::<StoredBucket<GexSnapshot>>(&blob) {
            Ok(bucket) => compatible_gex_bucket_records(bucket, dataset_key, bucket_start),
            Err(current_error) => {
                match decode_checked::<StoredBucket<LegacyGexSnapshotV1>>(&blob) {
                    Ok(legacy) => compatible_gex_bucket_records(
                        gex_bucket_from_legacy(legacy),
                        dataset_key,
                        bucket_start,
                    ),
                    Err(_) => {
                        log::warn!(
                            "CACHE GexBucketReset | dataset={dataset_key} bucket={bucket_start} reason=corrupt error={current_error}"
                        );
                        Vec::new()
                    }
                }
            }
        },
    };
    records.push(snapshot.clone());
    records.retain(GexSnapshot::is_semantically_valid);
    records.sort_by_key(|value| value.observed_at);
    records.dedup_by_key(|value| value.observed_at);
    Ok(records)
}

impl MarketDataCache {
    fn open() -> Result<Self, String> {
        let path = data::data_path(Some("market_data/cache/market.redb"));
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|error| {
                format!(
                    "cannot create cache directory {}: {error}",
                    parent.display()
                )
            })?;
        }

        match open_initialized_database(&path) {
            Ok(db) => Ok(Self { db, path }),
            Err(first_error) => {
                if path.exists() {
                    quarantine_database(&path, &first_error)?;
                }
                let db = open_initialized_database(&path).map_err(|second_error| {
                    format!(
                        "cache recreation failed after {first_error}; second error: {second_error}"
                    )
                })?;
                Ok(Self { db, path })
            }
        }
    }

    pub fn read_klines(
        &self,
        ticker_info: TickerInfo,
        timeframe: Timeframe,
        from: UnixMs,
        to_exclusive: UnixMs,
    ) -> CacheSlice<Kline> {
        let key = dataset_key(
            ticker_info,
            &format!("kline|timeframe_ms={}", timeframe.to_milliseconds()),
        );
        let timeframe_ms = timeframe.to_milliseconds();
        let record_from = from.saturating_sub(timeframe_ms.saturating_sub(1));
        let mut slice: CacheSlice<Kline> =
            self.read_records(CacheKind::Kline, &key, from, to_exclusive, record_from);

        // Coverage is not sufficient proof of a continuous candle series. A
        // partial/truncated response may have persisted coverage around a
        // missing candle. Turn every internal discontinuity back into a network
        // gap so the fetcher can repair it.
        let mut gaps = slice
            .gaps
            .iter()
            .map(|(gap_from, gap_to)| (gap_from.as_u64(), gap_to.as_u64()))
            .collect::<Vec<_>>();
        let gaps_before = gaps.len();
        if timeframe_ms > 0 {
            for pair in slice.records.windows(2) {
                let expected = pair[0].time.saturating_add(timeframe_ms);
                let next = pair[1].time;
                if next > expected {
                    let gap_from = expected.max(from);
                    let gap_to = next.min(to_exclusive);
                    if gap_from < gap_to {
                        gaps.push((gap_from.as_u64(), gap_to.as_u64()));
                    }
                }
            }
        }
        gaps = merge_intervals(gaps);
        if gaps.len() > gaps_before {
            log::warn!(
                "CACHE KlineIntegrityGap | key={} records={} detected_gaps={} range={}..{}",
                key,
                slice.records.len(),
                gaps.len().saturating_sub(gaps_before),
                from.as_u64(),
                to_exclusive.as_u64()
            );
        }
        slice.gaps = gaps
            .into_iter()
            .map(|(gap_from, gap_to)| (UnixMs::new(gap_from), UnixMs::new(gap_to)))
            .collect();
        slice
    }

    pub fn store_klines(
        &self,
        ticker_info: TickerInfo,
        timeframe: Timeframe,
        from: UnixMs,
        to_exclusive: UnixMs,
        records: &[Kline],
    ) {
        let key = dataset_key(
            ticker_info,
            &format!("kline|timeframe_ms={}", timeframe.to_milliseconds()),
        );
        self.store_records(CacheKind::Kline, &key, from, to_exclusive, records);
    }

    pub fn read_trades(
        &self,
        ticker_info: TickerInfo,
        from: UnixMs,
        to_exclusive: UnixMs,
    ) -> CacheSlice<Trade> {
        let key = dataset_key(ticker_info, "trade");
        self.read_records(CacheKind::Trade, &key, from, to_exclusive, from)
    }

    pub fn store_trades(
        &self,
        ticker_info: TickerInfo,
        from: UnixMs,
        to_exclusive: UnixMs,
        records: &[Trade],
    ) {
        let key = dataset_key(ticker_info, "trade");
        self.store_records(CacheKind::Trade, &key, from, to_exclusive, records);
    }

    pub fn read_open_interest(
        &self,
        ticker_info: TickerInfo,
        timeframe: Timeframe,
        from: UnixMs,
        to_exclusive: UnixMs,
    ) -> CacheSlice<OpenInterest> {
        let key = open_interest_dataset_key(ticker_info, timeframe);
        self.read_records(CacheKind::OpenInterest, &key, from, to_exclusive, from)
    }

    pub fn store_open_interest(
        &self,
        ticker_info: TickerInfo,
        timeframe: Timeframe,
        from: UnixMs,
        to_exclusive: UnixMs,
        records: &[OpenInterest],
    ) {
        let key = open_interest_dataset_key(ticker_info, timeframe);
        self.store_records(CacheKind::OpenInterest, &key, from, to_exclusive, records);
    }

    pub fn read_bubble_summaries(
        &self,
        ticker_info: TickerInfo,
        timeframe_ms: u64,
        price_step_units: i64,
        max_candidates_per_candle: usize,
        cluster_window_ms: u32,
        cluster_price_ticks: u32,
        from: UnixMs,
        to_exclusive: UnixMs,
    ) -> CacheSlice<BubbleVolumeSummary> {
        let key = bubble_dataset_key(
            ticker_info,
            timeframe_ms,
            price_step_units,
            max_candidates_per_candle,
            cluster_window_ms,
            cluster_price_ticks,
        );
        let record_from = from.saturating_sub(timeframe_ms.saturating_sub(1));
        self.read_records(
            CacheKind::BubbleSummary,
            &key,
            from,
            to_exclusive,
            record_from,
        )
    }

    pub fn store_bubble_summaries(
        &self,
        ticker_info: TickerInfo,
        timeframe_ms: u64,
        price_step_units: i64,
        max_candidates_per_candle: usize,
        cluster_window_ms: u32,
        cluster_price_ticks: u32,
        from: UnixMs,
        to_exclusive: UnixMs,
        records: &[BubbleVolumeSummary],
    ) {
        let key = bubble_dataset_key(
            ticker_info,
            timeframe_ms,
            price_step_units,
            max_candidates_per_candle,
            cluster_window_ms,
            cluster_price_ticks,
        );
        self.store_records(CacheKind::BubbleSummary, &key, from, to_exclusive, records);
    }

    #[cfg(test)]
    fn read_gex_history(&self, dataset_key: &str, from: UnixMs, to: UnixMs) -> Vec<GexSnapshot> {
        self.read_gex_history_detailed(dataset_key, from, to)
            .expect("read gex history")
            .snapshots
    }

    pub fn read_gex_history_detailed(
        &self,
        dataset_key: &str,
        from: UnixMs,
        to: UnixMs,
    ) -> Result<GexHistoryCacheRead, CacheStorageError> {
        let mut report = GexHistoryCacheRead {
            buckets_requested: ((to.saturating_diff(from) / HOURLY_BUCKET_MS) + 1) as usize,
            ..GexHistoryCacheRead::default()
        };
        let read = self.db.begin_read().map_err(|error| {
            CacheStorageError::new("read_gex_history_detailed/begin_read", error.to_string())
        })?;
        let table = match read.open_table(GEX_HISTORY_TABLE) {
            Ok(table) => table,
            Err(TableError::TableDoesNotExist(..)) => return Ok(report),
            Err(error) => {
                return Err(CacheStorageError::new(
                    "read_gex_history_detailed/open_table",
                    error.to_string(),
                ));
            }
        };
        let prefix = format!("{dataset_key}|");
        let iter = table.iter().map_err(|error| {
            CacheStorageError::new("read_gex_history_detailed/iter", error.to_string())
        })?;
        for entry in iter {
            let entry = entry.map_err(|error| {
                CacheStorageError::new("read_gex_history_detailed/entry", error.to_string())
            })?;
            let key = entry.0.value();
            if !key.starts_with(&prefix) {
                continue;
            }
            let Some(key_bucket_start) = key
                .rsplit('|')
                .next()
                .and_then(|value| value.parse::<u64>().ok())
            else {
                continue;
            };
            if key_bucket_start > to.as_u64()
                || key_bucket_start.saturating_add(HOURLY_BUCKET_MS) < from.as_u64()
            {
                continue;
            }
            report.buckets_found += 1;
            let bucket = match decode_checked::<StoredBucket<GexSnapshot>>(entry.1.value()) {
                Ok(bucket) => bucket,
                Err(_) => {
                    match decode_checked::<StoredBucket<LegacyGexSnapshotV1>>(entry.1.value()) {
                        Ok(legacy) => gex_bucket_from_legacy(legacy),
                        Err(_) => {
                            report.corrupt_buckets += 1;
                            log::debug!(
                                "CACHE GexBucketIgnored | key={key} reason=decode_or_checksum"
                            );
                            continue;
                        }
                    }
                }
            };
            if bucket.schema != CACHE_SCHEMA
                || bucket.dataset_key != dataset_key
                || bucket.bucket_start != key_bucket_start
            {
                report.discarded += bucket.records.len();
                continue;
            }
            report.decoded += bucket.records.len();
            for snapshot in bucket.records {
                if snapshot.observed_at >= from
                    && snapshot.observed_at <= to
                    && snapshot.is_semantically_valid()
                {
                    report.snapshots.push(snapshot);
                    report.valid += 1;
                } else {
                    report.discarded += 1;
                }
            }
        }
        report
            .snapshots
            .sort_by_key(|snapshot| snapshot.observed_at);
        let before = report.snapshots.len();
        report
            .snapshots
            .dedup_by_key(|snapshot| snapshot.observed_at);
        report.deduplicated = before.saturating_sub(report.snapshots.len());
        Ok(report)
    }

    pub fn store_gex_snapshot(
        &self,
        dataset_key: &str,
        snapshot: &GexSnapshot,
    ) -> Result<(), CacheStorageError> {
        if !snapshot.is_semantically_valid() {
            return Ok(());
        }
        let bucket_start = snapshot.observed_at.as_u64() / HOURLY_BUCKET_MS * HOURLY_BUCKET_MS;
        let key = format!("{dataset_key}|{bucket_start:020}");
        let existing = self.read_value(GEX_HISTORY_TABLE, &key);
        let records = merge_gex_bucket_records(dataset_key, bucket_start, existing, snapshot)?;
        let bucket = StoredBucket {
            schema: CACHE_SCHEMA,
            dataset_key: dataset_key.to_owned(),
            bucket_start,
            records,
        };
        let encoded = encode_checked(&bucket)
            .map_err(|error| CacheStorageError::new("store_gex_snapshot/encode", error))?;
        let write = self.db.begin_write().map_err(|error| {
            CacheStorageError::new("store_gex_snapshot/begin_write", error.to_string())
        })?;
        {
            let mut table = write.open_table(GEX_HISTORY_TABLE).map_err(|error| {
                CacheStorageError::new("store_gex_snapshot/open_table", error.to_string())
            })?;
            table
                .insert(key.as_str(), encoded.as_slice())
                .map_err(|error| {
                    CacheStorageError::new("store_gex_snapshot/insert", error.to_string())
                })?;
            let cutoff = snapshot
                .observed_at
                .as_u64()
                .saturating_sub(24 * 60 * 60 * 1_000);
            let prefix = format!("{dataset_key}|");
            table
                .retain(|stored_key, _| {
                    if !stored_key.starts_with(&prefix) {
                        return true;
                    }
                    stored_key
                        .rsplit('|')
                        .next()
                        .and_then(|value| value.parse::<u64>().ok())
                        .is_none_or(|start| start + HOURLY_BUCKET_MS >= cutoff)
                })
                .map_err(|error| {
                    CacheStorageError::new("store_gex_snapshot/retain", error.to_string())
                })?;
        }
        write.commit().map_err(|error| {
            CacheStorageError::new("store_gex_snapshot/commit", error.to_string())
        })?;
        Ok(())
    }

    pub fn read_gex_proxy_history(
        &self,
        dataset_key: &str,
    ) -> Result<CacheRecord<Vec<GexProxyHistoryPoint>>, CacheStorageError> {
        let Some(blob) = self.read_value(GEX_PROXY_HISTORY_TABLE, dataset_key)? else {
            return Ok(CacheRecord::Missing);
        };
        let bucket = match decode_checked::<StoredBucket<GexProxyHistoryPoint>>(&blob) {
            Ok(bucket) => bucket,
            Err(error) => {
                return Ok(CacheRecord::Invalid {
                    kind: error.invalid_kind(),
                });
            }
        };
        if let Err(kind) = validate_record_identity(
            bucket.schema,
            &bucket.dataset_key,
            dataset_key,
            bucket.bucket_start,
            0,
        ) {
            return Ok(CacheRecord::Invalid { kind });
        }
        Ok(CacheRecord::Found(normalize_gex_proxy_history(
            bucket.records,
            i64::try_from(UnixMs::now().as_u64()).unwrap_or(i64::MAX),
        )))
    }

    pub fn store_gex_proxy_history(
        &self,
        dataset_key: &str,
        records: &[GexProxyHistoryPoint],
        now_ms: i64,
    ) -> Result<(), CacheStorageError> {
        let records = normalize_gex_proxy_history(records.to_vec(), now_ms);
        if records.is_empty() {
            return Ok(());
        }
        let bucket = StoredBucket {
            schema: CACHE_SCHEMA,
            dataset_key: dataset_key.to_owned(),
            bucket_start: 0,
            records,
        };
        let encoded = encode_checked(&bucket)
            .map_err(|error| CacheStorageError::new("store_gex_proxy_history/encode", error))?;
        let write = self.db.begin_write().map_err(|error| {
            CacheStorageError::new("store_gex_proxy_history/begin_write", error.to_string())
        })?;
        {
            let mut table = write.open_table(GEX_PROXY_HISTORY_TABLE).map_err(|error| {
                CacheStorageError::new("store_gex_proxy_history/open_table", error.to_string())
            })?;
            table
                .insert(dataset_key, encoded.as_slice())
                .map_err(|error| {
                    CacheStorageError::new("store_gex_proxy_history/insert", error.to_string())
                })?;
        }
        write.commit().map_err(|error| {
            CacheStorageError::new("store_gex_proxy_history/commit", error.to_string())
        })?;
        Ok(())
    }

    pub fn read_derive_maker_trades(
        &self,
        dataset_key: &str,
    ) -> Result<CacheRecord<Vec<DeriveMakerTrade>>, CacheStorageError> {
        let Some(blob) = self.read_value(DERIVE_MAKER_TRADES_TABLE, dataset_key)? else {
            return Ok(CacheRecord::Missing);
        };
        let bucket = match decode_checked::<StoredBucket<DeriveMakerTrade>>(&blob) {
            Ok(bucket) => bucket,
            Err(error) => {
                return Ok(CacheRecord::Invalid {
                    kind: error.invalid_kind(),
                });
            }
        };
        if let Err(kind) = validate_record_identity(
            bucket.schema,
            &bucket.dataset_key,
            dataset_key,
            bucket.bucket_start,
            0,
        ) {
            return Ok(CacheRecord::Invalid { kind });
        }
        Ok(CacheRecord::Found(normalize_derive_maker_trades(
            bucket.records,
            UnixMs::now(),
        )))
    }

    pub fn store_derive_maker_trades(
        &self,
        dataset_key: &str,
        records: &[DeriveMakerTrade],
        now: UnixMs,
    ) -> Result<(), CacheStorageError> {
        let records = normalize_derive_maker_trades(records.to_vec(), now);
        let bucket = StoredBucket {
            schema: CACHE_SCHEMA,
            dataset_key: dataset_key.to_owned(),
            bucket_start: 0,
            records,
        };
        let encoded = encode_checked(&bucket)
            .map_err(|error| CacheStorageError::new("store_derive_maker_trades/encode", error))?;
        let write = self.db.begin_write().map_err(|error| {
            CacheStorageError::new("store_derive_maker_trades/begin_write", error.to_string())
        })?;
        {
            let mut table = write
                .open_table(DERIVE_MAKER_TRADES_TABLE)
                .map_err(|error| {
                    CacheStorageError::new(
                        "store_derive_maker_trades/open_table",
                        error.to_string(),
                    )
                })?;
            table
                .insert(dataset_key, encoded.as_slice())
                .map_err(|error| {
                    CacheStorageError::new("store_derive_maker_trades/insert", error.to_string())
                })?;
        }
        write.commit().map_err(|error| {
            CacheStorageError::new("store_derive_maker_trades/commit", error.to_string())
        })?;
        Ok(())
    }

    /// Removes every persisted market-data record while keeping the database
    /// open and its schema metadata intact.
    pub fn clear_all(&self) -> Result<(), String> {
        let result = self.clear_all_inner();
        if result.is_ok() {
            bump_cache_epoch();
        }
        result
    }

    fn clear_all_inner(&self) -> Result<(), String> {
        let write = self.db.begin_write().map_err(|error| error.to_string())?;

        for definition in [
            COVERAGE_TABLE,
            KLINE_TABLE,
            TRADE_TABLE,
            OI_TABLE,
            BUBBLE_TABLE,
            GEX_HISTORY_TABLE,
            GEX_PROXY_HISTORY_TABLE,
            DERIVE_MAKER_TRADES_TABLE,
        ] {
            let mut table = write
                .open_table(definition)
                .map_err(|error| error.to_string())?;
            table
                .retain(|_, _| false)
                .map_err(|error| error.to_string())?;
        }

        write.commit().map_err(|error| error.to_string())?;
        log::warn!("CACHE Cleared | path={}", self.path.display());
        Ok(())
    }

    fn read_records<T: CacheableRecord>(
        &self,
        kind: CacheKind,
        dataset_key: &str,
        from: UnixMs,
        to_exclusive: UnixMs,
        record_from: UnixMs,
    ) -> CacheSlice<T> {
        if from >= to_exclusive {
            return CacheSlice::miss(from, to_exclusive);
        }

        let coverage_blob = match self.read_value(COVERAGE_TABLE, dataset_key) {
            Ok(Some(blob)) => blob,
            Ok(None) => return CacheSlice::miss(from, to_exclusive),
            Err(error) => {
                log::error!(
                    "CACHE Read Error | dataset={} key={} error={error}",
                    kind.label(),
                    dataset_key
                );
                return CacheSlice::miss(from, to_exclusive);
            }
        };

        let coverage = match decode_checked::<StoredCoverage>(&coverage_blob) {
            Ok(coverage)
                if coverage.schema == CACHE_SCHEMA
                    && coverage.dataset_key == dataset_key
                    && valid_intervals(&coverage.intervals) =>
            {
                coverage
            }
            Ok(_) | Err(_) => {
                self.invalidate(kind, dataset_key, None, "invalid coverage record");
                return CacheSlice::miss(from, to_exclusive);
            }
        };

        let from_u64 = from.as_u64();
        let to_u64 = to_exclusive.as_u64();
        let intersections = coverage_intersections(&coverage.intervals, from_u64, to_u64);
        let gaps_u64 = coverage_gaps(&coverage.intervals, from_u64, to_u64);
        if intersections.is_empty() {
            return CacheSlice::miss(from, to_exclusive);
        }

        let mut required_buckets = BTreeSet::new();
        for (covered_from, covered_to) in &intersections {
            add_bucket_starts(kind, &mut required_buckets, *covered_from, *covered_to);
        }
        let mut optional_buckets = BTreeSet::new();
        if record_from < from {
            add_bucket_starts(
                kind,
                &mut optional_buckets,
                record_from.as_u64(),
                from.as_u64(),
            );
            optional_buckets.retain(|bucket| !required_buckets.contains(bucket));
        }

        let bucket_specs = required_buckets
            .iter()
            .map(|bucket| (*bucket, true))
            .chain(optional_buckets.iter().map(|bucket| (*bucket, false)))
            .collect::<Vec<_>>();
        let bucket_keys = bucket_specs
            .iter()
            .map(|(bucket, _)| bucket_key(dataset_key, *bucket))
            .collect::<Vec<_>>();
        let bucket_blobs = match self.read_values(kind.table(), &bucket_keys) {
            Ok(blobs) => blobs,
            Err(error) => {
                log::error!(
                    "CACHE Read Error | dataset={} key={} error={error}",
                    kind.label(),
                    dataset_key
                );
                return CacheSlice::miss(from, to_exclusive);
            }
        };

        let mut records = Vec::new();
        for (((bucket_start, required), key), blob) in
            bucket_specs.into_iter().zip(bucket_keys).zip(bucket_blobs)
        {
            let blob = match blob {
                Some(blob) => blob,
                None if !required => continue,
                None => {
                    self.invalidate(kind, dataset_key, Some(&key), "missing covered bucket");
                    return CacheSlice::miss(from, to_exclusive);
                }
            };

            let bucket = match decode_checked::<StoredBucket<T>>(&blob) {
                Ok(bucket)
                    if bucket.schema == CACHE_SCHEMA
                        && bucket.dataset_key == dataset_key
                        && bucket.bucket_start == bucket_start
                        && bucket.records.len() <= MAX_RECORDS_PER_BUCKET
                        && bucket.records.iter().all(|record| {
                            record.is_semantically_valid()
                                && bucket_for(kind, record.timestamp().as_u64()) == bucket_start
                        }) =>
                {
                    bucket
                }
                Ok(_) | Err(_) => {
                    self.invalidate(kind, dataset_key, Some(&key), "invalid data bucket");
                    return CacheSlice::miss(from, to_exclusive);
                }
            };
            records.extend(bucket.records);
        }

        records.retain(|record| {
            let time = record.timestamp();
            time >= record_from && time < to_exclusive
        });
        records = T::normalize(records);
        let gaps = gaps_u64
            .into_iter()
            .map(|(gap_from, gap_to)| (UnixMs::new(gap_from), UnixMs::new(gap_to)))
            .collect::<Vec<_>>();

        log::info!(
            "CACHE {} | dataset={} key={} records={} gaps={}",
            if gaps.is_empty() { "Hit" } else { "Partial" },
            kind.label(),
            dataset_key,
            records.len(),
            gaps.len()
        );

        CacheSlice { records, gaps }
    }

    fn store_records<T: CacheableRecord>(
        &self,
        kind: CacheKind,
        dataset_key: &str,
        from: UnixMs,
        to_exclusive: UnixMs,
        records: &[T],
    ) {
        if from >= to_exclusive {
            return;
        }
        // An empty response is not durable evidence that a range is genuinely
        // empty: it can mean a future request, a reconnect race, exchange lag or
        // a partial API failure. Keep negative coverage short-lived in memory
        // instead of poisoning the persistent cache across restarts.
        if records.is_empty() {
            log::debug!(
                "CACHE Write Skipped | dataset={} key={} range={}..{} reason=empty_unverified",
                kind.label(),
                dataset_key,
                from.as_u64(),
                to_exclusive.as_u64()
            );
            return;
        }
        if records.iter().any(|record| !record.is_semantically_valid()) {
            log::warn!(
                "CACHE Write Rejected | dataset={} key={} reason=invalid_source_record",
                kind.label(),
                dataset_key
            );
            return;
        }

        if let Err(error) = self.store_records_inner(
            kind,
            dataset_key,
            from.as_u64(),
            to_exclusive.as_u64(),
            records,
        ) {
            log::error!(
                "CACHE Write Error | dataset={} key={} records={} error={error}",
                kind.label(),
                dataset_key,
                records.len()
            );
        }
    }

    fn store_records_inner<T: CacheableRecord>(
        &self,
        kind: CacheKind,
        dataset_key: &str,
        from: u64,
        to_exclusive: u64,
        records: &[T],
    ) -> Result<(), String> {
        let mut records_by_bucket: BTreeMap<u64, Vec<T>> = BTreeMap::new();
        add_empty_buckets(kind, &mut records_by_bucket, from, to_exclusive);
        for record in records {
            records_by_bucket
                .entry(bucket_for(kind, record.timestamp().as_u64()))
                .or_default()
                .push(record.clone());
        }

        let write = self.db.begin_write().map_err(|error| error.to_string())?;
        {
            let mut table = write
                .open_table(kind.table())
                .map_err(|error| error.to_string())?;
            for (bucket_start, new_records) in records_by_bucket {
                let key = bucket_key(dataset_key, bucket_start);
                let existing_blob = {
                    table
                        .get(key.as_str())
                        .map_err(|error| error.to_string())?
                        .map(|value| value.value().to_vec())
                };
                let mut merged = existing_blob
                    .and_then(|blob| decode_checked::<StoredBucket<T>>(&blob).ok())
                    .filter(|bucket| {
                        bucket.schema == CACHE_SCHEMA
                            && bucket.dataset_key == dataset_key
                            && bucket.bucket_start == bucket_start
                            && bucket.records.len() <= MAX_RECORDS_PER_BUCKET
                            && bucket.records.iter().all(|record| {
                                record.is_semantically_valid()
                                    && bucket_for(kind, record.timestamp().as_u64()) == bucket_start
                            })
                    })
                    .map_or_else(Vec::new, |bucket| bucket.records);
                merged.extend(new_records);
                merged = T::normalize(merged);
                if merged.len() > MAX_RECORDS_PER_BUCKET {
                    return Err(format!(
                        "bucket {bucket_start} exceeds {MAX_RECORDS_PER_BUCKET} records"
                    ));
                }
                let encoded = encode_checked(&StoredBucket {
                    schema: CACHE_SCHEMA,
                    dataset_key: dataset_key.to_string(),
                    bucket_start,
                    records: merged,
                })?;
                table
                    .insert(key.as_str(), encoded.as_slice())
                    .map_err(|error| error.to_string())?;
            }
        }

        {
            let mut coverage_table = write
                .open_table(COVERAGE_TABLE)
                .map_err(|error| error.to_string())?;
            let existing_blob = {
                coverage_table
                    .get(dataset_key)
                    .map_err(|error| error.to_string())?
                    .map(|value| value.value().to_vec())
            };
            let mut intervals = existing_blob
                .and_then(|blob| decode_checked::<StoredCoverage>(&blob).ok())
                .filter(|coverage| {
                    coverage.schema == CACHE_SCHEMA
                        && coverage.dataset_key == dataset_key
                        && valid_intervals(&coverage.intervals)
                })
                .map_or_else(Vec::new, |coverage| coverage.intervals);
            intervals.push((from, to_exclusive));
            intervals = merge_intervals(intervals);
            let encoded = encode_checked(&StoredCoverage {
                schema: CACHE_SCHEMA,
                dataset_key: dataset_key.to_string(),
                intervals,
            })?;
            coverage_table
                .insert(dataset_key, encoded.as_slice())
                .map_err(|error| error.to_string())?;
        }

        write.commit().map_err(|error| error.to_string())?;
        log::debug!(
            "CACHE Stored | dataset={} key={} range={}..{} records={}",
            kind.label(),
            dataset_key,
            from,
            to_exclusive,
            records.len()
        );
        Ok(())
    }

    fn read_value(
        &self,
        definition: TableDefinition<'static, &'static str, &'static [u8]>,
        key: &str,
    ) -> Result<Option<Vec<u8>>, CacheStorageError> {
        let read = self
            .db
            .begin_read()
            .map_err(|error| CacheStorageError::new("read_value/begin_read", error.to_string()))?;
        let table = match read.open_table(definition) {
            Ok(table) => table,
            Err(TableError::TableDoesNotExist(..)) => return Ok(None),
            Err(error) => {
                return Err(CacheStorageError::new(
                    "read_value/open_table",
                    error.to_string(),
                ));
            }
        };
        let value = table
            .get(key)
            .map_err(|error| CacheStorageError::new("read_value/get", error.to_string()))?;
        Ok(value.map(|guard| guard.value().to_vec()))
    }

    fn read_values(
        &self,
        definition: TableDefinition<'static, &'static str, &'static [u8]>,
        keys: &[String],
    ) -> Result<Vec<Option<Vec<u8>>>, CacheStorageError> {
        let read = self
            .db
            .begin_read()
            .map_err(|error| CacheStorageError::new("read_values/begin_read", error.to_string()))?;
        let table = match read.open_table(definition) {
            Ok(table) => table,
            Err(TableError::TableDoesNotExist(..)) => return Ok(vec![None; keys.len()]),
            Err(error) => {
                return Err(CacheStorageError::new(
                    "read_values/open_table",
                    error.to_string(),
                ));
            }
        };
        let mut values = Vec::with_capacity(keys.len());
        for key in keys {
            let value = table
                .get(key.as_str())
                .map_err(|error| CacheStorageError::new("read_values/get", error.to_string()))?;
            values.push(value.map(|guard| guard.value().to_vec()));
        }
        Ok(values)
    }

    fn invalidate(
        &self,
        kind: CacheKind,
        dataset_key: &str,
        bucket_key: Option<&str>,
        reason: &str,
    ) {
        let result = (|| -> Result<(), String> {
            let write = self.db.begin_write().map_err(|error| error.to_string())?;
            if let Some(bucket_key) = bucket_key {
                let mut table = write
                    .open_table(kind.table())
                    .map_err(|error| error.to_string())?;
                let removed = table
                    .remove(bucket_key)
                    .map_err(|error| error.to_string())?;
                drop(removed);
            }
            {
                let mut coverage = write
                    .open_table(COVERAGE_TABLE)
                    .map_err(|error| error.to_string())?;
                let removed = coverage
                    .remove(dataset_key)
                    .map_err(|error| error.to_string())?;
                drop(removed);
            }
            write.commit().map_err(|error| error.to_string())
        })();

        match result {
            Ok(()) => log::warn!(
                "CACHE Invalidated | dataset={} key={} reason={reason}",
                kind.label(),
                dataset_key
            ),
            Err(error) => log::error!(
                "CACHE Invalidation Error | dataset={} key={} reason={reason} error={error}",
                kind.label(),
                dataset_key
            ),
        }
    }
}

fn open_initialized_database(path: &Path) -> Result<Database, String> {
    let db = Database::create(path).map_err(|error| error.to_string())?;
    let write = db.begin_write().map_err(|error| error.to_string())?;
    {
        let mut meta = write
            .open_table(META_TABLE)
            .map_err(|error| error.to_string())?;
        let existing_schema = {
            meta.get(SCHEMA_KEY)
                .map_err(|error| error.to_string())?
                .map(|value| value.value())
        };
        if let Some(existing_schema) = existing_schema {
            if existing_schema != CACHE_SCHEMA {
                return Err(format!(
                    "unsupported cache schema {existing_schema}, expected {CACHE_SCHEMA}"
                ));
            }
        } else {
            meta.insert(SCHEMA_KEY, &CACHE_SCHEMA)
                .map_err(|error| error.to_string())?;
        }
    }
    // Opening all tables here validates their persisted definitions before the
    // cache is considered usable.
    {
        let _ = write
            .open_table(COVERAGE_TABLE)
            .map_err(|error| error.to_string())?;
        let _ = write
            .open_table(KLINE_TABLE)
            .map_err(|error| error.to_string())?;
        let _ = write
            .open_table(TRADE_TABLE)
            .map_err(|error| error.to_string())?;
        let _ = write
            .open_table(OI_TABLE)
            .map_err(|error| error.to_string())?;
        let _ = write
            .open_table(BUBBLE_TABLE)
            .map_err(|error| error.to_string())?;
        let _ = write
            .open_table(GEX_HISTORY_TABLE)
            .map_err(|error| error.to_string())?;
        let _ = write
            .open_table(GEX_PROXY_HISTORY_TABLE)
            .map_err(|error| error.to_string())?;
        let _ = write
            .open_table(DERIVE_MAKER_TRADES_TABLE)
            .map_err(|error| error.to_string())?;
    }
    write.commit().map_err(|error| error.to_string())?;
    Ok(db)
}

fn quarantine_database(path: &Path, cause: &str) -> Result<(), String> {
    let timestamp = UnixMs::now().as_u64();
    let file_name = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("market.redb");
    let quarantine = path.with_file_name(format!("{file_name}.corrupt-{timestamp}"));
    match std::fs::rename(path, &quarantine) {
        Ok(()) => {
            log::warn!(
                "CACHE Database Quarantined | path={} quarantine={} cause={cause}",
                path.display(),
                quarantine.display()
            );
            Ok(())
        }
        Err(rename_error) => {
            std::fs::remove_file(path).map_err(|remove_error| {
                format!(
                    "cannot quarantine invalid cache ({rename_error}) or remove it ({remove_error})"
                )
            })?;
            log::warn!(
                "CACHE Database Removed | path={} cause={cause} rename_error={rename_error}",
                path.display()
            );
            Ok(())
        }
    }
}

fn dataset_key(ticker_info: TickerInfo, suffix: &str) -> String {
    format!(
        "v{CACHE_SCHEMA}|{}|{suffix}",
        ticker_info.ticker.symbol_and_exchange_string()
    )
}

fn open_interest_dataset_key(ticker_info: TickerInfo, timeframe: Timeframe) -> String {
    dataset_key(
        ticker_info,
        &format!("open_interest|timeframe_ms={}", timeframe.to_milliseconds()),
    )
}

fn bubble_dataset_key(
    ticker_info: TickerInfo,
    timeframe_ms: u64,
    price_step_units: i64,
    max_candidates_per_candle: usize,
    cluster_window_ms: u32,
    cluster_price_ticks: u32,
) -> String {
    dataset_key(
        ticker_info,
        &format!(
            "bubble_summary|algorithm=v2|timeframe_ms={timeframe_ms}|price_step_units={price_step_units}|max_candidates={max_candidates_per_candle}|cluster_ms={cluster_window_ms}|cluster_ticks={cluster_price_ticks}"
        ),
    )
}

fn bucket_for(kind: CacheKind, timestamp: u64) -> u64 {
    let bucket_ms = kind.bucket_ms();
    (timestamp / bucket_ms) * bucket_ms
}

fn bucket_key(dataset_key: &str, bucket_start: u64) -> String {
    format!("{dataset_key}|bucket={bucket_start:020}")
}

fn add_bucket_starts(kind: CacheKind, target: &mut BTreeSet<u64>, from: u64, to_exclusive: u64) {
    if from >= to_exclusive {
        return;
    }
    let bucket_ms = kind.bucket_ms();
    let mut bucket = bucket_for(kind, from);
    let last_bucket = bucket_for(kind, to_exclusive.saturating_sub(1));
    loop {
        target.insert(bucket);
        if bucket >= last_bucket {
            break;
        }
        let next = bucket.saturating_add(bucket_ms);
        if next <= bucket {
            break;
        }
        bucket = next;
    }
}

fn add_empty_buckets<T>(
    kind: CacheKind,
    target: &mut BTreeMap<u64, Vec<T>>,
    from: u64,
    to_exclusive: u64,
) {
    let mut starts = BTreeSet::new();
    add_bucket_starts(kind, &mut starts, from, to_exclusive);
    for start in starts {
        target.entry(start).or_default();
    }
}

fn encode_checked<T: Serialize>(value: &T) -> Result<Vec<u8>, String> {
    let payload = bincode::serde::encode_to_vec(value, bincode::config::standard())
        .map_err(|error| error.to_string())?;
    if payload.len() > MAX_BLOB_BYTES {
        return Err(format!("cache blob is too large: {} bytes", payload.len()));
    }
    let payload_len = u64::try_from(payload.len()).map_err(|error| error.to_string())?;
    let mut encoded = Vec::with_capacity(HEADER_LEN + payload.len());
    encoded.extend_from_slice(CACHE_MAGIC);
    encoded.extend_from_slice(&CACHE_SCHEMA.to_le_bytes());
    encoded.extend_from_slice(&payload_len.to_le_bytes());
    encoded.extend_from_slice(&crc32(&payload).to_le_bytes());
    encoded.extend_from_slice(&payload);
    Ok(encoded)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CacheDecodeError {
    Corrupt,
    SchemaMismatch { found: u64 },
}

impl CacheDecodeError {
    fn invalid_kind(self) -> CacheInvalidKind {
        match self {
            Self::SchemaMismatch { found } => CacheInvalidKind::SchemaMismatch {
                found,
                expected: CACHE_SCHEMA,
            },
            Self::Corrupt => CacheInvalidKind::Corrupt,
        }
    }
}

impl std::fmt::Display for CacheDecodeError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Corrupt => formatter.write_str("corrupt cache blob"),
            Self::SchemaMismatch { found } => {
                write!(formatter, "unsupported cache blob schema {found}")
            }
        }
    }
}

fn decode_checked<T: DeserializeOwned>(encoded: &[u8]) -> Result<T, CacheDecodeError> {
    if encoded.len() < HEADER_LEN || &encoded[..8] != CACHE_MAGIC {
        return Err(CacheDecodeError::Corrupt);
    }
    let schema = u64::from_le_bytes(
        encoded[8..16]
            .try_into()
            .map_err(|_| CacheDecodeError::Corrupt)?,
    );
    if schema != CACHE_SCHEMA {
        return Err(CacheDecodeError::SchemaMismatch { found: schema });
    }
    let payload_len = u64::from_le_bytes(
        encoded[16..24]
            .try_into()
            .map_err(|_| CacheDecodeError::Corrupt)?,
    );
    let payload_len = usize::try_from(payload_len).map_err(|_| CacheDecodeError::Corrupt)?;
    if payload_len > MAX_BLOB_BYTES || encoded.len() != HEADER_LEN + payload_len {
        return Err(CacheDecodeError::Corrupt);
    }
    let expected_crc = u32::from_le_bytes(
        encoded[24..28]
            .try_into()
            .map_err(|_| CacheDecodeError::Corrupt)?,
    );
    let payload = &encoded[HEADER_LEN..];
    if crc32(payload) != expected_crc {
        return Err(CacheDecodeError::Corrupt);
    }
    let (value, consumed) =
        bincode::serde::decode_from_slice::<T, _>(payload, bincode::config::standard())
            .map_err(|_| CacheDecodeError::Corrupt)?;
    if consumed != payload.len() {
        return Err(CacheDecodeError::Corrupt);
    }
    Ok(value)
}

fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = 0xffff_ffffu32;
    for byte in bytes {
        crc ^= u32::from(*byte);
        for _ in 0..8 {
            let mask = 0u32.wrapping_sub(crc & 1);
            crc = (crc >> 1) ^ (0xedb8_8320 & mask);
        }
    }
    !crc
}

fn valid_intervals(intervals: &[(u64, u64)]) -> bool {
    intervals.iter().all(|(from, to)| from < to)
        && intervals.windows(2).all(|window| {
            let (_, previous_to) = window[0];
            let (next_from, _) = window[1];
            previous_to < next_from
        })
}

fn merge_intervals(mut intervals: Vec<(u64, u64)>) -> Vec<(u64, u64)> {
    intervals.retain(|(from, to)| from < to);
    intervals.sort_unstable_by_key(|interval| interval.0);
    let mut merged: Vec<(u64, u64)> = Vec::with_capacity(intervals.len());
    for (from, to) in intervals {
        if let Some((_, previous_to)) = merged.last_mut()
            && from <= *previous_to
        {
            *previous_to = (*previous_to).max(to);
        } else {
            merged.push((from, to));
        }
    }
    merged
}

fn coverage_intersections(
    intervals: &[(u64, u64)],
    from: u64,
    to_exclusive: u64,
) -> Vec<(u64, u64)> {
    intervals
        .iter()
        .filter_map(|(covered_from, covered_to)| {
            let intersection_from = from.max(*covered_from);
            let intersection_to = to_exclusive.min(*covered_to);
            (intersection_from < intersection_to).then_some((intersection_from, intersection_to))
        })
        .collect()
}

fn coverage_gaps(intervals: &[(u64, u64)], from: u64, to_exclusive: u64) -> Vec<(u64, u64)> {
    if from >= to_exclusive {
        return Vec::new();
    }
    let mut cursor = from;
    let mut gaps = Vec::new();
    for (covered_from, covered_to) in coverage_intersections(intervals, from, to_exclusive) {
        if cursor < covered_from {
            gaps.push((cursor, covered_from));
        }
        cursor = cursor.max(covered_to);
    }
    if cursor < to_exclusive {
        gaps.push((cursor, to_exclusive));
    }
    gaps
}

/// Merge V2 smart-cluster summaries by stable cluster id. Overlapping fetches keep the most
/// complete cluster and are never summed, preventing duplicate volume.
pub fn merge_bubble_summaries(
    summaries: impl IntoIterator<Item = BubbleVolumeSummary>,
    max_candidates_per_candle: usize,
) -> Vec<BubbleVolumeSummary> {
    let mut grouped: BTreeMap<UnixMs, BTreeMap<u64, BubbleCandidate>> = BTreeMap::new();
    for summary in summaries {
        if summary.algorithm_version != data::chart::kline::BUBBLE_SUMMARY_ALGORITHM_VERSION {
            continue;
        }
        for candidate in summary.candidates {
            grouped
                .entry(summary.candle_time)
                .or_default()
                .entry(candidate.id)
                .and_modify(|existing| {
                    if candidate.trade_count > existing.trade_count
                        || (candidate.trade_count == existing.trade_count
                            && candidate.last_time > existing.last_time)
                    {
                        *existing = candidate;
                    }
                })
                .or_insert(candidate);
        }
    }

    grouped
        .into_iter()
        .map(|(candle_time, candidates)| {
            let mut candidates = candidates.into_values().collect::<Vec<_>>();
            candidates.sort_by_key(|candidate| std::cmp::Reverse(candidate.total_qty));
            candidates.truncate(max_candidates_per_candle);
            BubbleVolumeSummary::new(candle_time, candidates)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bubble_candidate(
        qty: f64,
        first_time: u64,
        last_time: u64,
        trade_count: usize,
    ) -> BubbleCandidate {
        let qty = exchange::unit::Qty::from_f64(qty);
        BubbleCandidate {
            id: first_time,
            candle_time: UnixMs::new(60_000),
            first_time: UnixMs::new(first_time),
            last_time: UnixMs::new(last_time),
            weighted_time: UnixMs::new((first_time + last_time) / 2),
            vwap_price: exchange::unit::Price::from_f64(100.0),
            total_qty: qty,
            buy_qty: qty,
            sell_qty: exchange::unit::Qty::ZERO,
            delta_qty: qty,
            trade_count,
            largest_trade_qty: qty,
            percentile_rank: 0.0,
            importance_score: qty.to_f32_lossy(),
        }
    }

    fn ticker_info() -> TickerInfo {
        TickerInfo::new(
            exchange::Ticker::new("BTCUSDT", exchange::adapter::Exchange::BinanceLinear),
            0.1,
            0.001,
            None,
        )
    }

    #[test]
    fn open_interest_cache_is_separated_by_source_timeframe() {
        assert_ne!(
            open_interest_dataset_key(ticker_info(), Timeframe::M1),
            open_interest_dataset_key(ticker_info(), Timeframe::M5)
        );
    }

    #[test]
    fn merges_coverage_and_finds_only_real_gaps() {
        let coverage = merge_intervals(vec![(100, 200), (150, 250), (300, 400)]);
        assert_eq!(coverage, vec![(100, 250), (300, 400)]);
        assert_eq!(
            coverage_gaps(&coverage, 50, 450),
            vec![(50, 100), (250, 300), (400, 450)]
        );
    }

    #[test]
    fn checked_blob_detects_corruption() {
        let coverage = StoredCoverage {
            schema: CACHE_SCHEMA,
            dataset_key: "test".to_string(),
            intervals: vec![(1, 2)],
        };
        let mut encoded = encode_checked(&coverage).unwrap();
        let last = encoded.len() - 1;
        encoded[last] ^= 0xff;
        assert!(decode_checked::<StoredCoverage>(&encoded).is_err());
    }

    #[test]
    fn overlapping_bubble_summaries_are_not_added_twice() {
        let candle_time = UnixMs::new(60_000);
        let duplicate = bubble_candidate(10.0, 61_000, 62_000, 4);
        let merged = merge_bubble_summaries(
            [
                BubbleVolumeSummary::new(candle_time, vec![duplicate]),
                BubbleVolumeSummary::new(candle_time, vec![duplicate]),
            ],
            3,
        );

        assert_eq!(merged.len(), 1);
        assert_eq!(merged[0].candidates.len(), 1);
        assert_eq!(merged[0].candidates[0].total_qty.to_f64(), 10.0);
        assert_eq!(merged[0].candidates[0].trade_count, 4);
    }

    #[test]
    fn different_cluster_ids_are_preserved_without_summing() {
        let candle_time = UnixMs::new(60_000);
        let merged = merge_bubble_summaries(
            [
                BubbleVolumeSummary::new(
                    candle_time,
                    vec![bubble_candidate(10.0, 61_000, 62_000, 4)],
                ),
                BubbleVolumeSummary::new(
                    candle_time,
                    vec![bubble_candidate(5.0, 62_001, 63_000, 2)],
                ),
            ],
            3,
        );

        assert_eq!(merged[0].candidates.len(), 2);
        assert_eq!(
            merged[0]
                .candidates
                .iter()
                .map(|c| c.total_qty.to_f64())
                .sum::<f64>(),
            15.0
        );
    }

    #[test]
    fn clear_all_removes_data_and_coverage_but_keeps_database_usable() {
        let _epoch_guard = CACHE_EPOCH_TEST_LOCK.lock().unwrap();
        let path = std::env::temp_dir().join(format!(
            "flowsurface-cache-clear-{}-{}.redb",
            std::process::id(),
            uuid::Uuid::new_v4()
        ));
        let db = open_initialized_database(&path).unwrap();
        let cache = MarketDataCache {
            db,
            path: path.clone(),
        };

        let write = cache.db.begin_write().unwrap();
        {
            let mut data = write.open_table(KLINE_TABLE).unwrap();
            data.insert("test-bucket", b"cached".as_slice()).unwrap();
            let mut coverage = write.open_table(COVERAGE_TABLE).unwrap();
            coverage
                .insert("test-dataset", b"covered".as_slice())
                .unwrap();
        }
        write.commit().unwrap();

        cache.clear_all().unwrap();
        assert!(
            cache
                .read_value(KLINE_TABLE, "test-bucket")
                .unwrap()
                .is_none()
        );
        assert!(
            cache
                .read_value(COVERAGE_TABLE, "test-dataset")
                .unwrap()
                .is_none()
        );

        drop(cache);
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn corrupt_gex_bucket_is_ignored_without_blocking_cache() {
        let path = std::env::temp_dir().join(format!(
            "flowsurface-cache-gex-corrupt-{}-{}.redb",
            std::process::id(),
            uuid::Uuid::new_v4()
        ));
        let db = open_initialized_database(&path).unwrap();
        let cache = MarketDataCache {
            db,
            path: path.clone(),
        };
        let write = cache.db.begin_write().unwrap();
        {
            let mut table = write.open_table(GEX_HISTORY_TABLE).unwrap();
            table
                .insert("series|00000000000000000000", b"corrupt".as_slice())
                .unwrap();
        }
        write.commit().unwrap();
        assert!(
            cache
                .read_gex_history("series", UnixMs::new(0), UnixMs::new(u64::MAX))
                .is_empty()
        );
        drop(cache);
        std::fs::remove_file(path).unwrap();
    }

    fn expect_found<T: std::fmt::Debug>(record: CacheRecord<T>) -> T {
        match record {
            CacheRecord::Found(value) => value,
            other => panic!("expected cache record Found, got {other:?}"),
        }
    }

    fn write_cache_blob(
        cache: &MarketDataCache,
        table: TableDefinition<'static, &'static str, &'static [u8]>,
        key: &'static str,
        blob: &[u8],
    ) {
        let write = cache.db.begin_write().unwrap();
        {
            let mut stored = write.open_table(table).unwrap();
            stored.insert(key, blob).unwrap();
        }
        write.commit().unwrap();
    }

    fn cached_gex_snapshot(observed_at: u64) -> GexSnapshot {
        GexSnapshot {
            provider: OptionsProvider::Deribit,
            underlying: OptionsUnderlying::Btc,
            model: GexSignModel::CallPutOiProxy,
            expiry_filter: GexExpiryFilter::SevenDays,
            gamma_source: GexGammaSource::BlackScholesDerived,
            gamma_provenance: GexGammaProvenance::Derived,
            source_spot: 100_000.0,
            observed_at: UnixMs::new(observed_at),
            calculated_at: UnixMs::new(observed_at),
            net_gex_1pct: Some(1.0),
            absolute_gex_1pct: 1.0,
            call_wall: None,
            put_wall: None,
            gamma_flip: None,
            intrinsic_stress: IntrinsicStressMetrics::default(),
            gamma_vega: GammaVegaMetrics::default(),
            strikes: std::sync::Arc::from([]),
            expiry_strikes: std::sync::Arc::from([]),
            scenario_curve: std::sync::Arc::from([GexScenarioPoint {
                price: 100_000.0,
                net_gex_1pct: 1.0,
                absolute_gex_1pct: 1.0,
            }]),
            scale_p95: 1.0,
            proxy: None,
        }
    }

    #[test]
    fn gex_history_roundtrips_across_hourly_buckets_and_commits() {
        let path = std::env::temp_dir().join(format!(
            "flowsurface-cache-gex-roundtrip-{}-{}.redb",
            std::process::id(),
            uuid::Uuid::new_v4()
        ));
        let cache = MarketDataCache {
            db: open_initialized_database(&path).unwrap(),
            path: path.clone(),
        };
        let first = cached_gex_snapshot(1_800_000_000_000);
        let second = cached_gex_snapshot(first.observed_at.as_u64() + HOURLY_BUCKET_MS + 15_000);
        cache
            .store_gex_snapshot("canonical-series", &first)
            .unwrap();
        cache
            .store_gex_snapshot("canonical-series", &second)
            .unwrap();
        cache
            .store_gex_snapshot("canonical-series", &second)
            .unwrap();
        let report = cache
            .read_gex_history_detailed(
                "canonical-series",
                first.observed_at.saturating_sub(1),
                second.observed_at.saturating_add(1),
            )
            .unwrap();
        assert_eq!(report.buckets_found, 2);
        assert_eq!(report.snapshots.len(), 2);
        assert_eq!(report.snapshots[0].observed_at, first.observed_at);
        drop(cache);
        let reopened = MarketDataCache {
            db: open_initialized_database(&path).unwrap(),
            path: path.clone(),
        };
        assert_eq!(
            reopened
                .read_gex_history("canonical-series", first.observed_at, second.observed_at)
                .len(),
            2
        );
        drop(reopened);
        std::fs::remove_file(path).unwrap();
    }

    fn proxy_point(observed_at: i64) -> GexProxyHistoryPoint {
        GexProxyHistoryPoint {
            observed_at,
            source_spot: 100_000.0,
            total_gex: observed_at as f64,
            flip_level: Some(99_000.0),
            call_wall: Some(102_000.0),
            put_wall: Some(98_000.0),
            positive_level_1: Some(101_000.0),
            positive_level_2: None,
            negative_level_1: Some(99_000.0),
            negative_level_2: None,
        }
    }

    #[test]
    fn gex_proxy_history_roundtrips_retains_24h_and_caps_records() {
        let _epoch_guard = CACHE_EPOCH_TEST_LOCK.lock().unwrap();
        let path = std::env::temp_dir().join(format!(
            "flowsurface-cache-gex-proxy-{}-{}.redb",
            std::process::id(),
            uuid::Uuid::new_v4()
        ));
        let cache = MarketDataCache {
            db: open_initialized_database(&path).unwrap(),
            path: path.clone(),
        };
        let now = i64::try_from(UnixMs::now().as_u64()).unwrap();
        let mut records = (0..400)
            .map(|index| proxy_point(now - (399 - index) * 60_000))
            .collect::<Vec<_>>();
        records.push(records[300].clone());
        records.push(proxy_point(now - 25 * 60 * 60 * 1_000));
        cache
            .store_gex_proxy_history("source=gexmonitor|underlying=BTC", &records, now)
            .unwrap();
        drop(cache);

        let reopened = MarketDataCache {
            db: open_initialized_database(&path).unwrap(),
            path: path.clone(),
        };
        let restored = expect_found(
            reopened
                .read_gex_proxy_history("source=gexmonitor|underlying=BTC")
                .unwrap(),
        );
        assert_eq!(restored.len(), 320);
        assert!(
            restored
                .windows(2)
                .all(|pair| pair[0].observed_at < pair[1].observed_at)
        );
        assert!(
            restored
                .iter()
                .all(|point| point.observed_at >= now - (24 * 60 + 10) * 60_000)
        );
        reopened.clear_all().unwrap();
        assert!(matches!(
            reopened
                .read_gex_proxy_history("source=gexmonitor|underlying=BTC")
                .unwrap(),
            CacheRecord::Missing
        ));
        drop(reopened);
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn corrupt_middle_gex_bucket_does_not_hide_valid_neighbors() {
        let path = std::env::temp_dir().join(format!(
            "flowsurface-cache-gex-neighbors-{}-{}.redb",
            std::process::id(),
            uuid::Uuid::new_v4()
        ));
        let cache = MarketDataCache {
            db: open_initialized_database(&path).unwrap(),
            path: path.clone(),
        };
        let first = cached_gex_snapshot(1_800_000_000_000);
        let third = cached_gex_snapshot(first.observed_at.as_u64() + 2 * HOURLY_BUCKET_MS);
        cache.store_gex_snapshot("series", &first).unwrap();
        cache.store_gex_snapshot("series", &third).unwrap();
        let corrupt_start =
            first.observed_at.as_u64() / HOURLY_BUCKET_MS * HOURLY_BUCKET_MS + HOURLY_BUCKET_MS;
        let write = cache.db.begin_write().unwrap();
        {
            let mut table = write.open_table(GEX_HISTORY_TABLE).unwrap();
            table
                .insert(
                    format!("series|{corrupt_start:020}").as_str(),
                    b"corrupt".as_slice(),
                )
                .unwrap();
        }
        write.commit().unwrap();
        let report = cache
            .read_gex_history_detailed("series", first.observed_at, third.observed_at)
            .unwrap();
        assert_eq!(report.snapshots.len(), 2);
        assert_eq!(report.corrupt_buckets, 1);
        drop(cache);
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn first_heatmap_cache_schema_loads_through_legacy_decoder() {
        let path = std::env::temp_dir().join(format!(
            "flowsurface-cache-gex-legacy-{}-{}.redb",
            std::process::id(),
            uuid::Uuid::new_v4()
        ));
        let cache = MarketDataCache {
            db: open_initialized_database(&path).unwrap(),
            path: path.clone(),
        };
        let current = cached_gex_snapshot(1_800_000_000_000);
        let legacy = LegacyGexSnapshotV1 {
            provider: current.provider,
            underlying: current.underlying,
            model: current.model,
            expiry_filter: current.expiry_filter,
            source_spot: current.source_spot,
            observed_at: current.observed_at,
            calculated_at: current.calculated_at,
            net_gex_1pct: current.net_gex_1pct,
            absolute_gex_1pct: current.absolute_gex_1pct,
            call_wall: current.call_wall,
            put_wall: current.put_wall,
            gamma_flip: current.gamma_flip,
            intrinsic_stress: current.intrinsic_stress,
            gamma_vega: current.gamma_vega,
            strikes: std::sync::Arc::from([]),
            expiry_strikes: std::sync::Arc::from([]),
            scenario_curve: current.scenario_curve,
            scale_p95: current.scale_p95,
        };
        let bucket_start = legacy.observed_at.as_u64() / HOURLY_BUCKET_MS * HOURLY_BUCKET_MS;
        let encoded = encode_checked(&StoredBucket {
            schema: CACHE_SCHEMA,
            dataset_key: "legacy-series".to_owned(),
            bucket_start,
            records: vec![legacy],
        })
        .unwrap();
        let write = cache.db.begin_write().unwrap();
        {
            let mut table = write.open_table(GEX_HISTORY_TABLE).unwrap();
            table
                .insert(
                    format!("legacy-series|{bucket_start:020}").as_str(),
                    encoded.as_slice(),
                )
                .unwrap();
        }
        write.commit().unwrap();
        let loaded =
            cache.read_gex_history("legacy-series", current.observed_at, current.observed_at);
        assert_eq!(loaded.len(), 1);
        assert_eq!(loaded[0].gamma_source, GexGammaSource::BlackScholesDerived);
        assert_eq!(loaded[0].gamma_provenance, GexGammaProvenance::Derived);
        drop(cache);
        std::fs::remove_file(path).unwrap();
    }

    fn cached_derive_trade(id: &str, timestamp: UnixMs) -> DeriveMakerTrade {
        DeriveMakerTrade {
            trade_id: id.to_owned(),
            key: exchange::options::OptionContractMatchKey {
                underlying: OptionsUnderlying::Btc,
                expiry_utc_day: 30_000,
                strike_cents: 10_000_000,
                right: exchange::options::OptionRight::Call,
            },
            expiration_timestamp: timestamp.saturating_add(7 * 24 * 60 * 60 * 1_000),
            timestamp,
            side: exchange::options::derive::DeriveMakerSide::Buy,
            amount: 1.0,
            mark_price: 0.1,
            index_price: 100_000.0,
        }
    }

    #[test]
    fn derive_cache_roundtrips_deduplicates_retains_and_is_cleared() {
        let _epoch_guard = CACHE_EPOCH_TEST_LOCK.lock().unwrap();
        let path = std::env::temp_dir().join(format!(
            "flowsurface-cache-derive-{}-{}.redb",
            std::process::id(),
            uuid::Uuid::new_v4()
        ));
        let now = UnixMs::now();
        let cache = MarketDataCache {
            db: open_initialized_database(&path).unwrap(),
            path: path.clone(),
        };
        let recent = cached_derive_trade("same-id", now.saturating_sub(1_000));
        let duplicate = cached_derive_trade("same-id", now.saturating_sub(500));
        let expired = cached_derive_trade(
            "expired",
            now.saturating_sub(24 * 60 * 60 * 1_000 + 10 * 60 * 1_000 + 1),
        );
        cache
            .store_derive_maker_trades(
                "source=derive|underlying=BTC",
                &[recent, duplicate.clone(), expired],
                now,
            )
            .unwrap();
        drop(cache);
        let reopened = MarketDataCache {
            db: open_initialized_database(&path).unwrap(),
            path: path.clone(),
        };
        let restored = expect_found(
            reopened
                .read_derive_maker_trades("source=derive|underlying=BTC")
                .unwrap(),
        );
        assert_eq!(restored, vec![duplicate]);
        reopened.clear_all().unwrap();
        assert!(matches!(
            reopened
                .read_derive_maker_trades("source=derive|underlying=BTC")
                .unwrap(),
            CacheRecord::Missing
        ));
        drop(reopened);
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn missing_table_and_missing_keys_return_missing_or_empty_history() {
        let path = std::env::temp_dir().join(format!(
            "flowsurface-cache-gex-missing-{}-{}.redb",
            std::process::id(),
            uuid::Uuid::new_v4()
        ));
        let cache = MarketDataCache {
            db: Database::create(&path).unwrap(),
            path: path.clone(),
        };
        assert!(matches!(
            cache.read_gex_proxy_history("missing").unwrap(),
            CacheRecord::Missing
        ));
        assert!(matches!(
            cache.read_derive_maker_trades("missing").unwrap(),
            CacheRecord::Missing
        ));
        let report = cache
            .read_gex_history_detailed("missing", UnixMs::new(0), UnixMs::new(10))
            .unwrap();
        assert_eq!(report.buckets_found, 0);
        assert_eq!(report.valid, 0);
        assert_eq!(report.corrupt_buckets, 0);
        drop(cache);
        let cache = MarketDataCache {
            db: open_initialized_database(&path).unwrap(),
            path: path.clone(),
        };
        assert!(matches!(
            cache.read_gex_proxy_history("missing").unwrap(),
            CacheRecord::Missing
        ));
        assert!(matches!(
            cache.read_derive_maker_trades("missing").unwrap(),
            CacheRecord::Missing
        ));
        let report = cache
            .read_gex_history_detailed("missing", UnixMs::new(0), UnixMs::new(10))
            .unwrap();
        assert_eq!(report.valid, 0);
        assert_eq!(report.corrupt_buckets, 0);
        drop(cache);
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn corrupt_and_mismatched_gex_records_return_invalid_kinds() {
        let path = std::env::temp_dir().join(format!(
            "flowsurface-cache-gex-invalid-{}-{}.redb",
            std::process::id(),
            uuid::Uuid::new_v4()
        ));
        let cache = MarketDataCache {
            db: open_initialized_database(&path).unwrap(),
            path: path.clone(),
        };
        let key = "source=gexmonitor|underlying=BTC";
        write_cache_blob(&cache, GEX_PROXY_HISTORY_TABLE, key, b"corrupt");
        assert!(matches!(
            cache.read_gex_proxy_history(key).unwrap(),
            CacheRecord::Invalid {
                kind: CacheInvalidKind::Corrupt
            }
        ));

        let now_ms = i64::try_from(UnixMs::now().as_u64()).unwrap();
        cache
            .store_gex_proxy_history(key, &[proxy_point(now_ms)], now_ms)
            .unwrap();
        let repaired = expect_found(cache.read_gex_proxy_history(key).unwrap());
        assert_eq!(repaired.len(), 1);

        let wrong_key = encode_checked(&StoredBucket {
            schema: CACHE_SCHEMA,
            dataset_key: "other".to_owned(),
            bucket_start: 0,
            records: vec![proxy_point(now_ms)],
        })
        .unwrap();
        write_cache_blob(&cache, GEX_PROXY_HISTORY_TABLE, key, &wrong_key);
        assert!(matches!(
            cache.read_gex_proxy_history(key).unwrap(),
            CacheRecord::Invalid {
                kind: CacheInvalidKind::KeyMismatch
            }
        ));

        let wrong_schema = encode_checked(&StoredBucket {
            schema: CACHE_SCHEMA + 1,
            dataset_key: key.to_owned(),
            bucket_start: 0,
            records: vec![proxy_point(now_ms)],
        })
        .unwrap();
        write_cache_blob(&cache, GEX_PROXY_HISTORY_TABLE, key, &wrong_schema);
        assert!(matches!(
            cache.read_gex_proxy_history(key).unwrap(),
            CacheRecord::Invalid {
                kind: CacheInvalidKind::SchemaMismatch { found, expected }
            } if found == CACHE_SCHEMA + 1 && expected == CACHE_SCHEMA
        ));

        let wrong_bucket = encode_checked(&StoredBucket {
            schema: CACHE_SCHEMA,
            dataset_key: key.to_owned(),
            bucket_start: 5,
            records: vec![proxy_point(now_ms)],
        })
        .unwrap();
        write_cache_blob(&cache, GEX_PROXY_HISTORY_TABLE, key, &wrong_bucket);
        assert!(matches!(
            cache.read_gex_proxy_history(key).unwrap(),
            CacheRecord::Invalid {
                kind: CacheInvalidKind::BucketMismatch {
                    found: 5,
                    expected: 0
                }
            }
        ));

        let derive_key = "source=derive|underlying=BTC";
        write_cache_blob(&cache, DERIVE_MAKER_TRADES_TABLE, derive_key, b"corrupt");
        assert!(matches!(
            cache.read_derive_maker_trades(derive_key).unwrap(),
            CacheRecord::Invalid {
                kind: CacheInvalidKind::Corrupt
            }
        ));
        drop(cache);
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn store_gex_snapshot_merge_propagates_read_errors_without_losing_bucket_records() {
        let first = cached_gex_snapshot(1_800_000_000_000);
        let bucket_start = first.observed_at.as_u64() / HOURLY_BUCKET_MS * HOURLY_BUCKET_MS;
        let read_error = CacheStorageError::new("read_value/get", "simulated storage failure");
        let error =
            merge_gex_bucket_records("series", bucket_start, Err(read_error), &first).unwrap_err();
        assert_eq!(
            error.to_string(),
            "read_value/get: simulated storage failure"
        );

        let second = cached_gex_snapshot(first.observed_at.as_u64() + 5_000);
        let existing = encode_checked(&StoredBucket {
            schema: CACHE_SCHEMA,
            dataset_key: "series".to_owned(),
            bucket_start,
            records: vec![first.clone()],
        })
        .unwrap();
        let merged =
            merge_gex_bucket_records("series", bucket_start, Ok(Some(existing)), &second).unwrap();
        assert_eq!(merged.len(), 2);
        assert_eq!(merged[0].observed_at, first.observed_at);
        assert_eq!(merged[1].observed_at, second.observed_at);

        let rebuilt = merge_gex_bucket_records(
            "series",
            bucket_start,
            Ok(Some(b"corrupt".to_vec())),
            &second,
        )
        .unwrap();
        assert_eq!(rebuilt.len(), 1);
        assert_eq!(rebuilt[0].observed_at, second.observed_at);
    }

    #[test]
    fn worker_preserves_write_clear_read_fifo_order() {
        use std::sync::{Arc, Condvar, Mutex};
        let _epoch_guard = CACHE_EPOCH_TEST_LOCK.lock().unwrap();

        let path = std::env::temp_dir().join(format!(
            "flowsurface-cache-fifo-{}-{}.redb",
            std::process::id(),
            uuid::Uuid::new_v4()
        ));
        let db = open_initialized_database(&path).unwrap();
        let cache = Arc::new(Mutex::new(MarketDataCache {
            db,
            path: path.clone(),
        }));
        let worker = CacheWorker::spawn(8, "test-cache-worker-fifo").expect("cache worker");
        let gate = Arc::new((Mutex::new(false), Condvar::new()));
        let (started_tx, started_rx) = mpsc::sync_channel(1);
        let blocker_gate = Arc::clone(&gate);
        worker
            .try_enqueue(Box::new(move || {
                let _ = started_tx.send(());
                let (lock, condvar) = &*blocker_gate;
                let mut released = lock.lock().unwrap();
                while !*released {
                    released = condvar.wait(released).unwrap();
                }
            }))
            .expect("blocker enqueue");
        started_rx.recv().expect("worker started blocker");

        let order = Arc::new(Mutex::new(Vec::<&'static str>::new()));
        let write_cache = Arc::clone(&cache);
        let write_order = Arc::clone(&order);
        worker
            .try_enqueue(Box::new(move || {
                let cache = write_cache.lock().unwrap();
                let write = cache.db.begin_write().unwrap();
                {
                    let mut table = write.open_table(KLINE_TABLE).unwrap();
                    table.insert("fifo-test", b"cached".as_slice()).unwrap();
                }
                write.commit().unwrap();
                write_order.lock().unwrap().push("write");
            }))
            .expect("write enqueue");

        let clear_cache = Arc::clone(&cache);
        let clear_order = Arc::clone(&order);
        worker
            .try_enqueue(Box::new(move || {
                clear_cache.lock().unwrap().clear_all().unwrap();
                clear_order.lock().unwrap().push("clear");
            }))
            .expect("clear enqueue");

        let (read_tx, read_rx) = mpsc::sync_channel(1);
        let read_cache = Arc::clone(&cache);
        let read_order = Arc::clone(&order);
        worker
            .try_enqueue(Box::new(move || {
                let remaining = read_cache
                    .lock()
                    .unwrap()
                    .read_value(KLINE_TABLE, "fifo-test")
                    .unwrap();
                read_order.lock().unwrap().push("read");
                let _ = read_tx.send(remaining.is_some());
            }))
            .expect("read enqueue");

        {
            let (lock, condvar) = &*gate;
            *lock.lock().unwrap() = true;
            condvar.notify_all();
        }
        let read_saw_data = read_rx.recv().expect("read result");
        assert_eq!(
            *order.lock().unwrap(),
            vec!["write", "clear", "read"],
            "worker must preserve FIFO operation order"
        );
        assert!(!read_saw_data, "clear must run after write and before read");

        let (done_tx, done_rx) = mpsc::sync_channel(1);
        worker
            .try_enqueue(Box::new(move || {
                let _ = done_tx.send(());
            }))
            .expect("done enqueue");
        done_rx.recv().expect("worker drained");
        drop(cache);
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn worker_queue_is_bounded_and_reports_full() {
        use std::sync::{Arc, Condvar, Mutex};

        let worker = CacheWorker::spawn_with_limits(2, 100, "test-cache-worker-bounded")
            .expect("cache worker");
        let gate = Arc::new((Mutex::new(false), Condvar::new()));
        let (started_tx, started_rx) = mpsc::sync_channel(1);
        let blocker_gate = Arc::clone(&gate);
        worker
            .try_enqueue_job(
                "blocker",
                0,
                None,
                JobCancellation::Write,
                Box::new(move || {
                    let _ = started_tx.send(());
                    let (lock, condvar) = &*blocker_gate;
                    let mut released = lock.lock().unwrap();
                    while !*released {
                        released = condvar.wait(released).unwrap();
                    }
                }),
            )
            .expect("blocker enqueue");
        started_rx.recv().expect("blocker started");

        let (fill_tx, fill_rx) = mpsc::sync_channel(2);
        for index in 0..2usize {
            let tx = fill_tx.clone();
            worker
                .try_enqueue_job(
                    "fill",
                    10,
                    None,
                    JobCancellation::Write,
                    Box::new(move || {
                        let _ = tx.send(index);
                    }),
                )
                .expect("queue accepts up to capacity");
        }
        assert_eq!(worker.shared.reserved_bytes_for_test(), 20);
        for _ in 0..32 {
            let rejected = worker.try_enqueue_job(
                "overflow",
                10,
                None,
                JobCancellation::Write,
                Box::new(|| {}),
            );
            assert_eq!(
                rejected,
                Err(CacheEnqueueError::Full),
                "full queue must reject immediately without accumulating waiters"
            );
        }
        assert_eq!(
            worker.shared.reserved_bytes_for_test(),
            20,
            "rejected queue submissions must release their byte reservations"
        );
        {
            let (lock, condvar) = &*gate;
            *lock.lock().unwrap() = true;
            condvar.notify_all();
        }
        assert_eq!(fill_rx.recv().unwrap(), 0);
        assert_eq!(fill_rx.recv().unwrap(), 1);
        let (drained_tx, drained_rx) = mpsc::sync_channel(1);
        worker
            .try_enqueue_job(
                "drained",
                0,
                None,
                JobCancellation::Write,
                Box::new(move || {
                    let _ = drained_tx.send(());
                }),
            )
            .expect("queue has space after drain");
        drained_rx.recv().expect("worker drained");
        assert_eq!(worker.shared.reserved_bytes_for_test(), 0);
    }

    #[test]
    fn worker_byte_budget_rejects_over_capacity_and_releases_on_completion() {
        use std::sync::{Arc, Condvar, Mutex};

        let worker = CacheWorker::spawn_with_limits(8, 100, "test-cache-worker-budget")
            .expect("cache worker");
        let gate = Arc::new((Mutex::new(false), Condvar::new()));
        let (started_tx, started_rx) = mpsc::sync_channel(1);
        let blocker_gate = Arc::clone(&gate);
        worker
            .try_enqueue_job(
                "blocker",
                60,
                None,
                JobCancellation::Write,
                Box::new(move || {
                    let _ = started_tx.send(());
                    let (lock, condvar) = &*blocker_gate;
                    let mut released = lock.lock().unwrap();
                    while !*released {
                        released = condvar.wait(released).unwrap();
                    }
                }),
            )
            .expect("blocker enqueue");
        started_rx.recv().expect("blocker started");
        assert_eq!(worker.shared.reserved_bytes_for_test(), 60);

        let rejected = worker.try_enqueue_job(
            "over_budget",
            60,
            None,
            JobCancellation::Write,
            Box::new(|| {}),
        );
        assert_eq!(rejected, Err(CacheEnqueueError::BudgetFull));
        assert_eq!(worker.shared.reserved_bytes_for_test(), 60);

        {
            let (lock, condvar) = &*gate;
            *lock.lock().unwrap() = true;
            condvar.notify_all();
        }
        let (done_tx, done_rx) = mpsc::sync_channel(1);
        worker
            .try_enqueue_job(
                "done",
                0,
                None,
                JobCancellation::Write,
                Box::new(move || {
                    let _ = done_tx.send(());
                }),
            )
            .expect("barrier enqueue");
        done_rx.recv().expect("blocker finished");
        assert_eq!(worker.shared.reserved_bytes_for_test(), 0);

        let (accepted_tx, accepted_rx) = mpsc::sync_channel(1);
        worker
            .try_enqueue_job(
                "accepted",
                60,
                None,
                JobCancellation::Write,
                Box::new(move || {
                    let _ = accepted_tx.send(());
                }),
            )
            .expect("budget released after completion");
        accepted_rx.recv().expect("accepted job ran");
        let (final_tx, final_rx) = mpsc::sync_channel(1);
        worker
            .try_enqueue_job(
                "final",
                0,
                None,
                JobCancellation::Write,
                Box::new(move || {
                    let _ = final_tx.send(());
                }),
            )
            .expect("final barrier enqueue");
        final_rx.recv().expect("final barrier ran");
        assert_eq!(worker.shared.reserved_bytes_for_test(), 0);
    }

    #[test]
    fn cancelled_reply_job_releases_reservation_and_skips_execution() {
        use std::sync::{Arc, Condvar, Mutex};

        let worker = CacheWorker::spawn_with_limits(8, 100, "test-cache-worker-cancel")
            .expect("cache worker");
        let gate = Arc::new((Mutex::new(false), Condvar::new()));
        let (started_tx, started_rx) = mpsc::sync_channel(1);
        let blocker_gate = Arc::clone(&gate);
        worker
            .try_enqueue_job(
                "blocker",
                0,
                None,
                JobCancellation::Write,
                Box::new(move || {
                    let _ = started_tx.send(());
                    let (lock, condvar) = &*blocker_gate;
                    let mut released = lock.lock().unwrap();
                    while !*released {
                        released = condvar.wait(released).unwrap();
                    }
                }),
            )
            .expect("blocker enqueue");
        started_rx.recv().expect("blocker started");

        let executed = Arc::new(AtomicBool::new(false));
        let executed_in_job = Arc::clone(&executed);
        let mut future = Box::pin(enqueue_reply_job(
            &worker,
            "cancelled_read",
            60,
            None,
            move || {
                executed_in_job.store(true, Ordering::SeqCst);
            },
        ));
        {
            use std::task::{Context, Poll, Wake, Waker};
            struct NoopWake;
            impl Wake for NoopWake {
                fn wake(self: Arc<Self>) {}
            }
            let waker = Waker::from(Arc::new(NoopWake));
            let mut cx = Context::from_waker(&waker);
            assert!(matches!(future.as_mut().poll(&mut cx), Poll::Pending));
        }
        assert_eq!(worker.shared.reserved_bytes_for_test(), 60);
        drop(future);

        let (barrier_tx, barrier_rx) = mpsc::sync_channel(1);
        worker
            .try_enqueue_job(
                "barrier",
                0,
                None,
                JobCancellation::Write,
                Box::new(move || {
                    let _ = barrier_tx.send(());
                }),
            )
            .expect("barrier enqueue");
        {
            let (lock, condvar) = &*gate;
            *lock.lock().unwrap() = true;
            condvar.notify_all();
        }
        barrier_rx.recv().expect("barrier finished");
        assert!(!executed.load(Ordering::SeqCst));
        assert_eq!(worker.shared.reserved_bytes_for_test(), 0);
    }

    fn wait_for_worker_reservation_release(worker: &CacheWorker, expected: usize) {
        let (done_tx, done_rx) = mpsc::sync_channel(1);
        worker
            .try_enqueue_job(
                "reservation_barrier",
                0,
                None,
                JobCancellation::Write,
                Box::new(move || {
                    let _ = done_tx.send(());
                }),
            )
            .expect("barrier enqueue");
        done_rx.recv().expect("barrier ran");
        assert_eq!(worker.shared.reserved_bytes_for_test(), expected);
    }

    #[test]
    fn worker_panic_is_contained_and_releases_reservation() {
        let worker = CacheWorker::spawn_with_limits(8, 100, "test-cache-worker-panic")
            .expect("cache worker");
        let before = block_on_cache_future(enqueue_reply_job(&worker, "before", 10, None, || 7));
        assert_eq!(before, Some(7));
        wait_for_worker_reservation_release(&worker, 0);
        let panicked = block_on_cache_future(enqueue_reply_job(
            &worker,
            "panic",
            40,
            None,
            || -> usize { panic!("boom") },
        ));
        assert_eq!(panicked, None);
        wait_for_worker_reservation_release(&worker, 0);
        let panicked_result = block_on_cache_future(worker.enqueue_reply_job_result_for_test(
            "panic_result",
            40,
            || -> usize { panic!("boom") },
        ));
        assert_eq!(panicked_result, Err(CacheReadError::WorkerFailed));
        wait_for_worker_reservation_release(&worker, 0);
        let after = block_on_cache_future(enqueue_reply_job(&worker, "after", 10, None, || 9));
        assert_eq!(after, Some(9));
        wait_for_worker_reservation_release(&worker, 0);
    }

    #[test]
    fn reply_read_reports_queue_saturation_and_recovers_after_drain() {
        use std::sync::{Arc, Condvar, Mutex};

        let worker = CacheWorker::spawn_with_limits(1, 100, "test-cache-worker-read-saturation")
            .expect("cache worker");
        let gate = Arc::new((Mutex::new(false), Condvar::new()));
        let (started_tx, started_rx) = mpsc::sync_channel(1);
        let blocker_gate = Arc::clone(&gate);
        worker
            .try_enqueue_job(
                "blocker",
                0,
                None,
                JobCancellation::Write,
                Box::new(move || {
                    let _ = started_tx.send(());
                    let (lock, condvar) = &*blocker_gate;
                    let mut released = lock.lock().unwrap();
                    while !*released {
                        released = condvar.wait(released).unwrap();
                    }
                }),
            )
            .expect("blocker enqueue");
        started_rx.recv().expect("blocker started");

        let (fill_tx, fill_rx) = mpsc::sync_channel(1);
        worker
            .try_enqueue_job(
                "fill",
                0,
                None,
                JobCancellation::Write,
                Box::new(move || {
                    let _ = fill_tx.send(());
                }),
            )
            .expect("queue accepts one filler job");

        let saturated = block_on_cache_future(worker.enqueue_reply_job_result_for_test(
            "read_saturated",
            0,
            || 42usize,
        ));
        assert_eq!(saturated, Err(CacheReadError::QueueSaturated));
        assert_eq!(worker.shared.reserved_bytes_for_test(), 0);

        {
            let (lock, condvar) = &*gate;
            *lock.lock().unwrap() = true;
            condvar.notify_all();
        }
        fill_rx.recv().expect("filler drained");
        let (barrier_tx, barrier_rx) = mpsc::sync_channel(1);
        worker
            .try_enqueue_job(
                "barrier",
                0,
                None,
                JobCancellation::Write,
                Box::new(move || {
                    let _ = barrier_tx.send(());
                }),
            )
            .expect("barrier enqueue after drain");
        barrier_rx.recv().expect("barrier ran");

        let recovered = block_on_cache_future(worker.enqueue_reply_job_result_for_test(
            "read_recovered",
            0,
            || 42usize,
        ));
        assert_eq!(recovered, Ok(42));
        assert_eq!(worker.shared.reserved_bytes_for_test(), 0);
    }

    #[test]
    fn cancelled_reply_read_result_skips_execution_while_queued() {
        use std::sync::{Arc, Condvar, Mutex};

        let worker = CacheWorker::spawn_with_limits(8, 100, "test-cache-worker-read-cancel")
            .expect("cache worker");
        let gate = Arc::new((Mutex::new(false), Condvar::new()));
        let (started_tx, started_rx) = mpsc::sync_channel(1);
        let blocker_gate = Arc::clone(&gate);
        worker
            .try_enqueue_job(
                "blocker",
                0,
                None,
                JobCancellation::Write,
                Box::new(move || {
                    let _ = started_tx.send(());
                    let (lock, condvar) = &*blocker_gate;
                    let mut released = lock.lock().unwrap();
                    while !*released {
                        released = condvar.wait(released).unwrap();
                    }
                }),
            )
            .expect("blocker enqueue");
        started_rx.recv().expect("blocker started");

        let executed = Arc::new(AtomicBool::new(false));
        let executed_in_job = Arc::clone(&executed);
        let mut future =
            Box::pin(
                worker.enqueue_reply_job_result_for_test("cancelled_read", 0, move || {
                    executed_in_job.store(true, Ordering::SeqCst);
                    7usize
                }),
            );
        {
            use std::task::{Context, Poll, Wake, Waker};
            struct NoopWake;
            impl Wake for NoopWake {
                fn wake(self: Arc<Self>) {}
            }
            let waker = Waker::from(Arc::new(NoopWake));
            let mut cx = Context::from_waker(&waker);
            assert!(matches!(future.as_mut().poll(&mut cx), Poll::Pending));
        }
        drop(future);

        let (barrier_tx, barrier_rx) = mpsc::sync_channel(1);
        worker
            .try_enqueue_job(
                "barrier",
                0,
                None,
                JobCancellation::Write,
                Box::new(move || {
                    let _ = barrier_tx.send(());
                }),
            )
            .expect("barrier enqueue");
        {
            let (lock, condvar) = &*gate;
            *lock.lock().unwrap() = true;
            condvar.notify_all();
        }
        barrier_rx.recv().expect("barrier finished");
        assert!(!executed.load(Ordering::SeqCst));
        assert_eq!(worker.shared.reserved_bytes_for_test(), 0);
    }

    #[test]
    fn worker_shutdown_drains_queued_work_joins_and_rejects_new_jobs() {
        let worker = CacheWorker::spawn_with_limits(8, 100, "test-cache-worker-shutdown")
            .expect("cache worker");
        let (drain_tx, drain_rx) = mpsc::sync_channel(3);
        for index in 0..3 {
            let tx = drain_tx.clone();
            worker
                .try_enqueue_job(
                    "queued",
                    10,
                    None,
                    JobCancellation::Write,
                    Box::new(move || {
                        let _ = tx.send(index);
                    }),
                )
                .expect("queued before shutdown");
        }
        assert_eq!(
            worker.shutdown_with_timeout(Duration::from_secs(2)),
            CacheShutdownOutcome::Drained
        );
        assert_eq!(
            worker.shutdown_with_timeout(Duration::from_secs(2)),
            CacheShutdownOutcome::AlreadyShutdown,
            "repeated shutdown must be idempotent"
        );
        let drained = (0..3)
            .map(|_| drain_rx.recv().expect("shutdown drained queued job"))
            .collect::<Vec<_>>();
        assert_eq!(drained, vec![0, 1, 2]);
        assert_eq!(worker.shared.reserved_bytes_for_test(), 0);
        assert_eq!(
            worker.flush_with_timeout(Duration::from_millis(50)),
            CacheFlushOutcome::Closed
        );
        assert_eq!(
            worker.try_enqueue(Box::new(|| {})),
            Err(CacheEnqueueError::Closed),
            "shutdown must reject new submissions"
        );
        assert_eq!(
            worker.try_enqueue_job(
                "post_shutdown",
                0,
                None,
                JobCancellation::Write,
                Box::new(|| {}),
            ),
            Err(CacheEnqueueError::Closed)
        );
        let closed_result = block_on_cache_future(worker.enqueue_reply_job_result_for_test(
            "closed_read",
            0,
            || 1usize,
        ));
        assert_eq!(closed_result, Err(CacheReadError::WorkerUnavailable));
    }

    #[test]
    fn concurrent_shutdown_calls_are_idempotent() {
        use std::sync::{Arc, Barrier, Condvar, Mutex};

        let worker = Arc::new(
            CacheWorker::spawn_with_limits(4, 100, "test-cache-worker-shutdown-concurrent")
                .expect("cache worker"),
        );
        let gate = Arc::new((Mutex::new(false), Condvar::new()));
        let (started_tx, started_rx) = mpsc::sync_channel(1);
        let blocker_gate = Arc::clone(&gate);
        worker
            .try_enqueue_job(
                "blocker",
                0,
                None,
                JobCancellation::Write,
                Box::new(move || {
                    let _ = started_tx.send(());
                    let (lock, condvar) = &*blocker_gate;
                    let mut released = lock.lock().unwrap();
                    while !*released {
                        released = condvar.wait(released).unwrap();
                    }
                }),
            )
            .expect("blocker enqueue");
        started_rx.recv().expect("blocker started");

        let start_barrier = Arc::new(Barrier::new(2));
        let handles = (0..2)
            .map(|_| {
                let worker = Arc::clone(&worker);
                let start_barrier = Arc::clone(&start_barrier);
                std::thread::spawn(move || {
                    start_barrier.wait();
                    worker.shutdown_with_timeout(Duration::from_secs(2))
                })
            })
            .collect::<Vec<_>>();
        std::thread::sleep(Duration::from_millis(20));
        {
            let (lock, condvar) = &*gate;
            *lock.lock().unwrap() = true;
            condvar.notify_all();
        }
        let outcomes = handles
            .into_iter()
            .map(|handle| handle.join().expect("shutdown thread"))
            .collect::<Vec<_>>();
        assert!(outcomes.contains(&CacheShutdownOutcome::Drained));
        assert!(outcomes.contains(&CacheShutdownOutcome::AlreadyShutdown));
    }

    #[test]
    fn shutdown_unblocks_waiting_control_submission_with_closed() {
        use std::sync::{Arc, Condvar, Mutex};

        let worker = Arc::new(
            CacheWorker::spawn_with_limits(1, 100, "test-cache-worker-shutdown-control")
                .expect("cache worker"),
        );
        let gate = Arc::new((Mutex::new(false), Condvar::new()));
        let (started_tx, started_rx) = mpsc::sync_channel(1);
        let blocker_gate = Arc::clone(&gate);
        worker
            .try_enqueue_job(
                "blocker",
                0,
                None,
                JobCancellation::Write,
                Box::new(move || {
                    let _ = started_tx.send(());
                    let (lock, condvar) = &*blocker_gate;
                    let mut released = lock.lock().unwrap();
                    while !*released {
                        released = condvar.wait(released).unwrap();
                    }
                }),
            )
            .expect("blocker enqueue");
        started_rx.recv().expect("blocker started");

        let (fill_tx, fill_rx) = mpsc::sync_channel(1);
        worker
            .try_enqueue_job(
                "fill",
                0,
                None,
                JobCancellation::Write,
                Box::new(move || {
                    let _ = fill_tx.send(());
                }),
            )
            .expect("filler fills the queue");

        let (clear_ran_tx, clear_ran_rx) = mpsc::sync_channel(1);
        let mut clear_future = Box::pin(worker.enqueue_control_job(
            "clear_all",
            None,
            Box::new(move || {
                let _ = clear_ran_tx.send(());
            }),
        ));
        {
            use std::task::{Context, Poll, Wake, Waker};
            struct NoopWake;
            impl Wake for NoopWake {
                fn wake(self: Arc<Self>) {}
            }
            let waker = Waker::from(Arc::new(NoopWake));
            let mut cx = Context::from_waker(&waker);
            assert!(
                matches!(clear_future.as_mut().poll(&mut cx), Poll::Pending),
                "control submission must wait while the queue is full"
            );
        }

        let shutdown_worker = Arc::clone(&worker);
        let shutdown_thread = std::thread::spawn(move || {
            shutdown_worker.shutdown_with_timeout(Duration::from_secs(2))
        });
        assert_eq!(
            block_on_cache_future(clear_future),
            Err(CacheEnqueueError::Closed),
            "shutdown must unblock the waiting control submission"
        );
        {
            let (lock, condvar) = &*gate;
            *lock.lock().unwrap() = true;
            condvar.notify_all();
        }
        fill_rx.recv().expect("filler drained");
        assert_eq!(
            shutdown_thread.join().expect("shutdown thread"),
            CacheShutdownOutcome::Drained
        );
        assert!(
            clear_ran_rx.try_recv().is_err(),
            "closed control job must not run"
        );
    }

    #[test]
    fn shutdown_times_out_promptly_when_blocked_and_later_drains() {
        use std::sync::{Arc, Condvar, Mutex};

        let worker = CacheWorker::spawn_with_limits(4, 100, "test-cache-worker-shutdown-timeout")
            .expect("cache worker");
        let gate = Arc::new((Mutex::new(false), Condvar::new()));
        let (started_tx, started_rx) = mpsc::sync_channel(1);
        let blocker_gate = Arc::clone(&gate);
        worker
            .try_enqueue_job(
                "blocker",
                0,
                None,
                JobCancellation::Write,
                Box::new(move || {
                    let _ = started_tx.send(());
                    let (lock, condvar) = &*blocker_gate;
                    let mut released = lock.lock().unwrap();
                    while !*released {
                        released = condvar.wait(released).unwrap();
                    }
                }),
            )
            .expect("blocker enqueue");
        started_rx.recv().expect("blocker started");

        let start = Instant::now();
        assert_eq!(
            worker.shutdown_with_timeout(Duration::from_millis(50)),
            CacheShutdownOutcome::TimedOut
        );
        assert!(
            start.elapsed() < Duration::from_secs(1),
            "shutdown timeout must return promptly"
        );
        assert_eq!(
            worker.shutdown_with_timeout(Duration::from_millis(50)),
            CacheShutdownOutcome::TimedOut,
            "a still blocked worker must time out again"
        );

        {
            let (lock, condvar) = &*gate;
            *lock.lock().unwrap() = true;
            condvar.notify_all();
        }
        assert_eq!(
            worker.shutdown_with_timeout(Duration::from_secs(2)),
            CacheShutdownOutcome::Drained
        );
        assert_eq!(
            worker.shutdown_with_timeout(Duration::from_secs(2)),
            CacheShutdownOutcome::AlreadyShutdown
        );
    }

    #[test]
    fn panic_is_isolated_subsequent_writes_drain_and_shutdown_succeeds() {
        let worker = CacheWorker::spawn_with_limits(8, 100, "test-cache-worker-panic-shutdown")
            .expect("cache worker");
        worker
            .try_enqueue_job(
                "panic",
                10,
                None,
                JobCancellation::Write,
                Box::new(|| panic!("boom")),
            )
            .expect("panicking job enqueue");
        let (write_tx, write_rx) = mpsc::sync_channel(1);
        worker
            .try_enqueue_job(
                "after_panic",
                10,
                None,
                JobCancellation::Write,
                Box::new(move || {
                    let _ = write_tx.send(77usize);
                }),
            )
            .expect("queued write after panic");
        assert_eq!(write_rx.recv().expect("queued write drained"), 77);
        assert_eq!(
            worker.flush_with_timeout(Duration::from_secs(2)),
            CacheFlushOutcome::Flushed
        );
        assert_eq!(
            worker.shared.reserved_bytes_for_test(),
            0,
            "panicking and subsequent jobs must release their reservations"
        );
        assert_eq!(
            worker.shutdown_with_timeout(Duration::from_secs(2)),
            CacheShutdownOutcome::Drained
        );
        assert_eq!(
            worker.shared.reserved_bytes_for_test(),
            0,
            "panicking and subsequent jobs must release their reservations"
        );
    }

    #[test]
    fn flush_drains_pending_writes_keeps_worker_open_and_times_out_when_blocked() {
        use std::sync::{Arc, Condvar, Mutex};

        let worker = CacheWorker::spawn_with_limits(8, 1000, "test-cache-worker-flush")
            .expect("cache worker");
        let (done_tx, done_rx) = mpsc::sync_channel(3);
        for index in 0..3usize {
            let tx = done_tx.clone();
            worker
                .try_enqueue_job(
                    "queued_write",
                    10,
                    None,
                    JobCancellation::Write,
                    Box::new(move || {
                        let _ = tx.send(index);
                    }),
                )
                .expect("queued write before flush");
        }
        assert_eq!(
            worker.flush_with_timeout(Duration::from_secs(2)),
            CacheFlushOutcome::Flushed
        );
        let drained = (0..3)
            .map(|_| {
                done_rx
                    .try_recv()
                    .expect("write drained before flush returned")
            })
            .collect::<Vec<_>>();
        assert_eq!(drained, vec![0, 1, 2]);

        let (after_tx, after_rx) = mpsc::sync_channel(1);
        worker
            .try_enqueue_job(
                "after_flush",
                10,
                None,
                JobCancellation::Write,
                Box::new(move || {
                    let _ = after_tx.send(1usize);
                }),
            )
            .expect("flush must keep the worker open");
        assert_eq!(after_rx.recv().expect("write after flush ran"), 1);

        let gate = Arc::new((Mutex::new(false), Condvar::new()));
        let (started_tx, started_rx) = mpsc::sync_channel(1);
        let blocker_gate = Arc::clone(&gate);
        worker
            .try_enqueue_job(
                "blocker",
                0,
                None,
                JobCancellation::Write,
                Box::new(move || {
                    let _ = started_tx.send(());
                    let (lock, condvar) = &*blocker_gate;
                    let mut released = lock.lock().unwrap();
                    while !*released {
                        released = condvar.wait(released).unwrap();
                    }
                }),
            )
            .expect("blocker enqueue");
        started_rx.recv().expect("blocker started");

        let start = Instant::now();
        assert_eq!(
            worker.flush_with_timeout(Duration::from_millis(50)),
            CacheFlushOutcome::TimedOut
        );
        assert!(
            start.elapsed() < Duration::from_secs(1),
            "flush timeout must return promptly"
        );
        {
            let (lock, condvar) = &*gate;
            *lock.lock().unwrap() = true;
            condvar.notify_all();
        }
        assert_eq!(
            worker.flush_with_timeout(Duration::from_secs(2)),
            CacheFlushOutcome::Flushed
        );
        let (post_tx, post_rx) = mpsc::sync_channel(1);
        worker
            .try_enqueue_job(
                "post_timeout_flush",
                10,
                None,
                JobCancellation::Write,
                Box::new(move || {
                    let _ = post_tx.send(2usize);
                }),
            )
            .expect("worker remains open after timed out flush");
        assert_eq!(post_rx.recv().expect("post-flush write ran"), 2);
        assert_eq!(
            worker.shutdown_with_timeout(Duration::from_secs(2)),
            CacheShutdownOutcome::Drained
        );
    }

    #[test]
    fn flush_reports_worker_failure_when_barrier_reply_drops() {
        let worker = CacheWorker::spawn_with_limits(4, 100, "test-cache-worker-flush-failed")
            .expect("cache worker");
        assert_eq!(
            worker.flush_with_barrier_for_test(Duration::from_secs(2), || panic!("barrier boom")),
            CacheFlushOutcome::WorkerFailed
        );
        assert_eq!(
            worker.flush_with_timeout(Duration::from_secs(2)),
            CacheFlushOutcome::Flushed,
            "worker must remain usable after a panicking barrier"
        );
        assert_eq!(
            worker.shutdown_with_timeout(Duration::from_secs(2)),
            CacheShutdownOutcome::Drained
        );
    }

    #[test]
    fn stale_write_before_clear_all_is_skipped_after_invalidation() {
        use std::sync::{Arc, Condvar, Mutex};

        let _epoch_guard = CACHE_EPOCH_TEST_LOCK.lock().unwrap();
        let path = std::env::temp_dir().join(format!(
            "flowsurface-cache-epoch-{}-{}.redb",
            std::process::id(),
            uuid::Uuid::new_v4()
        ));
        let cache = Arc::new(Mutex::new(MarketDataCache {
            db: open_initialized_database(&path).unwrap(),
            path: path.clone(),
        }));
        let worker = CacheWorker::spawn_with_limits(8, 1024, "test-cache-worker-epoch")
            .expect("cache worker");
        let gate = Arc::new((Mutex::new(false), Condvar::new()));
        let (started_tx, started_rx) = mpsc::sync_channel(1);
        let blocker_gate = Arc::clone(&gate);
        worker
            .try_enqueue_job(
                "blocker",
                0,
                None,
                JobCancellation::Write,
                Box::new(move || {
                    let _ = started_tx.send(());
                    let (lock, condvar) = &*blocker_gate;
                    let mut released = lock.lock().unwrap();
                    while !*released {
                        released = condvar.wait(released).unwrap();
                    }
                }),
            )
            .expect("blocker enqueue");
        started_rx.recv().expect("blocker started");
        let stale_epoch = current_cache_epoch();

        // Admit a clear and a write captured before the clear while the worker
        // is still blocked. The worker must skip the now-stale write.
        let clear_cache = Arc::clone(&cache);
        let (cleared_tx, cleared_rx) = mpsc::sync_channel(1);
        worker
            .try_enqueue_job(
                "clear_all",
                0,
                None,
                JobCancellation::Write,
                Box::new(move || {
                    clear_cache.lock().unwrap().clear_all().unwrap();
                    let _ = cleared_tx.send(());
                }),
            )
            .expect("clear enqueue");
        let stale_cache = Arc::clone(&cache);
        worker
            .try_enqueue_job(
                "stale_write",
                0,
                Some(stale_epoch),
                JobCancellation::Write,
                Box::new(move || {
                    let cache = stale_cache.lock().unwrap();
                    let write = cache.db.begin_write().unwrap();
                    {
                        let mut table = write.open_table(KLINE_TABLE).unwrap();
                        table.insert("stale", b"stale".as_slice()).unwrap();
                    }
                    write.commit().unwrap();
                }),
            )
            .expect("stale write enqueue before invalidation");

        let fresh_cache = Arc::clone(&cache);
        let (fresh_tx, fresh_rx) = mpsc::sync_channel(1);
        worker
            .try_enqueue_job(
                "fresh_write",
                0,
                None,
                JobCancellation::Write,
                Box::new(move || {
                    let cache = fresh_cache.lock().unwrap();
                    let write = cache.db.begin_write().unwrap();
                    {
                        let mut table = write.open_table(KLINE_TABLE).unwrap();
                        table.insert("fresh", b"fresh".as_slice()).unwrap();
                    }
                    write.commit().unwrap();
                    let _ = fresh_tx.send(());
                }),
            )
            .expect("fresh write enqueue");
        {
            let (lock, condvar) = &*gate;
            *lock.lock().unwrap() = true;
            condvar.notify_all();
        }
        cleared_rx.recv().expect("cache cleared");
        assert!(current_cache_epoch() > stale_epoch);
        fresh_rx.recv().expect("fresh write ran");

        {
            let cache = cache.lock().unwrap();
            assert!(
                cache.read_value(KLINE_TABLE, "stale").unwrap().is_none(),
                "pre-invalidation write must be skipped"
            );
            assert!(
                cache.read_value(KLINE_TABLE, "fresh").unwrap().is_some(),
                "worker must continue executing after skipped write"
            );
        }
        drop(worker);
        drop(cache);
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn stale_epoch_write_is_rejected_upfront_without_reserving_bytes_or_queue_slots() {
        let _epoch_guard = CACHE_EPOCH_TEST_LOCK.lock().unwrap();
        let worker = CacheWorker::spawn_with_limits(1, 100, "test-cache-worker-stale-upfront")
            .expect("cache worker");
        let stale_epoch = current_cache_epoch();
        let current_epoch = bump_cache_epoch();
        assert!(current_epoch > stale_epoch);

        let executed = Arc::new(AtomicBool::new(false));
        let executed_in_job = Arc::clone(&executed);
        let rejected = worker.try_enqueue_job(
            "stale_write",
            80,
            Some(stale_epoch),
            JobCancellation::Write,
            Box::new(move || {
                executed_in_job.store(true, Ordering::SeqCst);
            }),
        );
        assert_eq!(rejected, Err(CacheEnqueueError::StaleEpoch));
        assert_eq!(
            worker.shared.reserved_bytes_for_test(),
            0,
            "stale writes must not reserve payload bytes"
        );

        let (fresh_tx, fresh_rx) = mpsc::sync_channel(1);
        worker
            .try_enqueue_job(
                "fresh_write",
                80,
                Some(current_epoch),
                JobCancellation::Write,
                Box::new(move || {
                    let _ = fresh_tx.send(());
                }),
            )
            .expect("stale rejection must not consume a queue slot or byte budget");
        fresh_rx.recv().expect("fresh write ran");
        let (barrier_tx, barrier_rx) = mpsc::sync_channel(1);
        worker
            .try_enqueue_job(
                "barrier",
                0,
                None,
                JobCancellation::Write,
                Box::new(move || {
                    let _ = barrier_tx.send(());
                }),
            )
            .expect("barrier enqueue");
        barrier_rx.recv().expect("barrier ran");
        assert!(!executed.load(Ordering::SeqCst));
        assert_eq!(worker.shared.reserved_bytes_for_test(), 0);
    }

    #[test]
    fn control_clear_is_admitted_after_full_queue_of_stale_writes_drains() {
        use std::sync::{Arc, Condvar, Mutex};

        let _epoch_guard = CACHE_EPOCH_TEST_LOCK.lock().unwrap();
        let path = std::env::temp_dir().join(format!(
            "flowsurface-cache-control-clear-{}-{}.redb",
            std::process::id(),
            uuid::Uuid::new_v4()
        ));
        let cache = Arc::new(Mutex::new(MarketDataCache {
            db: open_initialized_database(&path).unwrap(),
            path: path.clone(),
        }));
        let worker = CacheWorker::spawn_with_limits(2, 1024, "test-cache-worker-control-clear")
            .expect("cache worker");
        let gate = Arc::new((Mutex::new(false), Condvar::new()));
        let (started_tx, started_rx) = mpsc::sync_channel(1);
        let blocker_gate = Arc::clone(&gate);
        worker
            .try_enqueue_job(
                "blocker",
                0,
                None,
                JobCancellation::Write,
                Box::new(move || {
                    let _ = started_tx.send(());
                    let (lock, condvar) = &*blocker_gate;
                    let mut released = lock.lock().unwrap();
                    while !*released {
                        released = condvar.wait(released).unwrap();
                    }
                }),
            )
            .expect("blocker enqueue");
        started_rx.recv().expect("blocker started");

        let stale_epoch = current_cache_epoch();
        let stale_executed = Arc::new(AtomicBool::new(false));
        for _ in 0..2 {
            let stale_executed_in_job = Arc::clone(&stale_executed);
            worker
                .try_enqueue_job(
                    "stale_fill",
                    10,
                    Some(stale_epoch),
                    JobCancellation::Write,
                    Box::new(move || {
                        stale_executed_in_job.store(true, Ordering::SeqCst);
                    }),
                )
                .expect("queue accepts stale write before invalidation");
        }
        assert_eq!(
            worker.try_enqueue_job(
                "overflow",
                10,
                Some(stale_epoch),
                JobCancellation::Write,
                Box::new(|| {}),
            ),
            Err(CacheEnqueueError::Full),
            "queue must be saturated before the clear is submitted"
        );
        assert_eq!(worker.shared.reserved_bytes_for_test(), 20);

        let current_epoch = bump_cache_epoch();
        assert!(current_epoch > stale_epoch);

        let clear_cache = Arc::clone(&cache);
        let (cleared_tx, cleared_rx) = mpsc::sync_channel(1);
        let mut clear_future = Box::pin(worker.enqueue_control_job(
            "clear_all",
            None,
            Box::new(move || {
                clear_cache.lock().unwrap().clear_all().unwrap();
                let _ = cleared_tx.send(());
            }),
        ));
        {
            use std::task::{Context, Poll, Wake, Waker};
            struct NoopWake;
            impl Wake for NoopWake {
                fn wake(self: Arc<Self>) {}
            }
            let waker = Waker::from(Arc::new(NoopWake));
            let mut cx = Context::from_waker(&waker);
            assert!(
                matches!(clear_future.as_mut().poll(&mut cx), Poll::Pending),
                "clear must wait for queue space without failing"
            );
        }
        {
            let (lock, condvar) = &*gate;
            *lock.lock().unwrap() = true;
            condvar.notify_all();
        }
        assert_eq!(
            block_on_cache_future(clear_future),
            Ok(()),
            "worker wakeup must admit the clear job"
        );
        cleared_rx.recv().expect("clear job ran");
        assert!(
            !stale_executed.load(Ordering::SeqCst),
            "stale queued writes must drain as no-ops"
        );
        assert_eq!(worker.shared.reserved_bytes_for_test(), 0);
        drop(worker);
        drop(cache);
        std::fs::remove_file(path).unwrap();
    }

    fn block_on_cache_future<F: std::future::Future>(future: F) -> F::Output {
        use std::task::{Context, Poll, Wake, Waker};
        struct NoopWake;
        impl Wake for NoopWake {
            fn wake(self: Arc<Self>) {}
        }
        let waker = Waker::from(Arc::new(NoopWake));
        let mut cx = Context::from_waker(&waker);
        let mut future = Box::pin(future);
        loop {
            if let Poll::Ready(output) = future.as_mut().poll(&mut cx) {
                return output;
            }
            std::thread::yield_now();
        }
    }
}
