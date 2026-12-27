// Common ticking base ported from upstream. Some cursor/session helpers are
// consumed only as panes migrate to pull-based updates, so keep the full API
// available instead of trimming it per consumer.
#![allow(dead_code, unused_imports)]

mod depth;
mod klines;
mod tick_cursor;
mod trades;

pub use depth::{
    DepthChanges, DepthCursor, DepthHistorySnapshot, DepthHistoryView, DepthProjection,
    DepthReplay, DepthRetention, DepthSubscription, DepthUpdate,
};
pub use klines::{CandleChange, Candles};
pub(crate) use tick_cursor::TickSessionCursor;
pub(crate) use trades::TradeChange;
pub use trades::{LiveTradeCursor, TradeAnchor, TradeRevision};

use depth::StoredDepths;
use exchange::{Ticker, TickerInfo, UnixMs, adapter::StreamKind};
pub(crate) use klines::DirectOiSeries;
use klines::{StoredKlines, StoredOi};
use rustc_hash::{FxHashMap, FxHashSet};
use trades::StoredTrades;

const MAX_STORE_BYTES: usize = 2 << 30;
const HEATMAP_HISTORY_MS: u64 = 4_096_000;

#[derive(Debug, Default)]
pub struct TickerStore {
    entries: FxHashMap<Ticker, TickerEntry>,
    pinned: FxHashSet<Ticker>,
    seq: u64,
}

impl TickerStore {
    fn next_seq(&mut self) -> u64 {
        self.seq = self.seq.wrapping_add(1).max(1);
        self.seq
    }

    fn entry_mut(&mut self, ticker: TickerInfo) -> (&mut TickerEntry, u64) {
        let seq = self.next_seq();
        let entry = self.entries.entry(ticker.ticker).or_default();
        entry.last_accessed = seq;
        (entry, seq)
    }

    pub fn stream_connected(&mut self, stream: &StreamKind, now: UnixMs) {
        if let StreamKind::Trades { ticker_info } = *stream {
            self.begin_live_trade_session(ticker_info, now);
        }
    }

    pub fn stream_disconnected(&mut self, stream: &StreamKind) {
        if let StreamKind::Trades { ticker_info } = *stream {
            self.break_live_trade_coverage(ticker_info);
        } else if let Some(subscription) = DepthSubscription::from_stream(stream) {
            self.break_depth_coverage(subscription);
        }
    }

    pub fn set_pinned(&mut self, tickers: impl IntoIterator<Item = TickerInfo>) {
        self.pinned.clear();
        self.pinned
            .extend(tickers.into_iter().map(|info| info.ticker));
    }

    pub fn approx_bytes(&self) -> usize {
        self.entries.values().map(TickerEntry::approx_bytes).sum()
    }

    pub fn enforce_budget(&mut self, keep: Option<TickerInfo>) {
        self.enforce_limit(keep, MAX_STORE_BYTES);
    }

    fn enforce_limit(&mut self, keep: Option<TickerInfo>, limit: usize) {
        let mut total = self.approx_bytes();
        if total <= limit {
            return;
        }

        let mut candidates: Vec<_> = self
            .entries
            .iter()
            .filter(|(ticker, _)| {
                Some(**ticker) != keep.map(|info| info.ticker) && !self.pinned.contains(*ticker)
            })
            .map(|(&ticker, entry)| (entry.last_accessed, ticker))
            .collect();
        candidates.sort_unstable();
        for (_, ticker) in candidates {
            if total <= limit {
                break;
            }
            if let Some(entry) = self.entries.remove(&ticker) {
                total -= entry.approx_bytes();
            }
        }
        for entry in self.entries.values_mut() {
            if total <= limit {
                return;
            }
            entry.depths.evict_inactive(&mut total, limit);
        }

        self.trim_depth_history(&mut total, limit);
        for entry in self.entries.values_mut() {
            if total <= limit {
                break;
            }
            entry.trades.trim_live_history(&mut total, limit);
        }
        let Self { entries, seq, .. } = self;
        for entry in entries.values_mut() {
            if total <= limit {
                break;
            }
            entry.trades.trim_history(&mut total, limit, seq);
        }
    }
}

#[derive(Debug, Default)]
struct TickerEntry {
    klines: StoredKlines,
    oi: StoredOi,
    depths: StoredDepths,
    trades: StoredTrades,
    last_accessed: u64,
}

impl TickerEntry {
    fn approx_bytes(&self) -> usize {
        self.klines.approx_bytes()
            + self.oi.approx_bytes()
            + self.depths.approx_bytes()
            + self.trades.approx_bytes()
    }
}

#[cfg(test)]
mod tests;
