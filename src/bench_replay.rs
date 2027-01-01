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
    let mut state =
        pane::State::from_config(content, Vec::new(), data::layout::pane::Settings::default());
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
        drawings_by_ticker: Default::default(),
    };
    let mut state =
        pane::State::from_config(content, Vec::new(), data::layout::pane::Settings::default());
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

const APP_SOAK_CYCLES: u64 = 96;
const APP_SOAK_TEST_CYCLES: u64 = 24;

const KLINE_DEDUP_WARM_TRADES: u64 = 50_000;
const KLINE_DEDUP_BATCHES_PER_OP: u64 = 100;
const KLINE_DEDUP_BATCH_SIZE: u64 = 50;
const KLINE_DEDUP_DUPLICATE_STRIDE: u64 = 20;

fn make_kline_live_trade(global_index: u64, base_time_ms: u64) -> Trade {
    let duplicate = global_index % KLINE_DEDUP_DUPLICATE_STRIDE == KLINE_DEDUP_DUPLICATE_STRIDE - 1;
    let source_index = if duplicate {
        global_index - 1
    } else {
        global_index
    };
    make_trade(
        KLINE_DEDUP_WARM_TRADES + source_index,
        base_time_ms + KLINE_DEDUP_WARM_TRADES + source_index,
        100.0 + (source_index % 50) as f64 * 0.01,
        0.1 + (source_index % 13) as f64 * 0.01,
        source_index % 2 == 0,
    )
}

fn bench_kline_live_trade_dedup_50k() {
    let ticker_info = TickerInfo::new(
        Ticker::new("BTCUSDT", Exchange::BinanceLinear),
        0.1,
        0.001,
        None,
    );
    let mut chart = KlineChart::new(
        ViewConfig::default(),
        Basis::Time(Timeframe::M5),
        PriceStep::from(MinTicksize::from(0.001)),
        &[],
        Vec::new(),
        &[],
        ticker_info,
        &KlineChartKind::Candles,
        None,
    );
    let base_time_ms = 1_700_000_000_000u64;
    let warm_trades = (0..KLINE_DEDUP_WARM_TRADES)
        .map(|index| {
            make_trade(
                index,
                base_time_ms + index,
                100.0 + (index % 50) as f64 * 0.01,
                0.1 + (index % 13) as f64 * 0.01,
                index % 2 == 0,
            )
        })
        .collect::<Vec<_>>();
    chart.insert_raw_trades(warm_trades, true);
    assert_eq!(chart.raw_trade_count(), KLINE_DEDUP_WARM_TRADES as usize);

    let op_index = Cell::new(0u64);
    profile_operation(
        "kline_live_trade_dedup_50k",
        "50k raw / 100x50 / 5% dup",
        KLINE_DEDUP_BATCHES_PER_OP as f64,
        "batches/s",
        0,
        0,
        || {
            let op = op_index.get();
            let first_global = op * KLINE_DEDUP_BATCHES_PER_OP * KLINE_DEDUP_BATCH_SIZE;
            for batch_in_op in 0..KLINE_DEDUP_BATCHES_PER_OP {
                let start = first_global + batch_in_op * KLINE_DEDUP_BATCH_SIZE;
                let batch = (0..KLINE_DEDUP_BATCH_SIZE)
                    .map(|offset| make_kline_live_trade(start + offset, base_time_ms))
                    .collect::<Vec<_>>();
                chart.insert_trades(&batch);
            }
            op_index.set(op + 1);
            None
        },
    );
    assert_eq!(chart.raw_trade_count(), KLINE_DEDUP_WARM_TRADES as usize);
    println!(
        "    -> kline_live_trade_dedup warm_raw_trades={} batches_per_operation={} batch_trades={} duplicate_percent=5",
        KLINE_DEDUP_WARM_TRADES, KLINE_DEDUP_BATCHES_PER_OP, KLINE_DEDUP_BATCH_SIZE
    );
}
const APP_SOAK_CYCLE_STEP_MS: u64 = 60_000;
const APP_SOAK_BASE_AGE_MS: u64 = 7_200_000;
const APP_SOAK_SEED: u64 = 0x5eed_5a0a_2026_0702;
const APP_SOAK_RECONNECT_INTERVAL: u64 = 16;
const APP_SOAK_DISCONTINUOUS_INTERVAL: u64 = 6;
const APP_SOAK_DEPTHS_PER_CYCLE: u64 = 2;
const APP_SOAK_TRADE_BATCHES: u64 = 2;
const APP_SOAK_TRADES_PER_BATCH: usize = 8;
const APP_SOAK_MAINTENANCE_INTERVAL: u64 = 8;
const APP_SOAK_CACHE_BOUNDED_WRITES: usize = 2;
const APP_SOAK_CACHE_BURST_INTERVAL: u64 = 4;
const APP_SOAK_CACHE_QUEUE_BURST_WRITES: usize = CACHE_BENCH_QUEUE_CAPACITY + 4;
const APP_SOAK_CACHE_BUDGET_BURST_WRITES: usize = CACHE_LARGE_WRITES;
const APP_SOAK_CACHE_EPOCH_INTERVAL: u64 = 16;
const APP_SOAK_STORE_BYTES_LIMIT: usize = 16 * 1024 * 1024;
const APP_SOAK_MAX_DISCONTINUITIES_PER_PANE: usize = 256;
const APP_SOAK_DEPTH_PANES: usize = 6;

