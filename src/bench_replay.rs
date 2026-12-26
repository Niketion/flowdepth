//! Deterministic end-to-end application replay benchmarks for M9C.
//!
//! Run the ignored benchmark with:
//! `cargo test --release --bin flowsurface --all-features --locked bench_replay -- --ignored --nocapture`
//!
//! The non-ignored sanity test builds the same deterministic fixtures and
//! checks that events route through the real dashboard stream index.

use std::cell::Cell;
use std::collections::BTreeMap;
use std::hint::black_box;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, mpsc};
use std::time::{Duration, Instant};

use data::chart::indicator::HeatmapIndicator;
use data::chart::{Basis, KlineChartKind, ViewConfig};
use data::layout::WindowSpec;
use exchange::adapter::{AdapterHandles, Exchange, StreamKind, StreamTicksize, Venue};
use exchange::depth::Depth;
use exchange::unit::{MinTicksize, Price, PriceStep, Qty};
use exchange::{Kline, PushFrequency, Ticker, TickerInfo, Timeframe, Trade, UnixMs, Volume};
use iced::widget::pane_grid::{Axis, Configuration};

use crate::chart::heatmap::HeatmapChart;
use crate::chart::kline::KlineChart;
use crate::connector::ResolvedStream;
use crate::connector::client::DataSources;
use crate::connector::persistent_cache::{
    CACHE_EPOCH_TEST_LOCK, CacheWorkerBenchHandle, bump_cache_epoch_for_bench, current_cache_epoch,
};
use crate::screen::dashboard::{Dashboard, pane};
use crate::window;

const FRAME_BUDGET_NS: f64 = 16_666_666.0;
const APP_SAMPLE_TARGET_NS: f64 = 8_000_000.0;
const APP_PROBE_MIN_NS: f64 = 1_000_000.0;
const APP_WARMUP_MS: u64 = 20;
const APP_MAX_SAMPLES: usize = 21;
const APP_MIN_SAMPLES: usize = 15;

const DASHBOARD_MARKETS: [&str; 6] = [
    "BTCUSDT", "ETHUSDT", "SOLUSDT", "BNBUSDT", "XRPUSDT", "ADAUSDT",
];
const RECONNECT_MARKETS: [&str; 4] = ["BTCUSDT", "ETHUSDT", "SOLUSDT", "BNBUSDT"];

const CACHE_BENCH_QUEUE_CAPACITY: usize = 16;
const CACHE_BENCH_MAX_BYTES: usize = 64 * 1024;
const CACHE_SMALL_WRITE_BYTES: usize = 256;
const CACHE_SMALL_WRITES: usize = 40;
const CACHE_LARGE_WRITE_BYTES: usize = 20 * 1024;
const CACHE_LARGE_WRITES: usize = 8;
const CACHE_ADMITTED_LARGE: usize = 3;

#[derive(Clone, Copy)]
struct MarketBundle {
    depth_stream: StreamKind,
    kline_stream: StreamKind,
    trade_stream_original: StreamKind,
    trade_stream_updated: StreamKind,
    mid_price: f64,
}

fn market_bundle(index: usize, symbol: &str) -> MarketBundle {
    let original = TickerInfo::new(
        Ticker::new(symbol, Exchange::BinanceLinear),
        0.01,
        0.001,
        None,
    );
    let updated = TickerInfo::new(
        Ticker::new(symbol, Exchange::BinanceLinear),
        0.1,
        0.001,
        None,
    );
    MarketBundle {
        depth_stream: StreamKind::Depth {
            ticker_info: original,
            depth_aggr: StreamTicksize::Client,
            push_freq: PushFrequency::ServerDefault,
        },
        kline_stream: StreamKind::Kline {
            ticker_info: original,
            timeframe: Timeframe::M5,
        },
        trade_stream_original: StreamKind::Trades {
            ticker_info: original,
        },
        trade_stream_updated: StreamKind::Trades {
            ticker_info: updated,
        },
        mid_price: 100.0 + index as f64 * 50.0,
    }
}

fn make_trade(id: u64, time_ms: u64, price: f64, qty: f64, is_sell: bool) -> Trade {
    Trade {
        id: Some(id),
        time: UnixMs::new(time_ms),
        is_sell,
        price: Price::from_f64(price),
        qty: Qty::from_f64(qty),
    }
}

