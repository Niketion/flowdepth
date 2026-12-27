use data::chart::gex::{
    Config, GexExpiryFilter, GexFreshness, GexGammaSource, GexScenarioResolution, GexSignModel,
    GexSnapshot, calculate_gex_at,
};
use exchange::{
    UnixMs,
    options::{OptionInstrument, OptionsUnderlying, RawOptionChainSnapshot},
};
use rustc_hash::{FxHashMap, FxHashSet};
use std::{collections::VecDeque, sync::Arc};

use super::cache_load::{
    CACHE_LOAD_MAX_ATTEMPTS, CacheLoadState, GexCacheLoadRequest, cache_load_failure_state,
    cache_load_loading_attempts, cache_load_should_enqueue, reset_exhausted_cache_loads,
    retry_temporary_cache_loads,
};
use super::failure::{self, FailureState};
use crate::connector::gex::fetch::{
    EXPIRED_THRESHOLD_MS, FRESH_THRESHOLD_MS, GexFetchKind, GexFetchResult, INSTRUMENT_TTL_MS,
    MARKET_SNAPSHOT_TTL_MS, OptionsChainKey,
};
use crate::connector::gex::persistence::{
    DerivedGexSeriesKey, legacy_series_cache_key, series_cache_key,
};
use crate::connector::persistent_cache::{
    CacheReadError, GexHistoryCacheRead, current_cache_epoch, estimate_gex_snapshot_bytes,
    try_enqueue_market_cache_write,
};

#[derive(Debug, Clone)]
struct CachedInstruments {
    values: Arc<[OptionInstrument]>,
    refreshed_at: UnixMs,
}

#[derive(Debug, Clone)]
pub(crate) struct CachedRawSnapshot {
    value: Arc<RawOptionChainSnapshot>,
    received_at: UnixMs,
    revision: u64,
    loaded_from_disk: bool,
}

