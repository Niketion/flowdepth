use data::chart::gex::{
    Config, DeriveMakerGammaFlow, GexExpiryFilter, GexFreshness, GexGammaSource,
    GexScenarioResolution, GexSignModel, GexSnapshot, calculate_gex_at, map_proxy_snapshot,
    quantwheel_snapshot,
};
use exchange::{
    Ticker, UnixMs,
    options::{
        GexSource, OptionInstrument, OptionsProvider, OptionsUnderlying, RawOptionChainSnapshot,
        derive::{DeriveMakerTrade, DeriveOptionInstrument},
        gex_monitor::GexProxyHistoryPoint,
        quantwheel::{QuantWheelGexSnapshot, QuantWheelQuota},
    },
};
use rustc_hash::{FxHashMap, FxHashSet};
use std::{collections::VecDeque, hash::Hash, path::PathBuf, sync::Arc};

mod derive;
mod failure;
mod proxy;

use derive::DeriveState;
use failure::{FAILURE_BACKOFF_BASE_MS, FAILURE_BACKOFF_MAX_MS, FailureState};
use proxy::ProxyState;

use super::fetch::{
    DeriveInstrumentsFetchResult, DeriveTradeFetchRequest, DeriveTradesFetchResult,
    EXPIRED_THRESHOLD_MS, FRESH_THRESHOLD_MS, GexConsumer, GexFetchKind, GexFetchResult,
    GexProxyFetchCompletion, INSTRUMENT_TTL_MS, MARKET_SNAPSHOT_TTL_MS, OptionsChainKey,
    QUANTWHEEL_REFRESH_MS, QuantWheelFetchCompletion, expiry_filter_days,
};
use super::persistence::{
    CACHE_FILENAME, DerivedGexSeriesKey, PERSISTENT_SAVE_DEBOUNCE_MS, PendingGexInvalidation,
    PendingGexSave, derive_cache_key, drain_gex_writer, legacy_series_cache_key,
    load_persistent_snapshots, next_persistence_epoch, next_persistence_owner, proxy_cache_key,
    series_cache_key,
};
use crate::connector::persistent_cache::{
    CacheReadError, CacheRecord, GexHistoryCacheRead, current_cache_epoch,
    estimate_gex_snapshot_bytes, run_market_cache_blocking_result, try_enqueue_market_cache_write,
};
pub(super) const CACHE_LOAD_RETRY_BASE_MS: u64 = 1_000;
pub(super) const CACHE_LOAD_RETRY_MAX_MS: u64 = 30_000;
pub(super) const CACHE_LOAD_MAX_ATTEMPTS: u32 = 5;

#[derive(Debug, Clone)]
struct CachedInstruments {
    values: Arc<[OptionInstrument]>,
    refreshed_at: UnixMs,
}

#[derive(Debug, Clone)]
pub(super) struct CachedRawSnapshot {
    value: Arc<RawOptionChainSnapshot>,
    received_at: UnixMs,
    revision: u64,
    loaded_from_disk: bool,
}

#[derive(Debug, Clone)]
struct CachedGexSnapshot {
    value: Arc<GexSnapshot>,
}