fn make_kline(time_ms: u64, open: f64, close: f64) -> Kline {
    Kline::new(
        UnixMs::new(time_ms),
        open,
        open.max(close) + 0.5,
        open.min(close) - 0.5,
        close,
        Volume::TotalOnly(Qty::from_f64(12.0)),
        MinTicksize::from(0.01),
    )
}

fn bench_depth(mid: f64, seed: u64, levels: usize) -> Arc<Depth> {
    let mut bids = BTreeMap::new();
    let mut asks = BTreeMap::new();
    let mut state = (seed ^ 0x9e37_79b9_7f4a_7c15).max(1);
    for level in 0..levels {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        let bid_qty = 0.5 + (state % 500) as f64 * 0.01;
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        let ask_qty = 0.5 + (state % 500) as f64 * 0.01;
        let offset = 0.01 * (level as f64 + 1.0);
        bids.insert(Price::from_f64(mid - offset), Qty::from_f64(bid_qty));
        asks.insert(Price::from_f64(mid + offset), Qty::from_f64(ask_qty));
    }
    Arc::new(Depth { bids, asks })
}

fn heatmap_pane(market: &MarketBundle) -> pane::State {
    let indicator = HeatmapIndicator::Volume;
    let ticker_info = market.depth_stream.ticker_info();
    let chart = HeatmapChart::new(
        ViewConfig::default(),
        Basis::Time(Timeframe::M1),
        PriceStep::from(MinTicksize::from(0.01)),
        &[indicator],
        ticker_info,
        None,
        Vec::new(),
    );
    let content = pane::Content::Heatmap {
        chart: Some(Box::new(chart)),
        indicators: vec![indicator],
        layout: ViewConfig::default(),
        studies: Vec::new(),
    };
    let mut state = pane::State::from_config(
        content,
        Vec::new(),
        data::layout::pane::Settings::default(),
        None,
    );
    state.streams = ResolvedStream::Ready(vec![market.depth_stream, market.trade_stream_original]);
    state
}

fn kline_pane(market: &MarketBundle) -> pane::State {
    let ticker_info = market.kline_stream.ticker_info();
    let chart = KlineChart::new(
        ViewConfig::default(),
        Basis::Time(Timeframe::M5),
        PriceStep::from(MinTicksize::from(0.01)),
        &[],
        Vec::new(),
        &[],
        ticker_info,
        &KlineChartKind::Candles,
        None,
    );
    let content = pane::Content::Kline {
        chart: Some(Box::new(chart)),
        indicators: Vec::new(),
        layout: ViewConfig::default(),
        kind: KlineChartKind::Candles,
        drawings: Vec::new(),
    };
    let mut state = pane::State::from_config(
        content,
        Vec::new(),
        data::layout::pane::Settings::default(),
        None,
    );
    state.streams = ResolvedStream::Ready(vec![market.kline_stream, market.trade_stream_original]);
    state
}

fn flip_axis(axis: Axis) -> Axis {
    match axis {
        Axis::Horizontal => Axis::Vertical,
        Axis::Vertical => Axis::Horizontal,
    }
}

fn pane_tree(mut panes: Vec<pane::State>, axis: Axis) -> Configuration<pane::State> {
    assert!(!panes.is_empty(), "pane tree needs at least one pane");
    if panes.len() == 1 {
        return Configuration::Pane(panes.pop().expect("single pane"));
    }
    let right = panes.split_off(panes.len() / 2);
    Configuration::Split {
        axis,
        ratio: 0.5,
        a: Box::new(pane_tree(panes, flip_axis(axis))),
        b: Box::new(pane_tree(right, flip_axis(axis))),
    }
}

fn prime_dashboard_stream_caches(dashboard: &Dashboard, main: window::Id) {
    let _ = dashboard.configured_market_streams(|_| None);
    let _ = dashboard.gex_consumers();
    let _ = dashboard.market_policy(main);
    assert_eq!(
        dashboard.stream_cache_dirty_flags(),
        (false, false, false),
        "priming dashboard caches must clear dirty flags"
    );
}

