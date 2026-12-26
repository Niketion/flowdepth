use std::path::PathBuf;

use data::chart::kline::{BubbleVolumeSummary, VolumeBubbleConfig, cluster_volume_bubble_trades};
use exchange::adapter::{AdapterError, Exchange, StreamKind, Venue};
use exchange::unit::PriceStep;
use exchange::{Kline, TickerInfo, Timeframe, Trade, UnixMs};
use rustc_hash::FxHashMap;
use uuid::Uuid;

use super::{
    FetchRange, FetchTaskStatus, FetchUpdate, FetchedData, TradeFetchMode, TradeFetchOutcome,
};
use crate::connector::persistent_cache::MarketDataCache;

/// Check if a trade range is fully contained within another
pub(super) fn trades_contained(
    inner_from: UnixMs,
    inner_to: UnixMs,
    outer_from: UnixMs,
    outer_to: UnixMs,
) -> bool {
    inner_from >= outer_from && inner_to <= outer_to
}

/// Binance historical trades are fetched automatically. Other exchanges use
/// the user-configured trade fetch mode.
pub(super) fn trade_fetch_enabled_for_mode(exchange: Exchange, mode: &TradeFetchMode) -> bool {
    exchange.venue() == Venue::Binance || *mode != TradeFetchMode::Off
}

pub fn supports_exchange_trade_fetch(exchange: Exchange) -> bool {
    matches!(
        exchange,
        Exchange::BinanceSpot
            | Exchange::BinanceLinear
            | Exchange::BinanceInverse
            | Exchange::MexcLinear
            | Exchange::MexcInverse
    )
}

pub(super) fn exchange_trade_data_path(exchange: Exchange) -> PathBuf {
    data::data_path(Some(match exchange.venue() {
        Venue::Mexc => "market_data/mexc/",
        _ => "market_data/binance/",
    }))
}

pub(super) const TRADE_GAP_COALESCE_BRIDGE_MS: u64 = 60_000;

/// Merge nearby uncovered cache slices before REST pagination. The original
/// gaps are still used to decide which records are new to the caller.
pub(super) fn coalesce_trade_fetch_gaps(
    gaps: &[(UnixMs, UnixMs)],
    max_bridge_ms: u64,
) -> Vec<(UnixMs, UnixMs)> {
    let mut coalesced: Vec<(UnixMs, UnixMs)> = Vec::with_capacity(gaps.len());
    for &(from, to) in gaps {
        if from >= to {
            continue;
        }
        if let Some((_, previous_to)) = coalesced.last_mut()
            && from.saturating_diff(*previous_to) <= max_bridge_ms
        {
            *previous_to = (*previous_to).max(to);
        } else {
            coalesced.push((from, to));
        }
    }
    coalesced
}

pub(super) fn trade_time_is_in_gaps(time: UnixMs, gaps: &[(UnixMs, UnixMs)]) -> bool {
    gaps.iter().any(|(from, to)| time >= *from && time < *to)
}

/// Keep only records inside the requested slice and remove REST pagination
/// overlap by stable exchange id. Id-less records are deliberately preserved:
/// equal price/qty/time values can still represent distinct real executions.
pub(super) fn filter_new_fetched_trades(
    mut batch: Vec<Trade>,
    from: UnixMs,
    to_exclusive: UnixMs,
    last_trade_id: &mut Option<u64>,
) -> (Vec<Trade>, usize) {
    let raw_count = batch.len();
    batch.sort_by_key(|trade| (trade.time, trade.id));
    batch.retain(|trade| {
        if trade.time < from || trade.time >= to_exclusive {
            return false;
        }
        let Some(id) = trade.id else {
            return true;
        };
        if last_trade_id.is_some_and(|last| id <= last) {
            return false;
        }
        *last_trade_id = Some((*last_trade_id).map_or(id, |last| last.max(id)));
        true
    });
    let discarded = raw_count.saturating_sub(batch.len());
    (batch, discarded)
}

pub(super) fn recent_kline_range(
    exchange: Exchange,
    timeframe: Timeframe,
    now: UnixMs,
) -> (UnixMs, UnixMs) {
    // Match the former latest-candle request sizes with one bounded page.
    let bars = match exchange.venue() {
        Venue::Binance => 400,
        Venue::Bybit => 200,
        Venue::Hyperliquid => 500,
        Venue::Okex => 300,
        Venue::Mexc if exchange == Exchange::MexcSpot => 500,
        Venue::Mexc => 2_000,
    };
    let from = now
        .floor_to(timeframe)
        .saturating_sub((bars - 1) * timeframe.to_milliseconds());
    (from, now.saturating_add(1))
}

