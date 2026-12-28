//! Compatibility facade for the extracted `flowsurface-gex` workspace crate.

pub(crate) use ::gex::{
    DeriveInstrumentsFetchResult, DeriveTradesFetchResult, GexCacheLoadRequest, GexCacheLoadResult,
    GexConsumer, GexDataCoordinator, GexFetchResult, GexProxyFetchCompletion,
    QuantWheelFetchCompletion, execute_cache_load, execute_derive_instruments_fetch,
    execute_derive_trades_fetch, execute_fetch, execute_proxy_fetch, execute_quantwheel_fetch,
};