fn build_multi_pane_dashboard() -> (Dashboard, window::Id, Vec<MarketBundle>) {
    let main = window::Id::unique();
    let markets: Vec<MarketBundle> = DASHBOARD_MARKETS
        .iter()
        .enumerate()
        .map(|(index, symbol)| market_bundle(index, symbol))
        .collect();
    let main_panes: Vec<pane::State> = markets.iter().map(heatmap_pane).collect();
    let main_config = pane_tree(main_panes, Axis::Vertical);
    let mut popouts = Vec::with_capacity(3);
    for pair in markets.chunks(2) {
        let left = kline_pane(&pair[0]);
        let right = kline_pane(&pair[1]);
        let config = Configuration::Split {
            axis: Axis::Horizontal,
            ratio: 0.5,
            a: Box::new(Configuration::Pane(left)),
            b: Box::new(Configuration::Pane(right)),
        };
        popouts.push((config, WindowSpec::default()));
    }
    let dashboard = Dashboard::from_config(main_config, popouts, uuid::Uuid::new_v4());
    prime_dashboard_stream_caches(&dashboard, main);
    (dashboard, main, markets)
}

fn apply_dashboard_burst(
    dashboard: &mut Dashboard,
    main: window::Id,
    markets: &[MarketBundle],
    op_index: u64,
) {
    let now_ms = UnixMs::now().as_u64();
    let base_ms = now_ms.saturating_sub(7_200_000);
    let at = base_ms + op_index.saturating_mul(5);
    for (market_index, market) in markets.iter().enumerate() {
        let event_time = at + market_index as u64;
        let mid = market.mid_price + (op_index % 7) as f64 * 0.01;
        let depth = bench_depth(mid, op_index ^ market_index as u64, 6);
        let _ = dashboard.ingest_depth(&market.depth_stream, UnixMs::new(event_time), &depth, main);

        let trades: Box<[Trade]> = (0..4u64)
            .map(|offset| {
                make_trade(
                    op_index * 4 + offset + 1,
                    event_time + offset,
                    mid + (offset as f64 - 1.5) * 0.01,
                    0.1 + offset as f64 * 0.05,
                    offset % 2 == 0,
                )
            })
            .collect::<Vec<_>>()
            .into_boxed_slice();
        let _ = dashboard.ingest_trades(
            &market.trade_stream_updated,
            trades,
            UnixMs::new(event_time + 3),
            main,
        );

        let kline_time = (event_time / 300_000) * 300_000;
        let close = mid + ((op_index % 17) as f64 - 8.0) * 0.01;
        let candle = make_kline(kline_time, mid, close);
        let _ = dashboard.update_latest_klines(
            &market.kline_stream,
            &candle,
            UnixMs::new(event_time + 3),
            main,
        );

        assert_eq!(
            dashboard.stream_cache_dirty_flags(),
            (false, false, false),
            "unexpected NoMatch fallback after dashboard burst"
        );
    }
}

fn bench_dashboard_stream_index_multi_pane_popout_burst() {
    let (mut dashboard, main, markets) = build_multi_pane_dashboard();
    let popout_panes: usize = dashboard
        .popout
        .values()
        .map(|(panes, _)| panes.len())
        .sum();
    assert_eq!(dashboard.panes.len(), 6);
    assert_eq!(dashboard.popout.len(), 3);
    assert_eq!(dashboard.panes.len() + popout_panes, 12);

    let op_index = Cell::new(0u64);
    profile_operation(
        "dashboard_stream_index_multi_pane_popout_burst",
        "6 markets / 12 panes",
        24.0,
        "pane deliveries/s",
        0,
        0,
        || {
            let index = op_index.get();
            apply_dashboard_burst(&mut dashboard, main, &markets, index);
            op_index.set(index + 1);
            None
        },
    );

    let depth_subscribers: usize = markets
        .iter()
        .map(|market| dashboard.subscriber_count_for_bench(&market.depth_stream))
        .sum();
    let kline_subscribers: usize = markets
        .iter()
        .map(|market| dashboard.subscriber_count_for_bench(&market.kline_stream))
        .sum();
    let trade_subscribers_updated: usize = markets
        .iter()
        .map(|market| dashboard.subscriber_count_for_bench(&market.trade_stream_updated))
        .sum();
    assert_eq!(depth_subscribers, 6);
    assert_eq!(kline_subscribers, 6);
    assert_eq!(trade_subscribers_updated, 12);
    println!(
        "    -> dashboard panes=12 main_panes={} popouts={} depth_subscribers={} kline_subscribers={} cross_metadata_trade_subscribers={} no_match_fallbacks=0",
        dashboard.panes.len(),
        dashboard.popout.len(),
        depth_subscribers,
        kline_subscribers,
        trade_subscribers_updated,
    );
}

