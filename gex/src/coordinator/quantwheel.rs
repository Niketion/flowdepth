use data::chart::gex::{
    GexExpiryFilter, GexFreshness, GexSnapshot, map_proxy_snapshot, quantwheel_snapshot,
};
use exchange::{
    Ticker, UnixMs,
    options::{
        OptionsUnderlying,
        quantwheel::{QuantWheelGexSnapshot, QuantWheelQuota},
    },
};
use rustc_hash::{FxHashMap, FxHashSet};
use std::{collections::VecDeque, sync::Arc};

use super::failure::{self, FailureState};
use crate::fetch::{QUANTWHEEL_REFRESH_MS, QuantWheelFetchCompletion};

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

#[derive(Debug, Default)]
pub(super) struct QuantWheelState {
    subscribers: FxHashMap<OptionsUnderlying, usize>,
    expiry_filters: FxHashMap<OptionsUnderlying, GexExpiryFilter>,
    snapshots: FxHashMap<QuantWheelSeriesKey, CachedQuantWheelSnapshot>,
    source_history: FxHashMap<QuantWheelSeriesKey, VecDeque<HistoricalQuantWheelSource>>,
    mapped_history: FxHashMap<QuantWheelMappedSeriesKey, VecDeque<HistoricalQuantWheelMapping>>,
    in_flight: FxHashSet<OptionsUnderlying>,
    failures: FxHashMap<OptionsUnderlying, FailureState>,
    force_refresh: FxHashSet<OptionsUnderlying>,
    quota: Option<QuantWheelQuota>,
}

impl QuantWheelState {
    pub(super) fn set_subscribers(
        &mut self,
        subscribers: FxHashMap<OptionsUnderlying, usize>,
        expiry_filters: FxHashMap<OptionsUnderlying, GexExpiryFilter>,
    ) -> bool {
        if self.subscribers == subscribers && self.expiry_filters == expiry_filters {
            return false;
        }
        for (&underlying, &count) in &subscribers {
            let next_filter = expiry_filters[&underlying];
            if count > 0
                && (self.subscribers.get(&underlying).copied().unwrap_or(0) == 0
                    || self.expiry_filters.get(&underlying).copied() != Some(next_filter))
            {
                self.force_refresh.insert(underlying);
            }
        }
        self.subscribers = subscribers;
        self.expiry_filters = expiry_filters;
        true
    }

    pub(super) fn mark_subscribed_force_refresh(&mut self) {
        self.force_refresh.extend(
            self.subscribers
                .iter()
                .filter_map(|(&underlying, &count)| (count > 0).then_some(underlying)),
        );
    }

    pub(super) fn due_fetches(
        &mut self,
        now: UnixMs,
        online: bool,
    ) -> Vec<(OptionsUnderlying, GexExpiryFilter)> {
        if !online {
            return Vec::new();
        }
        if self
            .quota
            .is_some_and(|quota| quota.remaining == Some(0) && now < quota.reset_at)
        {
            return Vec::new();
        }

        let mut due = Vec::new();
        for (&underlying, &count) in &self.subscribers {
            if count == 0 || self.in_flight.contains(&underlying) {
                continue;
            }
            if !failure::retry_due(&self.failures, &underlying, now)
                && !self.force_refresh.contains(&underlying)
            {
                continue;
            }
            let expired = self
                .snapshots
                .get(&QuantWheelSeriesKey {
                    underlying,
                    expiry_filter: self.expiry_filter(underlying),
                })
                .is_none_or(|cached| {
                    now.saturating_diff(cached.received_at) >= QUANTWHEEL_REFRESH_MS
                });
            if expired || self.force_refresh.contains(&underlying) {
                self.in_flight.insert(underlying);
                due.push((
                    underlying,
                    self.expiry_filters
                        .get(&underlying)
                        .copied()
                        .unwrap_or_default(),
                ));
            }
        }
        due
    }

    pub(super) fn expiry_filter(&self, underlying: OptionsUnderlying) -> GexExpiryFilter {
        self.expiry_filters
            .get(&underlying)
            .copied()
            .unwrap_or_default()
    }

