use super::trades::MAX_TRADE_HISTORY_ROWS;
use super::*;
use exchange::adapter::{Exchange, StreamKind, StreamTicksize};
use exchange::depth::Depth;
use exchange::unit::{Price, PriceStep, Qty};
use exchange::{Kline, PushFrequency, Ticker, TickerInfo, Timeframe, Trade, UnixMs, Volume};
use rustc_hash::{FxHashMap, FxHashSet};
use std::sync::Arc;

fn ticker() -> TickerInfo {
    TickerInfo::new(
        Ticker::new("BTCUSDT", Exchange::BinanceLinear),
        0.01,
        0.001,
        None,
    )
}

fn trade(time: UnixMs, price: f64, qty: f64) -> Trade {
    Trade {
        id: None,
        time,
        is_sell: false,
        price: Price::from_f64(price),
        qty: Qty::from_f64(qty),
    }
}

fn bar(time: UnixMs, close: f64) -> Kline {
    Kline {
        time,
        open: Price::from_f64(100.0),
        high: Price::from_f64(close.max(100.0)),
        low: Price::from_f64(close.min(100.0)),
        close: Price::from_f64(close),
        volume: Volume::TotalOnly(Qty::from_f64(1.0)),
    }
}

#[test]
fn live_trade_cursor_delivers_new_batches_once() {
    let mut store = TickerStore::default();
    let ticker = ticker();
    let now = UnixMs::now();
    store.push_trades(
        ticker,
        vec![trade(now.saturating_sub(2_000), 100.0, 1.0)].into_boxed_slice(),
    );

    let mut cursor = LiveTradeCursor::default();
    let first: Vec<_> = store
        .live_trades(ticker, &mut cursor)
        .map(|(_, rows)| rows.len())
        .collect();
    assert_eq!(first, vec![1]);
    assert_eq!(store.live_trades(ticker, &mut cursor).count(), 0);

    store.push_trades(
        ticker,
        vec![trade(now.saturating_sub(1_000), 101.0, 2.0)].into_boxed_slice(),
    );
    let second: Vec<_> = store
        .live_trades(ticker, &mut cursor)
        .map(|(_, rows)| rows.len())
        .collect();
    assert_eq!(second, vec![1]);

    let (_, snapshot) = store.live_trade_snapshot(ticker, UnixMs::ZERO);
    assert_eq!(snapshot.iter().map(|rows| rows.len()).sum::<usize>(), 2);
}

#[test]
fn trade_session_defers_backfill_and_repairs_after_disconnect() {
    let mut store = TickerStore::default();
    let ticker = ticker();
    let mut historical = FxHashSet::default();
    historical.insert(ticker);
    store.set_historical_trade_tickers(historical);
    let stream = StreamKind::Trades {
        ticker_info: ticker,
    };

    let now = UnixMs::now();
    let connect_at = now.saturating_sub(180_000).floor_to(Timeframe::M1);
    let from = connect_at.saturating_sub(60_000);
    store.stream_connected(&stream, connect_at);

    // The join gap stays deferred until the first live trade arrives.
    assert_eq!(
        store.first_fetchable_trade_gap(ticker, from, now),
        Some((from, connect_at))
    );

    let dispatched = store.live_trade_cursor();
    let first_live = connect_at.saturating_add(10_000);
    store.push_trades(
        ticker,
        vec![trade(first_live, 100.0, 1.0)].into_boxed_slice(),
    );
    // After the first trade, the uncovered gap up to it becomes fetchable.
    assert_eq!(
        store.first_fetchable_trade_gap(ticker, from, now),
        Some((from, first_live))
    );

    let history = vec![
        trade(from.saturating_add(1_000), 99.0, 2.0),
        trade(first_live.saturating_sub(1_000), 100.0, 1.5),
    ];
    store.insert_trade_history(ticker, from, first_live, history, dispatched);
    assert_eq!(store.trades_in_range(ticker, from, first_live).count(), 2);
    // Live streaming coverage closes the gap between history and the live tail.
    assert_eq!(
        store.first_fetchable_trade_gap(ticker, from, first_live.saturating_add(5_000)),
        None
    );
    assert!(store.has_live_trade_coverage(ticker));

    store.stream_disconnected(&stream);
    assert!(!store.has_live_trade_coverage(ticker));
    // After disconnect, the previously provisional tail is fetchable again.
    assert_eq!(
        store.first_fetchable_trade_gap(ticker, first_live, now),
        Some((first_live, now))
    );
}