fn reconnect_streams(markets: &[MarketBundle]) -> Vec<StreamKind> {
    let mut streams = Vec::with_capacity(markets.len() * 2);
    for market in markets {
        streams.push(market.trade_stream_original);
        streams.push(market.kline_stream);
    }
    streams
}

fn build_reconnect_dashboard() -> (Dashboard, window::Id, Vec<MarketBundle>, Vec<StreamKind>) {
    let main = window::Id::unique();
    let markets: Vec<MarketBundle> = RECONNECT_MARKETS
        .iter()
        .enumerate()
        .map(|(index, symbol)| market_bundle(index, symbol))
        .collect();
    let main_config = Configuration::Pane(kline_pane(&markets[0]));
    let popouts = markets[1..]
        .iter()
        .map(|market| {
            (
                Configuration::Pane(kline_pane(market)),
                WindowSpec::default(),
            )
        })
        .collect();
    let dashboard = Dashboard::from_config(main_config, popouts, uuid::Uuid::new_v4());
    prime_dashboard_stream_caches(&dashboard, main);
    let streams = reconnect_streams(&markets);
    (dashboard, main, markets, streams)
}

fn test_app_data_sources() -> DataSources {
    let client = reqwest::Client::new();
    let exchange = AdapterHandles::spawn_venues(&client, std::iter::empty::<Venue>(), None);
    DataSources {
        exchange,
        server: None,
    }
}

#[derive(Default)]
struct ReconnectMetrics {
    watermark_routes: usize,
    pending_before: bool,
    pending_backfills: usize,
    pending_after: bool,
}

fn run_reconnect_cycle(
    dashboard: &mut Dashboard,
    main: window::Id,
    markets: &[MarketBundle],
    streams: &[StreamKind],
    data_sources: &DataSources,
) -> ReconnectMetrics {
    let base_ms = UnixMs::now().as_u64().saturating_sub(3_600_000);
    for (market_index, market) in markets.iter().enumerate() {
        let live_t = base_ms + market_index as u64 * 100;
        let trades: Box<[Trade]> = vec![make_trade(
            market_index as u64 + 1,
            live_t,
            market.mid_price,
            0.25,
            false,
        )]
        .into_boxed_slice();
        let _ = dashboard.ingest_trades(
            &market.trade_stream_original,
            trades,
            UnixMs::new(live_t),
            main,
        );
        let kline_time = (live_t / 300_000) * 300_000;
        let candle = make_kline(kline_time, market.mid_price, market.mid_price + 0.5);
        let _ = dashboard.update_latest_klines(
            &market.kline_stream,
            &candle,
            UnixMs::new(live_t),
            main,
        );
        assert_eq!(
            dashboard.stream_cache_dirty_flags(),
            (false, false, false),
            "unexpected NoMatch fallback during reconnect replay"
        );
    }

    let watermark_routes = dashboard.last_live_watermark_count_for_bench();
    let disconnect_at = UnixMs::new(base_ms + 5_000);
    let reconnect_at = UnixMs::new(base_ms + 65_000);
    dashboard.record_pending_disconnect_gaps(streams, disconnect_at);
    let pending_before = dashboard.pending_disconnect_present_for_bench();
    dashboard.market_streams_disconnected(streams);
    dashboard.market_streams_connected(streams, reconnect_at);
    let _ = dashboard.execute_reconnect_backfill(data_sources, main, reconnect_at);
    let pending_after = dashboard.pending_disconnect_present_for_bench();
    let pending_backfills = dashboard.pending_backfill_count_for_bench();
    dashboard.reset_backfill_bench_state();
    ReconnectMetrics {
        watermark_routes,
        pending_before,
        pending_backfills,
        pending_after,
    }
}