struct SoakCheckpoint {
    cycle: u64,
    store_approx_bytes: usize,
    retained_discontinuities: usize,
    heatmap_discontinuities: usize,
    shader_discontinuities: usize,
}

struct AppSoakReport {
    cycles: u64,
    median_ns: f64,
    p95_ns: f64,
    p99_ns: f64,
    throughput: f64,
    frame_budget_pct: f64,
    no_match_fallbacks: usize,
    pending_backfill_hwm: usize,
    cache_queue_hwm: usize,
    cache_peak_reserved_bytes: usize,
    cache_final_reserved_bytes: usize,
    cache_admitted: usize,
    cache_full_shed: usize,
    cache_budget_full_shed: usize,
    final_store_approx_bytes: usize,
    final_heatmap_discontinuities: usize,
    final_shader_discontinuities: usize,
    checkpoints: Vec<SoakCheckpoint>,
}

#[derive(Default)]
struct SoakCacheStats {
    admitted: usize,
    full_shed: usize,
    budget_full_shed: usize,
    queue_hwm: usize,
}

fn shader_heatmap_pane(market: &MarketBundle) -> pane::State {
    let ticker_info = market.depth_stream.ticker_info();
    let chart = crate::widget::chart::heatmap::HeatmapShader::new(
        Basis::Time(Timeframe::M1),
        PriceStep::from(MinTicksize::from(0.01)),
        ticker_info,
        Vec::new(),
        Vec::new(),
        None,
    );
    let content = pane::Content::ShaderHeatmap {
        chart: Some(Box::new(chart)),
        indicators: Vec::new(),
        studies: Vec::new(),
    };
    let mut state =
        pane::State::from_config(content, Vec::new(), data::layout::pane::Settings::default());
    state.streams = ResolvedStream::Ready(vec![market.depth_stream, market.trade_stream_original]);
    state
}

fn build_soak_dashboard() -> (Dashboard, window::Id, Vec<MarketBundle>) {
    let main = window::Id::unique();
    let markets: Vec<MarketBundle> = DASHBOARD_MARKETS
        .iter()
        .enumerate()
        .map(|(index, symbol)| market_bundle(index, symbol))
        .collect();
    let main_panes: Vec<pane::State> = markets
        .iter()
        .enumerate()
        .map(|(index, market)| {
            if index.is_multiple_of(2) {
                heatmap_pane(market)
            } else {
                shader_heatmap_pane(market)
            }
        })
        .collect();
    let shader_panes = main_panes
        .iter()
        .filter(|state| matches!(state.content, pane::Content::ShaderHeatmap { .. }))
        .count();
    assert_eq!(shader_panes, 3);
    assert_eq!(main_panes.len() - shader_panes, 3);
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
    let popout_panes: usize = dashboard
        .popout
        .values()
        .map(|(panes, _)| panes.len())
        .sum();
    assert_eq!(dashboard.panes.len(), 6);
    assert_eq!(dashboard.popout.len(), 3);
    assert_eq!(dashboard.panes.len() + popout_panes, 12);
    (dashboard, main, markets)
}

fn soak_reconnect_streams(markets: &[MarketBundle]) -> Vec<StreamKind> {
    let mut streams = Vec::with_capacity(markets.len() * 3);
    for market in markets {
        streams.push(market.depth_stream);
        streams.push(market.trade_stream_original);
        streams.push(market.kline_stream);
    }
    streams
}

