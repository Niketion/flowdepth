use std::collections::VecDeque;
use std::time::Instant;

use data::chart::indicator::KlineIndicator;
use data::chart::kline::{BubbleVolumeSummary, VolumeBubbleConfig, cluster_volume_bubble_trades};
use exchange::unit::{Price, PriceStep};
use exchange::{Kline, OpenInterest as OIData, TickerInfo, Trade, UnixMs};
use rustc_hash::{FxHashMap, FxHashSet};

use crate::chart::{Chart, PlotData, ticks::y::PriceInfoLabel};
use crate::connector::fetcher::{self, FetchRange, ReqError, RequestHandler};

use super::KlineChart;

/// Maximum number of raw trades to retain in memory.
/// Older trades are pruned by exchange timestamp when this cap is exceeded.
/// 50k trades ≈ 1.5-3 MB depending on Trade size.
pub(super) const MAX_RAW_TRADES: usize = 50_000;
const MAX_LIVE_TRADE_BUCKETS: usize = 4_096;

pub(super) fn retain_latest_raw_trades(
    raw_trades: &mut VecDeque<Trade>,
    raw_trade_ids: &mut FxHashSet<u64>,
    previous_len: usize,
) -> usize {
    let len = raw_trades.len();
    let appended_start = previous_len.min(len);
    let appended_out_of_order = appended_start < len
        && (appended_start..len - 1)
            .any(|index| raw_trades[index].time > raw_trades[index + 1].time);
    let boundary_out_of_order = previous_len > 0
        && previous_len < len
        && raw_trades[previous_len - 1].time > raw_trades[previous_len].time;
    if boundary_out_of_order || appended_out_of_order {
        raw_trades.make_contiguous().sort_by_key(|trade| trade.time);
    }

    let excess = raw_trades.len().saturating_sub(MAX_RAW_TRADES);
    if excess > 0 {
        for _ in 0..excess {
            if let Some(trade) = raw_trades.pop_front()
                && let Some(id) = trade.id
            {
                raw_trade_ids.remove(&id);
            }
        }
    }
    excess
}

pub(super) fn deduplicate_incoming_trades(
    existing_ids: &FxHashSet<u64>,
    incoming: &[Trade],
    source: &'static str,
    ticker_info: Option<TickerInfo>,
) -> Vec<Trade> {
    let invalid_prices = incoming
        .iter()
        .filter(|trade| trade.price.units <= 0)
        .collect::<Vec<_>>();
    let invalid_price_count = invalid_prices.len();
    if invalid_price_count > 0 {
        // Keep a small sample in the warning so a venue/parser problem can be traced without
        // dumping the full batch or any account-related data into the log.
        let samples = invalid_prices
            .iter()
            .take(3)
            .map(|trade| {
                format!(
                    "id={} timestamp_ms={} side={} price={} price_units={} qty={}",
                    trade.id.map_or_else(|| "none".into(), |id| id.to_string()),
                    trade.time.as_u64(),
                    if trade.is_sell { "sell" } else { "buy" },
                    trade.price.to_f64(),
                    trade.price.units,
                    trade.qty.to_f64()
                )
            })
            .collect::<Vec<_>>()
            .join("; ");
        let (ticker, exchange, market) = ticker_info.map_or_else(
            || ("unknown".into(), "unknown".into(), "unknown".into()),
            |info| {
                (
                    info.ticker.to_string(),
                    format!("{:?}", info.exchange()),
                    format!("{:?}", info.market_type()),
                )
            },
        );
        log::warn!(
            "TRADE InvalidPriceDiscarded | source={source} exchange={exchange} ticker={ticker} market={market} count={invalid_price_count} batch_len={} batch_first_ms={} batch_last_ms={} samples=[{samples}] reason=non_positive_execution_price action=discarded_before_chart_aggregation",
            incoming.len(),
            incoming.first().map_or(0, |trade| trade.time.as_u64()),
            incoming.last().map_or(0, |trade| trade.time.as_u64())
        );
    }

    let mut batch_ids = FxHashSet::with_capacity_and_hasher(incoming.len(), Default::default());
    incoming
        .iter()
        .copied()
        // A non-positive execution price is never valid market data. Besides corrupting the
        // footprint bucket, it expands FitToVisible down to zero and compresses the real market
        // into a horizontal line.
        .filter(|trade| trade.price.units > 0)
        .filter(|trade| {
            trade
                .id
                .is_none_or(|id| !existing_ids.contains(&id) && batch_ids.insert(id))
        })
        .collect()
}

pub(super) fn collect_bucket_trades(
    raw_trades: &VecDeque<Trade>,
    bucket_start: UnixMs,
    interval: exchange::Timeframe,
) -> Vec<Trade> {
    if bucket_start.floor_to(interval) != bucket_start {
        return Vec::new();
    }
    let bucket_end = bucket_start.saturating_add(interval.to_milliseconds());
    let start = raw_trades.partition_point(|trade| trade.time < bucket_start);
    let end = raw_trades.partition_point(|trade| trade.time < bucket_end);
    raw_trades.range(start..end).copied().collect()
}

