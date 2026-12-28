//! Persistent, validated cache for every bounded historical market-data fetch.
//!
//! Data is stored in bounded time buckets so a later request can reuse an arbitrary
//! prefix/suffix and fetch only genuine coverage gaps. Every value has a schema
//! marker and checksum; decoded records are also validated semantically before
//! they are allowed back into the chart.

mod codec;
mod coverage;
mod database;
mod error;
mod gex;
mod worker;

#[cfg(test)]
mod tests;

pub use codec::{
    estimate_bubble_summaries_bytes, estimate_derive_trades_bytes, estimate_gex_snapshot_bytes,
    estimate_proxy_points_bytes, estimate_records_bytes, merge_bubble_summaries,
};
pub use coverage::CacheSlice;
pub use database::MarketDataCache;
pub use error::{CacheInvalidKind, CacheReadError, CacheRecord, CacheStorageError};
pub use gex::GexHistoryCacheRead;
#[cfg(any(test, feature = "test-support"))]
#[doc(hidden)]
pub use worker::CacheWorkerBenchHandle;
pub use worker::{CACHE_WORKER_SHUTDOWN_TIMEOUT, CacheFlushOutcome, CacheShutdownOutcome};

use error::CacheEnqueueError;
#[cfg(any(test, feature = "test-support"))]
use std::sync::Mutex;
use std::sync::{
    Arc, OnceLock,
    atomic::{AtomicBool, AtomicU64, Ordering},
};
use std::time::Duration;
use worker::{CACHE_WORKER, CacheTask, CacheWorker, JobCancellation, cache_worker};

/// Monotonic generation bumped whenever cached data is invalidated.
static CACHE_EPOCH: AtomicU64 = AtomicU64::new(0);

#[cfg(any(test, feature = "test-support"))]
#[doc(hidden)]
pub static CACHE_EPOCH_TEST_LOCK: Mutex<()> = Mutex::new(());

static CACHE: OnceLock<Option<MarketDataCache>> = OnceLock::new();

/// Lazily opens the process-wide cache. A cache failure never blocks fetching.
fn market_cache() -> Option<&'static MarketDataCache> {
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

pub fn current_cache_epoch() -> u64 {
    CACHE_EPOCH.load(Ordering::Acquire)
}

fn bump_cache_epoch() -> u64 {
    CACHE_EPOCH.fetch_add(1, Ordering::AcqRel).saturating_add(1)
}

#[cfg(any(test, feature = "test-support"))]
#[doc(hidden)]
pub fn bump_cache_epoch_for_bench() -> u64 {
    bump_cache_epoch()
}

/// Drains and shuts down the global cache worker for process exit without
/// initializing a worker that was never started.
pub fn shutdown_market_cache_worker(timeout: Duration) -> CacheShutdownOutcome {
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
pub fn flush_market_cache_worker(timeout: Duration) -> CacheFlushOutcome {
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
pub async fn run_market_cache_blocking_result<T, F>(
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
pub async fn run_market_cache_blocking<T, F>(operation: &'static str, f: F) -> Option<T>
where
    T: Send + 'static,
    F: FnOnce(&'static MarketDataCache) -> T + Send + 'static,
{
    run_market_cache_blocking_result(operation, f).await.ok()
}

/// Admits a fire-and-forget cache write gated by the invalidation epoch.
/// Returns false when the worker is closed, full, over budget, or the epoch is stale.
pub fn try_enqueue_market_cache_write<F>(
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
pub async fn run_market_cache_write<F>(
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
