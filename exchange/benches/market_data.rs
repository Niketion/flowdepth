//! Release microbenchmarks for `flowsurface-exchange` market-data hot paths.
//!
//! The benchmark uses a local timing harness (no external crates) with deterministic
//! seeded workloads, a warmup phase, adaptive iteration counts and per-operation
//! latency percentiles (median, p95, p99) plus throughput.

use std::hint::black_box;
use std::time::{Duration, Instant};

use flowsurface_exchange::UnixMs;
use flowsurface_exchange::depth::{DeOrder, DepthPayload, DepthUpdate, LocalDepthCache};
use flowsurface_exchange::unit::{MinTicksize, Price, Qty};
use flowsurface_exchange::{Trade, Volume};

const TARGET_SAMPLE_NS: f64 = 10_000_000.0;
const PROBE_MIN_NS: f64 = 2_000_000.0;
const MAX_SAMPLES: usize = 31;
const MIN_SAMPLES: usize = 21;
const WARMUP_MS: u64 = 50;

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

/// Runs a deterministic workload with warmup, adaptive calibration and `samples`
/// timed samples. `units_per_op` is converted into throughput at the median latency.
fn report(benchmark: &str, case: &str, units_per_op: f64, unit: &str, mut op: impl FnMut()) {
    let warmup_start = Instant::now();
    let mut warmup_ops = 0usize;
    while warmup_start.elapsed() < Duration::from_millis(WARMUP_MS) && warmup_ops < 10_000 {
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
        if elapsed >= PROBE_MIN_NS || probe_iters >= (1 << 20) {
            break (elapsed / probe_iters as f64).max(1.0);
        }
        probe_iters = (probe_iters * 2).min(1 << 20);
    };

    let samples = if per_op_ns > 50_000_000.0 {
        MIN_SAMPLES
    } else {
        MAX_SAMPLES
    };
    let iters_per_sample = ((TARGET_SAMPLE_NS / per_op_ns).ceil() as usize).clamp(1, 1 << 20);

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

    let median = percentile(&latencies, 0.5);
    let p95 = percentile(&latencies, 0.95);
    let p99 = percentile(&latencies, 0.99);
    let throughput = units_per_op * 1e9 / median;

    println!(
        "{:<28} {:<34} {:>12} {:>12} {:>12} {:>18}",
        benchmark,
        case,
        format_latency(median),
        format_latency(p95),
        format_latency(p99),
        format_throughput(throughput, unit)
    );
}