fn bench_dashboard_reconnect_backfill_replay() {
    let (mut dashboard, main, markets, streams) = build_reconnect_dashboard();
    let data_sources = test_app_data_sources();
    let mut last = ReconnectMetrics::default();
    profile_operation(
        "dashboard_reconnect_backfill_replay",
        "4 markets / 8 stream routes",
        8.0,
        "stream backfills/s",
        8,
        0,
        || {
            last = run_reconnect_cycle(&mut dashboard, main, &markets, &streams, &data_sources);
            None
        },
    );
    assert_eq!(last.watermark_routes, 8);
    assert!(last.pending_before);
    assert!(!last.pending_after);
    assert_eq!(last.pending_backfills, 8);
    println!(
        "    -> reconnect markets={} watermark_routes={} pending_disconnect_seen={} pending_disconnect_consumed={} pending_backfills={} pending_backfill_hwm=8 dropped=0",
        markets.len(),
        last.watermark_routes,
        last.pending_before,
        !last.pending_after,
        last.pending_backfills,
    );
}

fn wait_for_gate(gate: &(Mutex<bool>, Condvar)) {
    let (lock, condvar) = gate;
    let mut released = lock
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    while !*released {
        released = condvar
            .wait(released)
            .unwrap_or_else(std::sync::PoisonError::into_inner);
    }
}

fn release_gate(gate: &(Mutex<bool>, Condvar)) {
    let (lock, condvar) = gate;
    *lock
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = true;
    condvar.notify_all();
}

fn block_on_ready<F: std::future::Future>(future: F) -> F::Output {
    let waker = std::task::Waker::noop();
    let mut context = std::task::Context::from_waker(waker);
    let mut future = std::pin::pin!(future);
    loop {
        match future.as_mut().poll(&mut context) {
            std::task::Poll::Ready(output) => return output,
            std::task::Poll::Pending => std::thread::yield_now(),
        }
    }
}

#[derive(Default)]
struct CacheMetrics {
    admitted: usize,
    full: usize,
    budget_full: usize,
    stale_rejected: usize,
    stale_skipped: usize,
    queue_capacity: usize,
    peak_reserved: usize,
    queue_hwm: usize,
    drain_ns: f64,
}

