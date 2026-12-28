use data::chart::KlineChartKind;
use data::chart::indicator::KlineIndicator;
use exchange::UnixMs;

use crate::chart::{Action, Chart, PlotData, indicator, request_fetch};
use crate::connector::fetcher::{self, FetchRange};

use super::KlineChart;
use super::overlay::{
    align_session_start, bubbles::volume_bubble_effective_range, vwap::vwap_required_from,
};

struct HistoryFetchWindow {
    visible_earliest: UnixMs,
    visible_latest: UnixMs,
    prefetch_earliest: UnixMs,
    kline_earliest: UnixMs,
    kline_latest: UnixMs,
}

/// REST backfills stop at the last fully closed candle. Trades for the open
/// candle arrive through the live stream; chasing `now()` here would otherwise
/// create one historical request per chart tick and starve older gaps.
pub(super) fn historical_trade_target_to(
    kline_latest: UnixMs,
    timeframe_ms: u64,
    now: UnixMs,
) -> UnixMs {
    let latest_candle_end = kline_latest.saturating_add(timeframe_ms);
    if now < latest_candle_end {
        kline_latest
    } else {
        latest_candle_end
    }
}

impl KlineChart {
    pub(super) fn fetch_missing_data(&mut self, trade_fetch_enabled: bool) -> Option<Action> {
        self.request_handler.cleanup_stale();
        if self.fetching_trades.0 && !self.request_handler.has_pending_trade_requests() {
            log::warn!("CHART Footprint | action=clear_fetching reason=no_pending_trade_request");
            self.fetching_trades = (false, None);
        }

        log::debug!(
            "CHART FetchMissingStart | kind={:?} basis={:?} datapoints={} raw_trades={} covered_trade_ranges={} fetching_trades={} bubbles_enabled={} bubbles_session={:?} trade_fetch_enabled={}",
            self.kind,
            self.chart.basis,
            match &self.data_source {
                PlotData::TimeBased(timeseries) => timeseries.datapoints.len(),
                PlotData::TickBased(tick_aggr) => tick_aggr.datapoints.len(),
            },
            self.raw_trades.len(),
            self.covered_trade_ranges.len(),
            self.fetching_trades.0,
            self.indicator_enabled(KlineIndicator::VolumeBubbles),
            self.visual_config.volume_bubbles.session,
            trade_fetch_enabled
        );

        let PlotData::TimeBased(timeseries) = &self.data_source else {
            // TODO: implement trade fetch
            log::trace!(
                "CHART TickBased | action=skip reason=trade_fetch_todo kind={:?}",
                self.kind
            );
            return None;
        };
        let timeframe = timeseries.interval;
        let timeframe_ms = timeframe.to_milliseconds();
        let (kline_earliest, kline_latest) = timeseries.timerange();
        if timeseries.datapoints.is_empty()
            && let Some(action) = self.fetch_initial_klines(timeframe_ms)
        {
            return Some(action);
        }

        let Some((visible_earliest, visible_latest)) = self.visible_timerange() else {
            log::debug!(
                "CHART FetchMissingSkip | kind={:?} reason=visible_timerange_none bounds={:?}",
                self.kind,
                self.chart.bounds
            );
            return None;
        };
        let visible_span = visible_latest.saturating_sub(visible_earliest);
        let window = HistoryFetchWindow {
            visible_earliest: UnixMs::new(visible_earliest),
            visible_latest: UnixMs::new(visible_latest),
            prefetch_earliest: UnixMs::new(visible_earliest.saturating_sub(visible_span)),
            kline_earliest,
            kline_latest,
        };
        log::debug!(
            "CHART FetchMissingRange | visible_range={} kline_range={} visible_span_ms={} prefetch_earliest={}",
            fetcher::format_time_range(window.visible_earliest, window.visible_latest),
            fetcher::format_time_range(window.kline_earliest, window.kline_latest),
            visible_span,
            fetcher::format_time_short(window.prefetch_earliest)
        );

        // Candle buckets must exist before historical trades and summaries can attach.
        if let Some(action) = self
            .fetch_visible_klines(&window)
            .or_else(|| self.fetch_fixed_profile_klines(&window, timeframe_ms))
        {
            return Some(action);
        }

        let now = UnixMs::now();
        let historical_trade_to = historical_trade_target_to(kline_latest, timeframe_ms, now);
        let vwap_from = self.indicator_enabled(KlineIndicator::Vwap).then(|| {
            let target_to = kline_latest.saturating_add(timeframe_ms).min(now);
            let anchor_ms = self.visual_config.vwap.anchor.milliseconds();
            vwap_required_from(target_to, window.visible_earliest, anchor_ms)
        });
        let bubble_range = self.volume_bubble_history_range(kline_latest, timeframe_ms);
        if let Some(action) =
            self.fetch_overlay_klines(kline_earliest, timeframe_ms, vwap_from, bubble_range)
        {
            return Some(action);
        }

        if let Some(action) = self
            .fetch_footprint_trades(&window, historical_trade_to, trade_fetch_enabled)
            .or_else(|| {
                self.fetch_candle_overlay_trades(
                    &window,
                    historical_trade_to,
                    vwap_from,
                    trade_fetch_enabled,
                )
            })
            .or_else(|| {
                self.fetch_fixed_profile_trades(&window, historical_trade_to, trade_fetch_enabled)
            })
        {
            return Some(action);
        }

        // A summary built from retained trades also consumes this update.
        if let std::ops::ControlFlow::Break(action) = self.update_volume_bubble_history(
            bubble_range,
            historical_trade_to,
            timeframe_ms,
            trade_fetch_enabled,
        ) {
            return action;
        }

        self.fetch_indicator_history(&window, timeframe)
            .or_else(|| self.fetch_missing_klines(&window, timeframe_ms))
    }

