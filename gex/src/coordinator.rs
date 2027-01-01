use data::chart::gex::{Config, DeriveMakerGammaFlow, GexExpiryFilter, GexFreshness, GexSnapshot};
#[cfg(test)]
use exchange::options::quantwheel::QuantWheelGexSnapshot;
use exchange::{
    Ticker, UnixMs,
    options::{
        GexSource, OptionInstrument, OptionsProvider, OptionsUnderlying,
        derive::DeriveOptionInstrument, gex_monitor::GexProxyHistoryPoint,
        quantwheel::QuantWheelQuota,
    },
};
use rustc_hash::{FxHashMap, FxHashSet};
use std::{path::PathBuf, sync::Arc};

mod cache_load;
mod chain;
mod derive;
mod failure;
mod proxy;
mod quantwheel;

#[cfg(test)]
pub(super) use cache_load::{
    CACHE_LOAD_MAX_ATTEMPTS, CACHE_LOAD_RETRY_BASE_MS, CACHE_LOAD_RETRY_MAX_MS, CacheLoadState,
};
pub use cache_load::{GexCacheLoadRequest, GexCacheLoadResult, execute_cache_load};
use chain::ChainState;
#[cfg(test)]
use chain::{CachedRawSnapshot, HistoricalGexSnapshot};
use derive::DeriveState;
use proxy::ProxyState;
use quantwheel::QuantWheelState;

#[cfg(test)]
use std::collections::VecDeque;

use super::fetch::{
    DeriveInstrumentsFetchResult, DeriveTradeFetchRequest, DeriveTradesFetchResult, GexConsumer,
    GexFetchKind, GexFetchResult, GexProxyFetchCompletion, OptionsChainKey,
    QuantWheelFetchCompletion, expiry_filter_days,
};
#[cfg(test)]
use super::persistence::DerivedGexSeriesKey;
use super::persistence::{
    CACHE_FILENAME, PERSISTENT_SAVE_DEBOUNCE_MS, PendingGexInvalidation, PendingGexSave,
    drain_gex_writer, load_persistent_snapshots, next_persistence_epoch, next_persistence_owner,
};
use cache::current_cache_epoch;

