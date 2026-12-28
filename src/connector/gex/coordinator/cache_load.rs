use exchange::{
    UnixMs,
    options::{OptionsUnderlying, derive::DeriveMakerTrade, gex_monitor::GexProxyHistoryPoint},
};
use rustc_hash::FxHashMap;
use std::hash::Hash;

use crate::connector::gex::persistence::{
    DerivedGexSeriesKey, derive_cache_key, legacy_series_cache_key, proxy_cache_key,
    series_cache_key,
};
use crate::connector::persistent_cache::{
    CacheReadError, CacheRecord, GexHistoryCacheRead, run_market_cache_blocking_result,
};

pub(crate) const CACHE_LOAD_RETRY_BASE_MS: u64 = 1_000;
pub(crate) const CACHE_LOAD_RETRY_MAX_MS: u64 = 30_000;
pub(crate) const CACHE_LOAD_MAX_ATTEMPTS: u32 = 5;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum CacheLoadState {
    #[cfg(test)]
    NotRequested,
    Loading {
        epoch: u64,
        cache_epoch: u64,
        attempts: u32,
    },
    Loaded,
    LoadedEmpty,
    Invalid,
    TemporaryFailure {
        attempts: u32,
        retry_after: UnixMs,
        last_error: CacheReadError,
    },
}

#[derive(Debug, Clone)]
pub(crate) enum GexCacheLoadRequest {
    ProxyHistory {
        underlying: OptionsUnderlying,
        epoch: u64,
        cache_epoch: u64,
    },
    DeriveTrades {
        underlying: OptionsUnderlying,
        epoch: u64,
        cache_epoch: u64,
    },
    GexHistory {
        key: DerivedGexSeriesKey,
        from: UnixMs,
        to: UnixMs,
        epoch: u64,
        cache_epoch: u64,
    },
}

#[derive(Debug, Clone)]
pub(crate) enum GexCacheLoadResult {
    ProxyHistory {
        underlying: OptionsUnderlying,
        epoch: u64,
        cache_epoch: u64,
        result: Result<CacheRecord<Vec<GexProxyHistoryPoint>>, CacheReadError>,
    },
    DeriveTrades {
        underlying: OptionsUnderlying,
        epoch: u64,
        cache_epoch: u64,
        result: Result<CacheRecord<Vec<DeriveMakerTrade>>, CacheReadError>,
    },
    GexHistory {
        key: DerivedGexSeriesKey,
        epoch: u64,
        cache_epoch: u64,
        result: Result<(GexHistoryCacheRead, GexHistoryCacheRead), CacheReadError>,
    },
}

impl GexCacheLoadResult {
    pub(super) fn epochs(&self) -> (u64, u64) {
        match self {
            Self::ProxyHistory {
                epoch, cache_epoch, ..
            }
            | Self::DeriveTrades {
                epoch, cache_epoch, ..
            }
            | Self::GexHistory {
                epoch, cache_epoch, ..
            } => (*epoch, *cache_epoch),
        }
    }
}

pub(crate) async fn execute_cache_load(request: GexCacheLoadRequest) -> GexCacheLoadResult {
    match request {
        GexCacheLoadRequest::ProxyHistory {
            underlying,
            epoch,
            cache_epoch,
        } => {
            let key = proxy_cache_key(underlying);
            let result = run_market_cache_blocking_result("read_gex_proxy_history", move |cache| {
                cache.read_gex_proxy_history(&key)
            })
            .await
            .and_then(|result| result.map_err(CacheReadError::Storage));
            GexCacheLoadResult::ProxyHistory {
                underlying,
                epoch,
                cache_epoch,
                result,
            }
        }
        GexCacheLoadRequest::DeriveTrades {
            underlying,
            epoch,
            cache_epoch,
        } => {
            let key = derive_cache_key(underlying);
            let result =
                run_market_cache_blocking_result("read_derive_maker_trades", move |cache| {
                    cache.read_derive_maker_trades(&key)
                })
                .await
                .and_then(|result| result.map_err(CacheReadError::Storage));
            GexCacheLoadResult::DeriveTrades {
                underlying,
                epoch,
                cache_epoch,
                result,
            }
        }
        GexCacheLoadRequest::GexHistory {
            key,
            from,
            to,
            epoch,
            cache_epoch,
        } => {
            let canonical = series_cache_key(key);
            let legacy = legacy_series_cache_key(key);
            let result =
                run_market_cache_blocking_result("read_gex_history_detailed", move |cache| {
                    let report = cache.read_gex_history_detailed(&canonical, from, to)?;
                    let legacy_report = cache.read_gex_history_detailed(&legacy, from, to)?;
                    Ok((report, legacy_report))
                })
                .await
                .and_then(|result| result.map_err(CacheReadError::Storage));
            GexCacheLoadResult::GexHistory {
                key,
                epoch,
                cache_epoch,
                result,
            }
        }
    }
}

