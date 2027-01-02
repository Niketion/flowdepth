# Flowdepth Release Benchmark Baseline

> Historical record. Results refer to the revisions named below. Use the [current documentation](../../README.md) for active architecture and procedures.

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

### `flowsurface-exchange`: `market_data`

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

### `flowsurface-data`: `domain_hotpaths`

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

## Milestone 9C: Post-M9B Release Benchmarks & `origin/develop` (`af06eb9`) Comparison

- **Evaluated refactor commits**: `4ca47d4` for the existing `market_data` and
  `domain_hotpaths` benchmarks; `2cd9e24` for the new M9C end-to-end replay,
  backpressure and saturation benchmarks.
- **Date**: 2026-12-26.
- **Host and toolchain**: same host and toolchain as the M1 baseline
  (`rustc 1.95.0`, `x86_64-pc-windows-msvc`), `bench` profile with default release
  optimization settings.
- **Baseline comparison method**: a temporary detached worktree at `origin/develop`
  `af06eb9` with identical `market_data.rs` and `domain_hotpaths.rs` files, run with:
  - `cargo bench --locked -p flowsurface -p flowsurface-exchange --bench market_data`
  - `cargo bench --locked -p flowsurface -p flowsurface-data --bench domain_hotpaths`

  Note: `af06eb9` required workspace unification with `flowsurface` for the
  `reqwest/cookies` dependency resolution.

### `exchange/market_data` comparison (`af06eb9` vs `4ca47d4`)

| Benchmark | Case | `af06eb9` median | `4ca47d4` median | Delta | `4ca47d4` p95 | `4ca47d4` p99 | `4ca47d4` throughput |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: |
| `depth_snapshot_replace` | 50 levels/side | 1.34 us | 1.23 us | -8.2% | 1.28 us | 1.32 us | 814.90 K ops/s |
| `depth_snapshot_replace` | 500 levels/side | 12.03 us | 11.03 us | -8.3% | 11.43 us | 11.88 us | 90.68 K ops/s |
| `depth_snapshot_replace` | 2000 levels/side | 47.14 us | 47.32 us | +0.4% | 85.62 us | 87.23 us | 21.13 K ops/s |
| `depth_incremental_diff` | 10-order diff / 500-level book | 267.7 ns | 304.5 ns | +13.7% | 315.8 ns | 317.1 ns | 32.85 M orders/s |
| `depth_incremental_diff` | 100-order diff / 500-level book | 1.88 us | 2.29 us | +21.8% | 2.32 us | 2.33 us | 43.65 M orders/s |
| `depth_incremental_diff` | 10-order diff / 2000-level book | 333.9 ns | 334.5 ns | +0.2% | 354.6 ns | 406.3 ns | 29.90 M orders/s |
| `depth_incremental_diff` | 100-order diff / 2000-level book | 2.05 us | 2.59 us | +26.3% | 2.69 us | 2.71 us | 38.57 M orders/s |
| `depth_payload_parse` | 100 levels/side (200 orders) | 31.80 us | 10.13 us | -68.1% (3.14x faster) | 10.50 us | 10.65 us | 19.75 M orders/s |
| `depth_payload_parse` | 500 levels/side (1000 orders) | 133.45 us | 48.30 us | -63.8% (2.76x faster) | 49.81 us | 57.98 us | 20.70 M orders/s |
| `depth_payload_parse` | 2000 levels/side (4000 orders) | 525.46 us | 189.17 us | -64.0% (2.78x faster) | 196.19 us | 197.46 us | 21.15 M orders/s |
| `depth_clone_and_mid_price` | 500 levels/side | 5.67 us | 6.74 us | +18.9% | 6.98 us | 7.02 us | 148.46 K ops/s |
| `depth_clone_and_mid_price` | 2000 levels/side | 21.89 us | 26.21 us | +19.7% | 29.60 us | 31.31 us | 38.16 K ops/s |
| `trade_buffer_batching` | 1000 trades per ingest+flush batch | 4.10 us | 3.62 us | -11.7% | 4.06 us | 4.11 us | 275.92 M trades/s |

The positive deltas on `depth_incremental_diff` (+13.7%, +21.8%, +26.3%) and
`depth_clone_and_mid_price` (+18.9%, +19.7%) are on hot paths untouched since M2 and
match laptop clock/thermal variance rather than code changes. The `depth_payload_parse`
improvements (-63.8% to -68.1%, 2.76x-3.14x faster) match the M2 `DeOrder` streaming
visitor optimization.

### `data/domain_hotpaths` comparison (`af06eb9` vs `4ca47d4`)

| Benchmark | Case | `af06eb9` median | `4ca47d4` median | Delta | `4ca47d4` p95 | `4ca47d4` p99 | `4ca47d4` throughput |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: |
| `gex_snapshot_compute` | 200 strikes | 6.72 ms | 2.51 ms | -62.6% (2.68x faster) | 2.62 ms | 2.77 ms | 398.93 ops/s |
| `gex_snapshot_compute` | 1000 strikes | 32.61 ms | 12.70 ms | -61.1% (2.57x faster) | 13.24 ms | 14.00 ms | 78.77 ops/s |
| `time_series_trade_ingest` | 5000 trades / 50 candles (5% dup) | 192.02 us | 182.63 us | -4.9% | 207.07 us | 209.05 us | 27.38 M trades/s |
| `tick_aggr_ingest` | 5000 trades / 100-trade ticks | 75.55 us | 76.16 us | +0.8% | 83.23 us | 85.35 us | 65.65 M trades/s |

### M9C end-to-end replay benchmarks (`2cd9e24`)

All M9C benchmarks use only public `flowsurface`, `flowsurface-data` and
`flowsurface-exchange` APIs (plus `#[cfg(test)]` inspection helpers for the app
benchmark), deterministic fixed-seed workloads, warmup and per-operation latency
samples. Frame budget is the operation latency as a percentage of the 16.67 ms
60 FPS UI frame budget.

#### Data replay (`flowsurface-data`, `e2e_replay`)

Command: `cargo bench --locked -p flowsurface-data --bench e2e_replay`