#[derive(Debug, Clone)]
struct CachedQuantWheelSnapshot {
    mapped: FxHashMap<Ticker, Arc<GexSnapshot>>,
    received_at: UnixMs,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct QuantWheelSeriesKey {
    underlying: OptionsUnderlying,
    expiry_filter: GexExpiryFilter,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct QuantWheelMappedSeriesKey {
    source: QuantWheelSeriesKey,
    target: Ticker,
}

#[derive(Debug, Clone)]
struct HistoricalQuantWheelSource {
    revision: u64,
    value: Arc<GexSnapshot>,
    resolved_expirations: Arc<[String]>,
}

#[derive(Debug, Clone)]
struct HistoricalQuantWheelMapping {
    source_revision: u64,
    value: Arc<GexSnapshot>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct DerivedGexKey {
    chain: OptionsChainKey,
    model: GexSignModel,
    expiry: GexExpiryFilter,
    min_oi_bits: u64,
    min_gex_bits: u64,
    gamma_source: GexGammaSource,
    scenario_resolution: GexScenarioResolution,
    revision: u64,
}

#[derive(Debug, Clone)]
pub(super) struct HistoricalGexSnapshot {
    pub(super) revision: u64,
    pub(super) value: Arc<GexSnapshot>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum CacheLoadState {
    #[allow(dead_code)]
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

#[derive(Debug)]
pub struct GexDataCoordinator {
    instruments: FxHashMap<OptionsChainKey, CachedInstruments>,
    pub(super) raw_snapshots: FxHashMap<OptionsChainKey, CachedRawSnapshot>,
    derived_snapshots: FxHashMap<DerivedGexKey, CachedGexSnapshot>,
    pub(super) derived_history: FxHashMap<DerivedGexSeriesKey, VecDeque<HistoricalGexSnapshot>>,
    history_loads: FxHashMap<DerivedGexSeriesKey, CacheLoadState>,
    in_flight: FxHashSet<GexFetchKind>,
    failures: FxHashMap<OptionsChainKey, FailureState>,
    subscribers: FxHashMap<OptionsChainKey, usize>,
    force_refresh: FxHashSet<OptionsChainKey>,
    last_freshness: FxHashMap<OptionsChainKey, GexFreshness>,
    quantwheel_subscribers: FxHashMap<OptionsUnderlying, usize>,
    quantwheel_expiry_filters: FxHashMap<OptionsUnderlying, GexExpiryFilter>,
    quantwheel_snapshots: FxHashMap<QuantWheelSeriesKey, CachedQuantWheelSnapshot>,
    quantwheel_source_history: FxHashMap<QuantWheelSeriesKey, VecDeque<HistoricalQuantWheelSource>>,
    quantwheel_mapped_history:
        FxHashMap<QuantWheelMappedSeriesKey, VecDeque<HistoricalQuantWheelMapping>>,
    quantwheel_in_flight: FxHashSet<OptionsUnderlying>,
    quantwheel_failures: FxHashMap<OptionsUnderlying, FailureState>,
    quantwheel_force_refresh: FxHashSet<OptionsUnderlying>,
    quantwheel_quota: Option<QuantWheelQuota>,
    proxy: ProxyState,
    derive: DeriveState,
    next_revision: u64,
    cache_path: PathBuf,
    persist_heatmap: bool,
    owner_id: u64,
    persistence_epoch: u64,
    pending_cache_loads: Vec<GexCacheLoadRequest>,
    save_revision: u64,
    saved_revision: u64,
    persistent_dirty_since: Option<UnixMs>,
    persistent_in_flight: Option<(u64, u64)>,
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
    fn epochs(&self) -> (u64, u64) {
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

impl Default for GexDataCoordinator {
    fn default() -> Self {
        Self::new(data::data_path(Some(CACHE_FILENAME)))
    }
}

impl GexDataCoordinator {
    pub fn new(cache_path: PathBuf) -> Self {
        let persist_heatmap = cache_path == data::data_path(Some(CACHE_FILENAME));
        let owner_id = next_persistence_owner();
        let persistence_epoch = next_persistence_epoch();
        let mut coordinator = Self {
            instruments: FxHashMap::default(),
            raw_snapshots: FxHashMap::default(),
            derived_snapshots: FxHashMap::default(),
            derived_history: FxHashMap::default(),
            history_loads: FxHashMap::default(),
            in_flight: FxHashSet::default(),
            failures: FxHashMap::default(),
            subscribers: FxHashMap::default(),
            force_refresh: FxHashSet::default(),
            last_freshness: FxHashMap::default(),
            quantwheel_subscribers: FxHashMap::default(),
            quantwheel_expiry_filters: FxHashMap::default(),
            quantwheel_snapshots: FxHashMap::default(),
            quantwheel_source_history: FxHashMap::default(),
            quantwheel_mapped_history: FxHashMap::default(),
            quantwheel_in_flight: FxHashSet::default(),
            quantwheel_failures: FxHashMap::default(),
            quantwheel_force_refresh: FxHashSet::default(),
            quantwheel_quota: None,
            proxy: ProxyState::default(),
            derive: DeriveState::default(),
            next_revision: 1,
            cache_path,
            persist_heatmap,
            owner_id,
            persistence_epoch,
            pending_cache_loads: Vec::new(),
            save_revision: 0,
            saved_revision: 0,
            persistent_dirty_since: None,
            persistent_in_flight: None,
        };
        coordinator.load_persistent();
        let now = UnixMs::now();
        let persist_heatmap = coordinator.persist_heatmap;
        let epoch = coordinator.persistence_epoch;
        for underlying in OptionsUnderlying::ALL {
            coordinator.proxy.ensure_loaded(
                underlying,
                now,
                persist_heatmap,
                epoch,
                &mut coordinator.pending_cache_loads,
            );
        }
        coordinator
    }

    #[cfg(test)]
    pub(super) fn enable_persistent_cache_for_test(&mut self) {
        self.persist_heatmap = true;
    }

    pub(crate) fn persistence_epoch(&self) -> u64 {
        self.persistence_epoch
    }

    #[cfg(test)]
    pub(super) fn persistence_owner_id(&self) -> u64 {
        self.owner_id
    }

    pub fn set_consumers<I>(&mut self, consumers: I)
    where
        I: IntoIterator,
        I::Item: Into<GexConsumer>,
    {
        let mut next = FxHashMap::default();
        let mut quantwheel_subscribers = FxHashMap::default();
        let mut quantwheel_expiry_filters = FxHashMap::default();
        for consumer in consumers.into_iter().map(Into::into) {
            match consumer.source {
                GexSource::Native {
                    provider: OptionsProvider::Deribit,
                    underlying,
                } => {
                    *next
                        .entry(OptionsChainKey::deribit(underlying))
                        .or_insert(0usize) += 1;
                }
                GexSource::Proxy {
                    provider: OptionsProvider::QuantWheel,
                    source_symbol,
                    ..
                } if matches!(
                    source_symbol,
                    OptionsUnderlying::Gld | OptionsUnderlying::Ndx
                ) =>
                {
                    *quantwheel_subscribers
                        .entry(source_symbol)
                        .or_insert(0usize) += 1;
                    let current_filter = quantwheel_expiry_filters.get(&source_symbol).copied();
                    let filter = match current_filter {
                        Some(current)
                            if expiry_filter_days(current)
                                >= expiry_filter_days(consumer.expiry_filter) =>
                        {
                            current
                        }
                        _ => consumer.expiry_filter,
                    };
                    quantwheel_expiry_filters.insert(source_symbol, filter);
                }
                _ => {}
            }
        }
        for (&key, &count) in &next {
            if count > 0 && self.subscribers.get(&key).copied().unwrap_or(0) == 0 {
                self.force_refresh.insert(key);
                self.proxy.mark_force_refresh(key.underlying);
                let persist_heatmap = self.persist_heatmap;
                let epoch = self.persistence_epoch;
                self.derive.ensure_loaded(
                    key.underlying,
                    UnixMs::now(),
                    persist_heatmap,
                    epoch,
                    &mut self.pending_cache_loads,
                );
                self.derive.mark_force_instruments(key.underlying);
                self.derive.mark_force_trades(key.underlying);
            }
        }
        for (&underlying, &count) in &quantwheel_subscribers {
            let next_filter = quantwheel_expiry_filters[&underlying];
            if count > 0
                && (self
                    .quantwheel_subscribers
                    .get(&underlying)
                    .copied()
                    .unwrap_or(0)
                    == 0
                    || self.quantwheel_expiry_filters.get(&underlying).copied()
                        != Some(next_filter))
            {
                self.quantwheel_force_refresh.insert(underlying);
            }
        }
        self.quantwheel_subscribers = quantwheel_subscribers;
        self.quantwheel_expiry_filters = quantwheel_expiry_filters;
        self.subscribers = next;
    }

    pub fn subscriber_count(&self, underlying: OptionsUnderlying) -> usize {
        self.subscribers
            .get(&OptionsChainKey::deribit(underlying))
            .copied()
            .unwrap_or(0)
    }

    pub fn reconnect(&mut self) {
        for (&key, &count) in &self.subscribers {
            if count > 0 {
                self.force_refresh.insert(key);
                self.proxy.mark_force_refresh(key.underlying);
                self.derive.mark_force_instruments(key.underlying);
                self.derive.mark_force_trades(key.underlying);
            }
        }
        self.quantwheel_force_refresh.extend(
            self.quantwheel_subscribers
                .iter()
                .filter_map(|(&underlying, &count)| (count > 0).then_some(underlying)),
        );
        reset_exhausted_cache_loads(&mut self.history_loads);
        self.proxy.reset_exhausted_loads();
        self.derive.reset_exhausted_loads();
    }

    pub fn due_quantwheel_fetches(
        &mut self,
        now: UnixMs,
        online: bool,
    ) -> Vec<(OptionsUnderlying, GexExpiryFilter)> {
        if !online {
            return Vec::new();
        }
        if self
            .quantwheel_quota
            .is_some_and(|quota| quota.remaining == Some(0) && now < quota.reset_at)
        {
            return Vec::new();
        }

        let mut due = Vec::new();
        for (&underlying, &count) in &self.quantwheel_subscribers {
            if count == 0 || self.quantwheel_in_flight.contains(&underlying) {
                continue;
            }
            if !failure::retry_due(&self.quantwheel_failures, &underlying, now)
                && !self.quantwheel_force_refresh.contains(&underlying)
            {
                continue;
            }
            let expired = self
                .quantwheel_snapshots
                .get(&QuantWheelSeriesKey {
                    underlying,
                    expiry_filter: self.quantwheel_expiry_filter(underlying),
                })
                .is_none_or(|cached| {
                    now.saturating_diff(cached.received_at) >= QUANTWHEEL_REFRESH_MS
                });
            if expired || self.quantwheel_force_refresh.contains(&underlying) {
                self.quantwheel_in_flight.insert(underlying);
                due.push((
                    underlying,
                    self.quantwheel_expiry_filters
                        .get(&underlying)
                        .copied()
                        .unwrap_or_default(),
                ));
            }
        }
        due
    }

    pub fn quantwheel_expiry_filter(&self, underlying: OptionsUnderlying) -> GexExpiryFilter {
        self.quantwheel_expiry_filters
            .get(&underlying)
            .copied()
            .unwrap_or_default()
    }

    pub fn complete_quantwheel(
        &mut self,
        underlying: OptionsUnderlying,
        result: Result<QuantWheelGexSnapshot, Arc<str>>,
        now: UnixMs,
    ) {
        self.complete_quantwheel_with_metadata(
            underlying,
            self.quantwheel_expiry_filter(underlying),
            result,
            1,
            Arc::from([]),
            None,
            false,
            now,
        );
    }

    pub fn complete_quantwheel_fetch(
        &mut self,
        completion: QuantWheelFetchCompletion,
        now: UnixMs,
    ) {
        let underlying = completion.underlying;
        if completion.epoch != self.persistence_epoch {
            log::debug!(
                "GEX FetchCompletionIgnored | kind=quantwheel underlying={underlying} epoch={} current_epoch={}",
                completion.epoch,
                self.persistence_epoch
            );
            return;
        }
        if completion.expiry_filter != self.quantwheel_expiry_filter(underlying) {
            self.quantwheel_in_flight.remove(&underlying);
            if self
                .quantwheel_subscribers
                .get(&underlying)
                .copied()
                .unwrap_or(0)
                > 0
            {
                self.quantwheel_force_refresh.insert(underlying);
            }
            return;
        }
        self.complete_quantwheel_with_metadata(
            underlying,
            completion.expiry_filter,
            completion.result,
            completion.expiration_count,
            completion.resolved_expirations,
            completion.quota,
            completion.rate_limited,
            now,
        );
    }

    fn complete_quantwheel_with_metadata(
        &mut self,
        underlying: OptionsUnderlying,
        expiry_filter: GexExpiryFilter,
        result: Result<QuantWheelGexSnapshot, Arc<str>>,
        expiration_count: usize,
        resolved_expirations: Arc<[String]>,
        quota: Option<QuantWheelQuota>,
        rate_limited: bool,
        now: UnixMs,
    ) {
        self.quantwheel_in_flight.remove(&underlying);
        self.quantwheel_force_refresh.remove(&underlying);
        if let Some(quota) = quota {
            self.quantwheel_quota = Some(quota);
        }
        match result {
            Ok(source) => {
                if source.underlying != underlying {
                    self.complete_quantwheel_with_metadata(
                        underlying,
                        expiry_filter,
                        Err(Arc::from("QuantWheel returned a different underlying")),
                        expiration_count,
                        resolved_expirations,
                        None,
                        false,
                        now,
                    );
                    return;
                }
                let source = Arc::new(quantwheel_snapshot(
                    source,
                    expiry_filter,
                    expiration_count,
                    now,
                ));
                let cutoff = now.saturating_sub(24 * 60 * 60 * 1_000);
                let series_key = QuantWheelSeriesKey {
                    underlying,
                    expiry_filter,
                };
                let revision = self.next_revision;
                self.next_revision = self.next_revision.saturating_add(1);
                let source_history = self
                    .quantwheel_source_history
                    .entry(series_key)
                    .or_default();
                source_history.push_back(HistoricalQuantWheelSource {
                    revision,
                    value: source.clone(),
                    resolved_expirations: resolved_expirations.clone(),
                });
                while source_history
                    .front()
                    .is_some_and(|observation| observation.value.observed_at < cutoff)
                {
                    source_history.pop_front();
                }
                for (key, history) in &mut self.quantwheel_mapped_history {
                    if key.source.underlying == underlying {
                        while history
                            .front()
                            .is_some_and(|mapping| mapping.value.observed_at < cutoff)
                        {
                            history.pop_front();
                        }
                    }
                }
                self.quantwheel_snapshots.insert(
                    series_key,
                    CachedQuantWheelSnapshot {
                        mapped: FxHashMap::default(),
                        received_at: now,
                    },
                );
                failure::clear_failure(&mut self.quantwheel_failures, &underlying);
            }
            Err(error) => {
                let attempts = failure::next_attempts(&self.quantwheel_failures, &underlying);
                let backoff_delay = failure::backoff_delay_ms(attempts, 8);
                let retry_after = if rate_limited {
                    quota.map_or_else(|| now.saturating_add(backoff_delay), |quota| quota.reset_at)
                } else {
                    now.saturating_add(backoff_delay)
                };
                let delay = retry_after.saturating_diff(now);
                log::warn!(
                    "GEX FetchFailed kind=snapshot underlying={underlying} provider=QuantWheel attempt={attempts} backoff_ms={delay} error={error}"
                );
                self.quantwheel_failures.insert(
                    underlying,
                    FailureState {
                        attempts,
                        retry_after,
                        last_error: error,
                    },
                );
            }
        }
    }

    pub fn quantwheel_quota(&self) -> Option<QuantWheelQuota> {
        self.quantwheel_quota
    }

    pub fn mapped_quantwheel(
        &mut self,
        underlying: OptionsUnderlying,
        expiry_filter: GexExpiryFilter,
        target: Ticker,
        target_spot_anchor: f64,
    ) -> Option<Arc<GexSnapshot>> {
        let source_key = QuantWheelSeriesKey {
            underlying,
            expiry_filter,
        };
        let cached = self.quantwheel_snapshots.get_mut(&source_key)?;
        // Each target market consumes its anchor once for each accepted source
        // observation. Later ticks for that exact Ticker reuse immutable mapped
        // coordinates until QuantWheel supplies the next observation.
        let history_key = QuantWheelMappedSeriesKey {
            source: source_key,
            target,
        };
        let mapped_history = self
            .quantwheel_mapped_history
            .entry(history_key)
            .or_default();
        let last_revision = mapped_history
            .back()
            .map_or(0, |mapping| mapping.source_revision);
        let target_symbol = target.display_symbol_and_type().0;
        for observation in self
            .quantwheel_source_history
            .get(&source_key)
            .into_iter()
            .flatten()
            .filter(|observation| observation.revision > last_revision)
        {
            let mut mapped = map_proxy_snapshot(
                &observation.value,
                underlying.as_str(),
                &target_symbol,
                target_spot_anchor,
            )?;
            if let Some(proxy) = &mut mapped.proxy {
                proxy.resolved_expirations = observation.resolved_expirations.clone();
            }
            let mapped = Arc::new(mapped);
            mapped_history.push_back(HistoricalQuantWheelMapping {
                source_revision: observation.revision,
                value: mapped.clone(),
            });
            cached.mapped.insert(target, mapped);
        }
        cached.mapped.get(&target).cloned()
    }

    pub fn mapped_quantwheel_history(
        &self,
        underlying: OptionsUnderlying,
        expiry_filter: GexExpiryFilter,
        target: Ticker,
        retention_minutes: u16,
        now: UnixMs,
    ) -> Vec<Arc<GexSnapshot>> {
        let cutoff = now
            .saturating_sub(u64::from(retention_minutes.clamp(30, 24 * 60)).saturating_mul(60_000));
        self.quantwheel_mapped_history
            .get(&QuantWheelMappedSeriesKey {
                source: QuantWheelSeriesKey {
                    underlying,
                    expiry_filter,
                },
                target,
            })
            .into_iter()
            .flatten()
            .filter(|mapping| mapping.value.observed_at >= cutoff)
            .map(|mapping| mapping.value.clone())
            .collect()
    }

    pub fn quantwheel_freshness(&self, underlying: OptionsUnderlying, now: UnixMs) -> GexFreshness {
        let key = QuantWheelSeriesKey {
            underlying,
            expiry_filter: self.quantwheel_expiry_filter(underlying),
        };
        if self.quantwheel_failures.contains_key(&underlying) {
            GexFreshness::Error
        } else if self.quantwheel_in_flight.contains(&underlying)
            && !self.quantwheel_snapshots.contains_key(&key)
        {
            GexFreshness::Loading
        } else if let Some(cached) = self.quantwheel_snapshots.get(&key) {
            if now.saturating_diff(cached.received_at) <= QUANTWHEEL_REFRESH_MS {
                GexFreshness::Fresh
            } else {
                GexFreshness::Stale
            }
        } else {
            GexFreshness::Loading
        }
    }

    pub fn quantwheel_error(&self, underlying: OptionsUnderlying) -> Option<&str> {
        failure::last_error(&self.quantwheel_failures, &underlying)
    }

    pub fn due_proxy_fetches(&mut self, now: UnixMs, online: bool) -> Vec<OptionsUnderlying> {
        let underlyings = self.active_underlyings();
        let persist_heatmap = self.persist_heatmap;
        let epoch = self.persistence_epoch;
        self.proxy.due_fetches(
            &underlyings,
            now,
            online,
            persist_heatmap,
            epoch,
            &mut self.pending_cache_loads,
        )
    }

    pub fn complete_proxy(&mut self, completion: GexProxyFetchCompletion, now: UnixMs) {
        self.proxy.complete(
            completion,
            now,
            self.persistence_epoch,
            self.persist_heatmap,
        );
    }

    pub fn proxy_history(
        &mut self,
        underlying: OptionsUnderlying,
        now: UnixMs,
    ) -> Vec<Arc<GexProxyHistoryPoint>> {
        let persist_heatmap = self.persist_heatmap;
        let epoch = self.persistence_epoch;
        self.proxy.proxy_history(
            underlying,
            now,
            persist_heatmap,
            epoch,
            &mut self.pending_cache_loads,
        )
    }

    pub fn proxy_freshness(&self, underlying: OptionsUnderlying, now: UnixMs) -> GexFreshness {
        self.proxy.freshness(underlying, now)
    }

    pub fn proxy_error(&self, underlying: OptionsUnderlying) -> Option<&str> {
        self.proxy.last_error(underlying)
    }

    pub fn due_derive_instrument_fetches(
        &mut self,
        now: UnixMs,
        online: bool,
    ) -> Vec<OptionsUnderlying> {
        let underlyings = self.active_underlyings();
        let persist_heatmap = self.persist_heatmap;
        let epoch = self.persistence_epoch;
        self.derive.due_instrument_fetches(
            &underlyings,
            now,
            online,
            persist_heatmap,
            epoch,
            &mut self.pending_cache_loads,
        )
    }

    pub fn due_derive_trade_fetches(
        &mut self,
        now: UnixMs,
        online: bool,
    ) -> Vec<DeriveTradeFetchRequest> {
        let underlyings = self.active_underlyings();
        let persist_heatmap = self.persist_heatmap;
        let epoch = self.persistence_epoch;
        self.derive.due_trade_fetches(
            &underlyings,
            now,
            online,
            persist_heatmap,
            epoch,
            &mut self.pending_cache_loads,
        )
    }

    pub fn derive_instruments_for(
        &self,
        underlying: OptionsUnderlying,
    ) -> Arc<[DeriveOptionInstrument]> {
        self.derive.instruments_for(underlying)
    }

    pub fn complete_derive_instruments(
        &mut self,
        completion: DeriveInstrumentsFetchResult,
        now: UnixMs,
    ) {
        self.derive
            .complete_instruments(completion, now, self.persistence_epoch);
    }

    pub fn complete_derive_trades(&mut self, completion: DeriveTradesFetchResult, now: UnixMs) {
        let raw_chain = self
            .raw_snapshots
            .get(&OptionsChainKey::deribit(completion.underlying))
            .map(|raw| raw.value.as_ref());
        self.derive.complete_trades(
            completion,
            now,
            self.persistence_epoch,
            self.persist_heatmap,
            raw_chain,
        );
    }

    pub fn derive_flow(
        &self,
        underlying: OptionsUnderlying,
        config: &Config,
        now: UnixMs,
    ) -> Option<Arc<DeriveMakerGammaFlow>> {
        let raw = self
            .raw_snapshots
            .get(&OptionsChainKey::deribit(underlying))?;
        self.derive.derive_flow(underlying, &raw.value, config, now)
    }

    pub fn derive_freshness(&self, underlying: OptionsUnderlying, now: UnixMs) -> GexFreshness {
        self.derive.freshness(underlying, now)
    }

    fn active_underlyings(&self) -> FxHashSet<OptionsUnderlying> {
        self.subscribers
            .iter()
            .filter_map(|(&key, &count)| (count > 0).then_some(key.underlying))
            .collect()
    }

    pub fn due_fetches(&mut self, now: UnixMs, online: bool) -> Vec<GexFetchKind> {
        if !online {
            return Vec::new();
        }
        let keys = self
            .subscribers
            .iter()
            .filter_map(|(&key, &count)| (count > 0).then_some(key))
            .collect::<Vec<_>>();
        let mut due = Vec::new();
        for key in keys {
            if self
                .failures
                .get(&key)
                .is_some_and(|failure| now < failure.retry_after)
            {
                continue;
            }
            let instruments_due = self
                .instruments
                .get(&key)
                .is_none_or(|cached| now.saturating_diff(cached.refreshed_at) >= INSTRUMENT_TTL_MS);
            let force = self.force_refresh.contains(&key);
            let raw_due = self.raw_snapshots.get(&key).is_none_or(|cached| {
                now.saturating_diff(cached.received_at) >= MARKET_SNAPSHOT_TTL_MS
            });

            let kind = if instruments_due {
                Some(GexFetchKind::Instruments(key))
            } else if force || raw_due {
                Some(GexFetchKind::Snapshot(key))
            } else {
                None
            };
            if let Some(kind) = kind
                && self.in_flight.insert(kind)
            {
                due.push(kind);
            }
        }
        due
    }

    pub fn instruments_for(&self, key: OptionsChainKey) -> Arc<[OptionInstrument]> {
        self.instruments
            .get(&key)
            .map(|cached| cached.values.clone())
            .unwrap_or_default()
    }

    pub fn complete(&mut self, completion: GexFetchResult, now: UnixMs) {
        let epoch = completion.epoch();
        if epoch != self.persistence_epoch {
            log::debug!(
                "GEX FetchCompletionIgnored | kind=deribit epoch={epoch} current_epoch={}",
                self.persistence_epoch
            );
            return;
        }
        match completion {
            GexFetchResult::Instruments { key, result, .. } => {
                self.in_flight.remove(&GexFetchKind::Instruments(key));
                match result {
                    Ok(values) if !values.is_empty() => {
                        self.instruments.insert(
                            key,
                            CachedInstruments {
                                values: values.into(),
                                refreshed_at: now,
                            },
                        );
                        self.failures.remove(&key);
                        self.force_refresh.insert(key);
                    }
                    Ok(_) => self.record_failure(key, "empty instrument metadata".into(), now),
                    Err(error) => self.record_failure(key, error, now),
                }
            }
            GexFetchResult::Snapshot { key, result, .. } => {
                self.in_flight.remove(&GexFetchKind::Snapshot(key));
                self.force_refresh.remove(&key);
                match result {
                    Ok(value) if !value.contracts.is_empty() => {
                        let revision = self.next_revision;
                        self.next_revision = self.next_revision.saturating_add(1);
                        self.raw_snapshots.insert(
                            key,
                            CachedRawSnapshot {
                                value: Arc::new(value),
                                received_at: now,
                                revision,
                                loaded_from_disk: false,
                            },
                        );
                        self.derived_snapshots
                            .retain(|derived, _| derived.chain != key);
                        self.failures.remove(&key);
                        self.save_revision = self.save_revision.saturating_add(1);
                        self.persistent_dirty_since = Some(now);
                    }
                    Ok(_) => self.record_failure(key, "empty option chain".into(), now),
                    Err(error) => self.record_failure(key, error, now),
                }
            }
        }
    }

    pub fn derived(
        &mut self,
        underlying: OptionsUnderlying,
        config: &Config,
        now: UnixMs,
    ) -> Option<Arc<GexSnapshot>> {
        let chain = OptionsChainKey::deribit(underlying);
        let raw = self.raw_snapshots.get(&chain)?;
        let key = DerivedGexKey {
            chain,
            model: config.sign_model,
            expiry: config.expiry_filter,
            min_oi_bits: config.min_open_interest.to_bits(),
            min_gex_bits: config.min_absolute_gex.to_bits(),
            gamma_source: config.gamma_source,
            scenario_resolution: config.scenario_resolution,
            revision: raw.revision,
        };
        if let Some(cached) = self.derived_snapshots.get(&key) {
            return Some(cached.value.clone());
        }
        let value = Arc::new(calculate_gex_at(&raw.value, config, now));
        self.derived_snapshots.insert(
            key,
            CachedGexSnapshot {
                value: value.clone(),
            },
        );
        let series_key = DerivedGexSeriesKey {
            chain,
            model: config.sign_model,
            expiry: config.expiry_filter,
            min_oi_bits: config.min_open_interest.to_bits(),
            min_gex_bits: config.min_absolute_gex.to_bits(),
            gamma_source: config.gamma_source,
            scenario_resolution: config.scenario_resolution,
        };
        let revision = raw.revision;
        self.ensure_history_loaded(series_key, now);
        self.append_history(series_key, revision, value.clone(), now);
        Some(value)
    }

    pub fn history(
        &mut self,
        underlying: OptionsUnderlying,
        config: &Config,
        retention_minutes: u16,
        now: UnixMs,
    ) -> Vec<Arc<GexSnapshot>> {
        let key = DerivedGexSeriesKey {
            chain: OptionsChainKey::deribit(underlying),
            model: config.sign_model,
            expiry: config.expiry_filter,
            min_oi_bits: config.min_open_interest.to_bits(),
            min_gex_bits: config.min_absolute_gex.to_bits(),
            gamma_source: config.gamma_source,
            scenario_resolution: config.scenario_resolution,
        };
        self.ensure_history_loaded(key, now);
        let retention_ms = u64::from(retention_minutes.clamp(30, 24 * 60)) * 60_000;
        let cutoff = now.saturating_sub(retention_ms);
        self.derived_history
            .get(&key)
            .into_iter()
            .flatten()
            .filter(|entry| entry.value.observed_at >= cutoff)
            .map(|entry| entry.value.clone())
            .collect()
    }

    pub(super) fn append_history(
        &mut self,
        key: DerivedGexSeriesKey,
        revision: u64,
        value: Arc<GexSnapshot>,
        now: UnixMs,
    ) {
        const DISK_RETENTION_MS: u64 = 24 * 60 * 60 * 1_000;
        const MAX_HISTORY_SNAPSHOTS: usize = 5_760;
        let history = self.derived_history.entry(key).or_default();
        if history
            .iter()
            .any(|entry| entry.revision == revision || entry.value.observed_at == value.observed_at)
        {
            return;
        }
        let position = history
            .iter()
            .position(|entry| entry.value.observed_at > value.observed_at)
            .unwrap_or(history.len());
        let persisted = value.clone();
        history.insert(position, HistoricalGexSnapshot { revision, value });
        let cutoff = now.saturating_sub(DISK_RETENTION_MS);
        while history
            .front()
            .is_some_and(|entry| entry.value.observed_at < cutoff)
            || history.len() > MAX_HISTORY_SNAPSHOTS
        {
            history.pop_front();
        }
        if self.persist_heatmap {
            let cache_key = series_cache_key(key);
            let payload_bytes = estimate_gex_snapshot_bytes(persisted.as_ref());
            let cache_epoch = current_cache_epoch();
            try_enqueue_market_cache_write(
                "store_gex_snapshot",
                cache_epoch,
                payload_bytes,
                move |cache| {
                    if let Err(error) = cache.store_gex_snapshot(&cache_key, persisted.as_ref()) {
                        log::error!(
                            "CACHE StoreFailed | operation=store_gex_snapshot key={cache_key} error={error}"
                        );
                    }
                },
            );
        }
    }

    fn ensure_history_loaded(&mut self, key: DerivedGexSeriesKey, now: UnixMs) {
        if !self.persist_heatmap {
            return;
        }
        let Some(attempts) = cache_load_should_enqueue(self.history_loads.get(&key), now) else {
            return;
        };
        let epoch = self.persistence_epoch;
        let cache_epoch = current_cache_epoch();
        self.history_loads.insert(
            key,
            CacheLoadState::Loading {
                epoch,
                cache_epoch,
                attempts,
            },
        );
        let from = now.saturating_sub(24 * 60 * 60 * 1_000);
        self.pending_cache_loads
            .push(GexCacheLoadRequest::GexHistory {
                key,
                from,
                to: now,
                epoch,
                cache_epoch,
            });
    }

    pub(crate) fn take_cache_load_requests(&mut self, now: UnixMs) -> Vec<GexCacheLoadRequest> {
        if self.persist_heatmap {
            let epoch = self.persistence_epoch;
            let cache_epoch = current_cache_epoch();
            self.proxy
                .retry_loads(now, epoch, cache_epoch, &mut self.pending_cache_loads);
            self.derive
                .retry_loads(now, epoch, cache_epoch, &mut self.pending_cache_loads);
            retry_temporary_cache_loads(
                &mut self.history_loads,
                now,
                epoch,
                cache_epoch,
                &mut self.pending_cache_loads,
                |key, epoch, cache_epoch| GexCacheLoadRequest::GexHistory {
                    key,
                    from: now.saturating_sub(24 * 60 * 60 * 1_000),
                    to: now,
                    epoch,
                    cache_epoch,
                },
            );
        }
        std::mem::take(&mut self.pending_cache_loads)
    }

    pub(crate) fn complete_cache_load(&mut self, result: GexCacheLoadResult, now: UnixMs) {
        let (epoch, cache_epoch) = result.epochs();
        if epoch != self.persistence_epoch || cache_epoch != current_cache_epoch() {
            log::debug!(
                "GEX CacheLoadIgnored | reason=stale_epoch epoch={epoch} current_epoch={} cache_epoch={cache_epoch} current_cache_epoch={}",
                self.persistence_epoch,
                current_cache_epoch()
            );
            return;
        }
        match result {
            GexCacheLoadResult::ProxyHistory {
                underlying,
                epoch,
                cache_epoch,
                result,
            } => self
                .proxy
                .complete_cache_load(underlying, epoch, cache_epoch, result, now),
            GexCacheLoadResult::DeriveTrades {
                underlying,
                epoch,
                cache_epoch,
                result,
            } => self
                .derive
                .complete_cache_load(underlying, epoch, cache_epoch, result, now),
            GexCacheLoadResult::GexHistory {
                key,
                epoch,
                cache_epoch,
                result,
            } => {
                let Some(attempts) =
                    cache_load_loading_attempts(self.history_loads.get(&key), epoch, cache_epoch)
                else {
                    log::debug!(
                        "GEX CacheLoadIgnored | reason=not_loading kind=history key={} epoch={epoch} cache_epoch={cache_epoch}",
                        series_cache_key(key)
                    );
                    return;
                };
                match result {
                    Ok((report, legacy_report)) => {
                        let canonical = series_cache_key(key);
                        let legacy = legacy_series_cache_key(key);
                        let valid = report.valid.saturating_add(legacy_report.valid);
                        let corrupt_buckets = report
                            .corrupt_buckets
                            .saturating_add(legacy_report.corrupt_buckets);
                        let mut combined = report.snapshots.clone();
                        if !legacy_report.snapshots.is_empty() {
                            log::debug!(
                                "GEX HistoryLegacyKey | canonical={} legacy={} snapshots={}",
                                canonical,
                                legacy,
                                legacy_report.snapshots.len()
                            );
                            combined.extend(legacy_report.snapshots.clone());
                        }
                        let mut stored = combined
                            .into_iter()
                            .map(|value| HistoricalGexSnapshot {
                                revision: 0,
                                value: Arc::new(value),
                            })
                            .collect::<Vec<_>>();
                        stored.sort_by_key(|entry| entry.value.observed_at);
                        stored.dedup_by_key(|entry| entry.value.observed_at);
                        let first = stored.first().map(|entry| entry.value.observed_at.as_u64());
                        let last = stored.last().map(|entry| entry.value.observed_at.as_u64());
                        let loaded = stored.len();
                        let history = self.derived_history.entry(key).or_default();
                        for entry in stored {
                            if history.iter().any(|existing| {
                                existing.value.observed_at == entry.value.observed_at
                            }) {
                                continue;
                            }
                            let position = history
                                .iter()
                                .position(|existing| {
                                    existing.value.observed_at > entry.value.observed_at
                                })
                                .unwrap_or(history.len());
                            history.insert(position, entry);
                        }
                        let next_state = if loaded > 0 {
                            CacheLoadState::Loaded
                        } else if valid == 0 && corrupt_buckets > 0 {
                            CacheLoadState::Invalid
                        } else {
                            CacheLoadState::LoadedEmpty
                        };
                        let invalid = matches!(next_state, CacheLoadState::Invalid);
                        self.history_loads.insert(key, next_state);
                        if invalid {
                            log::warn!(
                                "GEX HistoryCacheInvalid | key={} requested_buckets={} found_buckets={} decoded={} valid={} discarded={} deduplicated={} corrupt_buckets={} canonical_corrupt={} legacy_corrupt={}",
                                canonical,
                                report.buckets_requested,
                                report.buckets_found,
                                report.decoded,
                                valid,
                                report.discarded,
                                report.deduplicated,
                                corrupt_buckets,
                                report.corrupt_buckets,
                                legacy_report.corrupt_buckets,
                            );
                        } else {
                            log::debug!(
                                "GEX HistoryLoaded | key={} requested_buckets={} found_buckets={} decoded={} valid={} discarded={} deduplicated={} corrupt_buckets={} loaded={} first={:?} last={:?}",
                                canonical,
                                report.buckets_requested,
                                report.buckets_found,
                                report.decoded,
                                report.valid,
                                report.discarded,
                                report.deduplicated,
                                report.corrupt_buckets,
                                loaded,
                                first,
                                last,
                            );
                        }
                    }
                    Err(error) => {
                        let error_label = error.label();
                        let (state, next_attempts, delay) =
                            cache_load_failure_state(attempts, error, now);
                        log::warn!(
                            "GEX CacheLoadFailed | kind=history key={} epoch={epoch} cache_epoch={cache_epoch} attempt={next_attempts} retry_in_ms={delay} max_attempts={CACHE_LOAD_MAX_ATTEMPTS} error={error_label}",
                            series_cache_key(key),
                        );
                        self.history_loads.insert(key, state);
                    }
                }
            }
        }
    }

    pub fn freshness(&mut self, underlying: OptionsUnderlying, now: UnixMs) -> GexFreshness {
        let key = OptionsChainKey::deribit(underlying);
        let freshness = if self.failures.contains_key(&key) {
            GexFreshness::Error
        } else if let Some(raw) = self.raw_snapshots.get(&key) {
            if raw.loaded_from_disk {
                GexFreshness::Stale
            } else {
                let age = now.saturating_diff(raw.received_at);
                if age <= FRESH_THRESHOLD_MS {
                    GexFreshness::Fresh
                } else if age <= EXPIRED_THRESHOLD_MS {
                    GexFreshness::Stale
                } else {
                    GexFreshness::Expired
                }
            }
        } else {
            GexFreshness::Loading
        };
        let previous = self.last_freshness.insert(key, freshness);
        if freshness == GexFreshness::Stale && previous != Some(GexFreshness::Stale) {
            log::warn!("GEX SnapshotStale underlying={underlying}");
        }
        freshness
    }

    pub fn last_error(&self, underlying: OptionsUnderlying) -> Option<&str> {
        self.failures
            .get(&OptionsChainKey::deribit(underlying))
            .map(|failure| failure.last_error.as_ref())
    }

    pub(crate) fn begin_persistent_invalidation(&mut self) -> PendingGexInvalidation {
        self.persistence_epoch = next_persistence_epoch();
        self.raw_snapshots.clear();
        self.derived_snapshots.clear();
        self.derived_history.clear();
        self.history_loads.clear();
        self.pending_cache_loads.clear();
        self.proxy.clear_for_invalidation();
        self.derive.clear_for_invalidation();
        self.quantwheel_snapshots.clear();
        self.quantwheel_source_history.clear();
        self.quantwheel_mapped_history.clear();
        self.in_flight.clear();
        self.quantwheel_in_flight.clear();
        self.saved_revision = self.save_revision;
        self.persistent_dirty_since = None;
        self.persistent_in_flight = None;
        PendingGexInvalidation::new(
            self.owner_id,
            self.persistence_epoch,
            self.cache_path.clone(),
        )
    }

    pub fn invalidate_persistent(&mut self) -> std::io::Result<()> {
        self.begin_persistent_invalidation().write_inner()
    }

    /// Returns a background save request once the debounce interval elapses.
    pub fn take_persistent_save(&mut self, now: UnixMs) -> Option<PendingGexSave> {
        if self.persistent_in_flight.is_some() || self.save_revision <= self.saved_revision {
            return None;
        }
        let dirty_since = self.persistent_dirty_since?;
        if now.saturating_diff(dirty_since) < PERSISTENT_SAVE_DEBOUNCE_MS {
            return None;
        }
        let epoch = self.persistence_epoch;
        let revision = self.save_revision;
        let snapshots = self
            .raw_snapshots
            .values()
            .map(|cached| cached.value.clone())
            .collect();
        self.persistent_in_flight = Some((epoch, revision));
        Some(PendingGexSave::new(
            self.owner_id,
            epoch,
            revision,
            self.cache_path.clone(),
            snapshots,
        ))
    }

    pub fn complete_persistent_save(
        &mut self,
        epoch: u64,
        revision: u64,
        result: Result<(), String>,
        now: UnixMs,
    ) {
        if epoch != self.persistence_epoch {
            log::debug!(
                "GEX SaveCompletionIgnored | reason=stale_epoch epoch={epoch} current_epoch={} revision={revision}",
                self.persistence_epoch
            );
            return;
        }
        if self.persistent_in_flight != Some((epoch, revision)) {
            log::debug!(
                "GEX SaveCompletionIgnored | reason=stale_in_flight epoch={epoch} revision={revision}"
            );
            return;
        }
        self.persistent_in_flight = None;
        match result {
            Ok(()) => {
                self.saved_revision = self.saved_revision.max(revision);
                if self.save_revision <= self.saved_revision {
                    self.persistent_dirty_since = None;
                }
            }
            Err(error) => {
                log::warn!("GEX cache write failed: {error}");
                self.persistent_dirty_since = Some(now);
            }
        }
    }

    /// Writes dirty snapshots synchronously and drains the ordered writer, including
    /// any already-in-flight async save, before returning.
    pub fn flush_and_drain(&mut self) -> std::io::Result<()> {
        let epoch = self.persistence_epoch;
        let revision = self.save_revision;
        if self.save_revision > self.saved_revision || self.persistent_in_flight.is_some() {
            let snapshots = self
                .raw_snapshots
                .values()
                .map(|cached| cached.value.clone())
                .collect();
            let result = PendingGexSave::new(
                self.owner_id,
                epoch,
                revision,
                self.cache_path.clone(),
                snapshots,
            )
            .write_inner();
            if result.is_ok() && self.persistence_epoch == epoch {
                self.saved_revision = self.saved_revision.max(revision);
                if self.save_revision <= self.saved_revision {
                    self.persistent_dirty_since = None;
                }
                self.persistent_in_flight = None;
            }
            result?;
        }
        drain_gex_writer()?;
        Ok(())
    }

    pub fn flush_pending_save(&mut self) -> std::io::Result<()> {
        self.flush_and_drain()
    }

    fn record_failure(&mut self, key: OptionsChainKey, error: Arc<str>, now: UnixMs) {
        let attempts = self
            .failures
            .get(&key)
            .map_or(1, |failure| failure.attempts.saturating_add(1));
        let exponent = attempts.saturating_sub(1).min(8);
        let backoff = FAILURE_BACKOFF_BASE_MS
            .saturating_mul(1u64 << exponent)
            .min(FAILURE_BACKOFF_MAX_MS);
        self.failures.insert(
            key,
            FailureState {
                attempts,
                retry_after: now.saturating_add(backoff),
                last_error: error,
            },
        );
    }

    #[cfg(test)]
    pub(super) fn proxy_load_state(&self, underlying: OptionsUnderlying) -> CacheLoadState {
        self.proxy.load_state(underlying)
    }

    #[cfg(test)]
    pub(super) fn derive_load_state(&self, underlying: OptionsUnderlying) -> CacheLoadState {
        self.derive.load_state(underlying)
    }

    #[cfg(test)]
    pub(super) fn history_load_state(&self, key: DerivedGexSeriesKey) -> CacheLoadState {
        self.history_loads
            .get(&key)
            .cloned()
            .unwrap_or(CacheLoadState::NotRequested)
    }

    fn load_persistent(&mut self) {
        for snapshot in load_persistent_snapshots(&self.cache_path) {
            if snapshot.contracts.is_empty() {
                continue;
            }
            let key = OptionsChainKey {
                provider: snapshot.provider,
                underlying: snapshot.underlying,
            };
            let revision = self.next_revision;
            self.next_revision = self.next_revision.saturating_add(1);
            self.raw_snapshots.insert(
                key,
                CachedRawSnapshot {
                    received_at: snapshot.observed_at,
                    value: snapshot,
                    revision,
                    loaded_from_disk: true,
                },
            );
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

fn cache_load_should_enqueue(state: Option<&CacheLoadState>, now: UnixMs) -> Option<u32> {
    match state {
        None | Some(CacheLoadState::NotRequested) => Some(0),
        Some(CacheLoadState::TemporaryFailure {
            attempts,
            retry_after,
            ..
        }) if *attempts < CACHE_LOAD_MAX_ATTEMPTS && now >= *retry_after => Some(*attempts),
        _ => None,
    }
}

fn cache_load_loading_attempts(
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

fn cache_load_failure_state(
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

fn reset_exhausted_cache_loads<K>(map: &mut FxHashMap<K, CacheLoadState>) {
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