#[derive(Debug)]
pub struct GexDataCoordinator {
    chain: ChainState,
    quantwheel: QuantWheelState,
    proxy: ProxyState,
    derive: DeriveState,
    subscribers: FxHashMap<OptionsChainKey, usize>,
    next_revision: u64,
    state_revision: u64,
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

impl Default for GexDataCoordinator {
    fn default() -> Self {
        Self::new(data::data_path(Some(CACHE_FILENAME)))
    }
}

impl GexDataCoordinator {
    pub(crate) fn new(cache_path: PathBuf) -> Self {
        let persist_heatmap = cache_path == data::data_path(Some(CACHE_FILENAME));
        let owner_id = next_persistence_owner();
        let persistence_epoch = next_persistence_epoch();
        let mut coordinator = Self {
            chain: ChainState::default(),
            quantwheel: QuantWheelState::default(),
            proxy: ProxyState::default(),
            derive: DeriveState::default(),
            subscribers: FxHashMap::default(),
            next_revision: 1,
            state_revision: 1,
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

    pub fn persistence_epoch(&self) -> u64 {
        self.persistence_epoch
    }

    pub fn state_revision(&self) -> u64 {
        self.state_revision
    }

    fn bump_state_revision(&mut self) {
        self.state_revision = self.state_revision.saturating_add(1);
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
        let subscribers_changed = self.subscribers != next;
        let quantwheel_changed = self
            .quantwheel
            .set_subscribers(quantwheel_subscribers, quantwheel_expiry_filters);
        if !subscribers_changed && !quantwheel_changed {
            return;
        }
        if subscribers_changed {
            for (&key, &count) in &next {
                if count > 0 && self.subscribers.get(&key).copied().unwrap_or(0) == 0 {
                    self.chain.mark_force_refresh(key);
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
            self.subscribers = next;
        }
        self.bump_state_revision();
    }

    #[cfg(test)]
    pub(super) fn subscriber_count(&self, underlying: OptionsUnderlying) -> usize {
        self.subscribers
            .get(&OptionsChainKey::deribit(underlying))
            .copied()
            .unwrap_or(0)
    }

    pub fn reconnect(&mut self) {
        for (&key, &count) in &self.subscribers {
            if count > 0 {
                self.chain.mark_force_refresh(key);
                self.proxy.mark_force_refresh(key.underlying);
                self.derive.mark_force_instruments(key.underlying);
                self.derive.mark_force_trades(key.underlying);
            }
        }
        self.quantwheel.mark_subscribed_force_refresh();
        self.chain.reset_exhausted_loads();
        self.proxy.reset_exhausted_loads();
        self.derive.reset_exhausted_loads();
        self.bump_state_revision();
    }

    pub fn due_quantwheel_fetches(
        &mut self,
        now: UnixMs,
        online: bool,
    ) -> Vec<(OptionsUnderlying, GexExpiryFilter)> {
        self.quantwheel.due_fetches(now, online)
    }

    #[cfg(test)]
    pub(super) fn complete_quantwheel(
        &mut self,
        underlying: OptionsUnderlying,
        result: Result<QuantWheelGexSnapshot, Arc<str>>,
        now: UnixMs,
    ) {
        let expiry_filter = self.quantwheel.expiry_filter(underlying);
        self.quantwheel.complete_with_metadata(
            underlying,
            expiry_filter,
            result,
            1,
            Arc::from([]),
            None,
            false,
            now,
            &mut self.next_revision,
        );
        self.bump_state_revision();
    }

    pub fn complete_quantwheel_fetch(
        &mut self,
        completion: QuantWheelFetchCompletion,
        now: UnixMs,
    ) {
        self.quantwheel.complete_fetch(
            completion,
            now,
            self.persistence_epoch,
            &mut self.next_revision,
        );
        self.bump_state_revision();
    }

    pub fn quantwheel_quota(&self) -> Option<QuantWheelQuota> {
        self.quantwheel.quota()
    }

    pub fn mapped_quantwheel(
        &mut self,
        underlying: OptionsUnderlying,
        expiry_filter: GexExpiryFilter,
        target: Ticker,
        target_spot_anchor: f64,
    ) -> Option<Arc<GexSnapshot>> {
        self.quantwheel
            .mapped(underlying, expiry_filter, target, target_spot_anchor)
    }

    pub fn mapped_quantwheel_history(
        &self,
        underlying: OptionsUnderlying,
        expiry_filter: GexExpiryFilter,
        target: Ticker,
        retention_minutes: u16,
        now: UnixMs,
    ) -> Vec<Arc<GexSnapshot>> {
        self.quantwheel
            .mapped_history(underlying, expiry_filter, target, retention_minutes, now)
    }

    pub fn quantwheel_freshness(&self, underlying: OptionsUnderlying, now: UnixMs) -> GexFreshness {
        self.quantwheel.freshness(underlying, now)
    }

    pub fn quantwheel_error(&self, underlying: OptionsUnderlying) -> Option<&str> {
        self.quantwheel.last_error(underlying)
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
        self.bump_state_revision();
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
        self.bump_state_revision();
    }

    pub fn complete_derive_trades(&mut self, completion: DeriveTradesFetchResult, now: UnixMs) {
        let persist_heatmap = self.persist_heatmap;
        let epoch = self.persistence_epoch;
        let raw_chain = self.chain.raw_chain(completion.underlying);
        self.derive
            .complete_trades(completion, now, epoch, persist_heatmap, raw_chain);
        self.bump_state_revision();
    }

    pub fn derive_flow(
        &self,
        underlying: OptionsUnderlying,
        config: &Config,
        now: UnixMs,
    ) -> Option<Arc<DeriveMakerGammaFlow>> {
        let raw = self.chain.raw_chain(underlying)?;
        self.derive.derive_flow(underlying, raw, config, now)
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
        self.chain.due_fetches(&keys, now)
    }

    pub fn instruments_for(&self, key: OptionsChainKey) -> Arc<[OptionInstrument]> {
        self.chain.instruments_for(key)
    }

    pub fn complete(&mut self, completion: GexFetchResult, now: UnixMs) {
        if self.chain.complete(
            completion,
            now,
            self.persistence_epoch,
            &mut self.next_revision,
        ) {
            self.save_revision = self.save_revision.saturating_add(1);
            self.persistent_dirty_since = Some(now);
        }
        self.bump_state_revision();
    }

    pub fn derived(
        &mut self,
        underlying: OptionsUnderlying,
        config: &Config,
        now: UnixMs,
    ) -> Option<Arc<GexSnapshot>> {
        let persist_heatmap = self.persist_heatmap;
        let epoch = self.persistence_epoch;
        self.chain.derived(
            underlying,
            config,
            now,
            persist_heatmap,
            epoch,
            &mut self.pending_cache_loads,
        )
    }

    pub fn history(
        &mut self,
        underlying: OptionsUnderlying,
        config: &Config,
        retention_minutes: u16,
        now: UnixMs,
    ) -> Vec<Arc<GexSnapshot>> {
        let persist_heatmap = self.persist_heatmap;
        let epoch = self.persistence_epoch;
        self.chain.history(
            underlying,
            config,
            retention_minutes,
            now,
            persist_heatmap,
            epoch,
            &mut self.pending_cache_loads,
        )
    }

    #[cfg(test)]
    pub(super) fn append_history(
        &mut self,
        key: DerivedGexSeriesKey,
        revision: u64,
        value: Arc<GexSnapshot>,
        now: UnixMs,
    ) {
        self.chain
            .append_history(key, revision, value, now, self.persist_heatmap);
    }

    pub fn take_cache_load_requests(&mut self, now: UnixMs) -> Vec<GexCacheLoadRequest> {
        if self.persist_heatmap {
            let epoch = self.persistence_epoch;
            let cache_epoch = current_cache_epoch();
            self.proxy
                .retry_loads(now, epoch, cache_epoch, &mut self.pending_cache_loads);
            self.derive
                .retry_loads(now, epoch, cache_epoch, &mut self.pending_cache_loads);
            self.chain
                .retry_loads(now, epoch, cache_epoch, &mut self.pending_cache_loads);
        }
        std::mem::take(&mut self.pending_cache_loads)
    }

    pub fn complete_cache_load(&mut self, result: GexCacheLoadResult, now: UnixMs) {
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
            } => self
                .chain
                .complete_cache_load(key, epoch, cache_epoch, result, now),
        }
        self.bump_state_revision();
    }

    pub fn freshness(&mut self, underlying: OptionsUnderlying, now: UnixMs) -> GexFreshness {
        self.chain.freshness(underlying, now)
    }

    pub fn last_error(&self, underlying: OptionsUnderlying) -> Option<&str> {
        self.chain.last_error(underlying)
    }

    pub fn begin_persistent_invalidation(&mut self) -> PendingGexInvalidation {
        self.persistence_epoch = next_persistence_epoch();
        self.chain.clear_for_invalidation();
        self.pending_cache_loads.clear();
        self.proxy.clear_for_invalidation();
        self.derive.clear_for_invalidation();
        self.quantwheel.clear_for_invalidation();
        self.saved_revision = self.save_revision;
        self.persistent_dirty_since = None;
        self.persistent_in_flight = None;
        self.bump_state_revision();
        PendingGexInvalidation::new(
            self.owner_id,
            self.persistence_epoch,
            self.cache_path.clone(),
        )
    }

    #[cfg(test)]
    pub(super) fn invalidate_persistent(&mut self) -> std::io::Result<()> {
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
        let snapshots = self.chain.snapshot_values();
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
            let snapshots = self.chain.snapshot_values();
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

    #[cfg(test)]
    pub(super) fn flush_pending_save(&mut self) -> std::io::Result<()> {
        self.flush_and_drain()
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
        self.chain.load_state(key)
    }

    #[cfg(test)]
    pub(super) fn raw_snapshots(&self) -> &FxHashMap<OptionsChainKey, CachedRawSnapshot> {
        self.chain.raw_snapshots()
    }

    #[cfg(test)]
    pub(super) fn derived_history(
        &self,
    ) -> &FxHashMap<DerivedGexSeriesKey, VecDeque<HistoricalGexSnapshot>> {
        self.chain.derived_history()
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
            let received_at = snapshot.observed_at;
            self.chain.insert_persisted_snapshot(
                key,
                snapshot,
                received_at,
                &mut self.next_revision,
            );
        }
    }
}