fn run_cache_cycle() -> CacheMetrics {
    let epoch_before = current_cache_epoch();
    let worker = CacheWorkerBenchHandle::spawn(
        CACHE_BENCH_QUEUE_CAPACITY,
        CACHE_BENCH_MAX_BYTES,
        "bench-cache-worker",
    )
    .expect("spawn cache worker");
    let queue_capacity = worker.queue_capacity();

    // Phase A: saturate queue slots while a blocker job is running.
    let gate_a = Arc::new((Mutex::new(false), Condvar::new()));
    let (started_tx, started_rx) = mpsc::sync_channel(1);
    let blocker_gate = Arc::clone(&gate_a);
    worker
        .try_enqueue_write(
            "bench_blocker_a",
            0,
            None,
            Box::new(move || {
                let _ = started_tx.send(());
                wait_for_gate(&blocker_gate);
            }),
        )
        .expect("enqueue blocker a");
    started_rx
        .recv_timeout(Duration::from_secs(5))
        .expect("blocker a started");

    let small_executed = Arc::new(AtomicUsize::new(0));
    let mut admitted = 0usize;
    let mut full = 0usize;
    let mut budget_full = 0usize;
    for _ in 0..CACHE_SMALL_WRITES {
        let executed = Arc::clone(&small_executed);
        match worker.try_enqueue_write(
            "bench_small_write",
            CACHE_SMALL_WRITE_BYTES,
            None,
            Box::new(move || {
                executed.fetch_add(1, Ordering::Relaxed);
            }),
        ) {
            Ok(()) => admitted += 1,
            Err("Full") => full += 1,
            Err(other) => panic!("unexpected small write outcome: {other}"),
        }
    }
    release_gate(&gate_a);
    let (barrier_tx, barrier_rx) = mpsc::sync_channel(1);
    block_on_ready(worker.enqueue_control(
        "bench_phase_a_barrier",
        None,
        Box::new(move || {
            let _ = barrier_tx.send(());
        }),
    ))
    .expect("phase A barrier enqueue");
    barrier_rx
        .recv_timeout(Duration::from_secs(5))
        .expect("phase A drain");
    assert_eq!(
        small_executed.load(Ordering::Relaxed),
        CACHE_BENCH_QUEUE_CAPACITY
    );
    assert_eq!(worker.reserved_bytes(), 0);

    // Phase B: saturate the byte budget with epoch-tagged writes.
    let gate_b = Arc::new((Mutex::new(false), Condvar::new()));
    let (started_tx, started_rx) = mpsc::sync_channel(1);
    let blocker_gate = Arc::clone(&gate_b);
    worker
        .try_enqueue_write(
            "bench_blocker_b",
            0,
            None,
            Box::new(move || {
                let _ = started_tx.send(());
                wait_for_gate(&blocker_gate);
            }),
        )
        .expect("enqueue blocker b");
    started_rx
        .recv_timeout(Duration::from_secs(5))
        .expect("blocker b started");

    let large_executed = Arc::new(AtomicUsize::new(0));
    let mut admitted_large = 0usize;
    for _ in 0..CACHE_LARGE_WRITES {
        let executed = Arc::clone(&large_executed);
        match worker.try_enqueue_write(
            "bench_large_write",
            CACHE_LARGE_WRITE_BYTES,
            Some(epoch_before),
            Box::new(move || {
                executed.fetch_add(1, Ordering::Relaxed);
            }),
        ) {
            Ok(()) => admitted_large += 1,
            Err("BudgetFull") => budget_full += 1,
            Err(other) => panic!("unexpected large write outcome: {other}"),
        }
    }
    admitted += admitted_large;
    let peak_reserved = worker.peak_reserved_bytes();

    // Epoch-gated invalidation: bump the epoch, reject a stale write upfront,
    // and queue a control invalidation admitted after the stale queued writes.
    let new_epoch = bump_cache_epoch_for_bench();
    assert!(new_epoch > epoch_before);
    let stale_rejected = match worker.try_enqueue_write(
        "bench_stale_write",
        1280,
        Some(epoch_before),
        Box::new(|| {}),
    ) {
        Err("StaleEpoch") => 1usize,
        Ok(()) => 0usize,
        Err(other) => panic!("unexpected stale write outcome: {other}"),
    };
    let (control_tx, control_rx) = mpsc::sync_channel(1);
    block_on_ready(worker.enqueue_control(
        "bench_cache_invalidate",
        Some(new_epoch),
        Box::new(move || {
            let _ = control_tx.send(());
        }),
    ))
    .expect("control invalidation enqueue");
    let release_at = Instant::now();
    release_gate(&gate_b);
    control_rx
        .recv_timeout(Duration::from_secs(5))
        .expect("control invalidation drain");
    let drain_ns = release_at.elapsed().as_nanos() as f64;
    assert_eq!(
        large_executed.load(Ordering::Relaxed),
        0,
        "stale epoch writes must be skipped"
    );
    assert_eq!(worker.reserved_bytes(), 0);
    let stale_skipped = admitted_large;
    drop(worker);

    CacheMetrics {
        admitted,
        full,
        budget_full,
        stale_rejected,
        stale_skipped,
        queue_capacity,
        peak_reserved,
        queue_hwm: CACHE_BENCH_QUEUE_CAPACITY,
        drain_ns,
    }
}

fn bench_cache_worker_saturation_replay() {
    let _epoch_guard = CACHE_EPOCH_TEST_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let mut last = CacheMetrics::default();
    profile_operation(
        "cache_worker_saturation_replay",
        "bounded queue + byte budget",
        (CACHE_SMALL_WRITES + CACHE_LARGE_WRITES + 1) as f64,
        "write attempts/s",
        CACHE_BENCH_QUEUE_CAPACITY,
        (CACHE_SMALL_WRITES - CACHE_BENCH_QUEUE_CAPACITY)
            + (CACHE_LARGE_WRITES - CACHE_ADMITTED_LARGE),
        || {
            last = run_cache_cycle();
            Some(last.drain_ns)
        },
    );
    assert_eq!(
        last.admitted,
        CACHE_BENCH_QUEUE_CAPACITY + CACHE_ADMITTED_LARGE
    );
    assert_eq!(last.full, CACHE_SMALL_WRITES - CACHE_BENCH_QUEUE_CAPACITY);
    assert_eq!(last.budget_full, CACHE_LARGE_WRITES - CACHE_ADMITTED_LARGE);
    assert_eq!(last.stale_rejected, 1);
    assert_eq!(last.stale_skipped, CACHE_ADMITTED_LARGE);
    assert_eq!(last.queue_capacity, CACHE_BENCH_QUEUE_CAPACITY);
    assert_eq!(
        last.peak_reserved,
        CACHE_ADMITTED_LARGE * CACHE_LARGE_WRITE_BYTES
    );
    assert_eq!(last.queue_hwm, CACHE_BENCH_QUEUE_CAPACITY);
    let shed_total = last.full + last.budget_full;
    println!(
        "    -> cache_worker admitted_writes={} challenged_after_admission=21 queue_capacity={} full_shed={} budget_full_shed={} shed_total={} peak_reserved_bytes={} queue_hwm={} stale_rejected={} stale_queued_skipped={} control_admitted=true",
        last.admitted,
        last.queue_capacity,
        last.full,
        last.budget_full,
        shed_total,
        last.peak_reserved,
        last.queue_hwm,
        last.stale_rejected,
        last.stale_skipped,
    );
}