    fn queue_history_fetch(&mut self, range: FetchRange) -> Option<Action> {
        request_fetch(
            &mut self.request_handler,
            range,
            Some(&self.chart.ticker_info),
        )
    }

    fn queue_trade_history_fetch(&mut self, range: FetchRange) -> Option<Action> {
        let action = self.queue_history_fetch(range)?;
        self.fetching_trades = (true, None);
        Some(action)
    }

    fn fetch_initial_klines(&mut self, timeframe_ms: u64) -> Option<Action> {
        let latest = chrono::Utc::now().timestamp_millis() as u64;
        let earliest = latest.saturating_sub(450 * timeframe_ms);
        let range = FetchRange::Kline(UnixMs::new(earliest), UnixMs::new(latest));

        log::info!(
            "KLINE InitialFetch | reason=empty_data range={}",
            fetcher::format_time_range(UnixMs::new(earliest), UnixMs::new(latest))
        );
        let action = self.queue_history_fetch(range);
        if action.is_some() {
            log::info!(
                "KLINE InitialFetchQueued | range={}",
                fetcher::format_time_range(UnixMs::new(earliest), UnixMs::new(latest))
            );
        } else {
            log::debug!(
                "KLINE InitialFetchSuppressed | range={} reason=request_handler",
                fetcher::format_time_range(UnixMs::new(earliest), UnixMs::new(latest))
            );
        }
        action
    }

    fn fetch_visible_klines(&mut self, window: &HistoryFetchWindow) -> Option<Action> {
        if window.visible_earliest >= window.kline_earliest {
            log::trace!(
                "KLINE PrioritySkip | reason=visible_not_before_earliest visible_earliest={} kline_earliest={}",
                fetcher::format_time_short(window.visible_earliest),
                fetcher::format_time_short(window.kline_earliest)
            );
            return None;
        }

        let range = FetchRange::Kline(window.prefetch_earliest, window.kline_earliest);
        log::info!(
            "KLINE PriorityFetch | reason=visible_before_earliest visible_earliest={} kline_earliest={} fetch={}",
            fetcher::format_time_short(window.visible_earliest),
            fetcher::format_time_short(window.kline_earliest),
            fetcher::format_fetch_range(&range)
        );
        let action = self.queue_history_fetch(range);
        if action.is_none() {
            log::debug!(
                "KLINE PriorityFetchSuppressed | reason=request_handler fetch={}",
                fetcher::format_fetch_range(&range)
            );
        }
        action
    }