#[test]
fn trade_history_is_bounded_for_active_kline_tickers() {
    let mut store = TickerStore::default();
    let ticker = ticker();
    let mut historical = FxHashSet::default();
    historical.insert(ticker);
    store.set_historical_trade_tickers(historical);
    let base = UnixMs::now()
        .saturating_sub(600_000)
        .floor_to(Timeframe::M1);

    for minute in 0..2u64 {
        for chunk in 0..30u64 {
            let rows: Vec<Trade> = (0..1_000u64)
                .map(|i| {
                    let offset = chunk * 1_000 + i;
                    trade(
                        base.saturating_add(minute * 60_000).saturating_add(offset),
                        100.0 + (offset as f64) * 0.01,
                        1.0,
                    )
                })
                .collect();
            store.push_trades(ticker, rows.into_boxed_slice());
        }
    }

    let retained = store
        .trades_in_range(ticker, base, base.saturating_add(120_000))
        .count();
    assert_eq!(retained, 30_000);
    assert!(retained <= MAX_TRADE_HISTORY_ROWS);
    assert_eq!(
        store
            .trades_in_range(ticker, base, base.saturating_add(60_000))
            .count(),
        0
    );
}

#[test]
fn budget_reclaims_history_from_pinned_trade_entries() {
    let mut store = TickerStore::default();
    let ticker = ticker();
    let mut historical = FxHashSet::default();
    historical.insert(ticker);
    store.set_historical_trade_tickers(historical);
    store.set_pinned([ticker]);
    let base = UnixMs::now()
        .saturating_sub(120_000)
        .floor_to(Timeframe::M1);

    for chunk in 0..10u64 {
        let rows: Vec<Trade> = (0..500u64)
            .map(|i| {
                let offset = chunk * 500 + i;
                trade(base.saturating_add(offset), 100.0, 1.0)
            })
            .collect();
        store.push_trades(ticker, rows.into_boxed_slice());
    }
    assert_eq!(
        store
            .trades_in_range(ticker, base, base.saturating_add(120_000))
            .count(),
        5_000
    );

    store.enforce_limit(None, 1);
    assert_eq!(
        store
            .trades_in_range(ticker, base, base.saturating_add(120_000))
            .count(),
        0
    );
}

#[test]
fn trim_rows_drops_coverage_for_discarded_rows() {
    let mut store = TickerStore::default();
    let ticker = ticker();
    let mut historical = FxHashSet::default();
    historical.insert(ticker);
    store.set_historical_trade_tickers(historical);
    let base = UnixMs::now()
        .saturating_sub(600_000)
        .floor_to(Timeframe::M1);

    for chunk in 0..51u64 {
        let rows: Vec<Trade> = (0..1_000u64)
            .map(|i| {
                let offset = chunk * 1_000 + i;
                trade(base.saturating_add(offset), 100.0, 1.0)
            })
            .collect();
        store.push_trades(ticker, rows.into_boxed_slice());
    }

    assert_eq!(
        store
            .trades_in_range(ticker, base, base.saturating_add(60_000))
            .count(),
        MAX_TRADE_HISTORY_ROWS
    );
    assert_eq!(
        store.first_fetchable_trade_gap(ticker, base, base.saturating_add(1_000)),
        Some((base, base.saturating_add(1_000)))
    );
}

#[test]
fn completed_fetch_enables_history_retention_before_policy() {
    let mut store = TickerStore::default();
    let ticker = ticker();
    let base = UnixMs::now()
        .saturating_sub(120_000)
        .floor_to(Timeframe::M1);
    let rows = vec![
        trade(base.saturating_add(1_000), 100.0, 1.0),
        trade(base.saturating_add(2_000), 101.0, 2.0),
    ];

    store.insert_trade_history(
        ticker,
        base,
        base.saturating_add(60_000),
        rows,
        LiveTradeCursor::default(),
    );

    assert_eq!(
        store
            .trades_in_range(ticker, base, base.saturating_add(60_000))
            .count(),
        2
    );
}

