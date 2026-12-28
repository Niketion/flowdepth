use std::sync::Arc;

use data::aggr::time::DataPoint;
use data::chart::Basis;
use data::chart::heatmap::CLEANUP_THRESHOLD;
use data::orderflow::iceberg::IcebergEvent;
use exchange::depth::Depth;
use exchange::{TickerInfo, Trade, UnixMs};

use crate::chart::ticks::y::PriceInfoLabel;

use super::HeatmapChart;

/// Upper bound for paused depth snapshots kept while the live edge is offscreen.
pub(super) const MAX_PAUSE_BUFFER_SNAPSHOTS: usize = 2_048;

/// Maximum paused snapshots replayed in one UI call (from `insert_depth` or
/// `invalidate`) so replay stays within a bounded frame budget.
pub(super) const MAX_PAUSE_REPLAY_PER_STEP: usize = 256;

impl HeatmapChart {
    pub fn sync_live_trades(
        &mut self,
        store: &data::TickerStore,
        ticker_info: TickerInfo,
        update_t: UnixMs,
        floor: data::store::LiveTradeCursor,
    ) {
        if self.live_trade_cursor == data::store::LiveTradeCursor::default() {
            self.live_trade_cursor = floor;
        }
        let batches: Vec<&[Trade]> = store
            .live_trades(ticker_info, &mut self.live_trade_cursor)
            .map(|(_, rows)| rows)
            .collect();
        for rows in batches {
            self.insert_trades(rows, update_t);
        }
    }

    pub fn insert_trades(&mut self, buffer: &[Trade], update_t: UnixMs) {
        let rounded_update_t = self.round_to_basis_time(update_t);

        let entry = self.trades.datapoints.entry(rounded_update_t).or_default();

        let tick_size = self.chart.tick_size;
        for trade in buffer {
            entry.add_trade(trade, tick_size);
        }
    }

    /// Mark historical depth as discontinuous across a depth stream disconnect.
    ///
    /// The next accepted depth snapshot starts fresh order runs instead of
    /// bridging pre-disconnect and post-reconnect history.
    pub fn mark_depth_discontinuity(&mut self) {
        self.heatmap.mark_discontinuity();
    }

    pub fn insert_depth(&mut self, depth: Arc<Depth>, update_t: UnixMs) {
        let rounded_depth_update = self.round_to_basis_time(update_t);
        if self
            .heatmap
            .last_snapshot_time()
            .is_some_and(|last| rounded_depth_update < last)
        {
            return;
        }

        let mid_price = depth.mid_price().unwrap_or(self.chart.base_price_y);
        self.chart.last_price = Some(PriceInfoLabel::Neutral(mid_price));

        if self.is_paused() {
            self.push_pause_snapshot_ordered(rounded_depth_update, depth);
            return;
        }

        if self.pause_buffer.is_empty() {
            self.pause_overflowed = false;
            self.pause_dropped_snapshots = 0;
            self.process_depth_at(rounded_depth_update, &depth);
            self.cleanup_old_data();
            return;
        }

        // Drain buffered snapshots in bounded batches. Live depth enters the
        // same ordered buffer so replay stays chronological. When the buffer is
        // full, make room first so appending live depth never evicts older data.
        let mut processed = 0usize;
        if self.pause_buffer.len() >= MAX_PAUSE_BUFFER_SNAPSHOTS {
            processed = self.replay_pause_buffer_batch(MAX_PAUSE_REPLAY_PER_STEP);
        }
        self.push_pause_snapshot_ordered(rounded_depth_update, depth);

        let remaining_budget = MAX_PAUSE_REPLAY_PER_STEP.saturating_sub(processed);
        if remaining_budget > 0 {
            self.replay_pause_buffer_batch(remaining_budget);
        }
    }

    pub(super) fn is_paused(&self) -> bool {
        let chart = &self.chart;
        chart.translation.x * chart.scaling > chart.bounds.width / 2.0
    }