    fn fetch_fixed_profile_klines(
        &mut self,
        window: &HistoryFetchWindow,
        timeframe_ms: u64,
    ) -> Option<Action> {
        if !matches!(self.kind, KlineChartKind::Candles) {
            return None;
        }

        // Restored drawings can refer to candles outside the loaded viewport.
        let mut ranges = self.fixed_volume_profiles();
        ranges.sort_by_key(|(from, _, _)| *from);
        for (from, to, _) in ranges {
            if from < window.kline_earliest {
                return self.queue_history_fetch(FetchRange::Kline(from, window.kline_earliest));
            }
            let capped_to = to.min(UnixMs::now());
            if capped_to > window.kline_latest.saturating_add(timeframe_ms) {
                return self.queue_history_fetch(FetchRange::Kline(window.kline_latest, capped_to));
            }
        }
        None
    }

    fn volume_bubble_history_range(
        &self,
        kline_latest: UnixMs,
        timeframe_ms: u64,
    ) -> Option<(UnixMs, UnixMs)> {
        if !self.indicator_enabled(KlineIndicator::VolumeBubbles)
            || !self.visual_config.volume_bubbles.enabled
        {
            return None;
        }
        volume_bubble_effective_range(
            kline_latest,
            timeframe_ms,
            UnixMs::now(),
            &self.visual_config.volume_bubbles,
        )
    }

    fn fetch_overlay_klines(
        &mut self,
        kline_earliest: UnixMs,
        timeframe_ms: u64,
        vwap_from: Option<UnixMs>,
        bubble_range: Option<(UnixMs, UnixMs)>,
    ) -> Option<Action> {
        let required_from = vwap_from
            .into_iter()
            .chain(
                bubble_range
                    .map(|(from, _)| UnixMs::new(from.as_u64() - (from.as_u64() % timeframe_ms))),
            )
            .min()?;
        if required_from < kline_earliest {
            return self.queue_history_fetch(FetchRange::Kline(required_from, kline_earliest));
        }
        None
    }

    fn fetch_footprint_trades(
        &mut self,
        window: &HistoryFetchWindow,
        historical_trade_to: UnixMs,
        trade_fetch_enabled: bool,
    ) -> Option<Action> {
        if !matches!(self.kind, KlineChartKind::Footprint { .. }) {
            return None;
        }
        if !trade_fetch_enabled {
            log::debug!("CHART Footprint | action=skip reason=trade_fetch_disabled");
            return None;
        }
        if self.fetching_trades.0 {
            log::debug!("CHART Footprint | action=skip reason=already_fetching");
            return None;
        }
        let PlotData::TimeBased(timeseries) = &self.data_source else {
            return None;
        };
        let Some((fetch_from, fetch_to)) =
            timeseries.suggest_trade_fetch_range(window.visible_earliest, window.visible_latest)
        else {
            log::debug!("CHART Footprint | action=skip reason=no_missing_trades");
            return None;
        };

        // Whitespace after the latest candle is not historical data.
        let fetch_to = fetch_to.min(historical_trade_to);
        log::debug!(
            "CHART Footprint | action=suggest_missing range={}",
            fetcher::format_time_range(fetch_from, fetch_to)
        );
        if fetch_to <= fetch_from {
            log::debug!(
                "CHART Footprint | action=skip reason=range_after_now range={}",
                fetcher::format_time_range(fetch_from, fetch_to)
            );
            return None;
        }
        let Some((from, to)) = self.subtract_covered_trade_ranges(fetch_from, fetch_to) else {
            log::debug!(
                "CHART Footprint | action=skip reason=already_covered range={}",
                fetcher::format_time_range(fetch_from, fetch_to)
            );
            return None;
        };
        log::info!(
            "CHART Footprint | action=fetch_trades reason=missing_range range={}",
            fetcher::format_time_range(from, to)
        );
        let range = FetchRange::Trades(from, to);
        let action = self.queue_trade_history_fetch(range);
        if action.is_none() {
            let reason = self
                .request_handler
                .last_suppression_reason()
                .map_or("throttled", |reason| reason.as_str());
            log::info!(
                "CHART Footprint | action=suppressed reason={} range={}",
                reason,
                fetcher::format_fetch_range(&range)
            );
        }
        action
    }