#[derive(Debug, Clone)]
struct CachedGexSnapshot {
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
pub(crate) struct HistoricalGexSnapshot {
    pub(crate) revision: u64,
    pub(crate) value: Arc<GexSnapshot>,
}

#[derive(Debug, Default)]
pub(super) struct ChainState {
    instruments: FxHashMap<OptionsChainKey, CachedInstruments>,
    raw_snapshots: FxHashMap<OptionsChainKey, CachedRawSnapshot>,
    derived_snapshots: FxHashMap<DerivedGexKey, CachedGexSnapshot>,
    derived_history: FxHashMap<DerivedGexSeriesKey, VecDeque<HistoricalGexSnapshot>>,
    history_loads: FxHashMap<DerivedGexSeriesKey, CacheLoadState>,
    in_flight: FxHashSet<GexFetchKind>,
    failures: FxHashMap<OptionsChainKey, FailureState>,
    force_refresh: FxHashSet<OptionsChainKey>,
    last_freshness: FxHashMap<OptionsChainKey, GexFreshness>,
}

impl ChainState {
    pub(super) fn due_fetches(
        &mut self,
        keys: &[OptionsChainKey],
        now: UnixMs,
    ) -> Vec<GexFetchKind> {
        let mut due = Vec::new();
        for &key in keys {
            if !failure::retry_due(&self.failures, &key, now) {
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

    pub(super) fn complete(
        &mut self,
        completion: GexFetchResult,
        now: UnixMs,
        current_epoch: u64,
        next_revision: &mut u64,
    ) -> bool {
        let epoch = completion.epoch();
        if epoch != current_epoch {
            log::debug!(
                "GEX FetchCompletionIgnored | kind=deribit epoch={epoch} current_epoch={current_epoch}"
            );
            return false;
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
                false
            }
            GexFetchResult::Snapshot { key, result, .. } => {
                self.in_flight.remove(&GexFetchKind::Snapshot(key));
                self.force_refresh.remove(&key);
                match result {
                    Ok(value) if !value.contracts.is_empty() => {
                        let revision = *next_revision;
                        *next_revision = next_revision.saturating_add(1);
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
                        true
                    }
                    Ok(_) => {
                        self.record_failure(key, "empty option chain".into(), now);
                        false
                    }
                    Err(error) => {
                        self.record_failure(key, error, now);
                        false
                    }
                }
            }
        }
    }

    pub(super) fn derived(
        &mut self,
        underlying: OptionsUnderlying,
        config: &Config,
        now: UnixMs,
        persist_heatmap: bool,
        epoch: u64,
        pending: &mut Vec<GexCacheLoadRequest>,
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
        self.ensure_history_loaded(series_key, now, persist_heatmap, epoch, pending);
        self.append_history(series_key, revision, value.clone(), now, persist_heatmap);
        Some(value)
    }

    pub(super) fn history(
        &mut self,
        underlying: OptionsUnderlying,
        config: &Config,
        retention_minutes: u16,
        now: UnixMs,
        persist_heatmap: bool,
        epoch: u64,
        pending: &mut Vec<GexCacheLoadRequest>,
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
        self.ensure_history_loaded(key, now, persist_heatmap, epoch, pending);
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
        persist_heatmap: bool,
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
        if persist_heatmap {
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

    pub(super) fn ensure_history_loaded(
        &mut self,
        key: DerivedGexSeriesKey,
        now: UnixMs,
        persist_heatmap: bool,
        epoch: u64,
        pending: &mut Vec<GexCacheLoadRequest>,
    ) {
        if !persist_heatmap {
            return;
        }
        let Some(attempts) = cache_load_should_enqueue(self.history_loads.get(&key), now) else {
            return;
        };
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
        pending.push(GexCacheLoadRequest::GexHistory {
            key,
            from,
            to: now,
            epoch,
            cache_epoch,
        });
    }

    pub(super) fn complete_cache_load(
        &mut self,
        key: DerivedGexSeriesKey,
        epoch: u64,
        cache_epoch: u64,
        result: Result<(GexHistoryCacheRead, GexHistoryCacheRead), CacheReadError>,
        now: UnixMs,
    ) {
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
                    if history
                        .iter()
                        .any(|existing| existing.value.observed_at == entry.value.observed_at)
                    {
                        continue;
                    }
                    let position = history
                        .iter()
                        .position(|existing| existing.value.observed_at > entry.value.observed_at)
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
                let (state, next_attempts, delay) = cache_load_failure_state(attempts, error, now);
                log::warn!(
                    "GEX CacheLoadFailed | kind=history key={} epoch={epoch} cache_epoch={cache_epoch} attempt={next_attempts} retry_in_ms={delay} max_attempts={CACHE_LOAD_MAX_ATTEMPTS} error={error_label}",
                    series_cache_key(key),
                );
                self.history_loads.insert(key, state);
            }
        }
    }

    pub(super) fn instruments_for(&self, key: OptionsChainKey) -> Arc<[OptionInstrument]> {
        self.instruments
            .get(&key)
            .map(|cached| cached.values.clone())
            .unwrap_or_default()
    }

    pub(super) fn freshness(&mut self, underlying: OptionsUnderlying, now: UnixMs) -> GexFreshness {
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

    pub(super) fn last_error(&self, underlying: OptionsUnderlying) -> Option<&str> {
        failure::last_error(&self.failures, &OptionsChainKey::deribit(underlying))
    }

    pub(super) fn reset_exhausted_loads(&mut self) {
        reset_exhausted_cache_loads(&mut self.history_loads);
    }

    pub(super) fn retry_loads(
        &mut self,
        now: UnixMs,
        epoch: u64,
        cache_epoch: u64,
        pending: &mut Vec<GexCacheLoadRequest>,
    ) {
        retry_temporary_cache_loads(
            &mut self.history_loads,
            now,
            epoch,
            cache_epoch,
            pending,
            |key, epoch, cache_epoch| GexCacheLoadRequest::GexHistory {
                key,
                from: now.saturating_sub(24 * 60 * 60 * 1_000),
                to: now,
                epoch,
                cache_epoch,
            },
        );
    }

    pub(super) fn clear_for_invalidation(&mut self) {
        self.raw_snapshots.clear();
        self.derived_snapshots.clear();
        self.derived_history.clear();
        self.history_loads.clear();
        self.in_flight.clear();
    }

    pub(super) fn mark_force_refresh(&mut self, key: OptionsChainKey) {
        self.force_refresh.insert(key);
    }

    pub(super) fn raw_chain(
        &self,
        underlying: OptionsUnderlying,
    ) -> Option<&RawOptionChainSnapshot> {
        self.raw_snapshots
            .get(&OptionsChainKey::deribit(underlying))
            .map(|raw| raw.value.as_ref())
    }

    pub(super) fn snapshot_values(&self) -> Vec<Arc<RawOptionChainSnapshot>> {
        self.raw_snapshots
            .values()
            .map(|cached| cached.value.clone())
            .collect()
    }

    pub(super) fn insert_persisted_snapshot(
        &mut self,
        key: OptionsChainKey,
        value: Arc<RawOptionChainSnapshot>,
        received_at: UnixMs,
        next_revision: &mut u64,
    ) {
        let revision = *next_revision;
        *next_revision = next_revision.saturating_add(1);
        self.raw_snapshots.insert(
            key,
            CachedRawSnapshot {
                value,
                received_at,
                revision,
                loaded_from_disk: true,
            },
        );
    }

    fn record_failure(&mut self, key: OptionsChainKey, error: Arc<str>, now: UnixMs) {
        failure::record_failure(&mut self.failures, key, error, now, 8);
    }

    #[cfg(test)]
    pub(super) fn load_state(&self, key: DerivedGexSeriesKey) -> CacheLoadState {
        self.history_loads
            .get(&key)
            .cloned()
            .unwrap_or(CacheLoadState::NotRequested)
    }

    #[cfg(test)]
    pub(super) fn raw_snapshots(&self) -> &FxHashMap<OptionsChainKey, CachedRawSnapshot> {
        &self.raw_snapshots
    }

    #[cfg(test)]
    pub(super) fn derived_history(
        &self,
    ) -> &FxHashMap<DerivedGexSeriesKey, VecDeque<HistoricalGexSnapshot>> {
        &self.derived_history
    }
}