    fn push_pause_snapshot_ordered(&mut self, time: UnixMs, depth: Arc<Depth>) {
        // Stale frames would be ignored by HistoricalDepth. Drop them before
        // buffering so they never take slots, trigger overflow, or delay replay.
        if self
            .heatmap
            .last_snapshot_time()
            .is_some_and(|last| time < last)
        {
            return;
        }
        match self.pause_buffer.binary_search_by_key(&time, |(t, _)| *t) {
            Ok(index) => {
                self.pause_buffer[index] = (time, depth);
            }
            Err(index) => {
                if self.pause_buffer.len() >= MAX_PAUSE_BUFFER_SNAPSHOTS {
                    if index == 0 {
                        // Older than every retained snapshot: drop it as overflow
                        // rather than evicting newer data.
                        self.record_pause_overflow();
                        return;
                    }
                    // Evict the earliest retained snapshot without ever exceeding
                    // the buffer cap.
                    self.pause_buffer.pop_front();
                    self.record_pause_overflow();
                    self.pause_buffer.insert(index - 1, (time, depth));
                } else {
                    self.pause_buffer.insert(index, (time, depth));
                }
            }
        }
    }

    fn record_pause_overflow(&mut self) {
        self.pause_dropped_snapshots = self.pause_dropped_snapshots.saturating_add(1);
        if !self.pause_overflowed {
            self.pause_overflowed = true;
            log::warn!(
                "HEATMAP PauseBufferOverflow | capacity={} dropped={} action=preserve_history_mark_discontinuity",
                MAX_PAUSE_BUFFER_SNAPSHOTS,
                self.pause_dropped_snapshots
            );
        }
    }

    pub(super) fn replay_pause_buffer_batch(&mut self, max_snapshots: usize) -> usize {
        if max_snapshots == 0 || self.is_paused() || self.pause_buffer.is_empty() {
            return 0;
        }

        if self.pause_overflowed {
            self.heatmap.mark_discontinuity();
        }
        self.pause_overflowed = false;
        self.pause_dropped_snapshots = 0;

        let count = self.pause_buffer.len().min(max_snapshots);
        for _ in 0..count {
            let Some((time, depth)) = self.pause_buffer.pop_front() else {
                break;
            };
            self.process_depth_at(time, &depth);
        }

        self.cleanup_old_data();
        count
    }

    fn process_depth_at(&mut self, rounded_update: UnixMs, depth: &Depth) {
        let accepted = self
            .heatmap
            .last_snapshot_time()
            .is_none_or(|last| rounded_update >= last);
        self.heatmap.insert_latest_depth(depth, rounded_update);

        let chart = &mut self.chart;
        if accepted {
            let mid_price = depth.mid_price().unwrap_or(chart.base_price_y);
            chart.base_price_y = mid_price.round_to_step(chart.tick_size);
            chart.max_price = chart.max_price.max(chart.base_price_y);
        }
        chart.latest_x = chart.latest_x.max(rounded_update.as_u64());
    }

    fn cleanup_old_data(&mut self) {
        if self.trades.datapoints.len() > CLEANUP_THRESHOLD {
            let keys_to_remove = self
                .trades
                .datapoints
                .keys()
                .take(CLEANUP_THRESHOLD / 10)
                .copied()
                .collect::<Vec<UnixMs>>();

            for key in keys_to_remove {
                self.trades.datapoints.remove(&key);
            }

            if let Some(oldest_time) = self.trades.datapoints.keys().next().copied() {
                self.heatmap.cleanup_old_price_levels(oldest_time);
            }
        }
    }

    fn round_to_basis_time(&self, update_t: UnixMs) -> UnixMs {
        match self.chart.basis {
            Basis::Time(interval) => update_t.floor_to(interval),
            Basis::Tick(_) => update_t,
        }
    }

    pub fn insert_iceberg_event(&mut self, event: IcebergEvent) {
        if !self.visual_config.iceberg_detector.enabled
            || event.ticker_info != self.chart.ticker_info
        {
            return;
        }
        if let Some(existing) = self
            .iceberg_events
            .iter_mut()
            .find(|existing| existing.id == event.id)
        {
            *existing = event;
        } else {
            self.iceberg_events.push_back(event);
        }
        let cutoff = self
            .iceberg_events
            .back()
            .map(|event| {
                event.last_updated_at.saturating_sub(
                    u64::from(self.visual_config.iceberg_detector.retention_seconds) * 1_000,
                )
            })
            .unwrap_or_default();
        while self
            .iceberg_events
            .front()
            .is_some_and(|event| event.last_updated_at < cutoff)
        {
            self.iceberg_events.pop_front();
        }
        self.invalidate(None);
    }
}