pub(super) fn retry_temporary_cache_loads<K, F>(
    loads: &mut FxHashMap<K, CacheLoadState>,
    now: UnixMs,
    epoch: u64,
    cache_epoch: u64,
    pending: &mut Vec<GexCacheLoadRequest>,
    make_request: F,
) where
    K: Copy + Eq + Hash,
    F: Fn(K, u64, u64) -> GexCacheLoadRequest,
{
    let retries = loads
        .iter()
        .filter_map(|(&key, state)| match state {
            CacheLoadState::TemporaryFailure {
                attempts,
                retry_after,
                ..
            } if *attempts < CACHE_LOAD_MAX_ATTEMPTS && now >= *retry_after => {
                Some((key, *attempts))
            }
            _ => None,
        })
        .collect::<Vec<_>>();
    for (key, attempts) in retries {
        loads.insert(
            key,
            CacheLoadState::Loading {
                epoch,
                cache_epoch,
                attempts,
            },
        );
        pending.push(make_request(key, epoch, cache_epoch));
    }
}

pub(super) fn cache_load_should_enqueue(
    state: Option<&CacheLoadState>,
    now: UnixMs,
) -> Option<u32> {
    match state {
        None => Some(0),
        #[cfg(test)]
        Some(CacheLoadState::NotRequested) => Some(0),
        Some(CacheLoadState::TemporaryFailure {
            attempts,
            retry_after,
            ..
        }) if *attempts < CACHE_LOAD_MAX_ATTEMPTS && now >= *retry_after => Some(*attempts),
        _ => None,
    }
}

pub(super) fn cache_load_loading_attempts(
    state: Option<&CacheLoadState>,
    epoch: u64,
    cache_epoch: u64,
) -> Option<u32> {
    match state {
        Some(CacheLoadState::Loading {
            epoch: state_epoch,
            cache_epoch: state_cache_epoch,
            attempts,
        }) if *state_epoch == epoch && *state_cache_epoch == cache_epoch => Some(*attempts),
        _ => None,
    }
}

pub(super) fn cache_load_failure_state(
    attempts: u32,
    error: CacheReadError,
    now: UnixMs,
) -> (CacheLoadState, u32, u64) {
    let attempts = attempts.saturating_add(1);
    let exponent = attempts.saturating_sub(1).min(16);
    let delay = CACHE_LOAD_RETRY_BASE_MS
        .saturating_mul(1u64 << exponent)
        .min(CACHE_LOAD_RETRY_MAX_MS);
    (
        CacheLoadState::TemporaryFailure {
            attempts,
            retry_after: now.saturating_add(delay),
            last_error: error,
        },
        attempts,
        delay,
    )
}

pub(super) fn reset_exhausted_cache_loads<K>(map: &mut FxHashMap<K, CacheLoadState>) {
    for state in map.values_mut() {
        if let CacheLoadState::TemporaryFailure {
            attempts,
            last_error,
            ..
        } = state
            && *attempts >= CACHE_LOAD_MAX_ATTEMPTS
        {
            *state = CacheLoadState::TemporaryFailure {
                attempts: 0,
                retry_after: UnixMs::ZERO,
                last_error: last_error.clone(),
            };
        }
    }
}