pub(super) fn exclude_historical_overlap_with_live(
    incoming: Vec<Trade>,
    live_buckets: &FxHashSet<UnixMs>,
    interval: exchange::Timeframe,
) -> (Vec<Trade>, usize) {
    let before = incoming.len();
    let filtered = incoming
        .into_iter()
        .filter(|trade| !live_buckets.contains(&trade.time.floor_to(interval)))
        .collect::<Vec<_>>();
    let discarded = before.saturating_sub(filtered.len());
    (filtered, discarded)
}

impl KlineChart {
    fn append_raw_trades(&mut self, trades: &[Trade], previous_len: usize) -> usize {
        self.raw_trades.extend(trades.iter().copied());
        self.raw_trade_ids
            .extend(trades.iter().filter_map(|trade| trade.id));

        // Historical backfills can arrive after newer live data. Retain by
        // exchange timestamp rather than insertion order so the newest raw
        // window remains available to overlays.
        retain_latest_raw_trades(&mut self.raw_trades, &mut self.raw_trade_ids, previous_len)
    }

    pub fn sync_live_kline(&mut self, store: &data::TickerStore, received_at: UnixMs) {
        let PlotData::TimeBased(timeseries) = &self.data_source else {
            return;
        };
        let ticker = self.chart.ticker_info;
        let timeframe = timeseries.interval;
        if self.store_candles_key != Some((ticker, timeframe)) {
            self.store_candles_key = Some((ticker, timeframe));
            self.store_candles = None;
        }
        let previous = self.store_candles.clone();
        let change = store.refresh_candles(ticker, timeframe, &mut self.store_candles);
        let latest = self.store_candles.as_ref().map(|candles| candles.latest);
        if change == data::store::CandleChange::Unchanged {
            if let Some(latest) = latest
                && latest.time.as_u64() >= self.chart.latest_x
            {
                self.latest_market_data_time = self
                    .latest_market_data_time
                    .max(received_at.max(latest.time));
            }
            return;
        }
        let Some(latest) = latest else {
            return;
        };
        let reindexed_bars = if change == data::store::CandleChange::Reindexed {
            if let Some(old) = previous.as_ref() {
                self.store_candles
                    .as_ref()
                    .map(|current| current.changed_since(old))
                    .unwrap_or_default()
            } else if let (PlotData::TimeBased(timeseries), Some(current)) =
                (&self.data_source, self.store_candles.as_ref())
            {
                current
                    .bars()
                    .filter(|bar| {
                        timeseries
                            .datapoints
                            .get(&bar.time)
                            .is_none_or(|datapoint| datapoint.kline != **bar)
                    })
                    .copied()
                    .collect()
            } else {
                Vec::new()
            }
        } else {
            Vec::new()
        };
        match change {
            data::store::CandleChange::Corrected(bars) if !bars.is_empty() => {
                for bar in bars {
                    self.update_latest_kline(&bar, received_at);
                }
            }
            data::store::CandleChange::Reindexed if !reindexed_bars.is_empty() => {
                for bar in reindexed_bars {
                    self.update_latest_kline(&bar, received_at);
                }
            }
            _ => self.update_latest_kline(&latest, received_at),
        }
    }

    #[cfg(test)]
    pub(crate) fn raw_trade_count(&self) -> usize {
        self.raw_trades.len()
    }

