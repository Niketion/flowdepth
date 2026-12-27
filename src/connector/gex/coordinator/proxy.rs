use data::chart::gex::GexFreshness;
use exchange::{
    UnixMs,
    options::{OptionsUnderlying, gex_monitor::GexProxyHistoryPoint},
};
use rustc_hash::{FxHashMap, FxHashSet};
use std::sync::Arc;

use super::cache_load::{
    CACHE_LOAD_MAX_ATTEMPTS, CacheLoadState, GexCacheLoadRequest, cache_load_failure_state,
    cache_load_loading_attempts, cache_load_should_enqueue, reset_exhausted_cache_loads,
    retry_temporary_cache_loads,
};
use super::failure::{self, FailureState};
use crate::connector::gex::fetch::{GexProxyFetchCompletion, PROXY_REFRESH_MS};
use crate::connector::gex::persistence::{normalize_proxy_points, proxy_cache_key};
use crate::connector::persistent_cache::{
    CacheReadError, CacheRecord, current_cache_epoch, estimate_proxy_points_bytes,
    try_enqueue_market_cache_write,
};

#[derive(Debug, Default)]
pub(super) struct ProxyState {
    history: FxHashMap<OptionsUnderlying, Vec<Arc<GexProxyHistoryPoint>>>,
    loads: FxHashMap<OptionsUnderlying, CacheLoadState>,
    in_flight: FxHashSet<OptionsUnderlying>,
    failures: FxHashMap<OptionsUnderlying, FailureState>,
    force_refresh: FxHashSet<OptionsUnderlying>,
    refreshed_at: FxHashMap<OptionsUnderlying, UnixMs>,
    stale: FxHashSet<OptionsUnderlying>,
}

impl ProxyState {
    pub(super) fn due_fetches(
        &mut self,
        underlyings: &FxHashSet<OptionsUnderlying>,
        now: UnixMs,
        online: bool,
        persist_heatmap: bool,
        epoch: u64,
        pending: &mut Vec<GexCacheLoadRequest>,
    ) -> Vec<OptionsUnderlying> {
        if !online {
            return Vec::new();
        }
        let mut due = Vec::new();
        for &underlying in underlyings {
            self.ensure_loaded(underlying, now, persist_heatmap, epoch, pending);
            if !failure::retry_due(&self.failures, &underlying, now)
                && !self.force_refresh.contains(&underlying)
            {
                continue;
            }
            let expired = self
                .refreshed_at
                .get(&underlying)
                .is_none_or(|last| now.saturating_diff(*last) >= PROXY_REFRESH_MS);
            if (expired || self.force_refresh.contains(&underlying))
                && self.in_flight.insert(underlying)
            {
                due.push(underlying);
            }
        }
        due
    }

    pub(super) fn complete(
        &mut self,
        completion: GexProxyFetchCompletion,
        now: UnixMs,
        current_epoch: u64,
        persist_heatmap: bool,
    ) {
        let GexProxyFetchCompletion {
            underlying,
            epoch,
            result,
        } = completion;
        if epoch != current_epoch {
            log::debug!(
                "GEX FetchCompletionIgnored | kind=proxy underlying={underlying} epoch={epoch} current_epoch={current_epoch}"
            );
            return;
        }
        self.in_flight.remove(&underlying);
        self.force_refresh.remove(&underlying);
        match result {
            Ok(response)
                if response.stale
                    && self.history.get(&underlying).is_some_and(|v| !v.is_empty()) =>
            {
                self.stale.insert(underlying);
                self.refreshed_at.insert(underlying, now);
                failure::clear_failure(&mut self.failures, &underlying);
            }
            Ok(response) => {
                let mut points = self
                    .history
                    .remove(&underlying)
                    .unwrap_or_default()
                    .into_iter()
                    .map(|point| (*point).clone())
                    .chain(response.points)
                    .collect::<Vec<_>>();
                normalize_proxy_points(&mut points, now);
                self.history
                    .insert(underlying, points.iter().cloned().map(Arc::new).collect());
                self.refreshed_at.insert(underlying, now);
                failure::clear_failure(&mut self.failures, &underlying);
                if response.stale {
                    self.stale.insert(underlying);
                } else {
                    self.stale.remove(&underlying);
                }
                if persist_heatmap {
                    let key = proxy_cache_key(underlying);
                    let cached_points = points.clone();
                    let payload_bytes = estimate_proxy_points_bytes(&cached_points);
                    let now_ms = i64::try_from(now.as_u64()).unwrap_or(i64::MAX);
                    let cache_epoch = current_cache_epoch();
                    try_enqueue_market_cache_write(
                        "store_gex_proxy_history",
                        cache_epoch,
                        payload_bytes,
                        move |cache| {
                            if let Err(error) =
                                cache.store_gex_proxy_history(&key, &cached_points, now_ms)
                            {
                                log::error!(
                                    "CACHE StoreFailed | operation=store_gex_proxy_history key={key} error={error}"
                                );
                            }
                        },
                    );
                }
            }
            Err(error) => self.record_failure(underlying, error, now),
        }
    }