| Workload | Case | Median | p95 | p99 | Throughput | Frame budget | Allocs/op | Alloc bytes/op | Peak heap Δ | Steady heap Δ | Notes |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | --- |
| `ticker_store_multi_market_burst` | 8 markets interleaved | 282.90 us | 341.40 us | 343.33 us | 2.71 M events/s | 1.70% | 1629 allocs/op | 610.36 KiB alloc/op | 299.97 KiB | 0 B | |
| `ticker_store_reconnect_backfill` | 4 markets gap repair | 28.16 us | 33.59 us | 33.93 us | 45.46 M trades/s | 0.17% | 156 allocs/op | 169.15 KiB alloc/op | 94.99 KiB | 0 B | |
| `orderflow_iceberg_replay` | gap + snapshot resync | 45.53 us | 51.60 us | 68.19 us | 2.75 M events/s | 0.27% | 548 allocs/op | 142.84 KiB alloc/op | 29.71 KiB | 0 B | emitted=22, gap_events=2, snapshot_resyncs=3, retained_events=0 |
| `gex_multi_underlying_burst` | BTC + ETH + SOL chains | 4.88 ms | 5.22 ms | 5.85 ms | 1.84 K chains/s | 29.30% | 810 allocs/op | 840.23 KiB alloc/op | 31.80 KiB | 0 B | |
| `extended_session_memory_retention` | 6 markets + heatmap cycles | 730.38 us | 936.39 us | 1.03 ms | 1.37 K sessions/s | 4.38% | 5156 allocs/session | 2.50 MiB alloc/session | peak_heap 966.05 KiB | steady_state_heap 0 B | recorded_discontinuities=3 |

#### WebSocket backpressure (`flowsurface-exchange`, `ws_backpressure_replay_benchmark`)

Command: `cargo test --release -p flowsurface-exchange --locked ws_backpressure_replay_benchmark -- --ignored --nocapture`

| Workload | Median | p95 | p99 | Throughput | Queue high-water mark | Coalesced depth | Coalesced kline | Coalesced trade batches | Orderflow gaps | Overflow resyncs |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| `depth+kline+trade+orderflow` | 3.07 ms | 3.15 ms | 3.22 ms | 540.13 K/s | 512 | 24 | 456 | 24 | 8 | 8 |

Raw-frame queue saturation in the same run: `raw_slot_hwm=512` (16 full),
`raw_peak_bytes=8,388,608` (4 full).

#### Application replay (`flowsurface`, `bench_replay`)

Command: `cargo test --release --bin flowsurface --all-features --locked bench_replay -- --ignored --nocapture`

| Workload | Case | Median | p95 | p99 | Throughput | Frame budget | Notes |
| --- | --- | ---: | ---: | ---: | ---: | ---: | --- |
| `dashboard_stream_index_multi_pane_popout_burst` | 6 markets / 12 panes / 3 popouts | 377.75 us | 708.72 us | 712.14 us | 63.53 K pane deliveries/s | 2.27% | no_match_fallbacks=0 |
| `dashboard_reconnect_backfill_replay` | 4 markets / 8 routes | 26.01 us | 27.64 us | 30.47 us | 307.62 K stream backfills/s | 0.16% | pending_backfill_hwm=8, dropped=0 |
| `cache_worker_saturation_replay` | bounded queue + byte budget | 92.96 us | 101.91 us | 103.98 us | 527.11 K write attempts/s | 0.56% | aux_drain_latency median 700.0 ns (p95 1.40 us, p99 2.00 us), queue_hwm=16, admitted=19, full_shed=24, budget_full_shed=5, stale_rejected=1, stale_queued_skipped=3, peak_reserved_bytes=61,440, control_admitted=true |

## Regression Thresholds & Acceptance Criteria

These thresholds apply to same-machine, same-toolchain runs in the `bench` profile.
They are grounded in the measured laptop repeatability of this host: untouched
micro-operations moved by +13.7% to +26.3% between the `af06eb9` and `4ca47d4` runs,
so the noise floor for micro-operations is about ±20-25%.

| Area | Threshold / acceptance criterion |
| --- | --- |
| Interactive UI-thread replay bursts | Median latency `<= 10%` of the 16.67 ms 60 FPS frame budget, i.e. `<= 1.67 ms`. Current dashboard replay bursts measure 377.75 us (2.27%), 26.01 us (0.16%) and 92.96 us (0.56%), so all pass. `gex_multi_underlying_burst` measures 4.88 ms (29.30%) and is a background/domain workload; it must stay off the UI thread. |
| Steady-state heap delta | `0 B` after release/cleanup for every replay workload (all five `e2e_replay` workloads measure steady heap Δ 0 B / `steady_state_heap` 0 B). |
| Routing correctness | Zero `NoMatch` routing fallbacks (`no_match_fallbacks=0`) in the dashboard stream-index burst. |
| Bounded queue and byte high-water marks | Must stay `<=` the configured caps: WebSocket event queue `queue_hwm=512 <= 512`, raw slot `raw_slot_hwm=512 <= 512`, raw bytes `raw_peak_bytes=8,388,608 <= 8,388,608`; cache worker `queue_hwm=16 <= 16` and `peak_reserved_bytes=61,440 <= 65,536`. |
| Backpressure visibility | High-rate drops and gaps must be reported, not silent: coalesced depth/kline/trade counts, orderflow gaps and overflow resyncs are emitted (`coalesced_depth=24`, `coalesced_kline=456`, `coalesced_trade_batches=24`, `orderflow_gaps=8`, `overflow_resyncs=8`); cache shedding is reported as `full_shed=24` and `budget_full_shed=5`. |
| Cache epoch gating | After an epoch bump, stale writes are rejected or skipped before they can mutate state (`stale_rejected=1`, `stale_queued_skipped=3`), while the new-epoch control job is admitted (`control_admitted=true`) and completes at `aux_drain_latency` median 700.0 ns (p95 1.40 us, p99 2.00 us). |
| Microbenchmark regression alert | Alert when the median regresses by more than `+30%` across 2 consecutive same-machine runs. The `+30%` margin sits above the measured ±20-25% laptop noise floor; deltas within the noise floor (such as the untouched M2 hot paths above) are not treated as regressions. |

## Milestone 11.1: Persistent Soak & Interleaved A/B Qualification

- **Branch:** `refactor/enterprise-reengineering`
- **Commit:** `3d63d7c`
- **Date:** 2026-12-27
- **Host and toolchain:** `rustc 1.95.0`, `x86_64-pc-windows-msvc`, `bench` / `--release` profile

### 3-round strictly interleaved A/B `market_data` comparison

`origin/develop` `af06eb9` vs `3d63d7c`. Both release binaries were prebuilt and run
alternately `DEV-1/REF-1/DEV-2/REF-2/DEV-3/REF-3` with zero concurrent compilation.
Values below report median-of-3-rounds medians plus round-3 p95/p99.