    pub fn sync_live_trades(
        &mut self,
        store: &data::TickerStore,
        ticker_info: TickerInfo,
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
            self.insert_trades(rows);
        }
    }

    pub fn update_latest_kline(&mut self, kline: &Kline, received_at: UnixMs) {
        match self.data_source {
            PlotData::TimeBased(ref mut timeseries) => {
                let previous_latest_x = self.chart.latest_x;
                let is_new_bucket = !timeseries.datapoints.contains_key(&kline.time);
                timeseries.insert_klines(&[*kline]);
                if is_new_bucket {
                    let bucket_trades =
                        collect_bucket_trades(&self.raw_trades, kline.time, timeseries.interval);
                    timeseries.insert_trades_existing_buckets(&bucket_trades);
                }

                self.indicators
                    .values_mut()
                    .filter_map(Option::as_mut)
                    .for_each(|indi| indi.on_insert_klines(&[*kline], &self.data_source));

                if kline.time.as_u64() >= previous_latest_x {
                    self.latest_market_data_time = self
                        .latest_market_data_time
                        .max(received_at.max(kline.time));
                }

                let chart = self.mut_state();

                let relation = if kline.time.as_u64() > chart.latest_x {
                    chart.latest_x = kline.time.as_u64();
                    "newer"
                } else if kline.time.as_u64() == chart.latest_x {
                    "equal"
                } else {
                    "older"
                };

                if relation != "older" {
                    chart.last_price = Some(PriceInfoLabel::new(kline.close, kline.open));
                }
                log::trace!(
                    "KLINE UpdateLatest | kline_t={} previous_latest_x={} new_latest_x={} relation={relation}",
                    fetcher::format_time_short(kline.time),
                    previous_latest_x,
                    chart.latest_x
                );
                chart.max_price = chart.max_price.max(kline.high);
            }
            PlotData::TickBased(_) => {
                log::trace!(
                    "KLINE UpdateLatest | kline_t={} reason=tick_based_ignored",
                    fetcher::format_time_short(kline.time)
                );
            }
        }
    }

    pub fn insert_trades(&mut self, buffer: &[Trade]) {
        let buffer = deduplicate_incoming_trades(
            &self.raw_trade_ids,
            buffer,
            "live_stream",
            Some(self.chart.ticker_info),
        );
        if let Some(latest_trade_time) = buffer.iter().map(|trade| trade.time).max() {
            self.latest_market_data_time = self.latest_market_data_time.max(latest_trade_time);
        }
        if self.chart.ticker_info.exchange() == exchange::adapter::Exchange::BinanceLinear
            && let PlotData::TimeBased(timeseries) = &self.data_source
        {
            let interval = timeseries.interval;
            let interval_ms = timeseries.interval.to_milliseconds();
            let latest_bucket = buffer
                .iter()
                .map(|trade| trade.time.floor_to(interval))
                .max();
            self.live_trade_buckets
                .extend(buffer.iter().map(|trade| trade.time.floor_to(interval)));
            if self.live_trade_buckets.len() > MAX_LIVE_TRADE_BUCKETS
                && let Some(latest) = latest_bucket
            {
                let cutoff = latest
                    .saturating_sub(interval_ms.saturating_mul(MAX_LIVE_TRADE_BUCKETS as u64));
                self.live_trade_buckets.retain(|bucket| *bucket >= cutoff);
            }
        }
        let raw_before = self.raw_trades.len();
        let excess = self.append_raw_trades(&buffer, raw_before);
        if excess > 0 {
            self.raw_trades_pruned = true;
            log::debug!(
                "DATA Trades Prune | reason=cap exceeded={} removed={excess} retained={}",
                self.raw_trades.len() + excess,
                self.raw_trades.len()
            );
        }

        let content_type = match self.data_source {
            PlotData::TickBased(_) => "TickBased",
            PlotData::TimeBased(_) => "TimeBased",
        };
        log::trace!(
            "TRADE InsertLive | content_type={content_type} buffer_len={} first_trade_t={} last_trade_t={} raw_before={} raw_after={}",
            buffer.len(),
            fetcher::format_optional_time(buffer.first().map(|trade| trade.time)),
            fetcher::format_optional_time(buffer.last().map(|trade| trade.time)),
            raw_before,
            self.raw_trades.len()
        );

        match self.data_source {
            PlotData::TickBased(ref mut tick_aggr) => {
                let old_dp_len = tick_aggr.datapoints.len();
                tick_aggr.insert_trades(&buffer);

                if let Some(last_dp) = tick_aggr.datapoints.last() {
                    self.chart.last_price =
                        Some(PriceInfoLabel::new(last_dp.kline.close, last_dp.kline.open));
                } else {
                    self.chart.last_price = None;
                }

                let max_price = buffer.iter().map(|t| t.price).max();
                self.chart.max_price = self
                    .chart
                    .max_price
                    .max(max_price.unwrap_or(Price::from_f32(0.0)));

                self.indicators
                    .values_mut()
                    .filter_map(Option::as_mut)
                    .for_each(|indi| indi.on_insert_trades(&buffer, old_dp_len, &self.data_source));

                self.invalidate(None);
            }
            PlotData::TimeBased(ref mut timeseries) => {
                timeseries.insert_trades_existing_buckets(&buffer);

                self.indicators
                    .values_mut()
                    .filter_map(Option::as_mut)
                    .for_each(|indi| indi.on_insert_trades(&buffer, 0, &self.data_source));

                self.invalidate(None);
            }
        }
    }

    pub fn insert_raw_trades(&mut self, raw_trades: Vec<Trade>, is_batches_done: bool) {
        let received_size = raw_trades.len();
        let raw_trades = deduplicate_incoming_trades(
            &self.raw_trade_ids,
            &raw_trades,
            "historical_fetch",
            Some(self.chart.ticker_info),
        );
        let (raw_trades, live_overlap_discarded) = match &self.data_source {
            PlotData::TimeBased(timeseries) => exclude_historical_overlap_with_live(
                raw_trades,
                &self.live_trade_buckets,
                timeseries.interval,
            ),
            PlotData::TickBased(_) => (raw_trades, 0),
        };
        let batch_size = raw_trades.len();
        let duplicate_count = received_size
            .saturating_sub(batch_size)
            .saturating_sub(live_overlap_discarded);
        let raw_before = self.raw_trades.len();
        let earliest = raw_trades.first().map(|t| t.time);
        let latest = raw_trades.last().map(|t| t.time);

        log::debug!(
            "DATA Trades | received={received_size} deduplicated={duplicate_count} live_overlap_discarded={live_overlap_discarded} fetched_batch={batch_size} raw_before={raw_before} raw_after={} first={} last={} is_batches_done={is_batches_done}",
            raw_before + batch_size,
            fetcher::format_optional_time(earliest),
            fetcher::format_optional_time(latest)
        );
        if matches!(&self.data_source, PlotData::TickBased(_)) {
            if is_batches_done {
                self.fetching_trades = (false, None);
            }
            return;
        }

        // Skip unnecessary work when the batch is empty (e.g. the final
        // batch was completely filtered out by until_time).  The true
        // "no data at all" case is handled separately via
        // mark_fetch_no_data in the dashboard.
        if raw_trades.is_empty() {
            if is_batches_done {
                self.fetching_trades = (false, None);
            }
            return;
        }

        if let PlotData::TimeBased(ref mut timeseries) = self.data_source {
            timeseries.insert_trades_existing_buckets(&raw_trades);
        }

        let excess = self.append_raw_trades(&raw_trades, raw_before);
        if excess > 0 {
            self.raw_trades_pruned = true;
            log::debug!(
                "DATA Trades Prune | reason=cap exceeded={} removed={excess} retained={}",
                self.raw_trades.len() + excess,
                self.raw_trades.len()
            );
        }

        self.indicators
            .values_mut()
            .filter_map(Option::as_mut)
            .for_each(|indi| indi.on_insert_trades(&raw_trades, 0, &self.data_source));

        if is_batches_done {
            self.fetching_trades = (false, None);
            log::info!(
                "DATA Trades Done | total_raw={} final_batch={batch_size} is_batches_done={is_batches_done}",
                self.raw_trades.len()
            );
            if batch_size == 0 {
                log::debug!(
                    "DATA Trades Done | final_batch=0 fetching_trades=false reason=terminal_signal_without_new_records"
                );
            }
        }

        self.invalidate(None);
    }

    pub fn insert_bubble_summaries(
        &mut self,
        summaries: Vec<BubbleVolumeSummary>,
        from: UnixMs,
        to: UnixMs,
        trades_seen: usize,
        raw_discarded: usize,
        req_id: Option<uuid::Uuid>,
    ) {
        let candles = summaries.len();
        let candidates = summaries
            .iter()
            .map(|summary| summary.candidates.len())
            .sum::<usize>();

        log::info!(
            "BUBBLE Summary Insert | req={} range={} candles={} candidates={} trades_seen={} raw_discarded={} raw_trades_kept={}",
            fetcher::format_req_id(req_id),
            fetcher::format_time_range(from, to),
            candles,
            candidates,
            trades_seen,
            raw_discarded,
            self.raw_trades.len()
        );

        if let PlotData::TimeBased(ref mut timeseries) = self.data_source {
            timeseries.insert_bubble_summaries(summaries);
        }

        self.complete_bubble_summary_fetch(req_id, from, to);
        self.invalidate(None);
    }

    pub(super) fn bubble_summaries_from_raw_trades(
        &self,
        from: UnixMs,
        to: UnixMs,
        timeframe_ms: u64,
        price_step: PriceStep,
        config: &VolumeBubbleConfig,
    ) -> Vec<BubbleVolumeSummary> {
        let mut buckets: FxHashMap<UnixMs, Vec<Trade>> = FxHashMap::default();
        let start = self.raw_trades.partition_point(|trade| trade.time < from);
        let end = self.raw_trades.partition_point(|trade| trade.time <= to);
        for trade in self.raw_trades.range(start..end) {
            let candle_time =
                UnixMs::new(trade.time.as_u64() - (trade.time.as_u64() % timeframe_ms));
            buckets.entry(candle_time).or_default().push(*trade);
        }
        let mut summaries = buckets
            .into_iter()
            .map(|(candle_time, trades)| {
                let mut candidates = cluster_volume_bubble_trades(
                    &trades,
                    candle_time,
                    timeframe_ms,
                    price_step,
                    config,
                );
                candidates.sort_by_key(|candidate| std::cmp::Reverse(candidate.total_qty));
                candidates.truncate(
                    config
                        .max_candidates_per_candle
                        .max(config.max_bubbles_per_bar),
                );
                BubbleVolumeSummary::new(candle_time, candidates)
            })
            .collect::<Vec<_>>();
        summaries.sort_by_key(|summary| summary.candle_time);
        summaries
    }

    pub fn insert_hist_klines(&mut self, req_id: uuid::Uuid, klines_raw: &[Kline]) {
        let count = klines_raw.len();
        let earliest = klines_raw.first().map(|k| k.time);
        let latest = klines_raw.last().map(|k| k.time);

        log::info!(
            "DATA Klines | req={} records={count} first={} last={}",
            fetcher::short_id(req_id),
            fetcher::format_optional_time(earliest),
            fetcher::format_optional_time(latest)
        );

        match self.data_source {
            PlotData::TimeBased(ref mut timeseries) => {
                let new_buckets = klines_raw
                    .iter()
                    .filter(|kline| !timeseries.datapoints.contains_key(&kline.time))
                    .map(|kline| kline.time)
                    .collect::<FxHashSet<_>>();
                timeseries.insert_klines(klines_raw);
                if !new_buckets.is_empty() {
                    let trades_for_new_buckets = self
                        .raw_trades
                        .iter()
                        .filter(|trade| {
                            new_buckets.contains(&trade.time.floor_to(timeseries.interval))
                        })
                        .copied()
                        .collect::<Vec<_>>();
                    timeseries.insert_trades_existing_buckets(&trades_for_new_buckets);
                    log::debug!(
                        "DATA Klines TradeBackfill | new_buckets={} trades={} reason=new_kline_buckets_only",
                        new_buckets.len(),
                        trades_for_new_buckets.len()
                    );
                }
                let max_high = klines_raw.iter().map(|k| k.high).max();
                self.chart.max_price = self
                    .chart
                    .max_price
                    .max(max_high.unwrap_or(Price::from_f32(0.0)));

                self.indicators
                    .values_mut()
                    .filter_map(Option::as_mut)
                    .for_each(|indi| indi.on_insert_klines(klines_raw, &self.data_source));

                if klines_raw.is_empty() {
                    log::warn!(
                        "DATA Klines Complete | req={} records=0 transition=no_data",
                        fetcher::short_id(req_id)
                    );
                    self.request_handler.mark_no_data(req_id);
                } else {
                    log::debug!(
                        "DATA Klines Complete | req={} records={} transition=completed",
                        fetcher::short_id(req_id),
                        klines_raw.len()
                    );
                    self.request_handler.mark_completed(req_id);
                }
                self.invalidate(None);
            }
            PlotData::TickBased(_) => {}
        }
    }

    pub fn insert_open_interest(&mut self, req_id: Option<uuid::Uuid>, oi_data: &[OIData]) {
        if let Some(req_id) = req_id {
            if oi_data.is_empty() {
                self.request_handler.mark_no_data(req_id);
            } else {
                self.request_handler.mark_completed(req_id);
            }
        }

        if let Some(indi) = self.indicators[KlineIndicator::OpenInterest].as_mut() {
            indi.on_open_interest(oi_data);
        }
    }

    pub fn reset_request_handler(&mut self) {
        let old_generation = self.request_handler.generation_id();
        let superseded_ids = self
            .request_handler
            .supersede_all_pending("settings_changed");

        log::info!(
            "CHART Reset | reason=settings_changed old_generation={} new_generation={} superseded_requests={}",
            old_generation,
            self.request_handler.generation_id(),
            superseded_ids.len()
        );

        // The superseded requests are still in the handler with Superseded status.
        // When their workers complete, they will be detected as stale generation.
        // We keep the handler (don't replace it) so we can track stale results.

        self.fetching_trades = (false, None);
        self.covered_trade_ranges.clear();
        self.covered_bubble_summary_ranges.clear();
    }

    /// Drops all derived historical market data so it is rebuilt from a fresh
    /// persistent-cache/network pass on the next chart tick.
    pub fn invalidate_market_data_cache(&mut self) {
        self.request_handler = RequestHandler::default();
        log::warn!("CHART Reset | reason=cache_invalidated request_history=discarded");
        self.raw_trades.clear();
        self.raw_trade_ids.clear();
        self.raw_trades_pruned = false;

        match &mut self.data_source {
            PlotData::TimeBased(timeseries) => {
                for data_point in timeseries.datapoints.values_mut() {
                    data_point.clear_trades();
                    data_point.bubble_summary = BubbleVolumeSummary::default();
                    data_point.trade_coverage = data::chart::kline::TradeCoverage::Unknown;
                }
                timeseries.update_poc_status();
            }
            PlotData::TickBased(_) => {}
        }

        for indicator in self.indicators.values_mut().filter_map(Option::as_mut) {
            indicator.rebuild_from_source(&self.data_source);
            indicator.clear_all_caches();
        }
        self.chart.cache.clear_all();
        self.drawings.clear_cache();
        self.last_tick = Instant::now() - std::time::Duration::from_secs(1);
    }

    /// Check if a fetch result should be applied or discarded as stale.
    pub fn is_fetch_stale(&self, req_id: uuid::Uuid) -> bool {
        self.request_handler.is_stale_generation(req_id)
    }

    /// Get the generation ID of a request for logging.
    pub fn request_generation(&self, req_id: uuid::Uuid) -> Option<u64> {
        self.request_handler.request_generation(req_id)
    }

    /// Get the current generation ID.
    pub fn current_generation(&self) -> u64 {
        self.request_handler.generation_id()
    }

    pub fn register_backfill_request(&mut self, req_id: uuid::Uuid, fetch: FetchRange) -> bool {
        match self
            .request_handler
            .add_request_with_id(req_id, fetch, Some(&self.chart.ticker_info))
        {
            Ok(Some(_)) => true,
            Ok(None) => false,
            Err(ReqError::Failed(reason)) => {
                log::error!("Failed to request {:?}: {}", fetch, reason);
                false
            }
        }
    }

    pub fn mark_trade_request_completed(&mut self, req_id: uuid::Uuid) {
        self.request_handler.mark_completed(req_id);
    }

    pub fn mark_request_failed(&mut self, req_id: uuid::Uuid, error: String) {
        let failed_trade_request = self.request_handler.is_trade_request(req_id);
        self.request_handler.mark_failed(req_id, error);
        if failed_trade_request {
            self.fetching_trades = (false, None);
        }
    }

    pub fn mark_trade_range_covered(&mut self, from: UnixMs, to: UnixMs) {
        if to <= from {
            log::warn!(
                "DATA Trades CoveredSkip | incoming_range={} reason=invalid_range",
                fetcher::format_time_range(from, to)
            );
            return;
        }

        let before = self.covered_trade_ranges.clone();
        self.covered_trade_ranges.push((from, to));
        self.covered_trade_ranges.sort_by_key(|(from, _)| *from);

        let mut merged: Vec<(UnixMs, UnixMs)> = Vec::new();
        for (range_from, range_to) in self.covered_trade_ranges.drain(..) {
            if let Some((_, last_to)) = merged.last_mut()
                && range_from <= *last_to
            {
                *last_to = (*last_to).max(range_to);
                continue;
            }

            merged.push((range_from, range_to));
        }

        self.covered_trade_ranges = merged;
        log::debug!(
            "DATA Trades Covered | incoming_range={} before={} after={}",
            fetcher::format_time_range(from, to),
            format_trade_ranges(&before),
            format_trade_ranges(&self.covered_trade_ranges)
        );
    }

    pub fn mark_bubble_summary_range_covered(&mut self, from: UnixMs, to: UnixMs) {
        if to <= from {
            log::warn!(
                "BUBBLE Summary Skip | reason=invalid_range range={}",
                fetcher::format_time_range(from, to)
            );
            return;
        }

        let before = self.covered_bubble_summary_ranges.clone();
        self.covered_bubble_summary_ranges.push((from, to));
        self.covered_bubble_summary_ranges
            .sort_by_key(|(from, _)| *from);

        let mut merged: Vec<(UnixMs, UnixMs)> = Vec::new();
        for (range_from, range_to) in self.covered_bubble_summary_ranges.drain(..) {
            if let Some((_, last_to)) = merged.last_mut()
                && range_from <= *last_to
            {
                *last_to = (*last_to).max(range_to);
                continue;
            }

            merged.push((range_from, range_to));
        }

        self.covered_bubble_summary_ranges = merged;
        log::debug!(
            "BUBBLE Summary Covered | incoming_range={} before={} after={}",
            fetcher::format_time_range(from, to),
            format_trade_ranges(&before),
            format_trade_ranges(&self.covered_bubble_summary_ranges)
        );
    }

    pub fn is_trade_range_covered(&self, from: UnixMs, to: UnixMs) -> bool {
        self.covered_trade_ranges
            .iter()
            .any(|(covered_from, covered_to)| from >= *covered_from && to <= *covered_to)
    }

    pub(super) fn is_raw_trade_range_available(&self, from: UnixMs, to: UnixMs) -> bool {
        self.is_trade_range_covered(from, to)
            && (!self.raw_trades_pruned
                || self
                    .raw_trades
                    .front()
                    .is_some_and(|earliest| earliest.time <= from))
    }

    pub fn subtract_covered_trade_ranges(
        &self,
        from: UnixMs,
        to: UnixMs,
    ) -> Option<(UnixMs, UnixMs)> {
        if to <= from {
            log::debug!(
                "DATA Trades SubtractCovered | input_range={} covered={} returned=- reason=invalid_range",
                fetcher::format_time_range(from, to),
                format_trade_ranges(&self.covered_trade_ranges)
            );
            return None;
        }

        if self.is_trade_range_covered(from, to) {
            log::debug!(
                "DATA Trades SubtractCovered | input_range={} covered={} returned=- reason=fully_covered",
                fetcher::format_time_range(from, to),
                format_trade_ranges(&self.covered_trade_ranges)
            );
            return None;
        }

        let mut cursor = from;
        for (covered_from, covered_to) in &self.covered_trade_ranges {
            if *covered_to <= cursor {
                continue;
            }

            if *covered_from > cursor {
                let result = (cursor, (*covered_from).min(to));
                log::debug!(
                    "DATA Trades SubtractCovered | input_range={} covered={} returned={} reason=gap_before_covered",
                    fetcher::format_time_range(from, to),
                    format_trade_ranges(&self.covered_trade_ranges),
                    fetcher::format_time_range(result.0, result.1)
                );
                return Some(result);
            }

            cursor = cursor.max(*covered_to);
            if cursor >= to {
                log::debug!(
                    "DATA Trades SubtractCovered | input_range={} covered={} returned=- reason=fully_covered_after_merge",
                    fetcher::format_time_range(from, to),
                    format_trade_ranges(&self.covered_trade_ranges)
                );
                return None;
            }
        }

        let result = (cursor, to);
        log::debug!(
            "DATA Trades SubtractCovered | input_range={} covered={} returned={} reason=tail_gap",
            fetcher::format_time_range(from, to),
            format_trade_ranges(&self.covered_trade_ranges),
            fetcher::format_time_range(result.0, result.1)
        );
        Some(result)
    }

    pub fn subtract_covered_bubble_summary_ranges(
        &self,
        from: UnixMs,
        to: UnixMs,
    ) -> Option<(UnixMs, UnixMs)> {
        subtract_covered_ranges(
            &self.covered_bubble_summary_ranges,
            from,
            to,
            "BUBBLE Summary",
        )
    }

    pub(super) fn latest_uncovered_trade_range(
        &self,
        from: UnixMs,
        to: UnixMs,
    ) -> Option<(UnixMs, UnixMs)> {
        select_trade_fetch_gap(&self.covered_trade_ranges, from, to)
    }

    pub(super) fn latest_uncovered_bubble_summary_range(
        &self,
        from: UnixMs,
        to: UnixMs,
    ) -> Option<(UnixMs, UnixMs)> {
        subtract_covered_ranges_latest(
            &self.covered_bubble_summary_ranges,
            from,
            to,
            "BUBBLE Summary Latest",
        )
    }

    pub fn missing_trade_range(&self, from: UnixMs, to: UnixMs) -> Option<(UnixMs, UnixMs)> {
        self.subtract_covered_trade_ranges(from, to)
    }

    pub fn complete_trade_fetch(
        &mut self,
        req_id: Option<uuid::Uuid>,
        fetch: Option<FetchRange>,
        outcome: fetcher::TradeFetchOutcome,
    ) {
        log::debug!(
            "TRADE CompleteFetch | req={} fetch={} fetching_before={} tail={}",
            fetcher::format_req_id(req_id),
            fetcher::format_fetch_range_compact(fetch),
            self.fetching_trades.0,
            outcome
                .unfilled_tail
                .map(|(f, t)| fetcher::format_time_range(f, t))
                .unwrap_or_else(|| "-".to_string())
        );
        if let Some(id) = req_id {
            self.mark_trade_request_completed(id);
        }

        if let Some(FetchRange::Trades(from, to)) = fetch {
            if let Some((tail_from, tail_to)) = outcome.empty_tail {
                log::info!(
                    "FETCH EmptyCovered | req={} range={}→{} reason=no_progress_near_target",
                    fetcher::format_req_id(req_id),
                    fetcher::format_time_short(tail_from),
                    fetcher::format_time_short(tail_to)
                );
                self.request_handler.mark_empty_trade_range(
                    &self.chart.ticker_info,
                    tail_from,
                    tail_to,
                );
            }
            self.mark_verified_trade_fetch_prefix(from, to, outcome.unfilled_tail);
        }

        self.fetching_trades = (false, None);
        log::debug!(
            "TRADE CompleteFetch | req={} fetching_after=false",
            fetcher::format_req_id(req_id)
        );
    }

    /// Mark a backfill as completed without touching per-pane fetching_trades
    /// state or RequestHandler. Backfill is tracked globally via pending_backfills.
    pub fn complete_backfill(
        &mut self,
        fetch: Option<FetchRange>,
        outcome: fetcher::TradeFetchOutcome,
    ) {
        log::info!(
            "BACKFILL Complete | fetch={} tail={}",
            fetcher::format_fetch_range_compact(fetch),
            outcome
                .unfilled_tail
                .map(|(f, t)| fetcher::format_time_range(f, t))
                .unwrap_or_else(|| "-".to_string())
        );

        if let Some(FetchRange::Trades(from, to)) = fetch {
            if let Some((tail_from, tail_to)) = outcome.empty_tail {
                self.request_handler.mark_empty_trade_range(
                    &self.chart.ticker_info,
                    tail_from,
                    tail_to,
                );
            }
            self.mark_verified_trade_fetch_prefix(from, to, outcome.unfilled_tail);
        }
    }

    /// Marks only the portion a trade worker actually traversed. An empty or
    /// no-progress tail is a retryable gap, not completed order-flow history.
    fn mark_verified_trade_fetch_prefix(
        &mut self,
        from: UnixMs,
        to: UnixMs,
        unfilled_tail: Option<(UnixMs, UnixMs)>,
    ) {
        let verified_to = unfilled_tail
            .map(|(tail_from, _)| tail_from.saturating_sub(1).min(to))
            .unwrap_or(to);

        if verified_to > from {
            self.mark_trade_range_covered(from, verified_to);
            self.mark_trade_buckets_complete(from, verified_to);
        } else {
            log::warn!(
                "DATA Trades CoverageSkipped | requested={} unfilled_tail={} reason=no_verified_prefix",
                fetcher::format_time_range(from, to),
                unfilled_tail
                    .map(|(tail_from, tail_to)| fetcher::format_time_range(tail_from, tail_to))
                    .unwrap_or_else(|| "-".to_string())
            );
        }
    }

    pub fn complete_bubble_summary_fetch(
        &mut self,
        req_id: Option<uuid::Uuid>,
        from: UnixMs,
        to: UnixMs,
    ) {
        log::info!(
            "BUBBLE Summary CompleteFetch | req={} range={}",
            fetcher::format_req_id(req_id),
            fetcher::format_time_range(from, to)
        );
        if let Some(id) = req_id {
            self.mark_trade_request_completed(id);
        }
        self.mark_bubble_summary_range_covered(from, to);
        // A BubbleSummary contains derived price/volume candidates, not the
        // raw executions needed by the footprint. It must not promote raw
        // trade coverage to Complete.
    }

    fn mark_trade_buckets_complete(&mut self, from: UnixMs, to: UnixMs) {
        match &mut self.data_source {
            PlotData::TimeBased(ts) => {
                ts.mark_range_trades_complete(from, to);
            }
            PlotData::TickBased(_) => {}
        }
        if let Some(cvd) = self.indicators[KlineIndicator::CumulativeDelta].as_mut() {
            cvd.rebuild_from_source(&self.data_source);
        }
    }

    /// Mark all fully traversed klines in the visible range as complete.
    /// Called when a trade fetch completes with empty results to prevent
    /// re-requesting the same range.
    pub fn mark_visible_range_trades_complete(&mut self) {
        let (visible_earliest, visible_latest) = match self.visible_timerange() {
            Some(range) => range,
            None => return,
        };
        let earliest_ms = exchange::UnixMs::new(visible_earliest);
        let latest_ms = exchange::UnixMs::new(visible_latest);

        match &mut self.data_source {
            PlotData::TimeBased(ts) => {
                ts.mark_range_trades_complete(earliest_ms, latest_ms);
            }
            PlotData::TickBased(_) => {}
        }
    }

    pub fn reset_trade_fetch_state(&mut self) {
        self.fetching_trades = (false, None);
    }

    /// Mark a fetch request as failed to unblock re-fetches of the same range.
    pub fn mark_fetch_failed(&mut self, req_id: uuid::Uuid) {
        self.request_handler
            .mark_failed(req_id, "Fetch failed".to_string());
    }

    /// Mark a fetch request as having no data. The source confirmed the
    /// range is empty and it should never be retried.
    pub fn mark_fetch_no_data(&mut self, req_id: uuid::Uuid) {
        self.request_handler.mark_no_data(req_id);
    }
}