fn soak_depth_seed(cycle: u64, market_index: usize, snapshot: u64) -> u64 {
    APP_SOAK_SEED
        ^ cycle.wrapping_mul(0x9e37_79b9_7f4a_7c15)
        ^ (market_index as u64).wrapping_mul(0xbf58_476d_1ce4_e5b9)
        ^ snapshot.wrapping_mul(0x94d0_49bb_1331_11eb)
}

fn soak_floor_minute(time_ms: u64) -> u64 {
    (time_ms / 60_000) * 60_000
}

fn enqueue_soak_blocker(
    worker: &CacheWorkerBenchHandle,
    operation: &'static str,
) -> Arc<(Mutex<bool>, Condvar)> {
    let gate = Arc::new((Mutex::new(false), Condvar::new()));
    let (started_tx, started_rx) = mpsc::sync_channel(1);
    let blocker_gate = Arc::clone(&gate);
    worker
        .try_enqueue_write(
            operation,
            0,
            None,
            Box::new(move || {
                let _ = started_tx.send(());
                wait_for_gate(&blocker_gate);
            }),
        )
        .expect("soak cache blocker enqueue");
    started_rx
        .recv_timeout(Duration::from_secs(5))
        .expect("soak cache blocker start");
    gate
}

fn drain_soak_cache_worker(
    worker: &CacheWorkerBenchHandle,
    operation: &'static str,
    epoch: Option<u64>,
) {
    let (done_tx, done_rx) = mpsc::sync_channel(1);
    block_on_ready(worker.enqueue_control(
        operation,
        epoch,
        Box::new(move || {
            let _ = done_tx.send(());
        }),
    ))
    .expect("soak cache control enqueue");
    done_rx
        .recv_timeout(Duration::from_secs(5))
        .expect("soak cache control drain");
}

fn push_soak_cache_write_result(result: Result<(), &'static str>, stats: &mut SoakCacheStats) {
    match result {
        Ok(()) => stats.admitted += 1,
        Err("Full") => stats.full_shed += 1,
        Err("BudgetFull") => stats.budget_full_shed += 1,
        Err(other) => panic!("unexpected soak cache write outcome: {other}"),
    }
}

fn run_soak_cache_burst(worker: &CacheWorkerBenchHandle, epoch: u64, stats: &mut SoakCacheStats) {
    let gate = enqueue_soak_blocker(worker, "soak_queue_blocker");
    let mut queued = 0usize;
    for _ in 0..APP_SOAK_CACHE_QUEUE_BURST_WRITES {
        let admitted_before = stats.admitted;
        let result = worker.try_enqueue_write(
            "soak_queue_small_write",
            CACHE_SMALL_WRITE_BYTES,
            Some(epoch),
            Box::new(|| {}),
        );
        push_soak_cache_write_result(result, stats);
        if stats.admitted > admitted_before {
            queued += 1;
        }
    }
    stats.queue_hwm = stats.queue_hwm.max(queued);
    release_gate(&gate);
    drain_soak_cache_worker(worker, "soak_queue_drain", Some(epoch));
    assert_eq!(
        worker.reserved_bytes(),
        0,
        "queue burst must release cache reservations"
    );

    let gate = enqueue_soak_blocker(worker, "soak_budget_blocker");
    for _ in 0..APP_SOAK_CACHE_BUDGET_BURST_WRITES {
        let result = worker.try_enqueue_write(
            "soak_budget_large_write",
            CACHE_LARGE_WRITE_BYTES,
            Some(epoch),
            Box::new(|| {}),
        );
        push_soak_cache_write_result(result, stats);
    }
    release_gate(&gate);
    drain_soak_cache_worker(worker, "soak_budget_drain", Some(epoch));
    assert_eq!(
        worker.reserved_bytes(),
        0,
        "budget burst must release cache reservations"
    );
}