- `depth_snapshot_replace`:
  - 50 levels/side: `af06eb9` 1.06 us `[1.20, 1.06, 1.05]` vs `3d63d7c` 975.0 ns
    `[999.7 ns, 975.0 ns, 961.8 ns]` (**-8.0%**, r3 p95 1.00 us / p99 1.02 us)
  - 500 levels/side: `af06eb9` 10.16 us `[10.16, 11.06, 9.19]` vs `3d63d7c` 8.44 us
    `[8.95, 8.43, 8.44]` (**-16.9%**, r3 p95 8.97 us / p99 9.81 us)
  - 2000 levels/side: `af06eb9` 45.29 us `[47.71, 38.59, 45.29]` vs `3d63d7c` 35.30 us
    `[35.30, 35.16, 35.84]` (**-22.1%**, r3 p95 73.42 us / p99 73.93 us)
- `depth_incremental_diff` (disproves the earlier single-run M9C regression; faster
  in all 4 cases):
  - 10-order / 500-level: `af06eb9` 251.8 ns `[251.8, 252.4, 250.8]` vs `3d63d7c` 248.1 ns
    `[248.1, 250.6, 246.8]` (**-1.5%**, r3 p95 269.6 ns / p99 269.8 ns)
  - 100-order / 500-level: `af06eb9` 1.82 us `[1.82, 1.83, 1.82]` vs `3d63d7c` 1.79 us
    `[1.77, 1.79, 1.82]` (**-1.6%**, r3 p95 1.92 us / p99 1.94 us)
  - 10-order / 2000-level: `af06eb9` 278.9 ns `[286.0, 278.9, 278.4]` vs `3d63d7c` 274.1 ns
    `[273.9, 279.0, 274.1]` (**-1.7%**, r3 p95 303.4 ns / p99 408.3 ns)
  - 100-order / 2000-level: `af06eb9` 2.13 us `[2.26, 2.13, 2.05]` vs `3d63d7c` 2.00 us
    `[2.00, 2.00, 1.99]` (**-6.1%**, r3 p95 2.08 us / p99 2.25 us)
- `depth_payload_parse`:
  - 100 levels/side: `af06eb9` 27.02 us vs `3d63d7c` 7.41 us (**-72.6%, 3.65x faster**,
    r3 p95 7.67 us / p99 7.92 us)
  - 500 levels/side: `af06eb9` 134.22 us vs `3d63d7c` 34.86 us (**-74.0%, 3.85x faster**,
    r3 p95 35.55 us / p99 38.26 us)
  - 2000 levels/side: `af06eb9` 530.68 us vs `3d63d7c` 137.54 us (**-74.1%, 3.86x faster**,
    r3 p95 147.77 us / p99 202.91 us)
- `depth_clone_and_mid_price` (honest finding; reproducible delta on AST-identical code):
  - 500 levels/side: `af06eb9` 5.48 us `[5.56, 5.48, 5.16]` vs `3d63d7c` 6.27 us
    `[6.29, 6.27, 6.20]` (**+14.4%**, r3 p95 6.38 us / p99 6.39 us)
  - 2000 levels/side: `af06eb9` 21.03 us `[21.03, 21.29, 20.25]` vs `3d63d7c` 25.32 us
    `[25.33, 25.32, 25.19]` (**+20.4%**, r3 p95 27.08 us / p99 27.84 us)
  - Root cause: `Depth`, `Price`, `Qty`, `Depth::mid_price()`, `LocalDepthCache::update`,
    root `Cargo.toml`, and `bench_depth_clone_and_mid_price` are AST-identical between
    `af06eb9` and `3d63d7c`. The reproducible delta arises from Windows LFH allocator
    state (in `af06eb9`, the immediately preceding `depth_payload_parse` allocates tens of
    thousands of `serde_json::Value` heap objects, pre-warming LFH buckets before
    `BTreeMap::clone`, whereas `3d63d7c` uses the zero-allocation streaming visitor) and
    cross-crate codegen/symbol alignment of `BTreeMap::clone`. Production code shares
    `Arc<Depth>` rather than deep-cloning per frame.
- `trade_buffer_batching`: `af06eb9` 3.93 us `[3.93, 3.91, 4.05]` vs `3d63d7c` 4.24 us
  `[4.51, 4.24, 4.11]` (+7.9%, converging to +1.5% in round 3).

### Persistent-instance sustained-session soak (`flowsurface-data/e2e_replay`)

Workload: `sustained_session_persistent_soak`, 120 cycles / 6 markets / 120 simulated min.

- Latency: median `73.50 us`, p95 `121.00 us`, p99 `172.30 us`, throughput
  `13.61 K cycles/s`, frame budget `0.44%`.
- Live heap above post-setup baseline (WITHOUT dropping instances): cycle 1
  `45.56 KiB` (`store_approx_bytes` `62.44 KiB`, 0 discontinuities) -> cycle 30
  `1.02 MiB` (`612.14 KiB`, 12) -> cycle 60 `2.00 MiB` (`1.15 MiB`, 24) -> cycle 90
  `2.40 MiB` (`1.50 MiB`, 24) -> cycle 120 `2.61 MiB` (`1.68 MiB`, 24); peak `2.66 MiB`;
  `retained_after_drop = 0 B`.

### Persistent-instance application soak (`flowsurface/bench_replay`)

Workload: `sustained_session_persistent_soak`, 96 cycles / 6 markets / 12 panes incl.
Heatmap + ShaderHeatmap + Kline + 3 popouts + CacheWorker.

- Latency: median `483.20 us`, p95 `649.60 us`, p99 `804.20 us`, throughput
  `2.07 K cycles/s`, frame budget `2.90%`.
- Bounded queues & memory: `no_match_fallbacks=0`, `pending_backfill_hwm=12`,
  `cache_queue_hwm=16` (cap 16), `cache_peak_reserved_bytes=61,440` (cap 65,536),
  `cache_final_reserved_bytes=0`, `cache_admitted=648`, `cache_full_shed=96`,
  `cache_budget_full_shed=120`.
- Checkpoints: cycle 1 `store_approx_bytes=20,448` (0 discontinuities) -> cycle 48
  `709,776` (12: 6 Heatmap + 6 ShaderHeatmap) -> cycle 96 `1,275,024` (30: 15 Heatmap +
  15 ShaderHeatmap).