    fn fetch_candle_overlay_trades(
        &mut self,
        window: &HistoryFetchWindow,
        historical_trade_to: UnixMs,
        vwap_from: Option<UnixMs>,
        trade_fetch_enabled: bool,
    ) -> Option<Action> {
        let svp_enabled = self.indicator_enabled(KlineIndicator::SessionVolumeProfile);
        let vwap_enabled = vwap_from.is_some();
        if !matches!(self.kind, KlineChartKind::Candles)
            || !(svp_enabled || vwap_enabled)
            || self.fetching_trades.0
            || !trade_fetch_enabled
        {
            return None;
        }

        let mut requested_from = window.visible_earliest;
        if svp_enabled {
            requested_from = requested_from.min(UnixMs::new(align_session_start(
                window.visible_earliest.as_u64(),
                self.visual_config
                    .session_volume_profile
                    .interval
                    .milliseconds(),
            )));
        }
        if let Some(vwap_from) = vwap_from {
            requested_from = requested_from.min(vwap_from);
        }
        let requested_to = if vwap_enabled {
            historical_trade_to
        } else {
            window
                .visible_latest
                .max(window.kline_latest)
                .min(historical_trade_to)
        };
        let requested_from = requested_from.max(window.kline_earliest);
        if requested_to <= requested_from {
            return None;
        }

        // Fetch the newest missing hour first so long sessions stay responsive.
        let (from, to) = self.latest_uncovered_trade_range(requested_from, requested_to)?;
        let chunk_from = UnixMs::new(from.as_u64().max(to.as_u64().saturating_sub(60 * 60_000)));
        let range = FetchRange::Trades(chunk_from, to);
        log::info!(
            "OVERLAY Fetch | svp={} vwap={} range={}",
            svp_enabled,
            vwap_enabled,
            fetcher::format_fetch_range(&range)
        );
        self.queue_trade_history_fetch(range)
    }

    fn fetch_fixed_profile_trades(
        &mut self,
        window: &HistoryFetchWindow,
        historical_trade_to: UnixMs,
        trade_fetch_enabled: bool,
    ) -> Option<Action> {
        if !matches!(self.kind, KlineChartKind::Candles)
            || !self.has_fixed_volume_profiles()
            || self.fetching_trades.0
            || !trade_fetch_enabled
        {
            return None;
        }

        // Keep profiles separate so gaps between drawings are not downloaded.
        let mut ranges = self
            .fixed_volume_profiles()
            .into_iter()
            .filter_map(|(from, to, _)| {
                let from = from.max(window.kline_earliest);
                let to = to.min(historical_trade_to);
                (to > from).then_some((from, to))
            })
            .collect::<Vec<_>>();
        ranges.sort_by_key(|(_, to)| std::cmp::Reverse(*to));
        for (from, to) in ranges {
            let Some((gap_from, gap_to)) = self.latest_uncovered_trade_range(from, to) else {
                continue;
            };
            let chunk_from = UnixMs::new(
                gap_from
                    .as_u64()
                    .max(gap_to.as_u64().saturating_sub(60 * 60_000)),
            );
            let range = FetchRange::Trades(chunk_from, gap_to);
            log::info!(
                "FIXED VP Fetch | range={}",
                fetcher::format_fetch_range(&range)
            );
            return self.queue_trade_history_fetch(range);
        }
        None
    }

    fn update_volume_bubble_history(
        &mut self,
        bubble_range: Option<(UnixMs, UnixMs)>,
        historical_trade_to: UnixMs,
        timeframe_ms: u64,
        trade_fetch_enabled: bool,
    ) -> std::ops::ControlFlow<Option<Action>> {
        use std::ops::ControlFlow::{Break, Continue};

        if !matches!(self.kind, KlineChartKind::Candles) || self.fetching_trades.0 {
            return Continue(());
        }
        let Some((window_from, window_to)) = bubble_range else {
            return Continue(());
        };
        if window_from >= historical_trade_to {
            return Continue(());
        }
        let window_to = window_to.min(historical_trade_to);
        let Some((gap_from, fetch_to)) =
            self.latest_uncovered_bubble_summary_range(window_from, window_to)
        else {
            return Continue(());
        };

        const BUBBLE_FETCH_CHUNK_MS: u64 = 15 * 60_000;
        let fetch_from = UnixMs::new(
            gap_from
                .as_u64()
                .max(fetch_to.as_u64().saturating_sub(BUBBLE_FETCH_CHUNK_MS)),
        );
        let config = self.visual_config.volume_bubbles;
        if config.use_raw_trades_when_available
            && self.is_raw_trade_range_available(fetch_from, fetch_to)
        {
            let summaries = self.bubble_summaries_from_raw_trades(
                fetch_from,
                fetch_to,
                timeframe_ms,
                self.chart.tick_size,
                &config,
            );
            self.insert_bubble_summaries(summaries, fetch_from, fetch_to, 0, 0, None);
            return Break(None);
        }

        if trade_fetch_enabled {
            let range = FetchRange::BubbleSummary {
                from: fetch_from,
                to: fetch_to,
                timeframe_ms,
                price_step: self.chart.tick_size,
                max_candidates_per_candle: config
                    .max_candidates_per_candle
                    .max(config.max_bubbles_per_bar),
                cluster_window_ms: config.cluster_window_ms,
                cluster_price_ticks: config.cluster_price_ticks,
            };
            if let Some(action) = self.queue_history_fetch(range) {
                return Break(Some(action));
            }
        }
        Continue(())
    }

