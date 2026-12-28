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

pub(crate) use {
    coordinator::GexDataCoordinator,
    fetch::{
        DeriveInstrumentsFetchResult, DeriveTradesFetchResult, GexConsumer, GexFetchResult,
        GexProxyFetchCompletion, QuantWheelFetchCompletion, execute_derive_instruments_fetch,
        execute_derive_trades_fetch, execute_fetch, execute_proxy_fetch, execute_quantwheel_fetch,
    },
};

#[cfg(test)]
pub(crate) use {
    fetch::{
        DERIVE_INITIAL_BACKFILL_MS, DERIVE_TRADE_REFRESH_MS, EXPIRED_THRESHOLD_MS,
        FRESH_THRESHOLD_MS, GexFetchKind, INSTRUMENT_TTL_MS, MARKET_SNAPSHOT_TTL_MS,
        OptionsChainKey, PROXY_REFRESH_MS, QUANTWHEEL_REFRESH_MS,
    },
    persistence::{DerivedGexSeriesKey, PERSISTENT_SAVE_DEBOUNCE_MS, PendingGexSave},
};
