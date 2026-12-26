//! FlowDepth GEX data coordination.
//!
//! The coordinator owns in-memory GEX/series/derive state. Network fetch helpers
//! live in `fetch`, and JSON snapshot persistence lives in `persistence`.

mod coordinator;
mod fetch;
mod persistence;
#[cfg(test)]
mod tests;

pub(crate) use coordinator::{GexCacheLoadRequest, GexCacheLoadResult, execute_cache_load};

#[allow(unused_imports)]
pub use {
    coordinator::GexDataCoordinator,
    fetch::{
        DERIVE_FETCH_OVERLAP_MS, DERIVE_INITIAL_BACKFILL_MS, DERIVE_INSTRUMENT_REFRESH_MS,
        DERIVE_RETENTION_MS, DERIVE_TRADE_REFRESH_MS, DeriveInstrumentsFetchResult,
        DeriveTradeFetchRequest, DeriveTradesFetchResult, EXPIRED_THRESHOLD_MS, FRESH_THRESHOLD_MS,
        GexConsumer, GexFetchKind, GexFetchResult, GexProxyFetchCompletion, INSTRUMENT_TTL_MS,
        MARKET_SNAPSHOT_TTL_MS, OptionsChainKey, PROXY_REFRESH_MS, QUANTWHEEL_REFRESH_MS,
        QuantWheelFetchCompletion, execute_derive_instruments_fetch, execute_derive_trades_fetch,
        execute_fetch, execute_proxy_fetch, execute_quantwheel_fetch,
    },
    persistence::{
        DerivedGexSeriesKey, PERSISTENT_SAVE_DEBOUNCE_MS, PendingGexInvalidation, PendingGexSave,
        series_cache_key,
    },
};