### Updated post-M11.1 release replay & domain numbers (`3d63d7c`)

- `ws_backpressure_replay_benchmark`: median `3.62 ms`, p95 `3.78 ms`, p99 `3.90 ms`,
  `queue_hwm=512`, `raw_slot_hwm=512`, `raw_peak_bytes=8,388,608`.
- `dashboard_stream_index_multi_pane_popout_burst`: median `309.73 us` (1.86% frame
  budget); `dashboard_reconnect_backfill_replay`: `18.57 us` (0.11%);
  `cache_worker_saturation_replay`: `76.41 us` (0.46%, `aux_drain_latency` median
  `1.30 us`).
- `domain_hotpaths`: `gex_snapshot_compute` 200 strikes `1.86 ms` (p95 `1.98 ms`, p99
  `2.71 ms`), 1000 strikes `9.38 ms` (p95 `9.69 ms`, p99 `9.71 ms`),
  `time_series_trade_ingest` `138.74 us`, `tick_aggr_ingest` `62.29 us`.

These are synthetic, deterministic benchmarks. They do not include real GUI rendering
(wgpu/iced frame pacing, OS window compositing) or live network/exchange feed behavior.

## Milestone 12: Post-Decomposition Release Benchmarks & Soak Qualification (`8932952`, 2026-12-28)

- **Branch:** `refactor/enterprise-reengineering`
- **Commit:** `8932952`
- **Date:** 2026-12-28
- **Host and toolchain:** `rustc 1.95.0`, `x86_64-pc-windows-msvc`, `bench` / `--release` profile
- **Comparison revisions:** M11.1 `3d63d7c` and `origin/develop` `af06eb9`

### `exchange/market_data` (`8932952`)

| Benchmark | Case | Median | Comparison |
| --- | --- | ---: | --- |
| `depth_snapshot_replace` | 50 levels/side | 1.23 us | |
| `depth_snapshot_replace` | 500 levels/side | 11.01 us | |
| `depth_snapshot_replace` | 2000 levels/side | 47.93 us | |
| `depth_incremental_diff` | 10-order diff / 500-level book | 301.3 ns | |
| `depth_incremental_diff` | 100-order diff / 500-level book | 2.18 us | |
| `depth_incremental_diff` | 10-order diff / 2000-level book | 333.1 ns | |
| `depth_incremental_diff` | 100-order diff / 2000-level book | 2.49 us | |
| `depth_payload_parse` | 100 levels/side | 10.55 us | ~2.7-3.0x faster than `af06eb9` |
| `depth_payload_parse` | 500 levels/side | 48.87 us | ~2.7-3.0x faster than `af06eb9` |
| `depth_payload_parse` | 2000 levels/side | 195.90 us | ~2.7-3.0x faster than `af06eb9` |
| `depth_clone_and_mid_price` | 500 levels/side | 7.04 us | |
| `depth_clone_and_mid_price` | 2000 levels/side | 27.24 us | |
| `trade_buffer_batching` | 1000 trades per ingest+flush batch | 3.71 us | |

### `data/domain_hotpaths` (`8932952`)

| Benchmark | Case | Median | Comparison |
| --- | --- | ---: | --- |
| `gex_snapshot_compute` | 200 strikes | 2.63 ms | ~2.55x faster than `af06eb9` |
| `gex_snapshot_compute` | 1000 strikes | 12.85 ms | ~2.55x faster than `af06eb9` |
| `time_series_trade_ingest` | 5000 trades / 50 candles (5% dup) | 197.66 us | |
| `tick_aggr_ingest` | 5000 trades / 100-trade ticks | 79.42 us | |

### `data/e2e_replay` (`8932952`)

| Workload | Median | Frame budget | Allocs/op | Alloc bytes/op | Peak heap | Steady heap |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| `ticker_store_multi_market_burst` | 313.60 us | 1.88% | 1,629 | 610.36 KiB | 299.97 KiB | 0 B |
| `ticker_store_reconnect_backfill` | 26.54 us | 0.16% | 156 | - | - | 0 B |
| `orderflow_iceberg_replay` | 45.15 us | 0.27% | 548 | - | - | 0 B |
| `gex_multi_underlying_burst` | 4.96 ms | 29.78% | 810 | - | - | 0 B |
| `extended_session_memory_retention` | 736.99 us | 4.42% | 5,156 | 2.50 MiB | 966.05 KiB | 0 B |

### Persistent soak and application replay (`8932952`)

- **`data` persistent soak (120 cycles / 6 markets):** median `88.00 us`
  (p95 `139.90 us`, p99 `159.50 us`, 0.53% frame budget). Live heap checkpoints
  cycle 1/30/60/90/120 = `45.56 KiB` / `1.02 MiB` / `2.00 MiB` / `2.40 MiB` /
  `2.61 MiB`, peak `2.66 MiB`, `final_store_approx_bytes = 1.68 MiB`,
  `retained_after_drop = 0 B` (byte-for-byte identical to M11.1 `3d63d7c`).
- **`flowsurface` app replay:**
  - `dashboard_stream_index_multi_pane_popout_burst`: `362.59 us` (2.18% frame
    budget, `no_match_fallbacks=0`).
  - `dashboard_reconnect_backfill_replay`: `26.06 us` (0.16% frame budget,
    `pending_backfill_hwm=8`, `dropped=0`).
  - `cache_worker_saturation_replay`: `101.80 us` (0.61% frame budget,
    `aux_drain_latency` `700.0 ns`, `queue_hwm=16`, `peak_reserved_bytes=61,440`,
    `control_admitted=true`).
- **`flowsurface` sustained session persistent soak (96 cycles / 12 panes):**
  median `568.00 us` (3.41% frame budget, p95 `885.10 us`, p99 `1.50 ms`),
  `cache_final_reserved_bytes=0`, checkpoints cycle 1/48/96 `store_approx_bytes`
  `20,448` / `709,776` / `1,275,024`, `final_heatmap_discontinuities=15`,
  `final_shader_heatmap_discontinuities=15` (byte-for-byte identical
  memory/bounds to M11.1 `3d63d7c`).
- **`ws_backpressure_replay_benchmark` (3 clean consecutive runs, zero concurrent
  compilation):** `[3.26 ms, 3.31 ms, 3.15 ms]`, median-of-3 `3.26 ms`
  (p95 `3.53 ms`, p99 `3.62 ms`; -10% vs M11.1 `3.62 ms`), `queue_hwm=512`,
  `co_d/k/t=24/456/24`, `of_gaps=8`, `overflow=8`, `raw_slot_hwm=512`,
  `raw_peak_bytes=8,388,608`. An initial post-compile cold run measured
  `5.32 ms`; the 3 clean runs disproved it.

