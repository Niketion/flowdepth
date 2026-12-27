use data::chart::gex::{
    Config, DeriveMakerGammaFlow, GexFreshness, calculate_derive_maker_gamma_flow,
};
use exchange::{
    UnixMs,
    options::{
        OptionContractMatchKey, OptionsUnderlying, RawOptionChainSnapshot,
        derive::{DeriveMakerTrade, DeriveOptionInstrument},
    },
};
use rustc_hash::{FxHashMap, FxHashSet};
use std::sync::Arc;

use super::cache_load::{
    CACHE_LOAD_MAX_ATTEMPTS, CacheLoadState, GexCacheLoadRequest, cache_load_failure_state,
    cache_load_loading_attempts, cache_load_should_enqueue, reset_exhausted_cache_loads,
    retry_temporary_cache_loads,
};
use super::failure::{self, FailureState};
use crate::connector::gex::fetch::{
    DERIVE_FETCH_OVERLAP_MS, DERIVE_INITIAL_BACKFILL_MS, DERIVE_INSTRUMENT_REFRESH_MS,
    DERIVE_RETENTION_MS, DERIVE_TRADE_REFRESH_MS, DeriveInstrumentsFetchResult,
    DeriveTradeFetchRequest, DeriveTradesFetchResult,
};
use crate::connector::gex::persistence::derive_cache_key;
use crate::connector::persistent_cache::{
    CacheReadError, CacheRecord, current_cache_epoch, estimate_derive_trades_bytes,
    try_enqueue_market_cache_write,
};

#[derive(Debug, Default)]
pub(super) struct DeriveState {
    instruments: FxHashMap<OptionsUnderlying, Arc<[DeriveOptionInstrument]>>,
    trades: FxHashMap<OptionsUnderlying, Vec<DeriveMakerTrade>>,
    loads: FxHashMap<OptionsUnderlying, CacheLoadState>,
    instruments_in_flight: FxHashSet<OptionsUnderlying>,
    trades_in_flight: FxHashSet<OptionsUnderlying>,
    instrument_failures: FxHashMap<OptionsUnderlying, FailureState>,
    trade_failures: FxHashMap<OptionsUnderlying, FailureState>,
    instruments_refreshed_at: FxHashMap<OptionsUnderlying, UnixMs>,
    trades_refreshed_at: FxHashMap<OptionsUnderlying, UnixMs>,
    watermarks: FxHashMap<OptionsUnderlying, UnixMs>,
    force_instruments: FxHashSet<OptionsUnderlying>,
    force_trades: FxHashSet<OptionsUnderlying>,
    stale: FxHashSet<OptionsUnderlying>,
}