#[test]
fn depth_snapshot_keeps_predecessor_chunk_for_as_of_lookup() {
    let mut store = TickerStore::default();
    let ticker = ticker();
    let subscription = DepthSubscription {
        ticker_info: ticker,
        depth_aggr: StreamTicksize::Client,
        push_freq: PushFrequency::ServerDefault,
    };
    let mut active = FxHashMap::default();
    active.insert(subscription, DepthRetention::Live);
    store.set_depth_subscriptions(active);

    let mut depth = Depth::default();
    for index in 0..129u64 {
        depth
            .bids
            .insert(Price::from_f64(100.0), Qty::from_f64(index as f64 + 1.0));
        store.insert_depth(
            subscription,
            Arc::new(depth.clone()),
            UnixMs::new(index * 1_000),
        );
    }

    let step = PriceStep {
        units: Price::from_f64(0.01).units,
    };
    let projection = DepthProjection {
        step,
        interval: Timeframe::MS500,
        start: UnixMs::new(127_500),
        end: UnixMs::new(128_500),
    };
    let view = store.depth_history(subscription).unwrap();
    let expected = view
        .at(UnixMs::new(127_500), step)
        .expect("full view as-of depth")
        .bids
        .get(&Price::from_f64(100.0))
        .copied();
    assert_eq!(expected, Some(Qty::from_f64(128.0)));
    let snapshot = view.snapshot(projection);
    let actual = snapshot
        .at(UnixMs::new(127_500))
        .expect("snapshot as-of depth")
        .bids
        .get(&Price::from_f64(100.0))
        .copied();
    assert_eq!(actual, expected);
}

#[test]
fn depth_snapshot_preserves_following_discontinuity() {
    let mut store = TickerStore::default();
    let ticker = ticker();
    let subscription = DepthSubscription {
        ticker_info: ticker,
        depth_aggr: StreamTicksize::Client,
        push_freq: PushFrequency::ServerDefault,
    };
    let mut active = FxHashMap::default();
    active.insert(subscription, DepthRetention::Live);
    store.set_depth_subscriptions(active);

    let mut depth = Depth::default();
    depth
        .bids
        .insert(Price::from_f64(100.0), Qty::from_f64(1.0));
    store.insert_depth(subscription, Arc::new(depth.clone()), UnixMs::new(1_000));
    store.break_depth_coverage(subscription);
    depth
        .bids
        .insert(Price::from_f64(100.0), Qty::from_f64(2.0));
    store.insert_depth(subscription, Arc::new(depth), UnixMs::new(3_000));

    let step = PriceStep {
        units: Price::from_f64(0.01).units,
    };
    let projection = DepthProjection {
        step,
        interval: Timeframe::MS500,
        start: UnixMs::new(1_000),
        end: UnixMs::new(2_000),
    };
    let view = store.depth_history(subscription).unwrap();
    assert!(view.at(UnixMs::new(2_000), step).is_none());
    let snapshot = view.snapshot(projection);
    assert!(snapshot.at(UnixMs::new(2_000)).is_none());
    let before_gap = view
        .at(UnixMs::new(1_000), step)
        .and_then(|depth| depth.bids.get(&Price::from_f64(100.0)).copied());
    let snapshot_before_gap = snapshot
        .at(UnixMs::new(1_000))
        .and_then(|depth| depth.bids.get(&Price::from_f64(100.0)).copied());
    assert_eq!(before_gap, Some(Qty::from_f64(1.0)));
    assert_eq!(snapshot_before_gap, before_gap);
}

#[test]
fn late_history_does_not_overwrite_live_trades() {
    let mut store = TickerStore::default();
    let ticker = ticker();
    let mut historical = FxHashSet::default();
    historical.insert(ticker);
    store.set_historical_trade_tickers(historical);
    let now = UnixMs::now();
    let t0 = now.saturating_sub(120_000).floor_to(Timeframe::M1);
    let live_t = t0.saturating_add(30_000);

    let dispatched = store.live_trade_cursor();
    store.push_trades(ticker, vec![trade(live_t, 100.0, 1.0)].into_boxed_slice());
    let history = vec![
        trade(t0.saturating_add(5_000), 90.0, 2.0),
        trade(live_t, 50.0, 9.0),
    ];
    store.insert_trade_history(
        ticker,
        t0,
        live_t.saturating_add(10_000),
        history,
        dispatched,
    );

    // The live execution that arrived after dispatch wins on the overlapping timestamp.
    let live_rows: Vec<_> = store
        .trades_in_range(ticker, live_t, live_t.saturating_add(1))
        .collect();
    assert_eq!(live_rows.len(), 1);
    assert_eq!(live_rows[0].price, Price::from_f64(100.0));
    // Earlier confirmed history is still stored.
    assert_eq!(store.trades_in_range(ticker, t0, live_t).count(), 1);
}