## Milestone 13: M13A-2 Interleaved A/B Investigation and Post-Extraction Qualification (`6ca3a05`, 2026-12-28)

### M13A-2 3-round strictly interleaved A/B investigation (`3d63d7c` M11.1 vs `8932952` M12)

Investigation of the previously reported cross-day benchmark discrepancies
between M11.1 `3d63d7c` and M12 `8932952`. Prebuilt release binaries were
verified by distinct SHA256 hashes, with zero concurrent compilation and
alternating run order `M11.1 R1 -> M12 R1 -> M11.1 R2 -> M12 R2 -> M11.1 R3 -> M12 R3`.
Values are median-of-3-rounds medians `[R1, R2, R3]`; p95/p99 are from round 3.

| Benchmark | Case | M11.1 `3d63d7c` median `[R1, R2, R3]` | M12 `8932952` median `[R1, R2, R3]` | Median delta | R3 p95/p99 M11.1 -> M12 |
| --- | --- | ---: | ---: | ---: | --- |
| `depth_payload_parse` | 100 levels/side | 8.56 us `[8.64, 8.56, 8.44]` | 8.74 us `[8.93, 8.74, 8.47]` | +2.10% | 9.03/9.50 -> 9.41/9.46 us |
| `depth_payload_parse` | 2000 levels/side | 159.41 us `[158.32, 159.41, 189.36]` | 163.40 us `[160.14, 163.40, 163.86]` | +2.50% | 231.05/239.03 -> 215.26/238.97 us |
| `gex_snapshot_compute` | 200 strikes | 2.05 ms `[2.06, 2.04, 2.05]` | 2.04 ms `[2.04, 2.03, 2.05]` | −0.49% | 2.24/2.30 -> 2.18/2.19 ms |
| `gex_snapshot_compute` | 1000 strikes | 10.25 ms `[10.25, 10.14, 10.29]` | 10.39 ms `[10.39, 10.54, 10.28]` | +1.37% | 11.16/11.61 -> 12.20/12.68 ms |
| `dashboard_stream_index_multi_pane_popout_burst` | 6 markets / 12 panes / 3 popouts | 353.70 us `[364.76, 352.75, 353.70]` | 367.52 us `[358.03, 367.52, 390.88]` | +3.91% | Bimodal p95/p99 `395–762 us` on both |
| `cache_worker_saturation_replay` | Bounded queue + byte budget | 92.26 us `[90.40, 92.26, 97.21]` | 93.88 us `[93.70, 101.53, 93.88]` | +1.76% | 108.32/125.39 -> 101.41/107.24 us |
| `sustained_session_persistent_soak` | M11.1 vs M12 | 526.20 us | 508.10 us | −3.44% | Byte-for-byte identical memory/discontinuity/queue/budget checkpoints |

Notes: R1 for `dashboard_stream_index_multi_pane_popout_burst` was faster on M12;
R3 for `cache_worker_saturation_replay` was faster on M12. All six previously
reported discrepancies converge within host noise (−0.49% to +3.91%
median-of-3) with identical soak/queue/memory invariants. The earlier cross-day
gap in `BENCHMARKS.md` was host clock/thermal variance between separate days,
matching the code diff audit that showed the benchmarked hot paths were
unchanged between `3d63d7c` and `8932952`. No confirmed M12 regression.

### Post-extraction release benchmarks and soak (`6ca3a05`, 2026-12-28)

Prebuilt binaries, sequential runs, zero concurrent compilation. Host and
toolchain: Windows x64, `rustc 1.95.0`; `bench` / `--release` profile.

#### `exchange/market_data` (`6ca3a05`)

| Benchmark | Case | Median | p95 | p99 |
| --- | --- | ---: | ---: | ---: |
| `depth_snapshot_replace` | 50 levels/side | 1.22 us | 1.27 us | 1.29 us |
| `depth_snapshot_replace` | 500 levels/side | 10.90 us | 11.61 us | 11.73 us |
| `depth_snapshot_replace` | 2000 levels/side | 45.53 us | 84.68 us | 87.78 us |
| `depth_incremental_diff` | 10-order diff / 500-level book | 296.9 ns | -- |: |
| `depth_incremental_diff` | 100-order diff / 500-level book | 2.16 us | -- |: |
| `depth_incremental_diff` | 10-order diff / 2000-level book | 330.9 ns | -- |: |
| `depth_incremental_diff` | 100-order diff / 2000-level book | 2.54 us | -- |: |
| `depth_payload_parse` | 100 levels/side | 10.25 us | 10.60 us | 10.70 us |
| `depth_payload_parse` | 500 levels/side | 48.14 us | 49.66 us | 50.70 us |
| `depth_payload_parse` | 2000 levels/side | 190.96 us | 195.80 us | 196.80 us |
| `depth_clone_and_mid_price` | 500 levels/side | 6.82 us | -- |: |
| `depth_clone_and_mid_price` | 2000 levels/side | 26.29 us | -- |: |
| `trade_buffer_batching` | 1000 trades per ingest+flush batch | 3.56 us | -- |: |

#### `data/domain_hotpaths` (`6ca3a05`)

| Benchmark | Case | Median | p95 | p99 |
| --- | --- | ---: | ---: | ---: |
| `gex_snapshot_compute` | 200 strikes | 2.55 ms | 2.63 ms | 2.66 ms |
| `gex_snapshot_compute` | 1000 strikes | 12.76 ms | 13.14 ms | 13.25 ms |
| `time_series_trade_ingest` | 5000 trades / 50 candles (5% dup) | 188.11 us | 212.22 us | 213.26 us |
| `tick_aggr_ingest` | 5000 trades / 100-trade ticks | 78.09 us | 84.00 us | 84.56 us |

#### `data/e2e_replay` (`6ca3a05`)

| Workload | Median | Frame budget | Heap |
| --- | ---: | ---: | --- |
| `ticker_store_multi_market_burst` | 271.22 us | 1.63% | steady `0 B` |
| `ticker_store_reconnect_backfill` | 26.53 us | 0.16% | steady `0 B` |
| `orderflow_iceberg_replay` | 45.19 us | 0.27% | steady `0 B` |
| `gex_multi_underlying_burst` | 4.91 ms | 29.44% | steady `0 B` |
| `extended_session_memory_retention` | 729.59 us | 4.38% | peak `966.05 KiB`, steady `0 B` |

