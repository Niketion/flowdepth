//! Compatibility facade for the extracted `flowsurface-cache` workspace crate.
//!
//! The cache singleton, worker lifecycle, database tables, codec, coverage
//! rules, and GEX/Derive stores live in `flowsurface-cache`.

pub(crate) use cache::{
    CACHE_WORKER_SHUTDOWN_TIMEOUT, CacheFlushOutcome, CacheReadError, CacheRecord,
    CacheShutdownOutcome, GexHistoryCacheRead, MarketDataCache, clear_market_cache_async,
    current_cache_epoch, estimate_bubble_summaries_bytes, estimate_derive_trades_bytes,
    estimate_gex_snapshot_bytes, estimate_proxy_points_bytes, estimate_records_bytes,
    flush_market_cache_worker, merge_bubble_summaries, run_market_cache_blocking,
    run_market_cache_blocking_result, run_market_cache_write, shutdown_market_cache_worker,
    try_enqueue_market_cache_write,
};

#[cfg(test)]
pub(crate) use cache::{
    CACHE_EPOCH_TEST_LOCK, CacheInvalidKind, CacheStorageError, CacheWorkerBenchHandle,
    bump_cache_epoch_for_bench,
};