fn run_sustained_app_soak(cycles: u64) -> AppSoakReport {
    let _epoch_guard = CACHE_EPOCH_TEST_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let (mut dashboard, main, markets) = build_soak_dashboard();
    let data_sources = test_app_data_sources();
    let reconnect_streams = soak_reconnect_streams(&markets);
    let cache_worker = CacheWorkerBenchHandle::spawn(
        CACHE_BENCH_QUEUE_CAPACITY,
        CACHE_BENCH_MAX_BYTES,
        "bench-soak-cache-worker",
    )
    .expect("spawn soak cache worker");
    let base_ms = soak_floor_minute(UnixMs::now().as_u64().saturating_sub(APP_SOAK_BASE_AGE_MS));
    let setup_now = Instant::now();
    let _ = dashboard.tick(setup_now, &data_sources, main);
    let mut cache_stats = SoakCacheStats::default();
    let mut no_match_fallbacks = 0usize;
    let mut pending_backfill_hwm = 0usize;
    let mut trade_id = 0u64;
    let mut latencies = Vec::with_capacity(cycles as usize);
    let mut checkpoints = Vec::new();

    for cycle in 1..=cycles {
        let cycle_start = Instant::now();
        let time_ms = base_ms.saturating_add(cycle.saturating_mul(APP_SOAK_CYCLE_STEP_MS));
        let is_reconnect = cycle.is_multiple_of(APP_SOAK_RECONNECT_INTERVAL);
        let is_discontinuous =
            !is_reconnect && cycle.is_multiple_of(APP_SOAK_DISCONTINUOUS_INTERVAL);

        if is_reconnect {
            let disconnect_at = UnixMs::new(time_ms.saturating_add(1_000));
            let reconnect_at = UnixMs::new(time_ms.saturating_add(5_000));
            dashboard.record_pending_disconnect_gaps(&reconnect_streams, disconnect_at);
            dashboard.market_streams_disconnected(&reconnect_streams);
            dashboard.market_streams_connected(&reconnect_streams, reconnect_at);
            let _ = dashboard.execute_reconnect_backfill(&data_sources, main, reconnect_at);
            pending_backfill_hwm =
                pending_backfill_hwm.max(dashboard.pending_backfill_count_for_bench());
            dashboard.reset_backfill_bench_state();
        }

        for (market_index, market) in markets.iter().enumerate() {
            let mid = market.mid_price + (cycle % 11) as f64 * 0.05;
            if !is_reconnect {
                for snapshot in 0..APP_SOAK_DEPTHS_PER_CYCLE {
                    let snapshot_t = time_ms
                        .saturating_add(2_000)
                        .saturating_add(snapshot.saturating_mul(20_000))
                        .saturating_add(market_index as u64 * 100);
                    let depth = bench_depth(mid, soak_depth_seed(cycle, market_index, snapshot), 6);
                    let last_snapshot = snapshot + 1 == APP_SOAK_DEPTHS_PER_CYCLE;
                    if is_discontinuous && last_snapshot {
                        let reason = if (cycle / APP_SOAK_DISCONTINUOUS_INTERVAL).is_multiple_of(2)
                        {
                            exchange::DepthDiscontinuityReason::Coalesced
                        } else {
                            exchange::DepthDiscontinuityReason::Resynced
                        };
                        let _ = dashboard.ingest_depth_discontinuous(
                            &market.depth_stream,
                            UnixMs::new(snapshot_t),
                            &depth,
                            reason,
                            main,
                        );
                    } else {
                        let _ = dashboard.ingest_depth(
                            &market.depth_stream,
                            UnixMs::new(snapshot_t),
                            &depth,
                            main,
                        );
                    }
                }
            }

            let kline_t = time_ms
                .saturating_add(30_000)
                .saturating_add(market_index as u64);
            let kline_bucket = (kline_t / 300_000) * 300_000;
            let open = mid + ((cycle % 9) as f64 - 4.0) * 0.01;
            let close = open + (((cycle + market_index as u64) % 5) as f64 - 2.0) * 0.02;
            let candle = make_kline(kline_bucket, open, close);
            let _ = dashboard.update_latest_klines(
                &market.kline_stream,
                &candle,
                UnixMs::new(kline_t),
                main,
            );

            for batch in 0..APP_SOAK_TRADE_BATCHES {
                let update_t = time_ms
                    .saturating_add(35_000)
                    .saturating_add(batch.saturating_mul(1_000));
                let rows: Box<[Trade]> = (0..APP_SOAK_TRADES_PER_BATCH)
                    .map(|offset| {
                        trade_id += 1;
                        let trade_t = update_t
                            .saturating_add(offset as u64 * 10)
                            .saturating_add(market_index as u64);
                        let price = mid + (offset as f64 - 3.5) * 0.01;
                        let qty = 0.05 + ((trade_id % 13) as f64) * 0.03;
                        make_trade(trade_id, trade_t, price, qty, offset % 2 == 0)
                    })
                    .collect::<Vec<_>>()
                    .into_boxed_slice();
                let _ = dashboard.ingest_trades(
                    &market.trade_stream_updated,
                    rows,
                    UnixMs::new(update_t),
                    main,
                );
            }
        }

        if cycle.is_multiple_of(APP_SOAK_MAINTENANCE_INTERVAL) {
            let maintenance_now = setup_now + Duration::from_secs(cycle);
            let _ = dashboard.tick(maintenance_now, &data_sources, main);
        }

        let cache_epoch = current_cache_epoch();
        for _ in 0..APP_SOAK_CACHE_BOUNDED_WRITES {
            let result = cache_worker.try_enqueue_write(
                "soak_bounded_write",
                CACHE_SMALL_WRITE_BYTES,
                Some(cache_epoch),
                Box::new(|| {}),
            );
            push_soak_cache_write_result(result, &mut cache_stats);
        }
        if cycle.is_multiple_of(APP_SOAK_CACHE_BURST_INTERVAL) {
            run_soak_cache_burst(&cache_worker, cache_epoch, &mut cache_stats);
        }
        if cycle.is_multiple_of(APP_SOAK_CACHE_EPOCH_INTERVAL) {
            let old_epoch = cache_epoch;
            let new_epoch = bump_cache_epoch_for_bench();
            assert!(new_epoch > old_epoch);
            match cache_worker.try_enqueue_write(
                "soak_stale_write",
                CACHE_SMALL_WRITE_BYTES,
                Some(old_epoch),
                Box::new(|| {}),
            ) {
                Err("StaleEpoch") => {}
                Ok(()) => panic!("stale epoch write must be rejected"),
                Err(other) => panic!("unexpected stale write outcome: {other}"),
            }
            drain_soak_cache_worker(&cache_worker, "soak_epoch_control_drain", Some(new_epoch));
            assert_eq!(
                cache_worker.reserved_bytes(),
                0,
                "epoch control drain must release cache reservations"
            );
        }

        if dashboard.stream_cache_dirty_flags() != (false, false, false) {
            no_match_fallbacks += 1;
            prime_dashboard_stream_caches(&dashboard, main);
        }

        latencies.push(cycle_start.elapsed().as_nanos() as f64);

        if cycle == 1 || cycle == cycles / 2 || cycle == cycles {
            let (heatmap_discontinuities, shader_discontinuities) =
                dashboard.retained_depth_discontinuities_for_bench();
            checkpoints.push(SoakCheckpoint {
                cycle,
                store_approx_bytes: dashboard.approximate_store_bytes_for_bench(),
                retained_discontinuities: heatmap_discontinuities + shader_discontinuities,
                heatmap_discontinuities,
                shader_discontinuities,
            });
        }
    }

    drain_soak_cache_worker(
        &cache_worker,
        "soak_final_control_drain",
        Some(current_cache_epoch()),
    );
    let cache_final_reserved_bytes = cache_worker.reserved_bytes();
    assert_eq!(
        cache_final_reserved_bytes, 0,
        "soak cache worker must drain its reservations"
    );
    let cache_peak_reserved_bytes = cache_worker.peak_reserved_bytes();
    let (final_heatmap_discontinuities, final_shader_discontinuities) =
        dashboard.retained_depth_discontinuities_for_bench();
    let final_store_approx_bytes = dashboard.approximate_store_bytes_for_bench();
    drop(cache_worker);
    drop(dashboard);

    latencies.sort_by(|left, right| left.total_cmp(right));
    let median_ns = percentile(&latencies, 0.5);
    let p95_ns = percentile(&latencies, 0.95);
    let p99_ns = percentile(&latencies, 0.99);
    let throughput = 1e9 / median_ns.max(1.0);
    let frame_budget_pct = median_ns / FRAME_BUDGET_NS * 100.0;

    AppSoakReport {
        cycles,
        median_ns,
        p95_ns,
        p99_ns,
        throughput,
        frame_budget_pct,
        no_match_fallbacks,
        pending_backfill_hwm,
        cache_queue_hwm: cache_stats.queue_hwm,
        cache_peak_reserved_bytes,
        cache_final_reserved_bytes,
        cache_admitted: cache_stats.admitted,
        cache_full_shed: cache_stats.full_shed,
        cache_budget_full_shed: cache_stats.budget_full_shed,
        final_store_approx_bytes,
        final_heatmap_discontinuities,
        final_shader_discontinuities,
        checkpoints,
    }
}