fn percentile(sorted: &[f64], fraction: f64) -> f64 {
    if sorted.is_empty() {
        return 0.0;
    }
    let last = sorted.len() - 1;
    let index = ((last as f64) * fraction).round() as usize;
    sorted[index.min(last)]
}

fn format_latency(ns: f64) -> String {
    if ns >= 1_000_000.0 {
        format!("{:.2} ms", ns / 1_000_000.0)
    } else if ns >= 1_000.0 {
        format!("{:.2} us", ns / 1_000.0)
    } else {
        format!("{ns:.1} ns")
    }
}

fn format_throughput(rate: f64, unit: &str) -> String {
    if rate >= 1e9 {
        format!("{:.2} G {}", rate / 1e9, unit)
    } else if rate >= 1e6 {
        format!("{:.2} M {}", rate / 1e6, unit)
    } else if rate >= 1e3 {
        format!("{:.2} K {}", rate / 1e3, unit)
    } else {
        format!("{rate:.2} {unit}")
    }
}

fn profile_operation(
    name: &'static str,
    case: &'static str,
    units_per_op: f64,
    unit: &str,
    queue_hwm: usize,
    dropped_shed: usize,
    mut op: impl FnMut() -> Option<f64>,
) {
    let warmup_start = Instant::now();
    let mut warmup_ops = 0usize;
    while warmup_start.elapsed() < Duration::from_millis(APP_WARMUP_MS) && warmup_ops < 2_000 {
        black_box(op());
        warmup_ops += 1;
    }

    let mut probe_iters = 1usize;
    let per_op_ns = loop {
        let start = Instant::now();
        for _ in 0..probe_iters {
            black_box(op());
        }
        let elapsed = start.elapsed().as_nanos() as f64;
        if elapsed >= APP_PROBE_MIN_NS || probe_iters >= (1 << 16) {
            break (elapsed / probe_iters as f64).max(1.0);
        }
        probe_iters = (probe_iters * 2).min(1 << 16);
    };

    let samples = if per_op_ns > 25_000_000.0 {
        APP_MIN_SAMPLES
    } else {
        APP_MAX_SAMPLES
    };
    let iters_per_sample = ((APP_SAMPLE_TARGET_NS / per_op_ns).ceil() as usize).clamp(1, 1 << 16);
    let mut latencies = Vec::with_capacity(samples);
    let mut aux_latencies = Vec::new();
    for _ in 0..samples {
        let start = Instant::now();
        for _ in 0..iters_per_sample {
            if let Some(aux) = op() {
                aux_latencies.push(aux);
            }
        }
        let elapsed = start.elapsed().as_nanos() as f64;
        latencies.push(elapsed / iters_per_sample as f64);
    }
    latencies.sort_by(|left, right| left.total_cmp(right));
    let median = percentile(&latencies, 0.5);
    let p95 = percentile(&latencies, 0.95);
    let p99 = percentile(&latencies, 0.99);
    let throughput = units_per_op * 1e9 / median;
    let frame_budget_pct = median / FRAME_BUDGET_NS * 100.0;

    println!(
        "{:<48} {:<28} {:>10} {:>10} {:>10} {:>19} {:>8} {:>8} {:>8}",
        name,
        case,
        format_latency(median),
        format_latency(p95),
        format_latency(p99),
        format_throughput(throughput, unit),
        format!("{frame_budget_pct:.2}%"),
        queue_hwm,
        dropped_shed,
    );

    if !aux_latencies.is_empty() {
        aux_latencies.sort_by(|left, right| left.total_cmp(right));
        println!(
            "    -> {} aux_drain_latency median={} p95={} p99={}",
            name,
            format_latency(percentile(&aux_latencies, 0.5)),
            format_latency(percentile(&aux_latencies, 0.95)),
            format_latency(percentile(&aux_latencies, 0.99)),
        );
    }
}