/// Split klines into contiguous runs and project each run onto the requested
/// cache coverage range.
fn contiguous_kline_runs(
    requested_from: UnixMs,
    requested_to_exclusive: UnixMs,
    timeframe: Timeframe,
    klines: &[Kline],
) -> Vec<(&[Kline], UnixMs, UnixMs)> {
    let interval = timeframe.to_milliseconds();
    if interval == 0 || klines.is_empty() {
        return Vec::new();
    }

    let mut runs = Vec::new();
    let mut run_start = 0usize;
    for index in 1..=klines.len() {
        let run_ended = index == klines.len()
            || klines[index].time > klines[index - 1].time.saturating_add(interval);
        if !run_ended {
            continue;
        }

        let run = &klines[run_start..index];
        let first = run[0].time;
        let last = run[run.len() - 1].time;
        let coverage_from =
            if first <= requested_from && first.saturating_add(interval) > requested_from {
                requested_from
            } else {
                first.max(requested_from)
            };
        let coverage_to = last.saturating_add(interval).min(requested_to_exclusive);

        if coverage_from < coverage_to {
            runs.push((run, coverage_from, coverage_to));
        }
        run_start = index;
    }
    runs
}

/// Persist only ranges proven by contiguous candles. Storing the complete REST
/// request around a partial response makes a missing candle look permanently
/// covered and prevents both the integrity repair and reconnect backfill.
pub(super) fn store_contiguous_klines(
    cache: &MarketDataCache,
    ticker_info: TickerInfo,
    timeframe: Timeframe,
    requested_from: UnixMs,
    requested_to_exclusive: UnixMs,
    klines: &[Kline],
) {
    for (run, coverage_from, coverage_to) in
        contiguous_kline_runs(requested_from, requested_to_exclusive, timeframe, klines)
    {
        cache.store_klines(ticker_info, timeframe, coverage_from, coverage_to, run);
    }
}

pub(super) fn interrupted_trade_fetch(
    requested_from: UnixMs,
    requested_to: UnixMs,
    retry_from: UnixMs,
    reason: String,
) -> Result<TradeFetchOutcome, AdapterError> {
    if retry_from > requested_from {
        Ok(TradeFetchOutcome::retryable(retry_from, requested_to))
    } else {
        Err(AdapterError::InvalidRequest(format!(
            "TimedOut: {reason} without progress"
        )))
    }
}

pub(super) fn kline_success_updates(
    layout_id: Uuid,
    pane_id: Uuid,
    stream: StreamKind,
    req_id: Option<Uuid>,
    range: Option<(UnixMs, UnixMs)>,
    klines: Vec<Kline>,
) -> (FetchUpdate, FetchUpdate) {
    let data = FetchUpdate::Data {
        layout_id,
        pane_id,
        data: FetchedData::Klines {
            data: klines,
            req_id,
        },
        stream,
    };
    let completed = FetchUpdate::Status {
        pane_id,
        status: FetchTaskStatus::Completed {
            req_id,
            fetch: range.map(|(from, to)| FetchRange::Kline(from, to)),
            trade_outcome: None,
        },
    };

    (data, completed)
}