fn format_trade_ranges(ranges: &[(UnixMs, UnixMs)]) -> String {
    if ranges.is_empty() {
        return "-".to_string();
    }

    ranges
        .iter()
        .map(|(from, to)| fetcher::format_time_range(*from, *to))
        .collect::<Vec<_>>()
        .join(",")
}

fn subtract_covered_ranges(
    covered_ranges: &[(UnixMs, UnixMs)],
    from: UnixMs,
    to: UnixMs,
    log_prefix: &str,
) -> Option<(UnixMs, UnixMs)> {
    if to <= from {
        log::debug!(
            "{log_prefix} SubtractCovered | input_range={} covered={} returned=- reason=invalid_range",
            fetcher::format_time_range(from, to),
            format_trade_ranges(covered_ranges)
        );
        return None;
    }

    if covered_ranges
        .iter()
        .any(|(covered_from, covered_to)| from >= *covered_from && to <= *covered_to)
    {
        log::debug!(
            "{log_prefix} SubtractCovered | input_range={} covered={} returned=- reason=fully_covered",
            fetcher::format_time_range(from, to),
            format_trade_ranges(covered_ranges)
        );
        return None;
    }

    let mut cursor = from;
    for (covered_from, covered_to) in covered_ranges {
        if *covered_to <= cursor {
            continue;
        }

        if *covered_from > cursor {
            let result = (cursor, (*covered_from).min(to));
            log::debug!(
                "{log_prefix} SubtractCovered | input_range={} covered={} returned={} reason=gap_before_covered",
                fetcher::format_time_range(from, to),
                format_trade_ranges(covered_ranges),
                fetcher::format_time_range(result.0, result.1)
            );
            return Some(result);
        }

        cursor = cursor.max(*covered_to);
        if cursor >= to {
            log::debug!(
                "{log_prefix} SubtractCovered | input_range={} covered={} returned=- reason=fully_covered_after_merge",
                fetcher::format_time_range(from, to),
                format_trade_ranges(covered_ranges)
            );
            return None;
        }
    }

    let result = (cursor, to);
    log::debug!(
        "{log_prefix} SubtractCovered | input_range={} covered={} returned={} reason=tail_gap",
        fetcher::format_time_range(from, to),
        format_trade_ranges(covered_ranges),
        fetcher::format_time_range(result.0, result.1)
    );
    Some(result)
}