#[test]
fn tick_session_cursor_reports_appends_and_rebuilds() {
    let mut store = TickerStore::default();
    let ticker = ticker();
    let mut historical = FxHashSet::default();
    historical.insert(ticker);
    store.set_historical_trade_tickers(historical);
    let now = UnixMs::now();
    let t0 = now.saturating_sub(120_000).floor_to(Timeframe::M1);
    store.push_trades(
        ticker,
        vec![
            trade(t0.saturating_add(1_000), 100.0, 1.0),
            trade(t0.saturating_add(2_000), 100.0, 1.0),
        ]
        .into_boxed_slice(),
    );

    let anchor = store.initial_tick_anchor(ticker).expect("tick anchor");
    assert!(store.contains_tick_anchor(ticker, anchor));

    let mut cursor = Some(TickSessionCursor {
        revision: store.trade_revision(ticker),
        anchor,
        count: 2,
    });
    assert!(matches!(
        store.tick_session_change(ticker, &mut cursor),
        TradeChange::Unchanged
    ));

    store.push_trades(
        ticker,
        vec![trade(t0.saturating_add(3_000), 101.0, 1.0)].into_boxed_slice(),
    );
    let change = store.tick_session_change(ticker, &mut cursor);
    assert!(matches!(
        change,
        TradeChange::Appended(anchor) if anchor.time == t0.saturating_add(2_000)
    ));
}

#[test]
fn depth_cursor_reports_changes_and_snapshot_replays() {
    let mut store = TickerStore::default();
    let ticker = ticker();
    let subscription = DepthSubscription {
        ticker_info: ticker,
        depth_aggr: StreamTicksize::Client,
        push_freq: PushFrequency::ServerDefault,
    };
    let mut active = FxHashMap::default();
    active.insert(subscription, DepthRetention::Live);
    store.set_depth_subscriptions(active);

    let mut depth = Depth::default();
    depth
        .bids
        .insert(Price::from_f64(100.0), Qty::from_f64(1.0));
    depth
        .asks
        .insert(Price::from_f64(101.0), Qty::from_f64(2.0));
    let t0 = UnixMs::now().floor_to(Timeframe::MS500);
    store.insert_depth(subscription, Arc::new(depth.clone()), t0);

    let mut cursor = DepthCursor::default();
    assert!(matches!(
        store
            .depth_history(subscription)
            .unwrap()
            .changes(&mut cursor),
        DepthChanges::Reset
    ));
    assert!(matches!(
        store
            .depth_history(subscription)
            .unwrap()
            .changes(&mut cursor),
        DepthChanges::Unchanged
    ));

    let first_seq = store.depth(subscription).unwrap().1;
    depth
        .bids
        .insert(Price::from_f64(100.0), Qty::from_f64(3.0));
    let t1 = t0.saturating_add(500);
    store.insert_depth(subscription, Arc::new(depth), t1);
    assert!(matches!(
        store.depth_history(subscription).unwrap().changes(&mut cursor),
        DepthChanges::Incremental { after } if after == first_seq
    ));

    let (latest, _, _) = store.depth(subscription).unwrap();
    assert_eq!(
        latest.bids.get(&Price::from_f64(100.0)),
        Some(&Qty::from_f64(3.0))
    );

    let step = PriceStep {
        units: Price::from_f64(0.01).units,
    };
    let projection = DepthProjection {
        step,
        interval: Timeframe::MS500,
        start: t0,
        end: t1,
    };
    let snapshot = store
        .depth_history(subscription)
        .unwrap()
        .snapshot(projection);
    let at_start = snapshot.at(t0).expect("depth at first update");
    assert_eq!(
        at_start.bids.get(&Price::from_f64(100.0)),
        Some(&Qty::from_f64(1.0))
    );
}

#[test]
fn kline_store_prefers_closed_bars_and_tracks_changes() {
    let mut store = TickerStore::default();
    let ticker = ticker();
    let bucket = UnixMs::now()
        .floor_to(Timeframe::M5)
        .saturating_sub(300_000);

    store.upsert_live_kline(ticker, Timeframe::M5, bar(bucket, 100.0));
    let mut cached = None;
    assert!(matches!(
        store.refresh_candles(ticker, Timeframe::M5, &mut cached),
        CandleChange::Reindexed
    ));

    let closed = bar(bucket, 102.0);
    store.insert_kline_batch(ticker, Timeframe::M5, &[closed]);
    assert!(matches!(
        store.refresh_candles(ticker, Timeframe::M5, &mut cached),
        CandleChange::Open
    ));
    assert_eq!(store.candles(ticker, Timeframe::M5).unwrap().latest, closed);

    let next_time = bucket.saturating_add(300_000);
    store.upsert_live_kline(ticker, Timeframe::M5, bar(next_time, 103.0));
    assert!(matches!(
        store.refresh_candles(ticker, Timeframe::M5, &mut cached),
        CandleChange::Appended(0)
    ));

    // A REST bar that corrects an older closed candle reports a correction.
    let corrected = bar(bucket, 105.0);
    store.insert_kline_batch(ticker, Timeframe::M5, &[corrected]);
    let CandleChange::Corrected(changed) =
        store.refresh_candles(ticker, Timeframe::M5, &mut cached)
    else {
        panic!("expected corrected change");
    };
    assert_eq!(changed, vec![corrected]);

    store.upsert_live_kline(ticker, Timeframe::M5, bar(next_time, 104.0));
    assert!(matches!(
        store.refresh_candles(ticker, Timeframe::M5, &mut cached),
        CandleChange::Open
    ));
    assert_eq!(
        store.missing_kline_ranges(
            ticker,
            Timeframe::M5,
            bucket,
            bucket.saturating_add(600_000)
        ),
        vec![(next_time, bucket.saturating_add(600_000))]
    );
}