    pub(super) fn proxy_history(
        &mut self,
        underlying: OptionsUnderlying,
        now: UnixMs,
        persist_heatmap: bool,
        epoch: u64,
        pending: &mut Vec<GexCacheLoadRequest>,
    ) -> Vec<Arc<GexProxyHistoryPoint>> {
        self.ensure_loaded(underlying, now, persist_heatmap, epoch, pending);
        let cutoff = i64::try_from(now.as_u64())
            .unwrap_or(i64::MAX)
            .saturating_sub(24 * 60 * 60 * 1_000);
        self.history
            .get(&underlying)
            .into_iter()
            .flatten()
            .filter(|point| point.observed_at >= cutoff)
            .cloned()
            .collect()
    }

    pub(super) fn freshness(&self, underlying: OptionsUnderlying, now: UnixMs) -> GexFreshness {
        if self.failures.contains_key(&underlying) {
            GexFreshness::Error
        } else if self.in_flight.contains(&underlying)
            && self.history.get(&underlying).is_none_or(Vec::is_empty)
        {
            GexFreshness::Loading
        } else if self.stale.contains(&underlying) {
            GexFreshness::Stale
        } else if let Some(last) = self.refreshed_at.get(&underlying) {
            if now.saturating_diff(*last) <= PROXY_REFRESH_MS {
                GexFreshness::Fresh
            } else {
                GexFreshness::Stale
            }
        } else if self.history.get(&underlying).is_some_and(|v| !v.is_empty()) {
            GexFreshness::Stale
        } else {
            GexFreshness::Loading
        }
    }

    pub(super) fn last_error(&self, underlying: OptionsUnderlying) -> Option<&str> {
        failure::last_error(&self.failures, &underlying)
    }

    pub(super) fn ensure_loaded(
        &mut self,
        underlying: OptionsUnderlying,
        now: UnixMs,
        persist_heatmap: bool,
        epoch: u64,
        pending: &mut Vec<GexCacheLoadRequest>,
    ) {
        if !persist_heatmap {
            return;
        }
        let Some(attempts) = cache_load_should_enqueue(self.loads.get(&underlying), now) else {
            return;
        };
        let cache_epoch = current_cache_epoch();
        self.loads.insert(
            underlying,
            CacheLoadState::Loading {
                epoch,
                cache_epoch,
                attempts,
            },
        );
        pending.push(GexCacheLoadRequest::ProxyHistory {
            underlying,
            epoch,
            cache_epoch,
        });
    }