/// Returns the newest uncovered sub-range inside `[from, to)`. Covered ranges
/// are expected to be sorted and merged, as maintained by `KlineChart`.
pub(super) fn subtract_covered_ranges_latest(
    covered_ranges: &[(UnixMs, UnixMs)],
    from: UnixMs,
    to: UnixMs,
    log_prefix: &str,
) -> Option<(UnixMs, UnixMs)> {
    if to <= from {
        log::debug!(
            "{log_prefix} SubtractCovered | input_range={} covered={} returned=- reason=invalid_range",
            fetcher::format_time_range(from, to),
            format_trade_ranges(covered_ranges)
        );
        return None;
    }

    let mut cursor = to;
    for (covered_from, covered_to) in covered_ranges.iter().rev() {
        if *covered_from >= cursor {
            continue;
        }

        if *covered_to < cursor {
            let result = ((*covered_to).max(from), cursor);
            if result.0 < result.1 {
                log::debug!(
                    "{log_prefix} SubtractCovered | input_range={} covered={} returned={} reason=latest_gap",
                    fetcher::format_time_range(from, to),
                    format_trade_ranges(covered_ranges),
                    fetcher::format_time_range(result.0, result.1)
                );
                return Some(result);
            }
        }

        cursor = cursor.min(*covered_from);
        if cursor <= from {
            log::debug!(
                "{log_prefix} SubtractCovered | input_range={} covered={} returned=- reason=fully_covered",
                fetcher::format_time_range(from, to),
                format_trade_ranges(covered_ranges)
            );
            return None;
        }
    }

    let result = (from, cursor);
    (result.0 < result.1).then_some(result)
}

/// Keep the moving live edge from starving a long historical backfill. A
/// recent tail of at most one minute can wait for the live stream while the
/// next worker advances the older gap. Once that tail grows, it is refreshed
/// before historical traversal resumes.
pub(super) fn select_trade_fetch_gap(
    covered_ranges: &[(UnixMs, UnixMs)],
    from: UnixMs,
    to: UnixMs,
) -> Option<(UnixMs, UnixMs)> {
    const LIVE_TAIL_DEFER_MS: u64 = 60_000;

    let latest = subtract_covered_ranges_latest(covered_ranges, from, to, "DATA Trades Latest")?;
    let latest_is_short_live_tail =
        latest.1 == to && latest.1.saturating_diff(latest.0) <= LIVE_TAIL_DEFER_MS;

    if latest_is_short_live_tail
        && let Some(oldest) =
            subtract_covered_ranges(covered_ranges, from, to, "DATA Trades Historical")
        && oldest != latest
    {
        return Some(oldest);
    }

    Some(latest)
}
