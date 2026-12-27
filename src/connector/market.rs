//! Shared market data ticking core.
//!
//! `MarketData` owns the single `TickerStore` fed by live exchange events.
//! It mirrors the upstream market-data boundary so future upstream tick/session
//! features can be ported without changing the app-side integration points.

use std::sync::Arc;
use std::time::{Duration, Instant};

use data::TickerStore;
use data::store::{DepthRetention, DepthSubscription};
use exchange::adapter::StreamKind;
use exchange::depth::Depth;
use exchange::{Kline, TickerInfo, Trade, UnixMs};
use rustc_hash::{FxHashMap, FxHashSet};

/// Minimum interval between policy applications and budget enforcement.
const POLICY_SYNC_INTERVAL: Duration = Duration::from_millis(500);

#[derive(Debug, Default, Clone)]
pub struct MarketPolicy {
    pub pinned_tickers: Vec<TickerInfo>,
    pub historical_trade_tickers: FxHashSet<TickerInfo>,
    pub depths: FxHashMap<DepthSubscription, DepthRetention>,
    pub heatmap_trades: FxHashSet<TickerInfo>,
}

impl MarketPolicy {
    /// Records retention for a depth route, merging metadata variants and
    /// keeping the stronger retention requirement.
    pub fn set_depth_retention(
        &mut self,
        subscription: DepthSubscription,
        retention: DepthRetention,
    ) {
        if let Some((_, existing)) = self.depths.iter_mut().find(|(existing, _)| {
            existing.ticker_info.ticker == subscription.ticker_info.ticker
                && existing.depth_aggr == subscription.depth_aggr
                && existing.push_freq == subscription.push_freq
        }) {
            *existing = (*existing).max(retention);
        } else {
            self.depths.insert(subscription, retention);
        }
    }

    pub fn retain_heatmap(&mut self, ticker: TickerInfo, depth: Option<DepthSubscription>) {
        self.heatmap_trades.insert(ticker);
        if let Some(depth) = depth {
            self.set_depth_retention(depth, DepthRetention::Heatmap);
        }
    }
}

pub struct MarketData {
    store: TickerStore,
    last_policy_sync: Option<Instant>,
}

impl Default for MarketData {
    fn default() -> Self {
        Self::new()
    }
}

impl MarketData {
    pub fn new() -> Self {
        Self {
            store: TickerStore::default(),
            last_policy_sync: None,
        }
    }

    pub fn store(&self) -> &TickerStore {
        &self.store
    }

    pub fn stream_connected(&mut self, stream: &StreamKind, now: UnixMs) {
        self.store.stream_connected(stream, now);
    }

    pub fn stream_disconnected(&mut self, stream: &StreamKind) {
        self.store.stream_disconnected(stream);
    }

    pub fn mark_depth_discontinuity(&mut self, stream: &StreamKind) {
        if let Some(subscription) = DepthSubscription::from_stream(stream) {
            self.store.mark_depth_discontinuity(subscription);
        }
    }

    pub fn insert_depth(&mut self, stream: &StreamKind, update_t: UnixMs, depth: Arc<Depth>) {
        if let Some(subscription) = DepthSubscription::from_stream(stream) {
            self.store.insert_depth(subscription, depth, update_t);
        }
    }

    pub fn push_trades(&mut self, ticker_info: TickerInfo, buffer: Box<[Trade]>) {
        self.store.push_trades(ticker_info, buffer);
    }

    pub fn insert_kline(&mut self, stream: &StreamKind, kline: Kline) {
        if let StreamKind::Kline {
            ticker_info,
            timeframe,
        } = *stream
        {
            self.store.upsert_live_kline(ticker_info, timeframe, kline);
        }
    }

    pub fn insert_trade_history(
        &mut self,
        ticker: TickerInfo,
        from: UnixMs,
        to: UnixMs,
        rows: Vec<Trade>,
        dispatched: data::store::LiveTradeCursor,
    ) {
        self.store
            .insert_trade_history(ticker, from, to, rows, dispatched);
    }

    pub fn policy_due(&self, now: Instant) -> bool {
        self.last_policy_sync
            .is_none_or(|last| now.saturating_duration_since(last) >= POLICY_SYNC_INTERVAL)
    }

    pub fn apply_policy(&mut self, policy: MarketPolicy, now: Instant) {
        self.last_policy_sync = Some(now);
        self.store.set_pinned(policy.pinned_tickers);
        self.store.set_depth_subscriptions(policy.depths);
        self.store.set_heatmap_trades(policy.heatmap_trades);
        self.store
            .set_historical_trade_tickers(policy.historical_trade_tickers);
        self.store.enforce_budget(None);
    }
}