impl DeriveState {
    pub(super) fn due_instrument_fetches(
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
            let force = self.force_instruments.contains(&underlying);
            if !force && !failure::retry_due(&self.instrument_failures, &underlying, now) {
                continue;
            }
            let expired = self
                .instruments_refreshed_at
                .get(&underlying)
                .is_none_or(|last| now.saturating_diff(*last) >= DERIVE_INSTRUMENT_REFRESH_MS);
            if (force || expired) && self.instruments_in_flight.insert(underlying) {
                due.push(underlying);
            }
        }
        due
    }

    pub(super) fn due_trade_fetches(
        &mut self,
        underlyings: &FxHashSet<OptionsUnderlying>,
        now: UnixMs,
        online: bool,
        persist_heatmap: bool,
        epoch: u64,
        pending: &mut Vec<GexCacheLoadRequest>,
    ) -> Vec<DeriveTradeFetchRequest> {
        if !online {
            return Vec::new();
        }
        let mut due = Vec::new();
        for &underlying in underlyings {
            self.ensure_loaded(underlying, now, persist_heatmap, epoch, pending);
            if self
                .instruments
                .get(&underlying)
                .is_none_or(|values| values.is_empty())
            {
                continue;
            }
            let force = self.force_trades.contains(&underlying);
            if !force && !failure::retry_due(&self.trade_failures, &underlying, now) {
                continue;
            }
            let expired = self
                .trades_refreshed_at
                .get(&underlying)
                .is_none_or(|last| now.saturating_diff(*last) >= DERIVE_TRADE_REFRESH_MS);
            if (force || expired) && self.trades_in_flight.insert(underlying) {
                let from = self
                    .watermarks
                    .get(&underlying)
                    .copied()
                    .map(|watermark| watermark.saturating_sub(DERIVE_FETCH_OVERLAP_MS))
                    .unwrap_or_else(|| now.saturating_sub(DERIVE_INITIAL_BACKFILL_MS));
                due.push(DeriveTradeFetchRequest {
                    underlying,
                    from,
                    to: now,
                });
            }
        }
        due
    }

    pub(super) fn instruments_for(
        &self,
        underlying: OptionsUnderlying,
    ) -> Arc<[DeriveOptionInstrument]> {
        self.instruments
            .get(&underlying)
            .cloned()
            .unwrap_or_default()
    }

    pub(super) fn complete_instruments(
        &mut self,
        completion: DeriveInstrumentsFetchResult,
        now: UnixMs,
        current_epoch: u64,
    ) {
        let DeriveInstrumentsFetchResult {
            underlying,
            epoch,
            result,
        } = completion;
        if epoch != current_epoch {
            log::debug!(
                "GEX FetchCompletionIgnored | kind=derive_instruments underlying={underlying} epoch={epoch} current_epoch={current_epoch}"
            );
            return;
        }
        self.instruments_in_flight.remove(&underlying);
        self.force_instruments.remove(&underlying);
        match result {
            Ok(values) if !values.is_empty() => {
                log::info!(
                    "Derive InstrumentsRefreshed underlying={underlying} count={} refreshed_at={now}",
                    values.len()
                );
                self.instruments.insert(underlying, values.into());
                self.instruments_refreshed_at.insert(underlying, now);
                failure::clear_failure(&mut self.instrument_failures, &underlying);
                self.force_trades.insert(underlying);
            }
            Ok(_) => self.record_failure(
                underlying,
                "empty Derive instrument metadata".into(),
                now,
                true,
            ),
            Err(error) => self.record_failure(underlying, error, now, true),
        }
    }

    pub(super) fn complete_trades(
        &mut self,
        completion: DeriveTradesFetchResult,
        now: UnixMs,
        current_epoch: u64,
        persist_heatmap: bool,
        raw_chain: Option<&RawOptionChainSnapshot>,
    ) {
        let DeriveTradesFetchResult {
            underlying,
            epoch,
            result,
        } = completion;
        if epoch != current_epoch {
            log::debug!(
                "GEX FetchCompletionIgnored | kind=derive_trades underlying={underlying} epoch={epoch} current_epoch={current_epoch}"
            );
            return;
        }
        self.trades_in_flight.remove(&underlying);
        self.force_trades.remove(&underlying);
        match result {
            Ok(values) => {
                let received = values.len();
                let mut by_id = self
                    .trades
                    .remove(&underlying)
                    .unwrap_or_default()
                    .into_iter()
                    .map(|trade| (trade.trade_id.clone(), trade))
                    .collect::<FxHashMap<_, _>>();
                for trade in values {
                    by_id.insert(trade.trade_id.clone(), trade);
                }
                let cutoff = now.saturating_sub(DERIVE_RETENTION_MS);
                let mut trades = by_id
                    .into_values()
                    .filter(|trade| trade.timestamp >= cutoff && trade.timestamp <= now)
                    .collect::<Vec<_>>();
                trades.sort_by_key(|trade| trade.timestamp);
                if trades.len() > 50_000 {
                    trades.drain(..trades.len() - 50_000);
                }
                if let Some(latest) = trades.last().map(|trade| trade.timestamp) {
                    self.watermarks.insert(underlying, latest);
                }
                self.trades.insert(underlying, trades);
                self.trades_refreshed_at.insert(underlying, now);
                failure::clear_failure(&mut self.trade_failures, &underlying);
                self.stale.remove(&underlying);
                let retained = self.trades.get(&underlying).map_or(0, Vec::len);
                let watermark = self
                    .watermarks
                    .get(&underlying)
                    .copied()
                    .unwrap_or(UnixMs::ZERO);
                let (window_30m, exact_matches_30m) = raw_chain
                    .and_then(|raw| {
                        self.trades
                            .get(&underlying)
                            .map(|trades| Self::derive_exact_match_count(raw, trades, now, 30))
                    })
                    .unwrap_or_default();
                log::info!(
                    "Derive TradesRefreshed underlying={underlying} received={received} retained={retained} window_30m={window_30m} exact_matches_30m={exact_matches_30m} watermark={watermark} refreshed_at={now}"
                );
                if persist_heatmap && let Some(trades) = self.trades.get(&underlying) {
                    let key = derive_cache_key(underlying);
                    let cached_trades = trades.clone();
                    let payload_bytes = estimate_derive_trades_bytes(&cached_trades);
                    let cache_epoch = current_cache_epoch();
                    try_enqueue_market_cache_write(
                        "store_derive_maker_trades",
                        cache_epoch,
                        payload_bytes,
                        move |cache| {
                            if let Err(error) =
                                cache.store_derive_maker_trades(&key, &cached_trades, now)
                            {
                                log::error!(
                                    "CACHE StoreFailed | operation=store_derive_maker_trades key={key} error={error}"
                                );
                            }
                        },
                    );
                }
            }
            Err(error) => self.record_failure(underlying, error, now, false),
        }
    }

    pub(super) fn derive_flow(
        &self,
        underlying: OptionsUnderlying,
        raw: &RawOptionChainSnapshot,
        config: &Config,
        now: UnixMs,
    ) -> Option<Arc<DeriveMakerGammaFlow>> {
        let trades = self.trades.get(&underlying)?;
        Some(Arc::new(calculate_derive_maker_gamma_flow(
            raw, trades, config, now,
        )))
    }

    pub(super) fn freshness(&self, underlying: OptionsUnderlying, now: UnixMs) -> GexFreshness {
        if self.trade_failures.contains_key(&underlying)
            || self.instrument_failures.contains_key(&underlying)
        {
            GexFreshness::Error
        } else if self.stale.contains(&underlying) {
            GexFreshness::Stale
        } else if self.trades_in_flight.contains(&underlying)
            && self.trades.get(&underlying).is_none_or(Vec::is_empty)
        {
            GexFreshness::Loading
        } else if self
            .trades_refreshed_at
            .get(&underlying)
            .is_some_and(|last| now.saturating_diff(*last) < DERIVE_TRADE_REFRESH_MS * 2)
        {
            GexFreshness::Fresh
        } else if self.trades.contains_key(&underlying) {
            GexFreshness::Stale
        } else {
            GexFreshness::Loading
        }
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
        pending.push(GexCacheLoadRequest::DeriveTrades {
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
        result: Result<CacheRecord<Vec<DeriveMakerTrade>>, CacheReadError>,
        now: UnixMs,
    ) {
        let Some(attempts) =
            cache_load_loading_attempts(self.loads.get(&underlying), epoch, cache_epoch)
        else {
            log::debug!(
                "GEX CacheLoadIgnored | reason=not_loading kind=derive_trades underlying={underlying} epoch={epoch} cache_epoch={cache_epoch}"
            );
            return;
        };
        match result {
            Ok(CacheRecord::Missing) => {
                self.loads.insert(underlying, CacheLoadState::LoadedEmpty);
                log::debug!(
                    "GEX DeriveCacheLoadedEmpty underlying={underlying} epoch={epoch} cache_epoch={cache_epoch} reason=missing"
                );
            }
            Ok(CacheRecord::Invalid { kind }) => {
                self.loads.insert(underlying, CacheLoadState::Invalid);
                log::warn!(
                    "GEX DeriveCacheInvalid underlying={underlying} epoch={epoch} cache_epoch={cache_epoch} reason={}",
                    kind.label()
                );
            }
            Ok(CacheRecord::Found(trades)) => {
                if trades.is_empty() {
                    self.loads.insert(underlying, CacheLoadState::LoadedEmpty);
                    log::debug!(
                        "GEX DeriveCacheLoadedEmpty underlying={underlying} epoch={epoch} cache_epoch={cache_epoch} reason=empty"
                    );
                    return;
                }
                let mut by_id = self
                    .trades
                    .remove(&underlying)
                    .unwrap_or_default()
                    .into_iter()
                    .map(|trade| (trade.trade_id.clone(), trade))
                    .collect::<FxHashMap<_, _>>();
                for trade in trades {
                    by_id.entry(trade.trade_id.clone()).or_insert(trade);
                }
                let cutoff = now.saturating_sub(DERIVE_RETENTION_MS);
                let mut merged = by_id
                    .into_values()
                    .filter(|trade| trade.timestamp >= cutoff && trade.timestamp <= now)
                    .collect::<Vec<_>>();
                merged.sort_by_key(|trade| trade.timestamp);
                if merged.len() > 50_000 {
                    merged.drain(..merged.len() - 50_000);
                }
                if let Some(latest) = merged.last().map(|trade| trade.timestamp) {
                    let watermark = self
                        .watermarks
                        .get(&underlying)
                        .copied()
                        .unwrap_or(UnixMs::ZERO);
                    if latest > watermark {
                        self.watermarks.insert(underlying, latest);
                    }
                }
                let retained = merged.len();
                self.trades.insert(underlying, merged);
                if !self.trades_refreshed_at.contains_key(&underlying) {
                    self.stale.insert(underlying);
                }
                self.loads.insert(underlying, CacheLoadState::Loaded);
                log::info!(
                    "Derive CacheLoaded underlying={underlying} trades={retained} watermark={} stale={}",
                    self.watermarks
                        .get(&underlying)
                        .copied()
                        .unwrap_or(UnixMs::ZERO),
                    self.stale.contains(&underlying)
                );
            }
            Err(error) => {
                let error_label = error.label();
                let (state, next_attempts, delay) = cache_load_failure_state(attempts, error, now);
                log::warn!(
                    "GEX CacheLoadFailed | kind=derive_trades underlying={underlying} epoch={epoch} cache_epoch={cache_epoch} attempt={next_attempts} retry_in_ms={delay} max_attempts={CACHE_LOAD_MAX_ATTEMPTS} error={error_label}"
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
        instruments: bool,
    ) {
        let failures = if instruments {
            &mut self.instrument_failures
        } else {
            &mut self.trade_failures
        };
        let kind = if instruments { "instruments" } else { "trades" };
        let (attempts, delay) =
            failure::record_failure(failures, underlying, error.clone(), now, 10);
        log::warn!(
            "Derive FetchFailed kind={kind} underlying={underlying} attempt={attempts} backoff_ms={delay} error={error}"
        );
    }

    pub(super) fn clear_for_invalidation(&mut self) {
        self.trades.clear();
        self.loads.clear();
        self.watermarks.clear();
        self.stale.clear();
        self.trades_refreshed_at.clear();
        self.instruments_in_flight.clear();
        self.trades_in_flight.clear();
    }

    pub(super) fn reset_exhausted_loads(&mut self) {
        reset_exhausted_cache_loads(&mut self.loads);
    }

    pub(super) fn mark_force_instruments(&mut self, underlying: OptionsUnderlying) {
        self.force_instruments.insert(underlying);
    }

    pub(super) fn mark_force_trades(&mut self, underlying: OptionsUnderlying) {
        self.force_trades.insert(underlying);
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
            |underlying, epoch, cache_epoch| GexCacheLoadRequest::DeriveTrades {
                underlying,
                epoch,
                cache_epoch,
            },
        );
    }

    fn derive_exact_match_count(
        chain: &RawOptionChainSnapshot,
        trades: &[DeriveMakerTrade],
        now: UnixMs,
        lookback_minutes: u16,
    ) -> (usize, usize) {
        const MAX_EXPIRY_DIFFERENCE_MS: u64 = 12 * 60 * 60 * 1_000;
        let cutoff = now.saturating_sub(u64::from(lookback_minutes) * 60 * 1_000);
        let mut expiries_by_key: FxHashMap<OptionContractMatchKey, Vec<UnixMs>> =
            FxHashMap::default();
        for contract in chain
            .contracts
            .iter()
            .filter(|contract| contract.instrument.expiration_timestamp > now)
        {
            let Some(key) = OptionContractMatchKey::new(
                chain.underlying,
                contract.instrument.expiration_timestamp,
                contract.instrument.strike,
                contract.instrument.right,
            ) else {
                continue;
            };
            expiries_by_key
                .entry(key)
                .or_default()
                .push(contract.instrument.expiration_timestamp);
        }
        let window = trades
            .iter()
            .filter(|trade| trade.timestamp >= cutoff && trade.timestamp <= now)
            .collect::<Vec<_>>();
        let exact_matches = window
            .iter()
            .filter(|trade| {
                expiries_by_key.get(&trade.key).is_some_and(|expiries| {
                    expiries.iter().any(|expiry| {
                        expiry
                            .as_u64()
                            .abs_diff(trade.expiration_timestamp.as_u64())
                            <= MAX_EXPIRY_DIFFERENCE_MS
                    })
                })
            })
            .count();
        (window.len(), exact_matches)
    }

    #[cfg(test)]
    pub(super) fn load_state(&self, underlying: OptionsUnderlying) -> CacheLoadState {
        self.loads
            .get(&underlying)
            .cloned()
            .unwrap_or(CacheLoadState::NotRequested)
    }
}