#[test]
fn kline_store_synthesizes_higher_timeframe_from_recent_m1() {
    let mut store = TickerStore::default();
    let ticker = ticker();
    let bucket = UnixMs::now()
        .floor_to(Timeframe::M5)
        .saturating_sub(300_000);
    let m0 = bucket;
    let m1 = bucket.saturating_add(60_000);
    let first = bar(m0, 100.0);
    let mut second = bar(m1, 101.0);
    second.high = Price::from_f64(102.0);
    second.volume = Volume::TotalOnly(Qty::from_f64(2.0));
    store.insert_kline_batch(ticker, Timeframe::M1, &[first, second]);

    let candles = store.candles(ticker, Timeframe::M5).expect("candles");
    assert_eq!(candles.latest.time, bucket);
    assert_eq!(candles.latest.close, Price::from_f64(101.0));
    assert_eq!(candles.latest.high, Price::from_f64(102.0));
    assert_eq!(candles.latest.volume.total(), Qty::from_f64(3.0));
}

#[test]
fn trim_rows_discards_shared_boundary_millisecond() {
    let mut store = TickerStore::default();
    let ticker = ticker();
    let base = UnixMs::now()
        .saturating_sub(600_000)
        .floor_to(Timeframe::M1);
    let mut rows = Vec::with_capacity(MAX_TRADE_HISTORY_ROWS + 1);
    rows.push(trade(base, 100.0, 1.0));
    rows.push(trade(base, 101.0, 2.0));
    for offset in 1..=MAX_TRADE_HISTORY_ROWS as u64 - 1 {
        rows.push(trade(base.saturating_add(offset), 100.0, 1.0));
    }
    assert_eq!(rows.len(), MAX_TRADE_HISTORY_ROWS + 1);

    store.insert_trade_history(
        ticker,
        base,
        base.saturating_add(60_000),
        rows,
        LiveTradeCursor::default(),
    );

    assert_eq!(
        store
            .trades_in_range(ticker, base, base.saturating_add(1))
            .count(),
        0
    );
    assert_eq!(
        store
            .trades_in_range(ticker, base.saturating_add(1), base.saturating_add(2))
            .count(),
        1
    );
    assert_eq!(
        store.first_fetchable_trade_gap(ticker, base, base.saturating_add(1)),
        Some((base, base.saturating_add(1)))
    );
    assert!(
        store
            .trades_in_range(ticker, base, base.saturating_add(60_000))
            .count()
            <= MAX_TRADE_HISTORY_ROWS
    );
}

#[test]
fn trim_rows_advances_store_sequence_for_history_corrections() {
    let mut store = TickerStore::default();
    let ticker = ticker();
    let mut historical = FxHashSet::default();
    historical.insert(ticker);
    store.set_historical_trade_tickers(historical);
    let base = UnixMs::now()
        .saturating_sub(600_000)
        .floor_to(Timeframe::M1);
    let rows: Vec<Trade> = (0..=MAX_TRADE_HISTORY_ROWS as u64)
        .map(|offset| trade(base.saturating_add(offset), 100.0, 1.0))
        .collect();
    store.push_trades(ticker, rows.into_boxed_slice());
    let dispatched = store.live_trade_cursor();
    let saved = store.trade_revision(ticker);

    let corrected_time = base.saturating_add(10);
    store.insert_trade_history(
        ticker,
        corrected_time,
        corrected_time.saturating_add(1),
        vec![trade(corrected_time, 123.0, 2.0)],
        dispatched,
    );

    let current = store.trade_revision(ticker);
    assert_ne!(current, saved);
    let changed = store
        .changed_trade_minutes_since(ticker, saved)
        .map(|minutes| minutes.collect::<Vec<_>>());
    assert!(
        changed.is_some_and(|minutes| minutes.contains(&base)),
        "changed minute must be reported after a trimmed revision"
    );
}