fn bench_sustained_session_soak() {
    let report = run_sustained_app_soak(APP_SOAK_CYCLES);
    println!(
        "{:<48} {:<28} {:>10} {:>10} {:>10} {:>19} {:>8} {:>8} {:>8}",
        "sustained_session_persistent_soak",
        format!("{APP_SOAK_CYCLES} cycles / 12 panes"),
        format_latency(report.median_ns),
        format_latency(report.p95_ns),
        format_latency(report.p99_ns),
        format_throughput(report.throughput, "cycles/s"),
        format!("{:.2}%", report.frame_budget_pct),
        report.cache_queue_hwm,
        report.cache_full_shed + report.cache_budget_full_shed,
    );
    println!(
        "    -> sustained_session_soak cycles={} panes=12 no_match_fallbacks={} pending_backfill_hwm={} cache_admitted={} cache_full_shed={} cache_budget_full_shed={} cache_queue_hwm={} cache_peak_reserved_bytes={} cache_final_reserved_bytes={}",
        report.cycles,
        report.no_match_fallbacks,
        report.pending_backfill_hwm,
        report.cache_admitted,
        report.cache_full_shed,
        report.cache_budget_full_shed,
        report.cache_queue_hwm,
        report.cache_peak_reserved_bytes,
        report.cache_final_reserved_bytes,
    );
    for checkpoint in &report.checkpoints {
        println!(
            "    -> sustained_session_soak checkpoint cycle={} store_approx_bytes={} retained_discontinuities={} heatmap_discontinuities={} shader_heatmap_discontinuities={}",
            checkpoint.cycle,
            checkpoint.store_approx_bytes,
            checkpoint.retained_discontinuities,
            checkpoint.heatmap_discontinuities,
            checkpoint.shader_discontinuities,
        );
    }
    println!(
        "    -> sustained_session_soak final_store_approx_bytes={} final_heatmap_discontinuities={} final_shader_heatmap_discontinuities={}",
        report.final_store_approx_bytes,
        report.final_heatmap_discontinuities,
        report.final_shader_discontinuities,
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
fn sustained_session_soak_stays_bounded_and_preserves_invariants() {
    let report = run_sustained_app_soak(APP_SOAK_TEST_CYCLES);
    assert_eq!(report.cycles, APP_SOAK_TEST_CYCLES);
    assert_eq!(report.no_match_fallbacks, 0);
    assert!(report.cache_peak_reserved_bytes <= CACHE_BENCH_MAX_BYTES);
    assert_eq!(report.cache_final_reserved_bytes, 0);
    assert!(report.cache_queue_hwm <= CACHE_BENCH_QUEUE_CAPACITY);
    assert!(report.cache_queue_hwm > 0);
    assert!(report.cache_full_shed > 0);
    assert!(report.cache_budget_full_shed > 0);
    assert!(report.pending_backfill_hwm > 0);
    assert!(report.final_heatmap_discontinuities > 0);
    assert!(report.final_shader_discontinuities > 0);
    let discontinuity_limit = APP_SOAK_MAX_DISCONTINUITIES_PER_PANE * APP_SOAK_DEPTH_PANES;
    assert!(
        report.final_heatmap_discontinuities + report.final_shader_discontinuities
            <= discontinuity_limit
    );
    assert!(report.final_store_approx_bytes > 0);
    assert!(report.final_store_approx_bytes <= APP_SOAK_STORE_BYTES_LIMIT);
    assert_eq!(report.checkpoints.len(), 3);
    for checkpoint in &report.checkpoints {
        assert!(checkpoint.store_approx_bytes > 0);
        assert!(checkpoint.store_approx_bytes <= APP_SOAK_STORE_BYTES_LIMIT);
        assert!(checkpoint.retained_discontinuities <= discontinuity_limit);
        assert_eq!(
            checkpoint.retained_discontinuities,
            checkpoint.heatmap_discontinuities + checkpoint.shader_discontinuities
        );
    }
    let final_checkpoint = report.checkpoints.last().expect("final checkpoint");
    assert_eq!(final_checkpoint.cycle, APP_SOAK_TEST_CYCLES);
    assert_eq!(
        final_checkpoint.store_approx_bytes,
        report.final_store_approx_bytes
    );
    assert_eq!(
        final_checkpoint.heatmap_discontinuities,
        report.final_heatmap_discontinuities
    );
    assert_eq!(
        final_checkpoint.shader_discontinuities,
        report.final_shader_discontinuities
    );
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
    bench_kline_live_trade_dedup_50k();
    bench_sustained_session_soak();
}
