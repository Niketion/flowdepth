//! Release microbenchmarks for `flowsurface-data` domain hot paths.
//!
//! The benchmark uses a local timing harness (no external crates) with deterministic
//! seeded workloads, a warmup phase, adaptive iteration counts and per-operation
//! latency percentiles (median, p95, p99) plus throughput.

use std::hint::black_box;
use std::time::{Duration, Instant};

use exchange::options::{
    OptionInstrument, OptionMarketPoint, OptionRight, OptionsProvider, OptionsUnderlying,
    RawOptionChainSnapshot, RawOptionContractSnapshot,
};
use exchange::unit::{MinTicksize, Price, PriceStep, Qty};
use exchange::{Kline, Timeframe, Trade, UnixMs, Volume};
use flowsurface_data::aggr::TickCount;
use flowsurface_data::aggr::ticks::TickAggr;
use flowsurface_data::aggr::time::TimeSeries;
use flowsurface_data::chart::gex::{Config, calculate_gex_at};
use flowsurface_data::chart::kline::KlineDataPoint;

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

const GEX_NOW_MS: u64 = 1_800_000_000_000;
const GEX_DAY_MS: u64 = 86_400_000;
const GEX_SPOT: f64 = 100_000.0;
const GEX_STRIKE_STEP: f64 = 100.0;

fn option_contract(
    strike: f64,
    right: OptionRight,
    open_interest: f64,
    expiration_ms: u64,
) -> RawOptionContractSnapshot {
    let suffix = match right {
        OptionRight::Call => "C",
        OptionRight::Put => "P",
    };
    let name = format!("BTC-{suffix}-{strike}");
    RawOptionContractSnapshot {
        instrument: OptionInstrument {
            instrument_name: name.clone(),
            underlying: OptionsUnderlying::Btc,
            expiration_timestamp: UnixMs::new(expiration_ms),
            strike,
            right,
            contract_size: 1.0,
        },
        market: OptionMarketPoint {
            instrument_name: name,
            open_interest_underlying: open_interest,
            mark_iv_percent: 55.0,
            underlying_price: GEX_SPOT,
            interest_rate: 0.0,
            observed_at: UnixMs::new(GEX_NOW_MS),
            native_gamma: None,
            native_gamma_observed_at: None,
        },
    }
}

fn synthetic_chain(strike_count: usize) -> RawOptionChainSnapshot {
    let center = (strike_count / 2) as i64;
    let expiration = GEX_NOW_MS + 3 * GEX_DAY_MS;
    let mut contracts = Vec::with_capacity(strike_count * 2);
    for index in 0..strike_count {
        let strike = GEX_SPOT + (index as i64 - center) as f64 * GEX_STRIKE_STEP;
        let distance = (index as i64 - center).unsigned_abs();
        let weight = 1_500.0 + 100u64.saturating_sub(distance) as f64 * 10.0;
        let (call_oi, put_oi) = if index > strike_count / 2 {
            (weight, 200.0)
        } else if index < strike_count / 2 {
            (200.0, weight)
        } else {
            (200.0, 200.0)
        };
        contracts.push(option_contract(
            strike,
            OptionRight::Call,
            call_oi,
            expiration,
        ));
        contracts.push(option_contract(
            strike,
            OptionRight::Put,
            put_oi,
            expiration,
        ));
    }
    RawOptionChainSnapshot {
        provider: OptionsProvider::Deribit,
        underlying: OptionsUnderlying::Btc,
        source_spot: GEX_SPOT,
        contracts: contracts.into(),
        observed_at: UnixMs::new(GEX_NOW_MS),
    }
}

fn bench_gex_snapshot_compute() {
    let config = Config::default();
    let now = UnixMs::new(GEX_NOW_MS);
    for strikes in [200usize, 1_000] {
        let chain = synthetic_chain(strikes);
        let case = format!("{strikes} strikes");
        report("gex_snapshot_compute", &case, 1.0, "ops/s", || {
            let snapshot = calculate_gex_at(&chain, &config, now);
            black_box((
                snapshot.strikes.len(),
                snapshot.absolute_gex_1pct,
                snapshot.scenario_curve.len(),
            ));
        });
    }
}

const SERIES_BUCKETS: usize = 50;
const TRADES_PER_BUCKET: usize = 100;
const SERIES_TRADES: usize = SERIES_BUCKETS * TRADES_PER_BUCKET;

fn time_series_workload() -> (Vec<Kline>, Vec<Vec<Trade>>) {
    let mut rng = XorShift64::new(0x7a11_cea5_e0dd_f00d);
    let mut klines = Vec::with_capacity(SERIES_BUCKETS);
    let mut chunks = Vec::with_capacity(SERIES_BUCKETS);
    for bucket in 0..SERIES_BUCKETS {
        let bucket_start = 60_000u64 * (bucket as u64 + 1);
        klines.push(Kline::new(
            UnixMs::new(bucket_start),
            100.0,
            100.5,
            99.5,
            100.2,
            Volume::BuySell(Qty::from_f64(10.0), Qty::from_f64(8.0)),
            MinTicksize::new(-1),
        ));

        let mut chunk = Vec::with_capacity(TRADES_PER_BUCKET);
        let base_id = bucket as u64 * 1_000 + 1;
        for index in 0..TRADES_PER_BUCKET {
            let offset = rng.range(11) as i64 - 5;
            let price = 100.0 + offset as f64 * 0.1;
            let qty = 0.01 + rng.range(100) as f64 * 0.01;
            // 5% of the trades reuse an earlier id in the same bucket (dedup input).
            let id = if index % 20 == 19 {
                base_id + index as u64 - 1
            } else {
                base_id + index as u64
            };
            chunk.push(Trade {
                id: Some(id),
                time: UnixMs::new(bucket_start + index as u64 * 500),
                is_sell: rng.range(2) == 0,
                price: Price::from_f64(price),
                qty: Qty::from_f64(qty),
            });
        }
        chunks.push(chunk);
    }
    (klines, chunks)
}

fn bench_time_series_trade_ingest() {
    let (klines, chunks) = time_series_workload();
    let step = PriceStep {
        units: Price::min_tick_units(MinTicksize::new(-1)),
    };
    report(
        "time_series_trade_ingest",
        "5000 trades / 50 candles (5% dup)",
        SERIES_TRADES as f64,
        "trades/s",
        || {
            let mut series = TimeSeries::<KlineDataPoint>::new(Timeframe::M1, step, &klines);
            for chunk in &chunks {
                series.insert_trades_existing_buckets(chunk);
            }
            black_box((series.latest_timestamp(), series.datapoints.len()));
        },
    );
}

fn bench_tick_aggr_ingest() {
    let (_, chunks) = time_series_workload();
    let trades: Vec<Trade> = chunks.iter().flatten().copied().collect();
    let step = PriceStep {
        units: Price::min_tick_units(MinTicksize::new(-1)),
    };
    report(
        "tick_aggr_ingest",
        "5000 trades / 100-trade ticks",
        SERIES_TRADES as f64,
        "trades/s",
        || {
            let mut aggr = TickAggr::new(TickCount(100), step, &[]);
            aggr.insert_trades(&trades);
            black_box((
                aggr.datapoints.len(),
                aggr.latest_dp().map(|(dp, idx)| idx + dp.tick_count),
            ));
        },
    );
}

fn main() {
    if std::env::args().any(|arg| arg == "--test") {
        return;
    }

    print_header("flowsurface-data domain release microbenchmarks");
    bench_gex_snapshot_compute();
    bench_time_series_trade_ingest();
    bench_tick_aggr_ingest();
}