- **`data` persistent soak (120 cycles):** median `90.50 us` (p95 `140.20 us`,
  p99 `184.60 us`, 0.54% frame budget); checkpoints identical (`45.56 KiB` /
  `1.02 MiB` / `2.00 MiB` / `2.40 MiB` / `2.61 MiB`, peak `2.66 MiB`,
  `final_store_approx_bytes=1.68 MiB`, `retained_after_drop=0 B`).

#### WebSocket backpressure (`flowsurface-exchange`, `ws_backpressure_replay_benchmark`)

- Median `3.31 ms` (p95 `3.61 ms`, p99 `3.64 ms`); `queue_hwm=512`,
  `co_d/k/t=24/456/24`, `of_gaps=8`, `overflow=8`, `raw_slot_hwm=512`,
  `raw_peak_bytes=8,388,608`.

#### Application replay (`flowsurface`, `bench_replay`)

| Workload | Median | p95 | p99 | Frame budget | Notes |
| --- | ---: | ---: | ---: | ---: | --- |
| `dashboard_stream_index_multi_pane_popout_burst` | 364.59 us | 440.17 us | 571.40 us | 2.19% | `no_match_fallbacks=0` |
| `dashboard_reconnect_backfill_replay` | 25.60 us | 26.25 us | 26.30 us | 0.15% | `pending_backfill_hwm=8`, `dropped=0` |
| `cache_worker_saturation_replay` | 99.51 us | 120.56 us | 121.73 us | 0.60% | `aux_drain_latency` `700.0 ns`, `queue_hwm=16`, `peak_reserved_bytes=61,440`, `control_admitted=true` |

- **`flowsurface` sustained session persistent soak (96 cycles / 12 panes):**
  median `534.70 us` (p95 `748.50 us`, p99 `986.00 us`, 3.21% frame budget);
  checkpoints identical (`20,448` / `709,776` / `1,275,024`,
  `final_heatmap_discontinuities=15`,
  `final_shader_heatmap_discontinuities=15`, `cache_final_reserved_bytes=0`).

### Measured crate-level warm-dependency build times (`6ca3a05`)

Measured on Windows x64 with `rustc 1.95.0` after `cargo clean -p <pkg>`:

| Package | Command | Reported build | Wall time |
| --- | --- | ---: | ---: |
| `flowsurface-cache` | `cargo check -p flowsurface-cache --locked` | 5.79s | 5.88s |
| `flowsurface-cache` | `cargo test -p flowsurface-cache --no-run --locked` | 5.91s | 6.02s |
| `flowsurface-gex` | `cargo check -p flowsurface-gex --locked` | 2.50s | 2.59s |
| `flowsurface-gex` | `cargo test -p flowsurface-gex --no-run --locked` | 8.98s | 9.14s |
| `flowsurface` desktop binary | `cargo check --bin flowsurface --locked` | 16.47s | 16.57s |
| `flowsurface` desktop binary | `cargo test --bin flowsurface --no-run --locked` | 43.61s | 43.71s |

Measured incremental developer-loop test build speedup vs the full desktop
binary test build: **7.3x faster for `flowsurface-cache`** (5.91s vs 43.61s) and
**4.8x faster for `flowsurface-gex`** (8.98s vs 43.61s). These are
warm-dependency rebuilds (`cargo clean -p <pkg>`); cold workspace builds were
not separately timed and remain dominated by compiling `iced`/`wgpu`.

## Milestone 14: M14J Release Benchmarks and Persistent Soak (`a16675f`, 2026-12-29)

Release benchmarks and persistent soak measured on verified M14 code commit
`a16675f` (Windows x64, `rustc 1.95.0`; sequential prebuilt release binaries,
zero concurrent compilation). All five release benchmark suites passed and no
confirmed regression vs M13 `6ca3a05` was found.

### `exchange/market_data` (`a16675f`)

| Benchmark | Case | Median |
| --- | --- | ---: |
| `depth_snapshot_replace` | 50 levels/side | 954.0 ns |
| `depth_snapshot_replace` | 500 levels/side | 8.40 us |
| `depth_snapshot_replace` | 2000 levels/side | 38.16 us |
| `depth_incremental_diff` | 10-order diff / 500-level book | 227.7 ns |
| `depth_incremental_diff` | 100-order diff / 500-level book | 1.61 us |
| `depth_incremental_diff` | 10-order diff / 2000-level book | 266.2 ns |
| `depth_incremental_diff` | 100-order diff / 2000-level book | 2.00 us |
| `depth_payload_parse` | 100 levels/side | 7.34 us |
| `depth_payload_parse` | 500 levels/side | 34.46 us |
| `depth_payload_parse` | 2000 levels/side | 137.65 us |
| `depth_clone_and_mid_price` | 500 levels/side | 6.06 us |
| `depth_clone_and_mid_price` | 2000 levels/side | 26.66 us |
| `trade_buffer_batching` | 1000 trades per ingest+flush batch | 4.12 us |

### `data/domain_hotpaths` (`a16675f`)

| Benchmark | Case | Median |
| --- | --- | ---: |
| `gex_snapshot_compute` | 200 strikes | 1.88 ms |
| `gex_snapshot_compute` | 1000 strikes | 9.51 ms |
| `time_series_trade_ingest` | 5000 trades / 50 candles (5% dup) | 150.91 us |
| `tick_aggr_ingest` | 5000 trades / 100-trade ticks | 60.76 us |

### `data/e2e_replay` (`a16675f`)

| Workload | Median | Frame budget | Heap |
| --- | ---: | ---: | --- |
| `ticker_store_multi_market_burst` | 254.35 us | 1.53% | steady `0 B` |
| `ticker_store_reconnect_backfill` | 21.92 us | 0.13% | steady `0 B` |
| `orderflow_iceberg_replay` | 39.82 us | 0.24% | steady `0 B` |
| `gex_multi_underlying_burst` | 3.55 ms | 21.33% | steady `0 B` |
| `extended_session_memory_retention` | 676.92 us | 4.06% | steady `0 B` |

