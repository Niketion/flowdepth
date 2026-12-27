//! Deterministic release replay benchmarks for M9C end-to-end data workloads.
//!
//! The benchmark uses a local zero-dependency timing harness, a counting global
//! allocator (per-operation allocations, allocated bytes, peak live heap delta
//! and steady-state live heap delta) and deterministic seeded workloads. It only
//! uses public `flowsurface_data` and `flowsurface_exchange` APIs so the same
//! workload file can be evaluated against older revisions where supported.

use std::alloc::{GlobalAlloc, Layout, System};
use std::collections::BTreeMap;
use std::hint::black_box;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use exchange::adapter::{Exchange, MarketKind, StreamKind, StreamTicksize};
use exchange::depth::Depth;
use exchange::options::{
    OptionInstrument, OptionMarketPoint, OptionRight, OptionsProvider, OptionsUnderlying,
    RawOptionChainSnapshot, RawOptionContractSnapshot,
};
use exchange::orderflow::{
    AggressorSide, BookContinuity, BookDeltaEvent, BookLevelDelta, NormalizedTradeEvent,
    OrderFlowDataQuality, OrderFlowEvent,
};
use exchange::unit::{MinQtySize, MinTicksize, Price, PriceStep, Qty};
use exchange::{Kline, PushFrequency, Ticker, TickerInfo, Timeframe, Trade, UnixMs, Volume};
use flowsurface_data::chart::gex::{Config as GexConfig, calculate_gex_at};
use flowsurface_data::chart::heatmap::{CoalesceKind, HistoricalDepth};
use flowsurface_data::orderflow::iceberg::{BinanceIcebergDetector, IcebergDetectorConfig};
use flowsurface_data::store::{
    CandleChange, DepthCursor, DepthRetention, DepthSubscription, LiveTradeCursor, TickerStore,
};
use rustc_hash::{FxHashMap, FxHashSet};

const TARGET_SAMPLE_NS: f64 = 8_000_000.0;
const PROBE_MIN_NS: f64 = 1_000_000.0;
const MAX_SAMPLES: usize = 21;
const MIN_SAMPLES: usize = 15;
const WARMUP_MS: u64 = 25;

static ALLOC_CALLS: AtomicU64 = AtomicU64::new(0);
static ALLOC_BYTES: AtomicU64 = AtomicU64::new(0);
static LIVE_BYTES: AtomicUsize = AtomicUsize::new(0);
static PEAK_BYTES: AtomicUsize = AtomicUsize::new(0);

struct CountingAllocator;

unsafe impl GlobalAlloc for CountingAllocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        if layout.size() == 0 {
            return std::ptr::NonNull::dangling().as_ptr();
        }
        let ptr = unsafe { System.alloc(layout) };
        if !ptr.is_null() {
            record_alloc(layout.size());
        }
        ptr
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        if layout.size() == 0 {
            return std::ptr::NonNull::dangling().as_ptr();
        }
        let ptr = unsafe { System.alloc_zeroed(layout) };
        if !ptr.is_null() {
            record_alloc(layout.size());
        }
        ptr
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        if layout.size() == 0 {
            return;
        }
        LIVE_BYTES.fetch_sub(layout.size(), Ordering::Relaxed);
        unsafe { System.dealloc(ptr, layout) }
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        let new_ptr = unsafe { System.realloc(ptr, layout, new_size) };
        if !new_ptr.is_null() {
            ALLOC_CALLS.fetch_add(1, Ordering::Relaxed);
            ALLOC_BYTES.fetch_add(new_size as u64, Ordering::Relaxed);
            let old_size = layout.size();
            if new_size >= old_size {
                record_live_growth(new_size - old_size);
            } else {
                LIVE_BYTES.fetch_sub(old_size - new_size, Ordering::Relaxed);
            }
        }
        new_ptr
    }
}

#[global_allocator]
static GLOBAL_ALLOCATOR: CountingAllocator = CountingAllocator;

fn record_alloc(size: usize) {
    ALLOC_CALLS.fetch_add(1, Ordering::Relaxed);
    ALLOC_BYTES.fetch_add(size as u64, Ordering::Relaxed);
    record_live_growth(size);
}

fn record_live_growth(size: usize) {
    let live = LIVE_BYTES.fetch_add(size, Ordering::Relaxed) + size;
    PEAK_BYTES.fetch_max(live, Ordering::Relaxed);
}