pub(super) fn bubble_summaries_from_buckets(
    buckets: FxHashMap<UnixMs, Vec<Trade>>,
    timeframe_ms: u64,
    price_step: PriceStep,
    max_candidates_per_candle: usize,
    config: &VolumeBubbleConfig,
) -> Vec<BubbleVolumeSummary> {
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
            candidates.truncate(max_candidates_per_candle);
            BubbleVolumeSummary::new(candle_time, candidates)
        })
        .collect::<Vec<_>>();

    summaries.sort_by_key(|summary| summary.candle_time);
    summaries
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn binance_trade_fetch_ignores_off_mode_for_supported_markets() {
        for exchange in [
            Exchange::BinanceSpot,
            Exchange::BinanceLinear,
            Exchange::BinanceInverse,
        ] {
            assert!(trade_fetch_enabled_for_mode(exchange, &TradeFetchMode::Off));
        }

        assert!(!trade_fetch_enabled_for_mode(
            Exchange::MexcLinear,
            &TradeFetchMode::Off
        ));
        assert!(trade_fetch_enabled_for_mode(
            Exchange::MexcLinear,
            &TradeFetchMode::Exchange
        ));
    }

    #[test]
    fn exchange_trade_fetch_support_is_limited_to_binance_and_mexc_markets() {
        for exchange in [
            Exchange::BinanceSpot,
            Exchange::BinanceLinear,
            Exchange::BinanceInverse,
            Exchange::MexcLinear,
            Exchange::MexcInverse,
        ] {
            assert!(supports_exchange_trade_fetch(exchange));
        }
        for exchange in [
            Exchange::BybitLinear,
            Exchange::BybitInverse,
            Exchange::BybitSpot,
            Exchange::HyperliquidLinear,
            Exchange::HyperliquidSpot,
            Exchange::OkexLinear,
            Exchange::OkexInverse,
            Exchange::OkexSpot,
            Exchange::MexcSpot,
        ] {
            assert!(!supports_exchange_trade_fetch(exchange));
        }
    }

    fn ticker_info() -> TickerInfo {
        TickerInfo::new(
            exchange::Ticker::new("BTCUSDT", Exchange::BinanceLinear),
            0.1,
            0.001,
            None,
        )
    }

    #[test]
    fn successful_kline_fetch_emits_data_then_terminal_completion() {
        let layout_id = Uuid::new_v4();
        let pane_id = Uuid::new_v4();
        let req_id = Uuid::new_v4();
        let range = (UnixMs::new(1_000), UnixMs::new(61_000));
        let stream = StreamKind::Kline {
            ticker_info: ticker_info(),
            timeframe: Timeframe::M1,
        };

        let (first, second) = kline_success_updates(
            layout_id,
            pane_id,
            stream,
            Some(req_id),
            Some(range),
            Vec::new(),
        );

        assert!(matches!(
            first,
            FetchUpdate::Data {
                layout_id: actual_layout,
                pane_id: actual_pane,
                stream: actual_stream,
                data: FetchedData::Klines {
                    req_id: Some(actual_req),
                    ..
                },
            } if actual_layout == layout_id
                && actual_pane == pane_id
                && actual_stream == stream
                && actual_req == req_id
        ));
        assert!(matches!(
            second,
            FetchUpdate::Status {
                pane_id: actual_pane,
                status: FetchTaskStatus::Completed {
                    req_id: Some(actual_req),
                    fetch: Some(FetchRange::Kline(from, to)),
                    trade_outcome: None,
                },
            } if actual_pane == pane_id
                && actual_req == req_id
                && (from, to) == range
        ));
    }

    fn trade(id: Option<u64>, time: u64) -> Trade {
        Trade {
            id,
            time: UnixMs::new(time),
            is_sell: false,
            price: exchange::unit::Price::from_f64(100.0),
            qty: exchange::unit::Qty::from_f64(1.0),
        }
    }

    #[test]
    fn fetched_trade_dedup_uses_exchange_id_not_trade_values() {
        let mut last_id = None;
        let (first, discarded) = filter_new_fetched_trades(
            vec![
                trade(Some(10), 1_000),
                trade(Some(10), 1_000),
                trade(Some(11), 1_000),
                trade(None, 1_000),
                trade(None, 1_000),
            ],
            UnixMs::new(1_000),
            UnixMs::new(2_000),
            &mut last_id,
        );
        assert_eq!(discarded, 1);
        assert_eq!(first.len(), 4);

        let (second, discarded) = filter_new_fetched_trades(
            vec![trade(Some(11), 1_000), trade(Some(12), 1_001)],
            UnixMs::new(1_000),
            UnixMs::new(2_000),
            &mut last_id,
        );
        assert_eq!(discarded, 1);
        assert_eq!(
            second
                .iter()
                .filter_map(|trade| trade.id)
                .collect::<Vec<_>>(),
            vec![12]
        );
    }

    #[test]
    fn fetched_trade_slice_filtering_keeps_only_requested_bounds() {
        let mut last_id = None;
        let (batch, discarded) = filter_new_fetched_trades(
            vec![
                trade(Some(1), 999),
                trade(Some(2), 1_000),
                trade(None, 1_500),
                trade(Some(3), 2_000),
            ],
            UnixMs::new(1_000),
            UnixMs::new(2_000),
            &mut last_id,
        );
        assert_eq!(discarded, 2);
        assert_eq!(
            batch.iter().map(|trade| trade.time).collect::<Vec<_>>(),
            vec![UnixMs::new(1_000), UnixMs::new(1_500)]
        );
        assert_eq!(last_id, Some(2));
    }

    #[test]
    fn nearby_trade_cache_gaps_are_fetched_as_one_span() {
        let gaps = vec![
            (UnixMs::new(1_000), UnixMs::new(2_000)),
            (UnixMs::new(2_500), UnixMs::new(3_000)),
            (UnixMs::new(70_000), UnixMs::new(71_000)),
        ];

        assert_eq!(
            coalesce_trade_fetch_gaps(&gaps, 1_000),
            vec![
                (UnixMs::new(1_000), UnixMs::new(3_000)),
                (UnixMs::new(70_000), UnixMs::new(71_000)),
            ]
        );
    }

    #[test]
    fn coalesced_trade_fetch_only_emits_original_cache_gaps() {
        let gaps = vec![
            (UnixMs::new(1_000), UnixMs::new(2_000)),
            (UnixMs::new(2_500), UnixMs::new(3_000)),
        ];

        assert!(trade_time_is_in_gaps(UnixMs::new(1_500), &gaps));
        assert!(!trade_time_is_in_gaps(UnixMs::new(2_250), &gaps));
        assert!(trade_time_is_in_gaps(UnixMs::new(2_750), &gaps));
    }

    fn bar(time: u64) -> Kline {
        Kline::new(
            time,
            100.0,
            101.0,
            99.0,
            100.0,
            exchange::Volume::TotalOnly(exchange::unit::Qty::from_f64(1.0)),
            exchange::unit::MinTicksize::from(0.01),
        )
    }

    #[test]
    fn contiguous_kline_runs_split_on_gaps_and_clip_requested_bounds() {
        let timeframe = Timeframe::M1;
        let interval = timeframe.to_milliseconds();
        let klines = vec![
            bar(0),
            bar(interval),
            bar(2 * interval),
            bar(4 * interval),
            bar(5 * interval),
        ];
        let runs = contiguous_kline_runs(
            UnixMs::new(0),
            UnixMs::new(6 * interval),
            timeframe,
            &klines,
        );
        assert_eq!(runs.len(), 2);
        assert_eq!(runs[0].0.len(), 3);
        assert_eq!(runs[0].1, UnixMs::new(0));
        assert_eq!(runs[0].2, UnixMs::new(3 * interval));
        assert_eq!(runs[1].0.len(), 2);
        assert_eq!(runs[1].1, UnixMs::new(4 * interval));
        assert_eq!(runs[1].2, UnixMs::new(6 * interval));

        let clipped = contiguous_kline_runs(
            UnixMs::new(interval / 2),
            UnixMs::new(5 * interval),
            timeframe,
            &klines,
        );
        assert_eq!(clipped.len(), 2);
        assert_eq!(clipped[0].1, UnixMs::new(interval / 2));
        assert_eq!(clipped[0].2, UnixMs::new(3 * interval));
        assert_eq!(clipped[1].1, UnixMs::new(4 * interval));
        assert_eq!(clipped[1].2, UnixMs::new(5 * interval));

        assert!(
            contiguous_kline_runs(UnixMs::new(0), UnixMs::new(6 * interval), timeframe, &[])
                .is_empty()
        );
    }

    #[test]
    fn latest_kline_range_includes_the_open_candle_at_the_interval_boundary() {
        let timeframe = Timeframe::M1;
        let interval_ms = timeframe.to_milliseconds();
        let now = UnixMs::new(1_000 * interval_ms);
        let (from, to) = recent_kline_range(Exchange::BinanceSpot, timeframe, now);
        assert_eq!(from, now.saturating_sub(399 * interval_ms));
        assert_eq!(to, now.saturating_add(1));
    }

    #[test]
    fn recent_kline_range_uses_venue_page_sizes() {
        let timeframe = Timeframe::M1;
        let interval = timeframe.to_milliseconds();
        let now = UnixMs::new(1_000 * interval);
        for (exchange, bars) in [
            (Exchange::BinanceSpot, 400u64),
            (Exchange::BybitLinear, 200),
            (Exchange::HyperliquidLinear, 500),
            (Exchange::OkexLinear, 300),
            (Exchange::MexcSpot, 500),
            (Exchange::MexcLinear, 2_000),
        ] {
            let (from, to) = recent_kline_range(exchange, timeframe, now);
            assert_eq!(
                from,
                now.floor_to(timeframe)
                    .saturating_sub((bars - 1) * interval)
            );
            assert_eq!(to, now.saturating_add(1));
        }
    }

    #[test]
    fn interrupted_trade_worker_preserves_progress_as_retryable_tail() {
        let outcome = interrupted_trade_fetch(
            UnixMs::new(1_000),
            UnixMs::new(5_000),
            UnixMs::new(3_000),
            "test budget".to_string(),
        )
        .unwrap();
        assert_eq!(
            outcome.unfilled_tail,
            Some((UnixMs::new(3_000), UnixMs::new(5_000)))
        );
        assert_eq!(outcome.empty_tail, None);
    }

    #[test]
    fn interrupted_trade_worker_without_progress_remains_an_error() {
        assert!(
            interrupted_trade_fetch(
                UnixMs::new(1_000),
                UnixMs::new(5_000),
                UnixMs::new(1_000),
                "test budget".to_string(),
            )
            .is_err()
        );
    }
}