fn print_header(title: &str) {
    println!("{title}");
    println!("latency is per operation; throughput is derived from the median latency\n");
    println!(
        "{:<28} {:<34} {:>12} {:>12} {:>12} {:>18}",
        "benchmark", "case", "median", "p95", "p99", "throughput"
    );
    println!("{}", "-".repeat(121));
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

fn tick_size() -> MinTicksize {
    MinTicksize::new(-2) // 0.01
}

fn order(price: f64, qty: f64) -> DeOrder {
    DeOrder { price, qty }
}

fn book_snapshot(levels: usize) -> DepthPayload {
    let mut bids = Vec::with_capacity(levels);
    let mut asks = Vec::with_capacity(levels);
    for index in 0..levels {
        let bid_price = 100.0 - index as f64 * 0.01;
        let ask_price = 100.01 + index as f64 * 0.01;
        bids.push(order(bid_price, 1.0 + (index % 17) as f64 * 0.25));
        asks.push(order(ask_price, 1.0 + (index % 13) as f64 * 0.25));
    }
    DepthPayload {
        last_update_id: 1,
        time: UnixMs::new(1_000),
        bids,
        asks,
    }
}

#[derive(serde::Deserialize)]
struct ParsedDepth {
    bids: Vec<DeOrder>,
    asks: Vec<DeOrder>,
}

/// Builds a depth payload JSON document with string-encoded `[price, qty]` levels,
/// matching the wire shape sent by exchanges.
fn depth_json_workload(levels: usize) -> String {
    let mut bids = Vec::with_capacity(levels);
    let mut asks = Vec::with_capacity(levels);
    for index in 0..levels {
        let bid_price = 100.0 - index as f64 * 0.01;
        let ask_price = 100.01 + index as f64 * 0.01;
        let bid_qty = 1.0 + (index % 17) as f64 * 0.25;
        let ask_qty = 1.0 + (index % 13) as f64 * 0.25;
        bids.push(format!("[\"{bid_price:.2}\",\"{bid_qty:.2}\"]"));
        asks.push(format!("[\"{ask_price:.2}\",\"{ask_qty:.2}\"]"));
    }
    format!(
        "{{\"lastUpdateId\":1,\"bids\":[{}],\"asks\":[{}]}}",
        bids.join(","),
        asks.join(",")
    )
}

fn clone_payload(source: &DepthPayload) -> DepthPayload {
    DepthPayload {
        last_update_id: source.last_update_id,
        time: source.time,
        bids: source.bids.clone(),
        asks: source.asks.clone(),
    }
}

/// Builds two alternating diff payloads that keep the book size stable:
/// each diff updates existing levels, inserts a fresh price set and deletes the
/// other fresh price set with zero quantities.
fn diff_workload(book_levels: usize, diff_size: usize) -> (DepthPayload, DepthPayload) {
    let quarter = (diff_size / 4).max(1);
    let updates = diff_size - 2 * quarter;
    let mut rng =
        XorShift64::new(0x9e37_79b9_7f4a_7c15 ^ (book_levels as u64) << 16 ^ diff_size as u64);

    let fresh_bid = |slot: usize| 100.0 - (book_levels + slot) as f64 * 0.01;
    let fresh_ask = |slot: usize| 100.01 + (book_levels + slot) as f64 * 0.01;

    let make_updates = |rng: &mut XorShift64, offset: f64| {
        let mut bid_updates = Vec::new();
        let mut ask_updates = Vec::new();
        for index in 0..updates {
            let level = rng.range(book_levels as u64) as usize;
            let qty = 0.5 + rng.range(200) as f64 * 0.05 + offset;
            if index % 2 == 0 {
                bid_updates.push(order(100.0 - level as f64 * 0.01, qty));
            } else {
                ask_updates.push(order(100.01 + level as f64 * 0.01, qty));
            }
        }
        (bid_updates, ask_updates)
    };

    let (mut bid_updates_a, mut ask_updates_a) = make_updates(&mut rng, 0.0);
    for slot in 0..quarter {
        bid_updates_a.push(order(fresh_bid(slot), 1.0 + slot as f64 * 0.1));
        ask_updates_a.push(order(fresh_ask(slot), 0.0));
    }

    let (mut bid_updates_b, mut ask_updates_b) = make_updates(&mut rng, 0.01);
    for slot in 0..quarter {
        bid_updates_b.push(order(fresh_bid(slot), 0.0));
        ask_updates_b.push(order(fresh_ask(slot), 1.0 + slot as f64 * 0.1));
    }

    let first = DepthPayload {
        last_update_id: 2,
        time: UnixMs::new(1_010),
        bids: bid_updates_a,
        asks: ask_updates_a,
    };
    let second = DepthPayload {
        last_update_id: 3,
        time: UnixMs::new(1_020),
        bids: bid_updates_b,
        asks: ask_updates_b,
    };
    (first, second)
}

fn trade_workload(count: usize) -> Vec<Trade> {
    let mut rng = XorShift64::new(0x005e_ed0f_b47c_4a11);
    let mut trades = Vec::with_capacity(count);
    for index in 0..count {
        let price = 100.0 + (rng.range(200) as i64 - 100) as f64 * 0.01;
        let qty = 0.01 + rng.range(50) as f64 * 0.01;
        trades.push(Trade {
            id: Some(index as u64 + 1),
            time: UnixMs::new(1_000 + index as u64),
            is_sell: rng.range(2) == 0,
            price: Price::from_f64(price),
            qty: Qty::from_f64(qty),
        });
    }
    trades
}

fn bench_depth_snapshot_replace() {
    let tick = tick_size();
    for levels in [50usize, 500, 2_000] {
        let base = book_snapshot(levels);
        let mut cache = LocalDepthCache::default();
        let mut next_id = 2u64;
        let case = format!("{levels} levels/side");
        report("depth_snapshot_replace", &case, 1.0, "ops/s", || {
            let mut payload = clone_payload(&base);
            payload.last_update_id = next_id;
            next_id += 1;
            cache.update(DepthUpdate::Snapshot(payload), tick);
            let stored_levels = cache.depth.bids.len() + cache.depth.asks.len();
            black_box((stored_levels, cache.depth.mid_price()));
        });
    }
}

fn bench_depth_incremental_diff() {
    let tick = tick_size();
    for (book_levels, diff_size) in [(500usize, 10usize), (500, 100), (2_000, 10), (2_000, 100)] {
        let base = book_snapshot(book_levels);
        let (first, second) = diff_workload(book_levels, diff_size);
        let mut cache = LocalDepthCache::default();
        cache.update(DepthUpdate::Snapshot(clone_payload(&base)), tick);
        let mut next_id = 2u64;
        let mut toggle = false;
        let case = format!("{diff_size}-order diff / {book_levels}-level book");
        report(
            "depth_incremental_diff",
            &case,
            diff_size as f64,
            "orders/s",
            || {
                toggle = !toggle;
                let mut payload = clone_payload(if toggle { &first } else { &second });
                payload.last_update_id = next_id;
                next_id += 1;
                cache.update(DepthUpdate::Diff(payload), tick);
                black_box((
                    cache.last_update_id,
                    cache.depth.bids.len(),
                    cache.depth.asks.len(),
                ));
            },
        );
    }
}

fn bench_depth_payload_parse() {
    for levels in [100usize, 500, 2_000] {
        let payload = depth_json_workload(levels);
        let case = format!("{levels} levels/side ({} orders)", levels * 2);
        report(
            "depth_payload_parse",
            &case,
            (levels * 2) as f64,
            "orders/s",
            || {
                let parsed: ParsedDepth =
                    sonic_rs::from_str(&payload).expect("benchmark payload is valid JSON");
                black_box((
                    parsed.bids.len(),
                    parsed.asks.len(),
                    parsed.bids.first().map(|order| (order.price, order.qty)),
                ));
            },
        );
    }
}

fn bench_depth_clone_and_mid_price() {
    let tick = tick_size();
    for levels in [500usize, 2_000] {
        let mut cache = LocalDepthCache::default();
        cache.update(DepthUpdate::Snapshot(book_snapshot(levels)), tick);
        let case = format!("{levels} levels/side");
        report("depth_clone_and_mid_price", &case, 1.0, "ops/s", || {
            let cloned = (*cache.depth).clone();
            let mid = cloned.mid_price();
            let total_qty_units: i64 = cloned
                .bids
                .values()
                .chain(cloned.asks.values())
                .map(|qty| qty.units)
                .sum();
            black_box((mid, total_qty_units));
        });
    }
}

fn bench_trade_buffer_batching() {
    let trades = trade_workload(1_000);
    let mut buffer: Vec<Trade> = Vec::with_capacity(trades.len());
    report(
        "trade_buffer_batching",
        "1000 trades per ingest+flush batch",
        1_000.0,
        "trades/s",
        || {
            buffer.extend_from_slice(&trades);
            let volume = buffer.iter().fold(Volume::empty_buy_sell(), |acc, trade| {
                acc.add_trade_qty(trade.is_sell, trade.qty)
            });
            let flushed: Box<[Trade]> = buffer.drain(..).collect();
            black_box((flushed.len(), volume.delta()));
            drop(flushed);
        },
    );
}

fn main() {
    if std::env::args().any(|arg| arg == "--test") {
        return;
    }

    print_header("flowsurface-exchange market data release microbenchmarks");
    bench_depth_snapshot_replace();
    bench_depth_incremental_diff();
    bench_depth_payload_parse();
    bench_depth_clone_and_mid_price();
    bench_trade_buffer_batching();
}