- **`data` persistent soak (120 cycles / 6 markets):** median `70.80 us`
  (p95 `108.50 us`, p99 `126.70 us`, peak `2.66 MiB`,
  `final_store_approx_bytes = 1.68 MiB`, `retained_after_drop = 0 B`); live heap
  checkpoints `45.56 KiB` / `1.02 MiB` / `2.00 MiB` / `2.40 MiB` / `2.61 MiB`,
  byte-for-byte identical to M13 `6ca3a05`.

### WebSocket backpressure (`flowsurface-exchange`, `ws_backpressure_replay_benchmark`)

- Median `3.50 ms` (p95 `3.67 ms`, p99 `3.98 ms`); `queue_hwm=512`,
  `co_d/k/t=24/456/24`, `of_gaps=8`, `overflow=8`, `raw_slot_hwm=512`,
  `raw_peak_bytes=8,388,608`.

### Application replay (`flowsurface`, `bench_replay`)

| Workload | Median | Frame budget | Notes |
| --- | ---: | ---: | --- |
| `dashboard_stream_index_multi_pane_popout_burst` | 318.92 us | 1.91% | `no_match_fallbacks=0` |
| `dashboard_reconnect_backfill_replay` | 19.25 us | 0.12% | -- |
| `cache_worker_saturation_replay` | 82.30 us | 0.49% | `aux_drain_latency` median `1.30 us`, `queue_hwm=16`, `peak_reserved_bytes=61,440`, `control_admitted=true` |

- **`flowsurface` sustained session persistent soak (96 cycles / 12 panes):**
  median `464.00 us` (2.78% frame budget; p95 `711.90 us`, p99 `1.25 ms`);
  `cache_final_reserved_bytes=0`; checkpoints cycle 1/48/96
  `store_approx_bytes` `20,448` / `709,776` / `1,275,024`; discontinuities
  `15 / 15`; byte-for-byte identical to M13 `6ca3a05`.

**Verdict:** All five release benchmark suites passed on `a16675f`; zero
confirmed regressions vs M13 `6ca3a05`.

## Milestone 14.2: M14.2 Focused Release Benchmarks (`34edd05`, 2026-12-30)

Focused release benchmarks on Windows x64, `rustc 1.95.0`, 2026-12-30.

### `flowsurface-exchange` (`market_data`)

| Benchmark | Case | Median |
| --- | --- | ---: |
| `depth_snapshot_replace` | 50 levels | 972.2 ns |
| `depth_snapshot_replace` | 500 levels | 8.59 us |
| `depth_snapshot_replace` | 2000 levels | 37.94 us |
| `depth_incremental_diff` | 10/500 | 233.6 ns |
| `depth_incremental_diff` | 100/500 | 1.65 us |
| `depth_incremental_diff` | 10/2000 | 261.8 ns |
| `depth_incremental_diff` | 100/2000 | 1.83 us |
| `depth_payload_parse` | 100 levels | 7.43 us |
| `depth_payload_parse` | 500 levels | 34.86 us |
| `depth_payload_parse` | 2000 levels | 137.43 us |
| `depth_clone_and_mid_price` | 500 levels/side | 6.50 us |
| `depth_clone_and_mid_price` | 2000 levels/side | 24.68 us |
| `trade_buffer_batching` | 1000 trades | 3.90 us (`256.51 M trades/s`) |

### `flowsurface-data` (`domain_hotpaths`)

| Benchmark | Case | Median | Notes |
| --- | --- | ---: | --- |
| `gex_snapshot_compute` | 200 strikes | 1.90 ms | p95 `2.09 ms`, `527.25 ops/s` |
| `gex_snapshot_compute` | 1000 strikes | 9.41 ms | p95 `9.88 ms`, `106.22 ops/s` |
| `time_series_trade_ingest` | -- | 138.45 us | `36.11 M trades/s` |
| `tick_aggr_ingest` | -- | 62.44 us | `80.07 M trades/s` |

### Application replay (`flowsurface`, `bench_replay`)

| Workload | Median | Frame budget | Notes |
| --- | ---: | ---: | --- |
| `dashboard_stream_index_multi_pane_popout_burst` | 318.06 us | 1.91% | `no_match_fallbacks=0` |
| `dashboard_reconnect_backfill_replay` | 19.67 us | 0.12% | -- |
| `cache_worker_saturation_replay` | 84.93 us | 0.51% | `aux_drain_latency` median `1.20 us`, `queue_hwm=16`, `peak_reserved_bytes=61,440`, `control_admitted=true` |

- **Sustained session persistent soak (96 cycles / 12 panes):** median `480.50 us` (2.88% frame budget), `no_match_fallbacks=0`, `cache_final_reserved_bytes=0`; checkpoints cycle 1/48/96 `store_approx_bytes` `20,448` / `709,776` / `1,275,024`; discontinuities `15 / 15`.

**Verdict:** All focused release benchmarks passed on `34edd05`; zero confirmed regressions vs M14 `a16675f`.

## Milestone 15: Brand, Mascot & Motion A/B/C/D Qualification (`84383de`, 2027-01-02)

Baseline: M14.5 HEAD `5fc5163`. Verified code: `84383de` (8 atomic commits on branch `refactor/enterprise-reengineering`; measured before branch publication). Environment: Windows x64, `rustc 1.95.0`, `RUSTFLAGS="-D warnings"`, `--locked`. Release replay figures were measured on `d6f3f88`; the isolated live desktop A/B/C/D runs compare release executables built from `5fc5163` and `84383de` with identical `1280×720` Starter/Default isolated `FLOWSURFACE_DATA_PATH`.

### Release replay benchmarks (`5fc5163` vs `d6f3f88`)

| Workload | Pre-M15 `5fc5163` | M15 `d6f3f88` | Delta | Frame budget / Notes |
| --- | ---: | ---: | ---: | --- |
| `dashboard_stream_index_multi_pane_popout_burst` | 15.70 us | 14.02 us | -10.7% | 0.08% frame budget, `no_match_fallbacks=0` |
| `dashboard_reconnect_backfill_replay` | 19.48 us | 18.99 us | -2.5% | 0.11% frame budget |
| `cache_worker_saturation_replay` | 91.53 us | 106.73 us | +16.6% | Within host noise floor; 0.64% frame budget; `aux_drain_latency` 1.20 us, `q_hwm=16`, `peak_bytes=61440` |
| `kline_live_trade_dedup_50k` | 190.60 us | 163.76 us | -14.1% | 0.98% frame budget |
| `sustained_session_persistent_soak` | 395.00 us | 378.10 us | -4.3% | 2.27% frame budget; byte-identical checkpoints `store=1,271,072 B`; `discont=15/15`; `cache_final_reserved_bytes=0` |