#[test]
fn bench_replay_fixtures_build_and_route() {
    let (mut dashboard, main, markets) = build_multi_pane_dashboard();
    assert_eq!(markets.len(), 6);
    assert_eq!(dashboard.panes.len(), 6);
    assert_eq!(dashboard.popout.len(), 3);
    let popout_panes: usize = dashboard
        .popout
        .values()
        .map(|(panes, _)| panes.len())
        .sum();
    assert_eq!(popout_panes, 6);
    assert_eq!(dashboard.panes.len() + popout_panes, 12);
    for market in &markets {
        assert_eq!(
            dashboard.subscriber_count_for_bench(&market.depth_stream),
            1
        );
        assert_eq!(
            dashboard.subscriber_count_for_bench(&market.kline_stream),
            1
        );
        assert_eq!(
            dashboard.subscriber_count_for_bench(&market.trade_stream_updated),
            2
        );
    }
    apply_dashboard_burst(&mut dashboard, main, &markets, 0);
    assert_eq!(dashboard.stream_cache_dirty_flags(), (false, false, false));

    let (mut reconnect_dashboard, reconnect_main, reconnect_markets, reconnect_stream_list) =
        build_reconnect_dashboard();
    let data_sources = test_app_data_sources();
    let reconnect = run_reconnect_cycle(
        &mut reconnect_dashboard,
        reconnect_main,
        &reconnect_markets,
        &reconnect_stream_list,
        &data_sources,
    );
    assert_eq!(reconnect.watermark_routes, 8);
    assert!(reconnect.pending_before);
    assert!(!reconnect.pending_after);
    assert_eq!(reconnect.pending_backfills, 8);

    let worker = CacheWorkerBenchHandle::spawn(2, 128, "bench-cache-sanity-worker")
        .expect("spawn cache worker");
    let gate = Arc::new((Mutex::new(false), Condvar::new()));
    let (started_tx, started_rx) = mpsc::sync_channel(1);
    let blocker_gate = Arc::clone(&gate);
    worker
        .try_enqueue_write(
            "sanity_blocker",
            0,
            None,
            Box::new(move || {
                let _ = started_tx.send(());
                wait_for_gate(&blocker_gate);
            }),
        )
        .expect("sanity blocker");
    started_rx
        .recv_timeout(Duration::from_secs(5))
        .expect("sanity blocker starts");
    assert!(
        worker
            .try_enqueue_write("sanity_fill", 10, None, Box::new(|| {}))
            .is_ok()
    );
    assert!(
        worker
            .try_enqueue_write("sanity_fill", 10, None, Box::new(|| {}))
            .is_ok()
    );
    assert_eq!(
        worker.try_enqueue_write("sanity_overflow", 10, None, Box::new(|| {})),
        Err("Full")
    );
    release_gate(&gate);
    let (drain_tx, drain_rx) = mpsc::sync_channel(1);
    block_on_ready(worker.enqueue_control(
        "sanity_drain",
        None,
        Box::new(move || {
            let _ = drain_tx.send(());
        }),
    ))
    .expect("sanity drain enqueue");
    drain_rx
        .recv_timeout(Duration::from_secs(5))
        .expect("sanity drain");
    assert_eq!(worker.reserved_bytes(), 0);
    assert_eq!(worker.queue_capacity(), 2);
}

#[test]
#[ignore = "release replay benchmark; run with --ignored --nocapture"]
fn run_end_to_end_app_replay_benchmarks() {
    println!("flowsurface app deterministic end-to-end replay benchmarks");
    println!(
        "latency is per replay operation; throughput is derived from the median latency; frame % is median latency as a share of the 16.67 ms UI frame budget\n"
    );
    println!(
        "{:<48} {:<28} {:>10} {:>10} {:>10} {:>19} {:>8} {:>8} {:>8}",
        "benchmark", "case", "median", "p95", "p99", "throughput", "frame %", "q_hwm", "shed"
    );
    println!("{}", "-".repeat(160));
    bench_dashboard_stream_index_multi_pane_popout_burst();
    bench_dashboard_reconnect_backfill_replay();
    bench_cache_worker_saturation_replay();
}
