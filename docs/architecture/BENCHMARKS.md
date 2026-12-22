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
