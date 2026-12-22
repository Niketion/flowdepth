# Flowdepth Release Benchmark Baseline

Baseline recorded for Milestone 1 on branch `refactor/enterprise-reengineering`.
Benchmark code commit: `e92bd50` (`perf(bench): add zero-dependency release microbenchmarks`).

## Environment

| Item | Value |
| --- | --- |
| CPU | 13th Gen Intel(R) Core(TM) i5-1335U, 10 cores / 12 logical processors, max clock 1300 MHz |
| RAM | 16,849,256,448 bytes (15.69 GiB) |
| OS | Microsoft Windows 11 Pro, version 10.0.26100, 64-bit |
| Rust | `rustc 1.95.0 (59807616e 2026-04-14)`, LLVM 22.1.2 |
| Host target | `x86_64-pc-windows-msvc` |
| Cargo | `cargo 1.95.0 (f2d3ce0bd 2026-03-21)` |
| Profile | `bench` (release, default optimization settings) |
| Benchmark commit | `e92bd50` |
| Date | 2026-12-22 |

Power management, background load and CPU frequency scaling were not pinned. See
[Caveats](#caveats).

## Method

- Both bench targets use `harness = false` and an in-file timing harness with only
  `std::time::Instant`, `std::hint::black_box` and a fixed-seed xorshift64 PRNG.
  No external crates were added; `Cargo.lock` is unchanged.
- Each case runs:
  1. Warmup: at least 50 ms of calls (capped at 10,000 calls).
  2. Calibration probe: doubling batches until at least 2 ms is measured, to estimate
     the per-operation cost.
  3. Measurement: 31 samples for operations up to 50 ms, 21 samples for slower
     operations. Each sample targets about 10 ms of work (at least one call).
- Reported latency is per operation: median, p95 and p99 across the samples
  (nearest-rank on sorted per-sample per-operation latencies).
- Throughput is derived from the median latency:
  `units_per_op * 1e9 / median_ns`. Units are shown per case (`ops/s`, `orders/s`,
  `trades/s`).
- Every workload output is passed through `black_box`.
- Bench targets return immediately when cargo passes `--test` (for example during
  `cargo test --all-targets`).

### Workload definitions

| Benchmark | Measured operation |
| --- | --- |
| `depth_snapshot_replace` | Clone a prebuilt `DepthPayload` (levels per side) and apply it with `LocalDepthCache::update(DepthUpdate::Snapshot(..))` on a 0.01 tick size. |
| `depth_incremental_diff` | Apply alternating `DepthUpdate::Diff` payloads to a pre-filled book. Each 10-order diff has 6 updates, 2 fresh inserts and 2 zero-quantity deletes; each 100-order diff has 50 updates, 25 inserts and 25 zero-quantity deletes. The two payloads alternate the fresh price sets so the book size stays stable. Throughput counts diff orders. |
| `depth_payload_parse` | Parse a JSON depth payload (`bids`/`asks` arrays of `["price","qty"]` string pairs) into `Vec<DeOrder>` with `sonic_rs::from_str`. Throughput counts parsed orders. Added in M2 (`23801a2`). |
| `depth_clone_and_mid_price` | Deep-clone `Depth` (levels per side), compute `mid_price()` and sum `Qty.units` over all levels. |
| `trade_buffer_batching` | Extend a preallocated `Vec<Trade>` with 1,000 trades, fold `Volume::add_trade_qty`, then drain the buffer into a `Box<[Trade]>` (ingest + flush). Throughput counts trades. |
| `gex_snapshot_compute` | `calculate_gex_at` with `Config::default()` (512 scenario samples, 7-day expiry filter, `CallPutOiProxy` sign model) on a synthetic Deribit BTC chain: spot 100,000, expiry now + 3 days, IV 55%, derived gamma, strike grid step 100 around spot (200 and 1,000 strikes). |
| `time_series_trade_ingest` | Build `TimeSeries<KlineDataPoint>` for `Timeframe::M1` from 50 prebuilt candles, then ingest 5,000 seeded trades in 50 per-candle chunks with `insert_trades_existing_buckets`. 5% of trade ids repeat an earlier id in the same candle to exercise deduplication. Throughput counts trades. |
| `tick_aggr_ingest` | Create `TickAggr::new(TickCount(100), ..)` and ingest 5,000 seeded trades with `insert_trades`. Throughput counts trades. |

## Baseline results

### `flowsurface-exchange` — `market_data`

Command: `cargo bench --locked -p flowsurface-exchange --bench market_data`

| Benchmark | Case | Median | p95 | p99 | Throughput |
| --- | --- | ---: | ---: | ---: | ---: |
| `depth_snapshot_replace` | 50 levels/side | 2.27 us | 4.79 us | 5.27 us | 439.65 K ops/s |
| `depth_snapshot_replace` | 500 levels/side | 17.21 us | 62.92 us | 68.51 us | 58.12 K ops/s |
| `depth_snapshot_replace` | 2000 levels/side | 98.65 us | 201.23 us | 234.96 us | 10.14 K ops/s |
| `depth_incremental_diff` | 10-order diff / 500-level book | 346.4 ns | 734.0 ns | 817.4 ns | 28.87 M orders/s |
| `depth_incremental_diff` | 100-order diff / 500-level book | 2.52 us | 4.33 us | 4.86 us | 39.66 M orders/s |
| `depth_incremental_diff` | 10-order diff / 2000-level book | 465.1 ns | 743.0 ns | 779.0 ns | 21.50 M orders/s |
| `depth_incremental_diff` | 100-order diff / 2000-level book | 2.87 us | 5.69 us | 9.61 us | 34.88 M orders/s |
| `depth_clone_and_mid_price` | 500 levels/side | 7.48 us | 10.57 us | 11.60 us | 133.72 K ops/s |
| `depth_clone_and_mid_price` | 2000 levels/side | 28.74 us | 152.36 us | 158.45 us | 34.79 K ops/s |
| `trade_buffer_batching` | 1000 trades per ingest+flush batch | 25.28 us | 35.12 us | 44.81 us | 39.55 M trades/s |

### `flowsurface-data` — `domain_hotpaths`

Command: `cargo bench --locked -p flowsurface-data --bench domain_hotpaths`

| Benchmark | Case | Median | p95 | p99 | Throughput |
| --- | --- | ---: | ---: | ---: | ---: |
| `gex_snapshot_compute` | 200 strikes | 7.52 ms | 18.35 ms | 19.86 ms | 133.01 ops/s |
| `gex_snapshot_compute` | 1000 strikes | 40.13 ms | 59.54 ms | 104.40 ms | 24.92 ops/s |
| `time_series_trade_ingest` | 5000 trades / 50 candles (5% dup) | 327.77 us | 583.75 us | 683.36 us | 15.25 M trades/s |
| `tick_aggr_ingest` | 5000 trades / 100-trade ticks | 103.21 us | 193.70 us | 197.84 us | 48.44 M trades/s |

## Milestone 2 optimization comparison

Branch `refactor/enterprise-reengineering`. Same machine and toolchain as the baseline
above. Command: `cargo bench --locked -p flowsurface-exchange --bench market_data`.

- **Before**: baseline `market_data` plus the new `depth_payload_parse` case, recorded
  before the hot-path commits (`23801a2`, working tree without `4d2d684`).
- **After**: commit `4d2d684` (`perf(exchange): optimize depth updates and order deserialization`).

| Benchmark | Case | Before median | After median | Delta | After p95 | After p99 | After throughput |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: |
| `depth_snapshot_replace` | 50 levels/side | 1.68 us | 1.50 us | -10.7% | 3.18 us | 3.68 us | 664.63 K ops/s |
| `depth_snapshot_replace` | 500 levels/side | 18.93 us | 14.13 us | -25.4% | 15.98 us | 18.53 us | 70.75 K ops/s |
| `depth_snapshot_replace` | 2000 levels/side | 130.34 us | 62.26 us | -52.2% | 118.77 us | 124.91 us | 16.06 K ops/s |
| `depth_incremental_diff` | 10-order diff / 500-level book | 500.5 ns | 347.3 ns | -30.6% | 490.5 ns | 510.9 ns | 28.80 M orders/s |
| `depth_incremental_diff` | 100-order diff / 500-level book | 3.75 us | 2.49 us | -33.6% | 2.89 us | 4.45 us | 40.09 M orders/s |
| `depth_incremental_diff` | 10-order diff / 2000-level book | 561.9 ns | 421.9 ns | -24.9% | 545.7 ns | 691.4 ns | 23.70 M orders/s |
| `depth_incremental_diff` | 100-order diff / 2000-level book | 4.17 us | 3.32 us | -20.4% | 4.26 us | 4.95 us | 30.16 M orders/s |
| `depth_payload_parse` | 100 levels/side (200 orders) | 53.85 us | 19.01 us | -64.7% | 23.93 us | 27.29 us | 10.52 M orders/s |
| `depth_payload_parse` | 500 levels/side (1000 orders) | not measured | 91.52 us | - | 142.70 us | 143.44 us | 10.93 M orders/s |
| `depth_payload_parse` | 2000 levels/side (4000 orders) | not measured | 491.45 us | - | 574.71 us | 583.21 us | 8.14 M orders/s |
| `depth_clone_and_mid_price` | 500 levels/side | 11.53 us | 13.39 us | +16.1% | 15.68 us | 16.24 us | 74.69 K ops/s |
| `depth_clone_and_mid_price` | 2000 levels/side | 75.43 us | 54.85 us | -27.3% | 62.76 us | 70.55 us | 18.23 K ops/s |
| `trade_buffer_batching` | 1000 trades per ingest+flush batch | 15.46 us | 7.69 us | -50.3% | 14.28 us | 14.46 us | 130.00 M trades/s |

Interpretation and caveats:

- The before run executed while other builds were running on the same laptop, so
  untouched cases (`depth_clone_and_mid_price`, `trade_buffer_batching`) also moved by
  16-50%. Treat the snapshot/diff deltas as indicative, not as isolated speedups; the
  earlier M1 baseline recorded 98.65 us for the 2000-level snapshot and 2.87 us for the
  100-order diff on a 2000-level book.
- The `depth_payload_parse` change directly matches the code change: `DeOrder` now uses
  a streaming footprint visitor instead of allocating a `serde_json::Value` per order,
  which cut the 100-level parse from 53.85 us to 19.01 us (2.8x) and also scaled to the
  larger 500/2000-level cases added in the benchmark.
- `depth_snapshot_replace` and `depth_incremental_diff` benefit from hoisting
  `Price::min_tick_units` out of the per-order loop (`round_to_step`),
  specialising the `qty_norm` branches, sharing the snapshot-side builder, and using
  exact `1e11`/`1e8` scale factors in `Price`/`Qty` conversions.

## Milestone 3 optimization comparison

Branch `refactor/enterprise-reengineering`. Command:
`cargo bench --locked -p flowsurface-data --bench domain_hotpaths`.

- **Before**: baseline `domain_hotpaths` run on the pre-optimization tree at `f45bdcb`
  (after the GEX and persistence refactors, before the GEX hot-path commit).
- **After**: commit `8ec2af5` (`perf(data): precompute GEX scenario terms and fuse Black-Scholes gamma/vega`).

| Benchmark | Case | M1 baseline | M3 before | M3 after | Delta vs before | Delta vs baseline | After p95 | After p99 | After throughput |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| `gex_snapshot_compute` | 200 strikes | 7.52 ms | 13.56 ms | 5.53 ms | -59.2% | -26.5% | 8.19 ms | 9.74 ms | 180.85 ops/s |
| `gex_snapshot_compute` | 1000 strikes | 40.13 ms | 65.28 ms | 18.61 ms | -71.5% | -53.6% | 35.31 ms | 43.84 ms | 53.75 ops/s |

Untouched data benchmarks in the same post-optimization run:

| Benchmark | Case | Median | p95 | p99 | Throughput |
| --- | --- | ---: | ---: | ---: | ---: |
| `time_series_trade_ingest` | 5000 trades / 50 candles (5% dup) | 310.62 us | 389.26 us | 435.54 us | 16.10 M trades/s |
| `tick_aggr_ingest` | 5000 trades / 100-trade ticks | 162.05 us | 212.81 us | 219.21 us | 30.85 M trades/s |

Interpretation and caveats:

- The host was noisy during M3 measurements (a background process consumed CPU). In the
  before run, untouched ingestion cases were 560.54 us (`time_series_trade_ingest`) and
  403.29 us (`tick_aggr_ingest`), compared with 310.62 us and 162.05 us in the after run,
  even though no ingestion code changed. Treat the raw before/after deltas as indicative
  and compare the relative GEX improvement rather than isolated absolute values.
- To remove build-time differences, before (`f45bdcb`) and after (`8ec2af5`) bench
  binaries were run alternately under heavier host load. Results were stable:
  - 200 strikes: before 31.55 ms / 34.79 ms, after 14.62 ms / 13.48 ms (about 2.2-2.3x faster).
  - 1000 strikes: before 171.23 ms / 180.42 ms, after 80.52 ms / 76.37 ms (about 2.2x faster).
- The optimization removes repeated per-grid-point option math: static per-contract
  Black-Scholes terms (`ln(strike)`, drift, volatility x sqrt(time), OI/size weight) are
  prepared once per snapshot, each scenario price computes `ln(price)` once, and the grid
  loop evaluates `d1`, the normal PDF and GEX without re-validating or recomputing the
  static terms. `gamma_flip_from_curve` reuses the prepared contracts, and bisection is
  skipped for sign models that do not expose `gamma_flip`. `calculate_gamma_vega` now
  computes gamma/vega in a single Black-Scholes pass via `contract_gamma_and_vega`.
- Numerical behavior is unchanged within existing tolerances: the snapshot determinism
  test (`calculate_gex_at` called twice gives equal snapshots) passes, gamma-flip tests
  pass (`find_gamma_flip` and snapshot flip agree within 1e-6), and scenario curves keep
  the same validation, point count, ordering and sign semantics. The d1 computation uses
  `ln(price) - ln(strike)` instead of `ln(price / strike)`, which can differ in the last
  floating-point bits but stays well inside test tolerances.

## How to reproduce

Run from the repository root on a machine with the same toolchain:

```bash
cargo bench --locked -p flowsurface-exchange --bench market_data
cargo bench --locked -p flowsurface-data --bench domain_hotpaths
```

Quality checks for the bench targets:

```bash
cargo fmt --all -- --check
RUSTFLAGS="-D warnings" cargo clippy -p flowsurface-exchange -p flowsurface-data --benches --all-features --locked -- -D warnings
```

## Caveats

- These numbers are a baseline, not a regression threshold. Thresholds belong to M7.
- The measurements come from a single run on a laptop-class CPU with shared power and
  thermal limits. Median values varied between runs (for example, the 500-level
  snapshot median was 13.48 us and 17.21 us in two runs), and tail percentiles are
  sensitive to scheduling noise. Compare only runs on the same machine and settings.
- `depth_snapshot_replace` and `depth_incremental_diff` include cloning the input
  payload inside the measured operation.
- `gex_snapshot_compute` uses `Config::default()` (512 scenario samples), so one
  operation is tens of milliseconds; M7 thresholds must account for this cost.
- Doctests on this Windows host need `TEMP` and `TMP` pointed inside the repository
  (for example `target/tmp`) because executing files from the default `%TEMP%`
  directory is blocked (`Accesso negato`, os error 5). The benchmarks are unaffected:
  release binaries run from `target/`.