    fn fetch_indicator_history(
        &mut self,
        window: &HistoryFetchWindow,
        timeframe: exchange::Timeframe,
    ) -> Option<Action> {
        let ctx = indicator::kline::FetchCtx {
            main_chart: &self.chart,
            timeframe,
            visible_earliest: window.visible_earliest,
            kline_latest: window.kline_latest,
            prefetch_earliest: window.prefetch_earliest,
        };
        for (indicator_kind, indi) in self.indicators.iter_mut() {
            let Some(range) = indi.as_mut().and_then(|indi| indi.fetch_range(&ctx)) else {
                continue;
            };
            log::debug!(
                "CHART IndicatorFetch | indicator={:?} range={}",
                indicator_kind,
                fetcher::format_fetch_range(&range)
            );
            if let Some(action) = request_fetch(
                &mut self.request_handler,
                range,
                Some(&self.chart.ticker_info),
            ) {
                log::info!(
                    "CHART IndicatorFetchQueued | indicator={:?} range={}",
                    indicator_kind,
                    fetcher::format_fetch_range(&range)
                );
                return Some(action);
            }
            log::debug!(
                "CHART IndicatorFetchSuppressed | indicator={:?} range={} reason=request_handler",
                indicator_kind,
                fetcher::format_fetch_range(&range)
            );
        }
        None
    }

    fn fetch_missing_klines(
        &mut self,
        window: &HistoryFetchWindow,
        timeframe_ms: u64,
    ) -> Option<Action> {
        let PlotData::TimeBased(timeseries) = &self.data_source else {
            return None;
        };
        let check_earliest = window.prefetch_earliest.max(window.kline_earliest);
        let check_latest = window.visible_latest.saturating_add(timeframe_ms);
        log::trace!(
            "KLINE IntegrityCheck | check_earliest={} check_latest={}",
            fetcher::format_time_short(check_earliest),
            fetcher::format_time_short(check_latest)
        );

        let Some(missing_keys) = timeseries.check_kline_integrity(check_earliest, check_latest)
        else {
            log::trace!(
                "KLINE IntegrityPassed | check_range={}",
                fetcher::format_time_range(check_earliest, check_latest)
            );
            return None;
        };
        let latest = missing_keys
            .iter()
            .max()
            .unwrap_or(&window.visible_latest)
            .saturating_add(timeframe_ms);
        let earliest = missing_keys
            .iter()
            .min()
            .unwrap_or(&window.visible_earliest)
            .saturating_sub(timeframe_ms);
        let range = FetchRange::Kline(earliest, latest);
        log::warn!(
            "KLINE IntegrityMissing | missing_count={} min={} max={} fetch={}",
            missing_keys.len(),
            missing_keys
                .iter()
                .min()
                .map_or("-".to_string(), |t| fetcher::format_time_short(*t)),
            missing_keys
                .iter()
                .max()
                .map_or("-".to_string(), |t| fetcher::format_time_short(*t)),
            fetcher::format_fetch_range(&range)
        );
        let action = self.queue_history_fetch(range);
        if action.is_none() {
            log::debug!(
                "KLINE IntegrityFetchSuppressed | reason=request_handler fetch={}",
                fetcher::format_fetch_range(&range)
            );
        }
        action
    }
}