    pub(super) fn complete_fetch(
        &mut self,
        completion: QuantWheelFetchCompletion,
        now: UnixMs,
        current_epoch: u64,
        next_revision: &mut u64,
    ) {
        let underlying = completion.underlying;
        if completion.epoch != current_epoch {
            log::debug!(
                "GEX FetchCompletionIgnored | kind=quantwheel underlying={underlying} epoch={} current_epoch={current_epoch}",
                completion.epoch,
            );
            return;
        }
        if completion.expiry_filter != self.expiry_filter(underlying) {
            self.in_flight.remove(&underlying);
            if self.subscribers.get(&underlying).copied().unwrap_or(0) > 0 {
                self.force_refresh.insert(underlying);
            }
            return;
        }
        self.complete_with_metadata(
            underlying,
            completion.expiry_filter,
            completion.result,
            completion.expiration_count,
            completion.resolved_expirations,
            completion.quota,
            completion.rate_limited,
            now,
            next_revision,
        );
    }

    pub(super) fn complete_with_metadata(
        &mut self,
        underlying: OptionsUnderlying,
        expiry_filter: GexExpiryFilter,
        result: Result<QuantWheelGexSnapshot, Arc<str>>,
        expiration_count: usize,
        resolved_expirations: Arc<[String]>,
        quota: Option<QuantWheelQuota>,
        rate_limited: bool,
        now: UnixMs,
        next_revision: &mut u64,
    ) {
        self.in_flight.remove(&underlying);
        self.force_refresh.remove(&underlying);
        if let Some(quota) = quota {
            self.quota = Some(quota);
        }
        match result {
            Ok(source) => {
                if source.underlying != underlying {
                    self.complete_with_metadata(
                        underlying,
                        expiry_filter,
                        Err(Arc::from("QuantWheel returned a different underlying")),
                        expiration_count,
                        resolved_expirations,
                        None,
                        false,
                        now,
                        next_revision,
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
                let revision = *next_revision;
                *next_revision = next_revision.saturating_add(1);
                let source_history = self.source_history.entry(series_key).or_default();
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
                for (key, history) in &mut self.mapped_history {
                    if key.source.underlying == underlying {
                        while history
                            .front()
                            .is_some_and(|mapping| mapping.value.observed_at < cutoff)
                        {
                            history.pop_front();
                        }
                    }
                }
                self.snapshots.insert(
                    series_key,
                    CachedQuantWheelSnapshot {
                        mapped: FxHashMap::default(),
                        received_at: now,
                    },
                );
                failure::clear_failure(&mut self.failures, &underlying);
            }
            Err(error) => {
                let attempts = failure::next_attempts(&self.failures, &underlying);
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
                self.failures.insert(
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

    pub(super) fn quota(&self) -> Option<QuantWheelQuota> {
        self.quota
    }

    pub(super) fn mapped(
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
        let cached = self.snapshots.get_mut(&source_key)?;
        // Each target market consumes its anchor once for each accepted source
        // observation. Later ticks for that exact Ticker reuse immutable mapped
        // coordinates until QuantWheel supplies the next observation.
        let history_key = QuantWheelMappedSeriesKey {
            source: source_key,
            target,
        };
        let mapped_history = self.mapped_history.entry(history_key).or_default();
        let last_revision = mapped_history
            .back()
            .map_or(0, |mapping| mapping.source_revision);
        let target_symbol = target.display_symbol_and_type().0;
        for observation in self
            .source_history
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

    pub(super) fn mapped_history(
        &self,
        underlying: OptionsUnderlying,
        expiry_filter: GexExpiryFilter,
        target: Ticker,
        retention_minutes: u16,
        now: UnixMs,
    ) -> Vec<Arc<GexSnapshot>> {
        let cutoff = now
            .saturating_sub(u64::from(retention_minutes.clamp(30, 24 * 60)).saturating_mul(60_000));
        self.mapped_history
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

    pub(super) fn freshness(&self, underlying: OptionsUnderlying, now: UnixMs) -> GexFreshness {
        let key = QuantWheelSeriesKey {
            underlying,
            expiry_filter: self.expiry_filter(underlying),
        };
        if self.failures.contains_key(&underlying) {
            GexFreshness::Error
        } else if self.in_flight.contains(&underlying) && !self.snapshots.contains_key(&key) {
            GexFreshness::Loading
        } else if let Some(cached) = self.snapshots.get(&key) {
            if now.saturating_diff(cached.received_at) <= QUANTWHEEL_REFRESH_MS {
                GexFreshness::Fresh
            } else {
                GexFreshness::Stale
            }
        } else {
            GexFreshness::Loading
        }
    }

    pub(super) fn last_error(&self, underlying: OptionsUnderlying) -> Option<&str> {
        failure::last_error(&self.failures, &underlying)
    }

    pub(super) fn clear_for_invalidation(&mut self) {
        self.snapshots.clear();
        self.source_history.clear();
        self.mapped_history.clear();
        self.in_flight.clear();
    }
}