- **`flowsurface-data/e2e_replay`:** steady heap delta `0 B` across all 5 workloads; 120-cycle persistent soak median `72.70 us`, peak `2.66 MiB`, `0 B` retained after drop.

### Live isolated release desktop A/B/C/D benchmarks (`5fc5163` vs `84383de`)

Identical `1280×720` Starter/Default workspace with isolated `FLOWSURFACE_DATA_PATH`.

| Variant | Startup ready | Active Working Set | Private | Dedicated GPU | Active CPU (5s) | Minimized CPU (5s) |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| A. Pre-M15 (`5fc5163`) | 8,365 ms | 282.93 MiB | 270.53 MiB | 85.77 MiB | 187.5 ms (3.8%) | 140.6 ms (2.8%) |
| B. M15 Standard (`84383de`) | 8,332 ms | 186.61 MiB (-96.32 MiB / -34.0%) | 240.03 MiB (-30.50 MiB) | 85.77 MiB (0.00 MiB overhead) | 234.4 ms (4.7%, animating Neri at 12.5 FPS) | 125.0 ms (2.5%) |
| C. M15 Reduced (`84383de`) | 8,207 ms | 192.16 MiB (-90.77 MiB) | 239.74 MiB | 85.77 MiB | 296.9 ms (5.9%) | 140.6 ms |
| D. M15 Disabled (`84383de`) | 7,930 ms | 195.56 MiB (-87.37 MiB) | 244.88 MiB | 85.77 MiB | 171.9 ms (3.4%, below Pre-M15) | 140.6 ms |

### M15 Startup Experience & Splash Screen Redesign (Baseline `9b47284` vs Redesigned Release)

Live isolated Windows x64 release builds (`rustc 1.95.0`, `RUSTFLAGS="-D warnings"`, `--locked`) comparing the pre-redesign baseline (`9b47284`) against the single-surface `640×400` splash redesign with zero artificial startup delays (`STARTUP_MIN_VISIBLE` and `STARTUP_READY_SETTLE` removed). Each run used isolated `FLOWSURFACE_DATA_PATH` storage (cold = empty directory; warm = reused directory after graceful shutdown) and measured `STARTUP Ready | elapsed_ms`, wall-clock ready time, and post-startup Working Set / Private Memory / 3 s active CPU once the Starter workspace was open.

| Variant | Wall Ready | `STARTUP Ready` Log | Delta vs Baseline | Post-Startup Working Set | Private Memory | Post-Startup CPU (3 s) |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Baseline Cold (`9b47284`) | 7,991 ms | 7,936 ms | — | 255.41 MiB | 246.07 MiB | 203.1 ms |
| Baseline Warm (`9b47284`) | 7,538 ms | 7,488 ms | — | 251.43 MiB | 239.38 MiB | 250.0 ms |
| Redesigned Standard Cold | 6,674 ms | 6,608 ms | -1,328 ms (-16.7%) | 191.21 MiB (-64.20 MiB) | 246.36 MiB | 218.8 ms |
| Redesigned Standard Warm | 6,934 ms | 6,880 ms | -608 ms (-8.1%) | 185.22 MiB (-66.21 MiB) | 238.79 MiB | 234.4 ms |
| Redesigned Reduced Warm | 7,036 ms | 6,960 ms | -528 ms (-7.1%) | 188.80 MiB (-62.63 MiB) | 240.07 MiB | 234.4 ms |
| Redesigned Disabled Warm | 8,061 ms | 8,016 ms | +528 ms (live REST variance) | 188.75 MiB (-62.68 MiB) | 240.62 MiB | 187.5 ms |

*Honest measurement note:* Total `STARTUP Ready` duration is dominated by live external exchange REST metadata fetches across 5 venues (~6–8 s, ±0.5–1.0 s network variance across single runs). Removing the artificial `900 ms` minimum display hold and `650 ms` ready settle hold removes dead wait time on every launch, and switching the splash to a single opaque surface with immediate close/cleanup reduces post-startup Working Set by ~62–66 MiB with zero lingering startup CPU overhead.

### Regression investigations resolved during M15.6

- `dfe128a` removed the `+32.07 MiB` GPU VRAM cost of the `AnimatedNeriCanvas` MSAA target by rendering Neri motion without an MSAA canvas (zero-MSAA `fill_quad`) and throttled ambient Neri cadence to 80 ms (12.5 FPS).
- `84383de` integer-snapped mascot SVG bounds to prevent `vector::Cache` thrashing and fixed `RedrawRequested(now)` timestamp checks in `src/widget/toast.rs` and `src/widget/motion_reveal.rs` to prevent intermittent CPU spins.

**Verdict:** No confirmed replay regression (`cache_worker_saturation_replay` +16.6% stays within host noise floor at 0.64% frame budget); M15 Standard reduces Active Working Set by 34.0% and adds 0.00 MiB dedicated GPU overhead. Live A/B/C/D runs are single-host Windows measurements; Linux/macOS runtime GUI, non-Windows OS reduced-motion detection, Linux package installation, and live exchange sessions remain pending.

## How to reproduce

Run from the repository root on a machine with the same toolchain. The persistent
soak benchmarks (M11.1, M12, M13, M14, M14.2, and M15) run as part of the `flowsurface-data`
`e2e_replay` and `flowsurface` `bench_replay` commands below in the
release/`bench` profile:

```bash
cargo bench --locked -p flowsurface-exchange --bench market_data
cargo bench --locked -p flowsurface-data --bench domain_hotpaths
cargo bench --locked -p flowsurface-data --bench e2e_replay
cargo test --release -p flowsurface-exchange --locked ws_backpressure_replay_benchmark -- --ignored --nocapture
cargo test --release --bin flowsurface --all-features --locked bench_replay -- --ignored --nocapture
```

Quality checks for the bench targets:

```bash
cargo fmt --all -- --check
RUSTFLAGS="-D warnings" cargo clippy -p flowsurface-exchange -p flowsurface-data --benches --all-features --locked -- -D warnings
cargo test --test workspace_architecture --locked
cargo test -p flowsurface-cache --locked
cargo test -p flowsurface-gex --locked
```

## Caveats

- The M1-M3 numbers are historical baselines. Measured laptop repeatability and the
  current regression thresholds are in
  [Regression Thresholds & Acceptance Criteria](#regression-thresholds--acceptance-criteria).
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
