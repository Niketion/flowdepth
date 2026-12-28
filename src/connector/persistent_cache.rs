//! Compatibility facade for the extracted `flowsurface-cache` workspace crate.
//!
//! The cache singleton, worker lifecycle, database tables, codec, coverage
//! rules, and GEX/Derive stores live in `flowsurface-cache`.

pub(crate) use cache::{
    CACHE_WORKER_SHUTDOWN_TIMEOUT, CacheFlushOutcome, CacheShutdownOutcome, MarketDataCache,
    clear_market_cache_async, current_cache_epoch, estimate_bubble_summaries_bytes,
    estimate_records_bytes, flush_market_cache_worker, merge_bubble_summaries,
    run_market_cache_blocking, run_market_cache_write, shutdown_market_cache_worker,
};

#[cfg(test)]
pub(crate) use cache::{CACHE_EPOCH_TEST_LOCK, CacheWorkerBenchHandle, bump_cache_epoch_for_bench};