    pub(super) fn complete_cache_load(
        &mut self,
        underlying: OptionsUnderlying,
        epoch: u64,
        cache_epoch: u64,
        result: Result<CacheRecord<Vec<GexProxyHistoryPoint>>, CacheReadError>,
        now: UnixMs,
    ) {
        let Some(attempts) =
            cache_load_loading_attempts(self.loads.get(&underlying), epoch, cache_epoch)
        else {
            log::debug!(
                "GEX CacheLoadIgnored | reason=not_loading kind=proxy underlying={underlying} epoch={epoch} cache_epoch={cache_epoch}"
            );
            return;
        };
        match result {
            Ok(CacheRecord::Missing) => {
                self.loads.insert(underlying, CacheLoadState::LoadedEmpty);
                log::debug!(
                    "GEX ProxyCacheLoadedEmpty underlying={underlying} epoch={epoch} cache_epoch={cache_epoch} reason=missing"
                );
            }
            Ok(CacheRecord::Invalid { kind }) => {
                self.loads.insert(underlying, CacheLoadState::Invalid);
                log::warn!(
                    "GEX ProxyCacheInvalid underlying={underlying} epoch={epoch} cache_epoch={cache_epoch} reason={}",
                    kind.label()
                );
            }
            Ok(CacheRecord::Found(points)) => {
                if points.is_empty() {
                    self.loads.insert(underlying, CacheLoadState::LoadedEmpty);
                    log::debug!(
                        "GEX ProxyCacheLoadedEmpty underlying={underlying} epoch={epoch} cache_epoch={cache_epoch} reason=empty"
                    );
                    return;
                }
                let mut merged = self
                    .history
                    .remove(&underlying)
                    .unwrap_or_default()
                    .into_iter()
                    .map(|point| (*point).clone())
                    .chain(points)
                    .collect::<Vec<_>>();
                normalize_proxy_points(&mut merged, now);
                let count = merged.len();
                self.history
                    .insert(underlying, merged.into_iter().map(Arc::new).collect());
                if !self.refreshed_at.contains_key(&underlying) {
                    self.stale.insert(underlying);
                }
                self.loads.insert(underlying, CacheLoadState::Loaded);
                log::debug!(
                    "GEX ProxyCacheLoaded underlying={underlying} points={count} stale={}",
                    self.stale.contains(&underlying)
                );
            }
            Err(error) => {
                let error_label = error.label();
                let (state, next_attempts, delay) = cache_load_failure_state(attempts, error, now);
                log::warn!(
                    "GEX CacheLoadFailed | kind=proxy underlying={underlying} epoch={epoch} cache_epoch={cache_epoch} attempt={next_attempts} retry_in_ms={delay} max_attempts={CACHE_LOAD_MAX_ATTEMPTS} error={error_label}"
                );
                self.loads.insert(underlying, state);
            }
        }
    }

    pub(super) fn record_failure(
        &mut self,
        underlying: OptionsUnderlying,
        error: Arc<str>,
        now: UnixMs,
    ) {
        log::debug!(
            "GEX Monitor FetchFailed underlying={underlying} error={error} provider=GEXMonitor"
        );
        failure::record_failure(&mut self.failures, underlying, error, now, 10);
    }

    pub(super) fn clear_for_invalidation(&mut self) {
        self.history.clear();
        self.loads.clear();
        self.stale.clear();
        self.refreshed_at.clear();
        self.in_flight.clear();
    }

    pub(super) fn reset_exhausted_loads(&mut self) {
        reset_exhausted_cache_loads(&mut self.loads);
    }

    pub(super) fn mark_force_refresh(&mut self, underlying: OptionsUnderlying) {
        self.force_refresh.insert(underlying);
    }

    pub(super) fn retry_loads(
        &mut self,
        now: UnixMs,
        epoch: u64,
        cache_epoch: u64,
        pending: &mut Vec<GexCacheLoadRequest>,
    ) {
        retry_temporary_cache_loads(
            &mut self.loads,
            now,
            epoch,
            cache_epoch,
            pending,
            |underlying, epoch, cache_epoch| GexCacheLoadRequest::ProxyHistory {
                underlying,
                epoch,
                cache_epoch,
            },
        );
    }

    #[cfg(test)]
    pub(super) fn load_state(&self, underlying: OptionsUnderlying) -> CacheLoadState {
        self.loads
            .get(&underlying)
            .cloned()
            .unwrap_or(CacheLoadState::NotRequested)
    }
}