fn reset_peak() {
    PEAK_BYTES.store(LIVE_BYTES.load(Ordering::Relaxed), Ordering::Relaxed);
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

fn format_bytes(bytes: f64) -> String {
    if bytes >= 1024.0 * 1024.0 {
        format!("{:.2} MiB", bytes / (1024.0 * 1024.0))
    } else if bytes >= 1024.0 {
        format!("{:.2} KiB", bytes / 1024.0)
    } else {
        format!("{bytes:.0} B")
    }
}

fn format_signed_bytes(delta: i64) -> String {
    if delta == 0 {
        "0 B".to_string()
    } else if delta > 0 {
        format!("+{}", format_bytes(delta as f64))
    } else {
        format!("-{}", format_bytes((-delta) as f64))
    }
}

struct ReportMetrics {
    median_ns: f64,
    p95_ns: f64,
    p99_ns: f64,
    throughput: f64,
    allocs_per_op: f64,
    alloc_bytes_per_op: f64,
    peak_live_delta: usize,
    steady_live_delta: i64,
}

/// Runs a deterministic workload with warmup, adaptive calibration, `samples`
/// timed samples and a single allocation-accounting pass.
fn report(
    benchmark: &str,
    case: &str,
    units_per_op: f64,
    unit: &str,
    mut op: impl FnMut(),
) -> ReportMetrics {
    let warmup_start = Instant::now();
    let mut warmup_ops = 0usize;
    while warmup_start.elapsed() < Duration::from_millis(WARMUP_MS) && warmup_ops < 2_000 {
        op();
        warmup_ops += 1;
    }

    let mut probe_iters = 1usize;
    let per_op_ns = loop {
        let start = Instant::now();
        for _ in 0..probe_iters {
            op();
        }
        let elapsed = start.elapsed().as_nanos() as f64;
        if elapsed >= PROBE_MIN_NS || probe_iters >= (1 << 16) {
            break (elapsed / probe_iters as f64).max(1.0);
        }
        probe_iters = (probe_iters * 2).min(1 << 16);
    };

    let samples = if per_op_ns > 25_000_000.0 {
        MIN_SAMPLES
    } else {
        MAX_SAMPLES
    };
    let iters_per_sample = ((TARGET_SAMPLE_NS / per_op_ns).ceil() as usize).clamp(1, 1 << 16);

    let mut latencies = Vec::with_capacity(samples);
    for _ in 0..samples {
        let start = Instant::now();
        for _ in 0..iters_per_sample {
            op();
        }
        let elapsed = start.elapsed().as_nanos() as f64;
        latencies.push(elapsed / iters_per_sample as f64);
    }
    latencies.sort_by(|left, right| left.total_cmp(right));

    let base_live = LIVE_BYTES.load(Ordering::Relaxed);
    reset_peak();
    let calls_before = ALLOC_CALLS.load(Ordering::Relaxed);
    let bytes_before = ALLOC_BYTES.load(Ordering::Relaxed);
    op();
    let alloc_calls = ALLOC_CALLS.load(Ordering::Relaxed) - calls_before;
    let alloc_bytes = ALLOC_BYTES.load(Ordering::Relaxed) - bytes_before;
    let after_live = LIVE_BYTES.load(Ordering::Relaxed);
    let peak_live_delta = PEAK_BYTES.load(Ordering::Relaxed).saturating_sub(base_live);
    let steady_live_delta = after_live as i64 - base_live as i64;

    let median = percentile(&latencies, 0.5);
    let p95 = percentile(&latencies, 0.95);
    let p99 = percentile(&latencies, 0.99);
    let throughput = units_per_op * 1e9 / median;
    let frame_budget_pct = median / 16_666_666.0 * 100.0;

    println!(
        "{:<28} {:<26} {:>10} {:>10} {:>10} {:>15} {:>8} {:>9} {:>11} {:>11} {:>11}",
        benchmark,
        case,
        format_latency(median),
        format_latency(p95),
        format_latency(p99),
        format_throughput(throughput, unit),
        format!("{frame_budget_pct:.2}%"),
        alloc_calls,
        format_bytes(alloc_bytes as f64),
        format_bytes(peak_live_delta as f64),
        format_signed_bytes(steady_live_delta),
    );

    ReportMetrics {
        median_ns: median,
        p95_ns: p95,
        p99_ns: p99,
        throughput,
        allocs_per_op: alloc_calls as f64,
        alloc_bytes_per_op: alloc_bytes as f64,
        peak_live_delta,
        steady_live_delta,
    }
}

fn print_header(title: &str) {
    println!("{title}");
    println!(
        "latency is per operation; throughput is derived from the median latency; frame % is median latency as a share of the 16.67 ms UI frame budget; heap columns are per-operation deltas\n"
    );
    println!(
        "{:<28} {:<26} {:>10} {:>10} {:>10} {:>15} {:>8} {:>9} {:>11} {:>11} {:>11}",
        "benchmark",
        "case",
        "median",
        "p95",
        "p99",
        "throughput",
        "frame %",
        "allocs/op",
        "alloc B/op",
        "peak Δ",
        "steady Δ"
    );
    println!("{}", "-".repeat(172));
}

/// Small deterministic PRNG (xorshift64) for repeatable workloads.
struct XorShift64(u64);

impl XorShift64 {
    fn new(seed: u64) -> Self {
        Self(seed.max(1))
    }

    fn next_u64(&mut self) -> u64 {
        let mut value = self.0;
        value ^= value << 13;
        value ^= value >> 7;
        value ^= value << 17;
        self.0 = value;
        value
    }

    fn range(&mut self, upper: u64) -> u64 {
        self.next_u64() % upper
    }
}

struct MarketFixture {
    ticker_info: TickerInfo,
    depth_subscription: DepthSubscription,
    trade_stream: StreamKind,
    mid: f64,
}

fn market_fixture(index: usize, symbol: &str) -> MarketFixture {
    let exchange = if index.is_multiple_of(2) {
        Exchange::BinanceLinear
    } else {
        Exchange::BybitLinear
    };
    let ticker_info = TickerInfo::new(Ticker::new(symbol, exchange), 0.01, 0.001, None);
    let depth_subscription = DepthSubscription {
        ticker_info,
        depth_aggr: StreamTicksize::Client,
        push_freq: PushFrequency::ServerDefault,
    };
    MarketFixture {
        ticker_info,
        depth_subscription,
        trade_stream: StreamKind::Trades { ticker_info },
        mid: 100.0 + index as f64 * 25.0,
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
        Volume::BuySell(Qty::from_f64(3.0), Qty::from_f64(2.0)),
        MinTicksize::from(0.01),
    )
}

fn build_depth(rng: &mut XorShift64, mid: f64, levels: usize) -> Depth {
    let mut bids = BTreeMap::new();
    let mut asks = BTreeMap::new();
    for level in 0..levels {
        let offset = 0.01 * (level as f64 + 1.0);
        let bid_price = Price::from_f64(mid - offset);
        let ask_price = Price::from_f64(mid + offset);
        let bid_qty = Qty::from_f64(1.0 + rng.range(500) as f64 * 0.02);
        let ask_qty = Qty::from_f64(1.0 + rng.range(500) as f64 * 0.02);
        bids.insert(bid_price, bid_qty);
        asks.insert(ask_price, ask_qty);
    }
    Depth { bids, asks }
}

fn floor_minute(now_ms: u64) -> u64 {
    (now_ms / 60_000) * 60_000
}

const BURST_MARKET_SYMBOLS: [&str; 8] = [
    "BTCUSDT", "ETHUSDT", "SOLUSDT", "BNBUSDT", "XRPUSDT", "ADAUSDT", "AVAXUSDT", "DOGEUSDT",
];
const BURST_ROUNDS: usize = 32;
const BURST_HISTORY_BARS: usize = 60;
const BURST_TRADES_PER_BATCH: usize = 4;

fn bench_ticker_store_multi_market_burst() {
    let markets: Vec<MarketFixture> = BURST_MARKET_SYMBOLS
        .iter()
        .enumerate()
        .map(|(index, symbol)| market_fixture(index, symbol))
        .collect();
    let now_ms = UnixMs::now().as_u64();
    let base_ms = floor_minute(now_ms.saturating_sub(600_000));
    let events_per_op = (markets.len() * BURST_ROUNDS * 3) as f64;

    report(
        "ticker_store_multi_market_burst",
        "8 markets interleaved",
        events_per_op,
        "events/s",
        || {
            let mut store = TickerStore::default();
            let tickers: FxHashSet<TickerInfo> =
                markets.iter().map(|market| market.ticker_info).collect();
            store.set_historical_trade_tickers(tickers.clone());
            store.set_heatmap_trades(tickers);
            let mut active_depths = FxHashMap::default();
            for market in &markets {
                active_depths.insert(market.depth_subscription, DepthRetention::Heatmap);
                store.stream_connected(&market.trade_stream, UnixMs::new(base_ms));
                let mut history = Vec::with_capacity(BURST_HISTORY_BARS);
                for bar in 0..BURST_HISTORY_BARS {
                    let offset = (BURST_HISTORY_BARS - 1 - bar) as u64;
                    let time = base_ms - offset * 60_000;
                    let open = market.mid + (bar % 7) as f64 * 0.05;
                    let close = open + ((bar % 5) as f64 - 2.0) * 0.03;
                    history.push(make_kline(time, open, close));
                }
                store.insert_kline_batch(market.ticker_info, Timeframe::M1, &history);
            }
            store.set_depth_subscriptions(active_depths);

            let mut rng = XorShift64::new(0x6d75_6c74_6900_0001);
            let mut trade_id = 1u64;
            for round in 0..BURST_ROUNDS {
                for (market_index, market) in markets.iter().enumerate() {
                    let at = base_ms + (round as u64) * 100 + market_index as u64;
                    let depth = Arc::new(build_depth(&mut rng, market.mid, 6));
                    store.insert_depth(market.depth_subscription, depth, UnixMs::new(at));

                    let trades: Vec<Trade> = (0..BURST_TRADES_PER_BATCH)
                        .map(|trade_index| {
                            trade_id += 1;
                            let price = market.mid + ((rng.range(9) as f64) - 4.0) * 0.01;
                            let qty = 0.01 + rng.range(200) as f64 * 0.01;
                            make_trade(
                                trade_id,
                                at + trade_index as u64,
                                price,
                                qty,
                                rng.range(2) == 0,
                            )
                        })
                        .collect();
                    store.push_trades(market.ticker_info, trades.into_boxed_slice());

                    let bucket = base_ms + ((round as u64) / 4) * 60_000;
                    let open = market.mid + (round % 9) as f64 * 0.02;
                    let close = open + ((round % 5) as f64 - 2.0) * 0.01;
                    store.upsert_live_kline(
                        market.ticker_info,
                        Timeframe::M1,
                        make_kline(bucket, open, close),
                    );
                }
            }

            let mut read_trades = 0usize;
            let mut read_depth_updates = 0usize;
            let mut read_bars = 0usize;
            for market in &markets {
                let mut cursor = LiveTradeCursor::default();
                read_trades += store
                    .live_trades(market.ticker_info, &mut cursor)
                    .map(|(_, rows)| rows.len())
                    .sum::<usize>();
                let repeated = store.live_trades(market.ticker_info, &mut cursor).count();
                black_box(repeated);

                if let Some(history) = store.depth_history(market.depth_subscription) {
                    let mut depth_cursor = DepthCursor::default();
                    let _ = history.changes(&mut depth_cursor);
                    let changes = history.changes(&mut depth_cursor);
                    let updates = history.updates_after(0).count();
                    read_depth_updates += updates;
                    black_box(changes);
                }

                if let Some(candles) = store.candles(market.ticker_info, Timeframe::M1) {
                    read_bars += candles.bars().count();
                }
                let mut cached = None;
                let change: CandleChange =
                    store.refresh_candles(market.ticker_info, Timeframe::M1, &mut cached);
                black_box(change);
                read_bars += cached.map_or(0, |candles| candles.bars().count());
            }
            black_box((read_trades, read_depth_updates, read_bars));
        },
    );
}

const RECONNECT_MARKETS: [&str; 4] = ["BTCUSDT", "ETHUSDT", "SOLUSDT", "BNBUSDT"];
const RECONNECT_LIVE_BATCHES: usize = 4;
const RECONNECT_TRADES_PER_BATCH: usize = 8;
const RECONNECT_HISTORY_ROWS: usize = 256;

fn bench_ticker_store_reconnect_backfill() {
    let markets: Vec<MarketFixture> = RECONNECT_MARKETS
        .iter()
        .enumerate()
        .map(|(index, symbol)| market_fixture(index, symbol))
        .collect();
    let now_ms = UnixMs::now().as_u64();
    let base_ms = floor_minute(now_ms.saturating_sub(900_000));
    let rows_per_market =
        RECONNECT_HISTORY_ROWS + RECONNECT_LIVE_BATCHES * RECONNECT_TRADES_PER_BATCH * 2;
    let units_per_op = (markets.len() * rows_per_market) as f64;

    report(
        "ticker_store_reconnect_backfill",
        "4 markets gap repair",
        units_per_op,
        "trades/s",
        || {
            let mut store = TickerStore::default();
            let tickers: FxHashSet<TickerInfo> =
                markets.iter().map(|market| market.ticker_info).collect();
            store.set_historical_trade_tickers(tickers);

            let mut trade_id = 1u64;
            let mut delivered_total = 0usize;
            for (market_index, market) in markets.iter().enumerate() {
                let join_time = base_ms + market_index as u64 * 100;
                store.stream_connected(&market.trade_stream, UnixMs::new(join_time));

                for batch in 0..RECONNECT_LIVE_BATCHES {
                    let start = join_time + 10_000 + batch as u64 * 1_000;
                    let rows: Vec<Trade> = (0..RECONNECT_TRADES_PER_BATCH)
                        .map(|index| {
                            trade_id += 1;
                            make_trade(
                                trade_id,
                                start + index as u64 * 10,
                                market.mid + index as f64 * 0.01,
                                0.1 + index as f64 * 0.01,
                                index.is_multiple_of(2),
                            )
                        })
                        .collect();
                    store.push_trades(market.ticker_info, rows.into_boxed_slice());
                }

                let last_live = join_time
                    + 10_000
                    + (RECONNECT_LIVE_BATCHES as u64 - 1) * 1_000
                    + (RECONNECT_TRADES_PER_BATCH as u64 - 1) * 10;
                store.stream_disconnected(&market.trade_stream);
                let reconnect_time = last_live + 60_000;
                store.stream_connected(&market.trade_stream, UnixMs::new(reconnect_time));
                let dispatched = store.live_trade_cursor();

                for batch in 0..RECONNECT_LIVE_BATCHES {
                    let start = reconnect_time + 1_000 + batch as u64 * 1_000;
                    let rows: Vec<Trade> = (0..RECONNECT_TRADES_PER_BATCH)
                        .map(|index| {
                            trade_id += 1;
                            make_trade(
                                trade_id,
                                start + index as u64 * 10,
                                market.mid + index as f64 * 0.01,
                                0.1 + index as f64 * 0.01,
                                index % 2 == 1,
                            )
                        })
                        .collect();
                    store.push_trades(market.ticker_info, rows.into_boxed_slice());
                }

                let history_from = last_live + 1;
                let history: Vec<Trade> = (0..RECONNECT_HISTORY_ROWS)
                    .map(|index| {
                        trade_id += 1;
                        let time = history_from + index as u64 * 200;
                        let price = market.mid + ((index % 11) as f64 - 5.0) * 0.01;
                        make_trade(
                            trade_id,
                            time,
                            price,
                            0.2 + (index % 7) as f64 * 0.03,
                            index.is_multiple_of(2),
                        )
                    })
                    .collect();
                store.insert_trade_history(
                    market.ticker_info,
                    UnixMs::new(history_from),
                    UnixMs::new(reconnect_time),
                    history,
                    dispatched,
                );

                let mut cursor = dispatched;
                let delivered: usize = store
                    .live_trades(market.ticker_info, &mut cursor)
                    .map(|(_, rows)| rows.len())
                    .sum();
                let delivered_again = store.live_trades(market.ticker_info, &mut cursor).count();
                delivered_total += delivered;
                let coverage = store.has_live_trade_coverage(market.ticker_info);
                let gap = store.first_fetchable_trade_gap(
                    market.ticker_info,
                    UnixMs::new(reconnect_time.saturating_sub(600_000)),
                    UnixMs::new(reconnect_time + 10_000),
                );
                let revision = store.trade_revision(market.ticker_info);
                let anchor = revision.tail().unwrap_or_default();
                let sliced: usize = store
                    .trade_slices_from(market.ticker_info, anchor)
                    .map(|rows| rows.len())
                    .sum();
                black_box((delivered_again, coverage, gap, revision, sliced));
                store.stream_disconnected(&market.trade_stream);
            }
            black_box(delivered_total);
        },
    );
}

const ICEBERG_BASE_MS: u64 = 1_800_000_000_000;

struct IcebergReplayBuilder {
    ticker_info: TickerInfo,
    bid: Price,
    ask: Price,
    bid_qty: Qty,
    ask_qty: Qty,
    update_id: u64,
    trade_id: u64,
    time_ms: u64,
    events: Vec<OrderFlowEvent>,
    resyncs: usize,
    gaps: usize,
}

impl IcebergReplayBuilder {
    fn new(ticker_info: TickerInfo, base_ms: u64) -> Self {
        Self {
            ticker_info,
            bid: Price::from_f64(100.0),
            ask: Price::from_f64(100.01),
            bid_qty: Qty::from_f64(10.0),
            ask_qty: Qty::from_f64(10.0),
            update_id: 1,
            trade_id: 1,
            time_ms: base_ms,
            events: Vec::new(),
            resyncs: 0,
            gaps: 0,
        }
    }

    fn delta(&mut self, continuity: BookContinuity) {
        self.time_ms += 100;
        let update_id = self.update_id;
        self.update_id += 1;
        let previous_bid = if continuity == BookContinuity::SnapshotBoundary {
            Qty::ZERO
        } else {
            self.bid_qty
        };
        let previous_ask = previous_bid;
        self.events.push(OrderFlowEvent::BookDelta(BookDeltaEvent {
            ticker_info: self.ticker_info,
            exchange_time: UnixMs::new(self.time_ms),
            transaction_time: None,
            receive_time: UnixMs::new(self.time_ms),
            first_update_id: update_id,
            final_update_id: update_id,
            previous_final_update_id: None,
            bids: Box::new([BookLevelDelta {
                price: self.bid,
                previous_qty: previous_bid,
                current_qty: self.bid_qty,
            }]),
            asks: Box::new([BookLevelDelta {
                price: self.ask,
                previous_qty: previous_ask,
                current_qty: self.ask_qty,
            }]),
            continuity,
        }));
    }

    fn trade(&mut self, price: Price, quantity: f64, aggressor: AggressorSide) {
        self.time_ms += 100;
        let trade_id = self.trade_id;
        self.trade_id += 1;
        self.events
            .push(OrderFlowEvent::Trade(NormalizedTradeEvent {
                ticker_info: self.ticker_info,
                event_time: UnixMs::new(self.time_ms),
                trade_time: UnixMs::new(self.time_ms),
                receive_time: UnixMs::new(self.time_ms),
                trade_id,
                price,
                quantity: Qty::from_f64(quantity),
                aggressor,
            }));
    }

    fn gap(&mut self) {
        self.time_ms += 100;
        self.gaps += 1;
        self.events.push(OrderFlowEvent::Quality {
            ticker_info: self.ticker_info,
            at: UnixMs::new(self.time_ms),
            quality: OrderFlowDataQuality::Gap,
        });
    }

    fn session(&mut self, refills: usize) {
        self.resyncs += 1;
        self.delta(BookContinuity::SnapshotBoundary);
        for _ in 0..12 {
            self.delta(BookContinuity::Continuous);
            self.trade(self.bid, 1.0, AggressorSide::Sell);
        }
        for _ in 0..refills {
            self.trade(self.bid, 6.0, AggressorSide::Sell);
            self.delta(BookContinuity::Continuous);
        }
    }

    fn finish(self) -> (Vec<OrderFlowEvent>, usize, usize) {
        (self.events, self.gaps, self.resyncs)
    }
}

fn build_iceberg_replay(ticker_info: TickerInfo) -> (Vec<OrderFlowEvent>, usize, usize) {
    let mut builder = IcebergReplayBuilder::new(ticker_info, ICEBERG_BASE_MS);
    builder.session(8);
    builder.gap();
    builder.session(8);
    builder.gap();
    builder.session(8);
    builder.finish()
}

fn bench_orderflow_iceberg_replay() {
    let ticker_info = TickerInfo::new(
        Ticker::new("BTCUSDT", Exchange::BinanceLinear),
        0.01,
        0.001,
        None,
    );
    let (events, gap_total, resync_total) = build_iceberg_replay(ticker_info);
    let event_count = events.len() as f64;
    let mut emitted_total = 0usize;

    report(
        "orderflow_iceberg_replay",
        "gap + snapshot resync",
        event_count,
        "events/s",
        || {
            let (events, _gaps, _resyncs) = build_iceberg_replay(ticker_info);
            let config = IcebergDetectorConfig {
                enabled: true,
                reorder_window_ms: 50,
                minimum_refill_count: 3,
                minimum_executed_to_displayed: 2.5,
                minimum_refill_ratio: 0.5,
                maximum_adverse_ticks: 1,
                minimum_score: 70,
                show_weak_candidates: true,
                ..IcebergDetectorConfig::default()
            };
            let mut detector = BinanceIcebergDetector::new(
                ticker_info,
                PriceStep::from(MinTicksize::from(0.01)),
                config,
            )
            .expect("binance linear detector");
            let mut emitted = 0usize;
            for event in events {
                emitted += detector.ingest(event).len();
            }
            emitted += detector.flush().len();
            emitted_total = emitted;
            black_box((
                emitted,
                detector.retained_events().len(),
                detector.episode_count(),
                detector.buffered_count(),
            ));
        },
    );

    println!(
        "    -> iceberg emitted_events={emitted_total} gap_events={gap_total} snapshot_resyncs={resync_total} retained_events={}",
        BinanceIcebergDetector::new(
            ticker_info,
            PriceStep::from(MinTicksize::from(0.01)),
            IcebergDetectorConfig {
                enabled: true,
                ..IcebergDetectorConfig::default()
            }
        )
        .map_or(0, |detector| detector.retained_events().len())
    );
}

const GEX_NOW_MS: u64 = 1_800_000_000_000;
const GEX_DAY_MS: u64 = 86_400_000;
const GEX_STRIKE_COUNT: usize = 48;
const GEX_BURST_ROUNDS: usize = 3;

#[derive(Clone, Copy)]
struct GexUnderlyingFixture {
    underlying: OptionsUnderlying,
    spot: f64,
    strike_step: f64,
}

fn synthetic_option_chain(fixture: GexUnderlyingFixture, now_ms: u64) -> RawOptionChainSnapshot {
    let center = (GEX_STRIKE_COUNT / 2) as i64;
    let expiration = UnixMs::new(now_ms + 3 * GEX_DAY_MS);
    let observed = UnixMs::new(now_ms);
    let mut contracts = Vec::with_capacity(GEX_STRIKE_COUNT * 2);
    for index in 0..GEX_STRIKE_COUNT {
        let strike = fixture.spot + (index as i64 - center) as f64 * fixture.strike_step;
        let distance = (index as i64 - center).unsigned_abs();
        let weight = 1_500.0 + 100u64.saturating_sub(distance) as f64 * 10.0;
        for right in [OptionRight::Call, OptionRight::Put] {
            let side = match right {
                OptionRight::Call => "C",
                OptionRight::Put => "P",
            };
            let name = format!("{}-{side}-{strike}", fixture.underlying.as_str());
            let open_interest = match right {
                OptionRight::Call => weight,
                OptionRight::Put => 200.0 + index as f64 * 3.0,
            };
            contracts.push(RawOptionContractSnapshot {
                instrument: OptionInstrument {
                    instrument_name: name.clone(),
                    underlying: fixture.underlying,
                    expiration_timestamp: expiration,
                    strike,
                    right,
                    contract_size: 1.0,
                },
                market: OptionMarketPoint {
                    instrument_name: name,
                    open_interest_underlying: open_interest,
                    mark_iv_percent: 55.0,
                    underlying_price: fixture.spot,
                    interest_rate: 0.0,
                    observed_at: observed,
                    native_gamma: None,
                    native_gamma_observed_at: None,
                },
            });
        }
    }
    RawOptionChainSnapshot {
        provider: OptionsProvider::Deribit,
        underlying: fixture.underlying,
        source_spot: fixture.spot,
        contracts: contracts.into(),
        observed_at: observed,
    }
}

fn bench_gex_multi_underlying_burst() {
    let fixtures = [
        GexUnderlyingFixture {
            underlying: OptionsUnderlying::Btc,
            spot: 100_000.0,
            strike_step: 1_000.0,
        },
        GexUnderlyingFixture {
            underlying: OptionsUnderlying::Eth,
            spot: 3_500.0,
            strike_step: 50.0,
        },
        GexUnderlyingFixture {
            underlying: OptionsUnderlying::Sol,
            spot: 200.0,
            strike_step: 5.0,
        },
    ];
    let chains: Vec<RawOptionChainSnapshot> = fixtures
        .iter()
        .map(|fixture| synthetic_option_chain(*fixture, GEX_NOW_MS))
        .collect();
    let config = GexConfig::default();
    let calculated_at = UnixMs::new(GEX_NOW_MS);
    let units_per_op = (fixtures.len() * GEX_BURST_ROUNDS) as f64;

    report(
        "gex_multi_underlying_burst",
        "BTC + ETH + SOL chains",
        units_per_op,
        "chains/s",
        || {
            for _ in 0..GEX_BURST_ROUNDS {
                for chain in &chains {
                    let snapshot = calculate_gex_at(chain, &config, calculated_at);
                    black_box((
                        snapshot.strikes.len(),
                        snapshot.scenario_curve.len(),
                        snapshot.absolute_gex_1pct,
                        snapshot.net_gex_1pct,
                    ));
                }
            }
        },
    );
}

const EXTENDED_MARKETS: [&str; 6] = [
    "BTCUSDT", "ETHUSDT", "SOLUSDT", "BNBUSDT", "XRPUSDT", "ADAUSDT",
];
const EXTENDED_DEPTH_UPDATES: usize = 160;
const EXTENDED_TRADE_BATCHES: usize = 10;
const EXTENDED_TRADES_PER_BATCH: usize = 64;
const EXTENDED_HISTORY_BARS: usize = 90;
const EXTENDED_LIVE_BARS: usize = 40;
const HEATMAP_CYCLES: u64 = 60;
const HEATMAP_CYCLE_STEP_MS: u64 = 600_000;

fn run_extended_session(markets: &[MarketFixture], base_ms: u64) -> usize {
    let mut store = TickerStore::default();
    let tickers: FxHashSet<TickerInfo> = markets.iter().map(|market| market.ticker_info).collect();
    store.set_historical_trade_tickers(tickers.clone());
    store.set_heatmap_trades(tickers);
    let mut active_depths = FxHashMap::default();
    for market in markets {
        active_depths.insert(market.depth_subscription, DepthRetention::Heatmap);
    }
    store.set_depth_subscriptions(active_depths);

    let mut rng = XorShift64::new(0x5eed_e33d_5e55_1007);
    let mut trade_id = 1u64;
    for (market_index, market) in markets.iter().enumerate() {
        store.stream_connected(&market.trade_stream, UnixMs::new(base_ms));
        let mut bars = Vec::with_capacity(EXTENDED_HISTORY_BARS);
        for bar in 0..EXTENDED_HISTORY_BARS {
            let offset = (EXTENDED_HISTORY_BARS - bar) as u64;
            let time = base_ms.saturating_sub(offset * 60_000);
            let open = market.mid + (bar % 7) as f64 * 0.05;
            let close = open + ((bar % 5) as f64 - 2.0) * 0.03;
            bars.push(make_kline(time, open, close));
        }
        store.insert_kline_batch(market.ticker_info, Timeframe::M1, &bars);
        for bar in 0..EXTENDED_LIVE_BARS {
            let time = base_ms + bar as u64 * 60_000;
            let open = market.mid + (bar % 5) as f64 * 0.04;
            let close = open + ((bar % 3) as f64 - 1.0) * 0.02;
            store.upsert_live_kline(
                market.ticker_info,
                Timeframe::M1,
                make_kline(time, open, close),
            );
        }
        for update in 0..EXTENDED_DEPTH_UPDATES {
            let depth = Arc::new(build_depth(&mut rng, market.mid, 8));
            let time = base_ms
                .saturating_sub(900_000)
                .saturating_add(update as u64 * 5_000)
                .saturating_add(market_index as u64);
            store.insert_depth(market.depth_subscription, depth, UnixMs::new(time));
        }
        for batch in 0..EXTENDED_TRADE_BATCHES {
            let rows: Vec<Trade> = (0..EXTENDED_TRADES_PER_BATCH)
                .map(|index| {
                    trade_id += 1;
                    let time = base_ms
                        .saturating_sub(300_000)
                        .saturating_add(batch as u64 * 5_000)
                        .saturating_add(index as u64 * 10);
                    let price = market.mid + ((index % 9) as f64 - 4.0) * 0.01;
                    let qty = 0.05 + (index % 13) as f64 * 0.04;
                    make_trade(trade_id, time, price, qty, index % 3 == 0)
                })
                .collect();
            store.push_trades(market.ticker_info, rows.into_boxed_slice());
        }
    }

    store.enforce_budget(None);

    let mut depth_updates = 0usize;
    let mut bars = 0usize;
    for market in markets {
        if let Some(history) = store.depth_history(market.depth_subscription) {
            let mut cursor = DepthCursor::default();
            let _ = history.changes(&mut cursor);
            depth_updates += history.updates_after(0).count();
        }
        bars += store
            .candles(market.ticker_info, Timeframe::M1)
            .map_or(0, |candles| candles.bars().count());
    }
    black_box((depth_updates, bars));

    let mut heatmap = HistoricalDepth::new(
        MinQtySize::from(0.001_f64),
        PriceStep::from(MinTicksize::from(0.01)),
        Timeframe::M1,
    );
    for cycle in 0..HEATMAP_CYCLES {
        let time = base_ms.saturating_add(cycle * HEATMAP_CYCLE_STEP_MS);
        if cycle % 4 == 3 {
            heatmap.mark_discontinuity();
        }
        let mid = 200.0 + cycle as f64 * 0.05;
        let depth = build_depth(&mut rng, mid, 8);
        heatmap.insert_latest_depth(&depth, UnixMs::new(time));
        if cycle % 8 == 7 {
            heatmap.cleanup_old_price_levels(UnixMs::new(time.saturating_sub(50 * 60_000)));
        }
        let runs = heatmap.coalesced_runs(
            UnixMs::new(time.saturating_sub(120_000)),
            UnixMs::new(time.saturating_add(60_000)),
            Price::from_f64(mid + 1.0),
            Price::from_f64(mid - 1.0),
            MarketKind::LinearPerps,
            0.0,
            CoalesceKind::Average(0.25),
        );
        black_box((runs.len(), heatmap.last_snapshot_time()));
    }
    let recorded_discontinuities = heatmap.discontinuities().len();
    black_box(heatmap.discontinuities());
    recorded_discontinuities
}

fn bench_extended_session_memory_retention() {
    let markets: Vec<MarketFixture> = EXTENDED_MARKETS
        .iter()
        .enumerate()
        .map(|(index, symbol)| market_fixture(index, symbol))
        .collect();
    let now_ms = UnixMs::now().as_u64();
    let base_ms = floor_minute(now_ms.saturating_sub(1_200_000));
    let discontinuities = std::cell::Cell::new(0usize);

    let metrics = report(
        "extended_session_memory_retention",
        "6 markets + heatmap cycles",
        1.0,
        "sessions/s",
        || {
            let recorded = run_extended_session(&markets, base_ms);
            discontinuities.set(recorded);
        },
    );

    println!(
        "    -> extended_session peak_heap={} steady_state_heap={} retained_after_release={} recorded_discontinuities={}",
        format_bytes(metrics.peak_live_delta as f64),
        format_bytes(metrics.steady_live_delta.max(0) as f64),
        format_signed_bytes(metrics.steady_live_delta),
        discontinuities.get(),
    );
    println!(
        "    -> extended_session allocs_per_session={:.1} alloc_bytes_per_session={} median={} p95={} p99={} throughput={}",
        metrics.allocs_per_op,
        format_bytes(metrics.alloc_bytes_per_op),
        format_latency(metrics.median_ns),
        format_latency(metrics.p95_ns),
        format_latency(metrics.p99_ns),
        format_throughput(metrics.throughput, "sessions/s"),
    );
}

const SOAK_CYCLES: u64 = 120;
const SOAK_CYCLE_STEP_MS: u64 = 60_000;
const SOAK_RECONNECT_INTERVAL: u64 = 15;
const SOAK_RECONNECT_START_OFFSET_MS: u64 = 55_000;
const SOAK_RECONNECT_HISTORY_STEP_MS: u64 = 2_000;
const SOAK_CLEANUP_INTERVAL: u64 = 4;
const SOAK_HEATMAP_RETENTION_MS: u64 = 50 * 60_000;
const SOAK_DEPTH_SNAPSHOTS: usize = 4;
const SOAK_DEPTH_OFFSETS_MS: [u64; SOAK_DEPTH_SNAPSHOTS] = [0, 15_000, 30_000, 45_000];
const SOAK_RECONNECT_DEPTH_OFFSETS_MS: [u64; SOAK_DEPTH_SNAPSHOTS] =
    [46_000, 50_000, 54_000, 58_000];
const SOAK_TRADE_BATCHES: u64 = 2;
const SOAK_TRADES_PER_BATCH: usize = 8;
const SOAK_TRADE_BASE_OFFSET_MS: u64 = 50_000;
const SOAK_HISTORY_BARS: usize = 90;

#[derive(Clone, Copy)]
struct SoakHeapCheckpoint {
    cycle: u64,
    live_above_baseline: usize,
    store_approx_bytes: usize,
    retained_discontinuities: usize,
}

fn soak_depth_stream(market: &MarketFixture) -> StreamKind {
    StreamKind::Depth {
        ticker_info: market.depth_subscription.ticker_info,
        depth_aggr: market.depth_subscription.depth_aggr,
        push_freq: market.depth_subscription.push_freq,
    }
}

fn bench_sustained_session_persistent_soak() {
    let markets: Vec<MarketFixture> = EXTENDED_MARKETS
        .iter()
        .enumerate()
        .map(|(index, symbol)| market_fixture(index, symbol))
        .collect();
    let mut latencies = Vec::with_capacity(SOAK_CYCLES as usize);
    let mut checkpoints = Vec::with_capacity(5);
    let mut rng = XorShift64::new(0x50a4_cafe_2026_7a01);
    let mut trade_id = 0u64;
    let base_ms = floor_minute(UnixMs::now().as_u64().saturating_sub(1_200_000));

    let harness_baseline = LIVE_BYTES.load(Ordering::Relaxed);

    let mut store = TickerStore::default();
    let tickers: FxHashSet<TickerInfo> = markets.iter().map(|market| market.ticker_info).collect();
    store.set_historical_trade_tickers(tickers.clone());
    store.set_heatmap_trades(tickers);
    let mut active_depths = FxHashMap::default();
    for market in &markets {
        active_depths.insert(market.depth_subscription, DepthRetention::Heatmap);
    }
    store.set_depth_subscriptions(active_depths);

    let mut heatmaps: Vec<HistoricalDepth> = markets
        .iter()
        .map(|market| {
            HistoricalDepth::new(
                market.ticker_info.min_qty,
                PriceStep::from(MinTicksize::from(0.01)),
                Timeframe::M1,
            )
        })
        .collect();

    for market in &markets {
        store.stream_connected(&market.trade_stream, UnixMs::new(base_ms));
        let mut bars = Vec::with_capacity(SOAK_HISTORY_BARS);
        for bar in 0..SOAK_HISTORY_BARS {
            let offset = (SOAK_HISTORY_BARS - bar) as u64;
            let time = base_ms.saturating_sub(offset * 60_000);
            let open = market.mid + (bar % 7) as f64 * 0.05;
            let close = open + ((bar % 5) as f64 - 2.0) * 0.03;
            bars.push(make_kline(time, open, close));
        }
        store.insert_kline_batch(market.ticker_info, Timeframe::M1, &bars);
    }

    let post_setup_baseline = LIVE_BYTES.load(Ordering::Relaxed);
    reset_peak();

    let mut previous_cycle_time_ms = base_ms;
    let mut last_cycle_time_ms = base_ms;

    for cycle in 1..=SOAK_CYCLES {
        let cycle_start = Instant::now();
        let is_reconnect = cycle.is_multiple_of(SOAK_RECONNECT_INTERVAL);
        let time_ms = base_ms.saturating_add(cycle.saturating_mul(SOAK_CYCLE_STEP_MS));

        if is_reconnect {
            let reconnect_at = UnixMs::new(time_ms);
            let history_from = previous_cycle_time_ms
                .saturating_add(SOAK_RECONNECT_START_OFFSET_MS)
                .saturating_add(1);
            for (market_index, market) in markets.iter().enumerate() {
                let depth_stream = soak_depth_stream(market);
                store.stream_disconnected(&market.trade_stream);
                store.stream_disconnected(&depth_stream);
                heatmaps[market_index].mark_discontinuity();
                store.stream_connected(&market.trade_stream, reconnect_at);
                store.stream_connected(&depth_stream, reconnect_at);

                let dispatched = store.live_trade_cursor();
                let gap_span = reconnect_at.as_u64().saturating_sub(history_from);
                let gap_rows_capacity =
                    (gap_span / SOAK_RECONNECT_HISTORY_STEP_MS).saturating_add(1) as usize;
                let mut gap_rows = Vec::with_capacity(gap_rows_capacity);
                let mut at = history_from;
                while at < reconnect_at.as_u64() {
                    trade_id += 1;
                    let price = market.mid + ((trade_id % 9) as f64 - 4.0) * 0.01;
                    gap_rows.push(make_trade(
                        trade_id,
                        at,
                        price,
                        0.2,
                        trade_id.is_multiple_of(2),
                    ));
                    at = at.saturating_add(SOAK_RECONNECT_HISTORY_STEP_MS);
                }
                if !gap_rows.is_empty() {
                    store.insert_trade_history(
                        market.ticker_info,
                        UnixMs::new(history_from),
                        reconnect_at,
                        gap_rows,
                        dispatched,
                    );
                }
            }
        }

        let depth_offsets = if is_reconnect {
            &SOAK_RECONNECT_DEPTH_OFFSETS_MS
        } else {
            &SOAK_DEPTH_OFFSETS_MS
        };
        for (market_index, market) in markets.iter().enumerate() {
            let mid = market.mid + (cycle % 7) as f64 * 0.01;
            for &offset in depth_offsets {
                let at = time_ms.saturating_add(offset);
                let depth = Arc::new(build_depth(&mut rng, mid, 8));
                heatmaps[market_index].insert_latest_depth(depth.as_ref(), UnixMs::new(at));
                store.insert_depth(market.depth_subscription, depth, UnixMs::new(at));
            }

            let bucket = (time_ms / 60_000) * 60_000;
            let open = mid + (cycle % 5) as f64 * 0.02;
            let close = open + ((cycle % 3) as f64 - 1.0) * 0.01;
            store.upsert_live_kline(
                market.ticker_info,
                Timeframe::M1,
                make_kline(bucket, open, close),
            );

            for batch in 0..SOAK_TRADE_BATCHES {
                let mut rows = Vec::with_capacity(SOAK_TRADES_PER_BATCH);
                for index in 0..SOAK_TRADES_PER_BATCH {
                    trade_id += 1;
                    let at = time_ms
                        .saturating_add(SOAK_TRADE_BASE_OFFSET_MS)
                        .saturating_add(batch.saturating_mul(4_000))
                        .saturating_add(index as u64 * 100)
                        .saturating_add(market_index as u64);
                    let price = mid + ((index % 9) as f64 - 4.0) * 0.01;
                    let qty = 0.05 + (index % 13) as f64 * 0.04;
                    rows.push(make_trade(trade_id, at, price, qty, index % 3 == 0));
                }
                store.push_trades(market.ticker_info, rows.into_boxed_slice());
            }

            let runs = heatmaps[market_index].coalesced_runs(
                UnixMs::new(time_ms.saturating_sub(120_000)),
                UnixMs::new(time_ms.saturating_add(60_000)),
                Price::from_f64(mid + 0.8),
                Price::from_f64(mid - 0.8),
                MarketKind::LinearPerps,
                0.0,
                CoalesceKind::Average(0.25),
            );
            black_box(runs.len());
        }

        if cycle % SOAK_CLEANUP_INTERVAL == 0 || cycle == SOAK_CYCLES {
            let cleanup_before = UnixMs::new(time_ms.saturating_sub(SOAK_HEATMAP_RETENTION_MS));
            for heatmap in &mut heatmaps {
                heatmap.cleanup_old_price_levels(cleanup_before);
            }
            store.enforce_budget(None);
        }

        let elapsed_ns = cycle_start.elapsed().as_nanos() as f64;
        latencies.push(elapsed_ns);
        previous_cycle_time_ms = time_ms;
        last_cycle_time_ms = time_ms;

        if matches!(cycle, 1 | 30 | 60 | 90 | 120) {
            let live_above_baseline = LIVE_BYTES
                .load(Ordering::Relaxed)
                .saturating_sub(post_setup_baseline);
            let retained_discontinuities = heatmaps
                .iter()
                .map(|heatmap| heatmap.discontinuities().len())
                .sum();
            checkpoints.push(SoakHeapCheckpoint {
                cycle,
                live_above_baseline,
                store_approx_bytes: store.approx_bytes(),
                retained_discontinuities,
            });
        }
    }

    let peak_live_above_baseline = PEAK_BYTES
        .load(Ordering::Relaxed)
        .saturating_sub(post_setup_baseline);
    latencies.sort_by(|left, right| left.total_cmp(right));
    let median = percentile(&latencies, 0.5);
    let p95 = percentile(&latencies, 0.95);
    let p99 = percentile(&latencies, 0.99);
    let throughput = 1e9 / median.max(1.0);
    let frame_budget_pct = median / 16_666_666.0 * 100.0;
    let simulated_ms = last_cycle_time_ms.saturating_sub(base_ms);

    drop(heatmaps);
    drop(store);
    let after_drop_live = LIVE_BYTES.load(Ordering::Relaxed);
    let retained_after_drop = after_drop_live as i64 - harness_baseline as i64;
    let retained_after_drop_vs_post_setup = after_drop_live as i64 - post_setup_baseline as i64;
    let final_store_approx_bytes = checkpoints
        .last()
        .map_or(0, |checkpoint| checkpoint.store_approx_bytes);
    let final_retained_discontinuities = checkpoints
        .last()
        .map_or(0, |checkpoint| checkpoint.retained_discontinuities);

    println!(
        "\nflowsurface-data sustained persistent soak ({} cycles, {} markets)",
        SOAK_CYCLES,
        markets.len()
    );
    println!(
        "    -> sustained_session_persistent_soak cycles={} markets={} simulated_minutes={:.1} median={} p95={} p99={} throughput={} frame_budget={:.2}%",
        SOAK_CYCLES,
        markets.len(),
        simulated_ms as f64 / 60_000.0,
        format_latency(median),
        format_latency(p95),
        format_latency(p99),
        format_throughput(throughput, "cycles/s"),
        frame_budget_pct,
    );
    for checkpoint in &checkpoints {
        println!(
            "    -> soak_checkpoint cycle={} live_heap_above_post_setup_baseline={} store_approx_bytes={} retained_discontinuities={}",
            checkpoint.cycle,
            format_bytes(checkpoint.live_above_baseline as f64),
            format_bytes(checkpoint.store_approx_bytes as f64),
            checkpoint.retained_discontinuities,
        );
    }
    println!(
        "    -> sustained_session_persistent_soak peak_live_heap_above_post_setup_baseline={} final_store_approx_bytes={} retained_discontinuities={} after_drop_live_bytes={} retained_after_drop={} retained_after_drop_vs_post_setup_baseline={}",
        format_bytes(peak_live_above_baseline as f64),
        format_bytes(final_store_approx_bytes as f64),
        final_retained_discontinuities,
        format_bytes(after_drop_live as f64),
        format_signed_bytes(retained_after_drop),
        format_signed_bytes(retained_after_drop_vs_post_setup),
    );
}

fn main() {
    if std::env::args().any(|arg| arg == "--test") {
        return;
    }

    print_header("flowsurface-data deterministic end-to-end replay benchmarks");
    bench_ticker_store_multi_market_burst();
    bench_ticker_store_reconnect_backfill();
    bench_orderflow_iceberg_replay();
    bench_gex_multi_underlying_burst();
    bench_extended_session_memory_retention();
    bench_sustained_session_persistent_soak();
}
