# Release Qualification Checklist and Operational Runbook

Status: M11.1 release qualification pack for branch
`refactor/enterprise-reengineering` at latest verified code commit `36b4a35`.
Local qualification platform: Windows x64, `rustc 1.95.0` (local 11-command gate on
`3d63d7c`). Final post-M11.1 `Refactor CI` run `52123977769` on `36b4a35` passed on
Linux `ubuntu-latest`, macOS `macos-15-intel`, and Windows `windows-latest`. Manual
GUI smoke tests still require human execution per `AGENTS.md`.

Related documents: [ARCHITECTURE.md](ARCHITECTURE.md), [ADR.md](ADR.md),
[UPSTREAM.md](UPSTREAM.md), [BENCHMARKS.md](BENCHMARKS.md),
[ROADMAP.md](ROADMAP.md).

## 1. Final Release Qualification Checklist

### 1.1 Code quality and formatting

- [x] `cargo fmt --all -- --check` passed on `3d63d7c` (Windows x64, `rustc 1.95.0`).
- [x] `cargo clippy --workspace --all-targets --locked -- -D warnings` passed (default features).
- [x] `cargo clippy --workspace --all-targets --all-features --locked -- -D warnings` passed (all features).
- [x] Zero targeted `#[allow(...)]` regressions in `3d63d7c`.
- [x] `.github/workflows/develop-ci.yml` `quality` job hardened in `4ce0429` with default-features Clippy, tests, and doctests alongside the existing all-features steps, so PRs targeting `develop` run all bounded WebSocket tests.

### 1.2 Complete 11-command workspace quality gate

Verified locally on `3d63d7c` (Windows x64, `rustc 1.95.0`) with
`RUSTFLAGS="-D warnings"` as used by CI:

| # | Command | Result |
| ---: | --- | --- |
| 1 | `cargo fmt --all -- --check` | Passed |
| 2 | `cargo check --workspace --all-targets --locked` | Passed |
| 3 | `cargo check --workspace --all-targets --all-features --locked` | Passed |
| 4 | `cargo clippy --workspace --all-targets --locked -- -D warnings` | Passed |
| 5 | `cargo clippy --workspace --all-targets --all-features --locked -- -D warnings` | Passed |
| 6 | `cargo test --workspace --all-targets --locked` | 688 passed, 0 failed, 13 ignored |
| 7 | `cargo test --workspace --all-targets --all-features --locked` | 667 passed, 0 failed, 12 ignored |
| 8 | `cargo test --workspace --doc --locked` | 6 passed, 0 failed |
| 9 | `cargo test --workspace --doc --all-features --locked` | 6 passed, 0 failed |
| 10 | `cargo run --locked -p flowsurface-indicator-engine --bin flowsurface-indicator -- test data/indicators/sources --namespace core` | 9/9 passed |
| 11 | `cargo run --locked -p flowsurface-indicator-engine --bin flowsurface-indicator -- test indicators/sources --namespace catalog` | 27/27 passed |

#### Test breakdown

| Configuration | Result |
| --- | --- |
| Default features (`--all-targets --locked`) | **688 passed, 0 failed, 13 ignored** |
| All features (`--all-targets --all-features --locked`) | **667 passed, 0 failed, 12 ignored** |
| Doctests (default and `--all-features`) | **6 passed, 0 failed** each |
| Indicator engine sources | **9/9 core + 27/27 catalog passed** |

Doctests: 6 passed, 0 failed under both default features and `--all-features`.

Indicator engine sources: 9/9 core and 27/27 catalog passed.

#### Ignored and opt-in tests

These tests are excluded from the default 11-command gate and were not counted
in the pass totals above:

- Pre-existing GPU/live/opt-in tests in `flowsurface` (9 ignored in both runs):
  - `chart::news::live_news_sources`
  - `chart::news::reaction::live_market_reaction`
  - `chart::news::preview::render_news_tracker_preview`
  - `config_verification::saved_configurations_preserve_layouts_markets_and_settings`
  - `config_verification::render_saved_layouts_and_upstream_indicator_configuration`
  - `config_verification::render_existing_dashboard_with_window_level_indicator_browser`
  - `indicators::tests::indicator_browser_gpu_layouts_and_pointer_interactions`
  - `screen::dashboard::pane::render_gex_responsive_header`
  - `bench_replay::run_end_to_end_app_replay_benchmarks` (opt-in release replay benchmark)
- `flowsurface-exchange` (2 ignored with default features / 1 ignored with
  `--all-features`):
  - `options::deribit::sol_live_chain_contains_only_sol_options` (live Deribit API)
  - `adapter::ws::ws_backpressure_replay_benchmark` (opt-in release replay benchmark)
- `flowsurface-indicator-engine` (2 ignored in both runs):
  - `flat_open_zones_handle_dense_10k_history_under_untrusted_limits`
  - `volume_pivot_zones_handle_dense_10k_history_under_untrusted_limits`

The two opt-in release replay benchmarks run explicitly with:

```sh
cargo test --release --bin flowsurface --all-features --locked bench_replay -- --ignored --nocapture
cargo test --release -p flowsurface-exchange --locked ws_backpressure_replay_benchmark -- --ignored --nocapture
```

#### Not yet executed

- [x] Task 1 cross-platform CI fix (`b75b742`) verified green on Linux
  `ubuntu-latest`, macOS `macos-15-intel`, and Windows `windows-latest` in
  `Refactor CI` run `52102695781`.
- [x] Final post-M11.1 cross-platform `Refactor CI` run `52123977769` on
  `36b4a35` passed on all three platforms: Linux `ubuntu-latest` (job
  `161175096478`, 5m51s), macOS `macos-15-intel` (job `161175096281`, 15m22s),
  and Windows `windows-latest` (job `161175096590`, 16m38s).
- [ ] Manual GUI smoke tests still require human execution (not launched per `AGENTS.md`):
  - Native popout docking on Windows.
  - Live feed reconnect/backfill visual verification.
  - Heatmap and shader-heatmap visual gap rendering.
  - Clean exit and restart with persisted cache.
- [x] Non-Windows compilation of the Windows-only native popout docking guards
  verified by final Linux/macOS `Refactor CI` run `52123977769` on `36b4a35`.

### 1.3 Compatibility and invariants

| Check | Result |
| --- | --- |
| `Cargo.lock` vs `origin/develop` (`af06eb9`) | `git diff origin/develop..3d63d7c -- Cargo.lock` is empty |
| `indicator-engine/` vs `origin/develop` (`af06eb9`) | `git diff origin/develop..3d63d7c -- indicator-engine/` is empty |
| Saved state | `saved-state.json` v1 preserved |
| Market cache | `market.redb` schema 3 / `FSCACHE1` preserved |
| GEX snapshot cache | `gex_option_chain_v1.json` schema 1 preserved |
| Dashboard templates | Template v1 preserved |
| Indicator catalog | Indicator catalog v1 preserved |
| Upstream merge-tree | `3d63d7c` vs `upstream/main` (`1db6b67`, tag `v0.9.1`): 116 conflicting paths / 118 conflict notices; 3 more than `af06eb9` (113 / 115), zero removed and zero new conflicts introduced by M11.1; new conflicts are `exchange/Cargo.toml`, `exchange/src/adapter/hub/bybit/stream.rs`, `exchange/src/adapter/hub/mexc/stream.rs`; see [UPSTREAM.md](UPSTREAM.md) |

### 1.4 Release and PR readiness

- [x] `refactor/enterprise-reengineering` pushed and cross-platform
  `.github/workflows/refactor-ci.yml` quality-only workflow verified: final
  post-M11.1 `Refactor CI` run `52123977769` on `36b4a35` passed on all three
  platforms.
- [ ] Optional manual GUI run with an isolated `FLOWSURFACE_DATA_PATH` still
  requires human execution (do not launch the GUI without an explicit user
  request); record the built commit, platform, and any manual limitations.
- [ ] Write the PR description using
  [`.github/PULL_REQUEST_TEMPLATE.md`](../../.github/PULL_REQUEST_TEMPLATE.md)
  with explicit AI-assistance disclosure: AGY as architect/reviewer and
  Freebuff MCP as implementation agent. Include compatibility impact.
- [ ] Decide whether to remove or archive the root `TODO.md` before the final PR.
- [x] Local 11-command workspace quality gate, compatibility invariants, and
  release checklist/runbook are complete for `3d63d7c`; automated cross-platform
  qualification is verified on `36b4a35`.

## 2. Operational Runbook

### 2.1 Diagnostic log telemetry tags and remediation playbook

| Telemetry tag(s) | Meaning | Remediation |
| --- | --- | --- |
| `WS EventQueuePressure` | WebSocket event pressure telemetry: high watermark, coalesced depth/kline/trade batches, orderflow gaps, and overflow resyncs. | Expected under sustained feed bursts; coalescing and resync protect state. If `overflow_resyncs` keeps increasing, reduce active subscriptions or panes, check link/venue latency, and verify backfill coverage after reconnect. |
| `WebSocket raw frame queue overflow (backpressure)` | Raw frame queue reached its slot/byte bound (`RAW_FRAME_QUEUE_CAPACITY = 512`, `8 MiB` cap). Oversized frames are admitted only when the queue is empty. | Let the session drain and resync; check for a slow consumer or large bursts. If repeated, reduce stream count or inspect the venue feed for oversized frames. |
| `WebSocket event queue overflow (backpressure)` | Per-event bounded `EventQueue` overflowed and the session applies backpressure/resync rather than silent desync. | Confirm the session resyncs and backfill repairs gaps; inspect `WS EventQueuePressure` counters. Reduce concurrent high-rate streams if persistent. |
| `CACHE WorkerQueueFull` | Persistent cache worker queue reached `CACHE_WORKER_QUEUE_CAPACITY` and shed work. | Back off concurrent cache work and let the worker drain; avoid overlapping large backfills. Work is refetchable from the venue or archive. If frequent, inspect saturation replay thresholds in [BENCHMARKS.md](BENCHMARKS.md). |
| `CACHE WorkerBudgetFull` | Persistent cache write exceeded the worker byte budget and was shed. | Same as queue saturation; retry after pending writes drain. If persistent, split large fetch ranges or verify cache pressure against the documented byte budget. |
| `CACHE ControlQueueWaiting` | A cache control/invalidation job waited for worker capacity instead of being dropped. | Expected during saturation; control invalidation still executes. If frequent, reduce background cache load. |
| `CACHE WriteRejected` | A cache write was rejected because its epoch is stale (`reason=stale_epoch`). | Expected after cache invalidation or epoch change. No action if it follows a clear/invalidation; if continuous, verify epoch bumps are not looping and refetch affected ranges. |
| `CACHE WriteSkipped` | A stale-epoch write was skipped before queue insertion. | Same as `WriteRejected`; stale work is intentionally ignored so old data cannot overwrite new cache state. |
| `CACHE JobPanicked` | A persistent cache worker job panicked; panic isolation keeps the worker available. | Capture the log with operation context and report a bug. Restart if needed; for a persistent failure, test with an isolated `FLOWSURFACE_DATA_PATH` and quarantine the cache as described below. |
| `GEX SaveSkipped` | GEX snapshot save skipped because its generation or revision is stale. | Expected when a newer snapshot or invalidation supersedes the write. No action unless it repeats without newer data appearing; then check invalidation/revision churn. |
| `GEX PersistentInvalidated` | Persisted GEX snapshot was invalidated for the recorded `owner`/`epoch`; the next valid snapshot rewrites it. | Expected after owner/epoch changes. If it repeats while GEX data never appears, verify fetch completion and retargeting/epoch handling. |
| `GEX FetchCompletionIgnored` | A GEX fetch completion arrived for a stale epoch and was ignored. | Expected after invalidation, retargeting, or underlying change. If all completions are ignored, inspect epoch transitions and the fetch owner. |
| `GEX WriterPanicked` | GEX persistence writer panicked; panic isolation leaves the prior valid file intact. | Capture the log and restart. The atomic replacement keeps the prior valid `gex_option_chain_v1.json`; if the file is repeatedly rejected, move it aside in an isolated data directory and refetch. |
| `HEATMAP PauseBufferOverflow` | Heatmap pause buffer exceeded its bound (`MAX_PAUSE_BUFFER_SNAPSHOTS = 2,048`); history is preserved with an explicit discontinuity marker (`action=preserve_history_mark_discontinuity`). | Expected after a long pause away from the live edge. Replay is bounded (`MAX_PAUSE_REPLAY_PER_STEP = 256`) and timestamp-ordered; resume to the live edge or reduce pause duration. The discontinuity markers explain the gap. |

### 2.2 Cache quarantine, invalidation, and isolated testing

`data::data_path` checks `FLOWSURFACE_DATA_PATH` first and then falls back to
the platform data directory under `flowsurface/`. Never run destructive cleanup
against the normal data directory when testing.

#### Isolated test setup

1. Create a throwaway directory outside the real data directory.
2. Set `FLOWSURFACE_DATA_PATH` for the test process only. In PowerShell:
   `$env:FLOWSURFACE_DATA_PATH = "C:\temp\flowdepth-m11-test"`. In bash:
   `export FLOWSURFACE_DATA_PATH="/tmp/flowdepth-m11-test"`.
3. Launch only the build requested for the test and confirm it uses the isolated
   directory. Expect `saved-state.json`, `metadata-cache.json`,
   `market_data/cache/market.redb`, `gex_option_chain_v1.json`, and `logs/` in
   that directory.
4. When finished, close the application and delete the throwaway directory.

#### Cache invalidation and quarantine

- Normal invalidation: use the application's cache clear action. Cache work is
  handed to the bounded worker; an epoch bump makes in-flight stale writes log
  `CACHE WriteRejected` or `CACHE WriteSkipped` and be ignored. The cache is
  rebuilt on demand.
- Manual reset in an isolated directory: close the application first, then
  rename or remove `market_data/cache/market.redb`. Restarting recreates the
  schema 3 cache. Do not delete the database while the application is running.
- Corrupt database: the cache performs semantic validation; an invalid or
  corrupt `market.redb` is quarantined and recreated. Check the log for the
  quarantine event and inspect the isolated data directory for the quarantined
  file before reporting a defect.
- GEX snapshot reset: close the application, then move
  `gex_option_chain_v1.json` aside in the isolated directory. The next GEX
  fetch writes a fresh schema 1 snapshot atomically; an interrupted replacement
  preserves the prior valid file.
- Saved-state reset: close the application and back up `saved-state.json` and
  its backups before removing them from the isolated directory. Saved-state v1
  remains compatible.

## 3. Independent AGY Review Log (Phase II: M9A – M11.1)

AGY acted as architect/reviewer; Freebuff MCP acted as implementation agent.
Completed tasks either passed independent review on the first pass (`APPROVED`
after independent diff review and validation) or had concrete
`REQUEST_CHANGES` findings fixed before `APPROVED`, as recorded in the
`Review cycle` column below. The M11 documentation pack was committed with
`495b6f1` and `88a45dd`.

### M9A — Correctness remediation

Freebuff persistent conversation ID: `2026-12-26T18-11-14.069Z`

| Task | Commit(s) and subject | Changed files | Review cycle | Verified tests |
| --- | --- | --- | --- | --- |
| M9A-1 | `04cc9d8` `fix(dashboard): canonicalize market-data routing, store identity, and watermarks` | `data/src/store.rs`, `data/src/store/depth.rs`, `data/src/store/klines.rs`, `data/src/store/tests.rs`, `data/src/store/tick_cursor.rs`, `data/src/store/trades.rs`, `src/chart/heatmap.rs`, `src/chart/kline.rs`, `src/connector/market.rs`, `src/screen/dashboard.rs`, `src/screen/dashboard/stream_index.rs` | `REQUEST_CHANGES` (test helper ticksize/qty order + Heatmap cross-metadata test) -> `APPROVED` | Store/dashboard/heatmap unit tests; M9A closure quality gate (631 passed, 0 failed, 11 ignored; 6 doctests; 9 core + 27 catalog sources) |
| M9A-2 | `42e4928` `fix(cache): bound persistent cache worker resources, epoch gating, and async GEX cache I/O` | `src/app/market_events.rs`, `src/app/tick.rs`, `src/connector/fetcher.rs`, `src/connector/gex.rs`, `src/connector/gex/coordinator.rs`, `src/connector/gex/tests.rs`, `src/connector/persistent_cache.rs`, `src/main.rs` | `REQUEST_CHANGES` (clippy redundant closure, stale allow, saturated `clear_market_cache_async` control lane & upfront `StaleEpoch` rejection) -> `APPROVED` | Cache worker and GEX unit tests (`src/connector/persistent_cache.rs`, `src/connector/gex/tests.rs`); M9A closure quality gate |
| M9A-3 | `37ca5fd` `fix(gex): harden persistence epochs, async invalidation, and atomic replacement` | `src/app/layout_window.rs`, `src/app/market_events.rs`, `src/app/modals.rs`, `src/app/tick.rs`, `src/connector/gex.rs`, `src/connector/gex/coordinator.rs`, `src/connector/gex/fetch.rs`, `src/connector/gex/persistence.rs`, `src/connector/gex/tests.rs`, `src/main.rs` | `APPROVED` (first pass) | GEX persistence/epoch unit tests (`src/connector/gex/tests.rs`); M9A closure quality gate |
| M9A-4 | `7f08286` `fix(heatmap): preserve depth history across pause overflow with explicit discontinuities and bounded replay` | `data/src/chart/heatmap.rs`, `src/chart/heatmap.rs` | `REQUEST_CHANGES` (O(1) discontinuity-bridging guard for absent levels & drop frames `< last_snapshot_time`) -> `APPROVED` | Heatmap discontinuity/pause-replay unit tests; M9A closure quality gate |
| M9A docs | `406c283` `docs(roadmap): record verified M9A completion and updated upstream reference` | `TODO.md`, `docs/architecture/ROADMAP.md` | `APPROVED` (first pass) | Documentation-only; no code tests required |

### M9B — End-to-end market-data backpressure

Freebuff persistent conversation ID: `2026-12-26T20-44-55.463Z`

| Task | Commit(s) and subject | Changed files | Review cycle | Verified tests |
| --- | --- | --- | --- | --- |
| M9B transport | `75f18ce` `feat(exchange): enforce bounded WS transport and event-aware backpressure` | `exchange/Cargo.toml`, `exchange/src/adapter/ws.rs` | `REQUEST_CHANGES` (non-blocking `OpCode::Ping` & empty-queue oversized-frame admission) -> `APPROVED` | Deterministic WebSocket backpressure/resync tests under default features and `--all-features`; `ws_backpressure_replay_benchmark` opt-in benchmark |
| M9B propagation | `4ca47d4` `fix(dashboard): propagate orderflow gaps and depth discontinuities downstream` | `src/chart/heatmap.rs`, `src/connector/iceberg.rs`, `src/screen/dashboard.rs` | `APPROVED` (first pass) | Dashboard/orderflow/heatmap discontinuity tests; M9 workspace quality gate |

### M9C — Release and replay benchmarks

Freebuff persistent conversation ID: `2026-12-26T21-25-50.813Z`

| Task | Commit(s) and subject | Changed files | Review cycle | Verified tests |
| --- | --- | --- | --- | --- |
| M9C-1 | `2cd9e24` `perf(bench): add deterministic end-to-end replay, backpressure, and saturation benchmarks` | `data/Cargo.toml`, `data/benches/e2e_replay.rs`, `exchange/src/adapter/ws.rs`, `src/bench_replay.rs`, `src/connector/persistent_cache.rs`, `src/main.rs`, `src/screen/dashboard.rs` | `REQUEST_CHANGES` (bench format arg & clippy lints in `e2e_replay.rs` / `ws.rs`) -> `APPROVED` | Release replay benchmarks executed (`e2e_replay`, `bench_replay`, `ws_backpressure_replay_benchmark`); results and thresholds recorded in [BENCHMARKS.md](BENCHMARKS.md) |
| M9C docs | `3a8bde7` `docs(benchmarks): record M9C replay benchmarks, develop comparison, and thresholds` | `TODO.md`, `docs/architecture/BENCHMARKS.md`, `docs/architecture/ROADMAP.md` | `APPROVED` (first pass) | Documentation-only; benchmark results reproduced and recorded |

### M10 — Deep architectural re-engineering

Freebuff persistent conversation ID: `2026-12-26T22-12-09.290Z`

| Task | Commit(s) and subject | Changed files | Review cycle | Verified tests |
| --- | --- | --- | --- | --- |
| M10-1 (M10B) | `4e91140` `refactor(dashboard): extract reconnect backfill state and policies into dashboard::backfill` | `src/screen/dashboard.rs`, `src/screen/dashboard/backfill.rs` | `APPROVED` (first pass) | Dashboard backfill/reconnect unit tests; final local gate on `49fd1e3` |
| M10-2 (M10D) | `f37d22b` `refactor(fetcher): extract diagnostic formatters and pure fetch policies into submodules` | `src/connector/fetcher.rs`, `src/connector/fetcher/format.rs`, `src/connector/fetcher/policy.rs` | `APPROVED` (first pass) | Fetcher format/policy unit tests; final local gate on `49fd1e3` |
| M10-3 (M10C) | `f3e989b` `refactor(charts): extract volume bubbles overlay from kline into kline::overlay::bubbles` | `src/chart/kline.rs`, `src/chart/kline/overlay/bubbles.rs`, `src/chart/kline/overlay/mod.rs` | `APPROVED` (first pass) | Kline overlay unit tests; final local gate on `49fd1e3` |
| M10-4 (CI + M10E + M10F) | `15453b9` `ci(quality): add cross-platform quality-only workflow for refactor branches`; `49fd1e3` `refactor(exchange): share OI limit helper and verify indicator catalog invariants` | `.github/workflows/refactor-ci.yml`; `data/src/chart/indicator.rs`, `data/src/chart/indicator/catalog.rs`, `exchange/src/adapter.rs`, `exchange/src/adapter/hub/binance/fetch.rs`, `exchange/src/adapter/hub/bybit/fetch.rs` | `APPROVED` (first pass) | OI limit unit tests, indicator catalog invariant tests, and local 11-command gate on `49fd1e3` (659 passed / 13 ignored default; 647 passed / 12 ignored all-features; 6 doctests; 9 core + 27 catalog sources); later verified cross-platform by final post-M11.1 `Refactor CI` run `52123977769` on `36b4a35` |

### M11 — Final qualification and upstream compatibility

Freebuff persistent conversation ID: `2026-12-26T23-08-44.378Z`

| Task | Commit(s) and subject | Changed files | Review cycle | Verified tests |
| --- | --- | --- | --- | --- |
| M11 docs (this pack) | `495b6f1` `docs(benchmarks): record M11.1 persistent soak and interleaved A/B results`; `88a45dd` `docs(architecture): update roadmap, checklist, ADRs, architecture, and upstream report for M11.1` | `docs/architecture/ADR.md`, `docs/architecture/ARCHITECTURE.md`, `docs/architecture/UPSTREAM.md`, `docs/architecture/RELEASE_CHECKLIST.md`, `docs/architecture/ROADMAP.md`, `TODO.md` | `REQUEST_CHANGES` (review polish) -> `APPROVED` | Documentation-only; `git diff --check`; local 11-command gate on `49fd1e3` recorded in section 1.2; final post-M11.1 `Refactor CI` run `52123977769` passed on all three platforms; manual GUI smoke test pending human execution |

### M11.1 — Final stabilization and acceptance

Freebuff persistent conversation IDs: `2026-12-26T23-08-44.378Z` (Tasks 1–6); `2026-12-27T13-38-19.237Z` (Tasks 7–8)

| Task | Commit(s) and subject | Review / verification |
| --- | --- | --- |
| M11.1 Task 1 | `ea8ae11` `docs(todo): add M11.1 stabilization tracking section`; `b75b742` `fix(app): guard Windows-only Arc import in layout_window` | Verified green on Linux `ubuntu-latest`, macOS `macos-15-intel`, Windows `windows-latest` (`Refactor CI` run `52102695781`) |
| M11.1 Task 2 | `c2d2a46` `fix(exchange): enforce genuinely bounded websocket event queues` | Strict queue invariant, bounded `BookDelta`/disconnect reasons, lossless compaction, `capacity_waker` + `send_critical_async`, bounded critical wait preserving heartbeat liveness |
| M11.1 Task 3 | `fcf104f` `fix(binance): isolate multi-market raw orderflow trade batches and gaps` | Per-ticker `TradeAdapter` buffering with global cap and isolated shedding/gap markers, homogeneous fast path + mixed-batch partitioning, guaranteed multi-market `Reconnect` delivery |
| M11.1 Task 4 | `64ef482` `fix(gex): track async cache load states and recover from transient failures` | Typed `CacheReadError`, `CacheLoadState`, bounded exponential backoff retries from `take_cache_load_requests(now)`, stale-epoch/invalidation protection |
| M11.1 Task 5 | `4078fa9` `fix(cache): add bounded explicit shutdown and restart flush for cache worker` | `shutdown_with_timeout` + `flush_with_timeout` on `CACHE_WORKER`, `CACHE_WORKER_SHUTDOWN_TIMEOUT = 3s`, wired on exit/restart/startup exit/post-`daemon.run()` |
| M11.1 Task 6 | `e13d330` `fix(heatmap): propagate depth coalescing and resync discontinuities end-to-end` | `Event::DepthDiscontinuous` (`Coalesced`/`Resynced`), `DepthSyncMachine::take_resynced`, `TickerStore::mark_depth_discontinuity`, `ShaderHeatmap`/`GridRing` gap clearing, both heatmap types marked on disconnect |
| M11.1 Task 7 | `3d63d7c` `perf(bench): add persistent-instance sustained-session soak benchmarks` | Persistent-instance soak benchmarks + `TickerStore::approx_bytes`; local 11-command gate on `3d63d7c` passed (688 default / 667 all-features / 6 doctests / 9+27 indicators); upstream merge-tree 118 notices vs `origin/develop` 115 (+3, zero new by M11.1) |
| M11.1 Task 7 (CI) | `4ce0429` `ci(develop): run default-features clippy, tests, and doctests on develop PRs` | Added default-features Clippy, tests, and doctests to the `quality` job so PRs targeting `develop` run all bounded WebSocket tests |
| M11.1 follow-up | `495b6f1` `docs(benchmarks): record M11.1 persistent soak and interleaved A/B results` | Recorded M11.1 persistent-instance soak and 3-round interleaved A/B benchmark results; updated `TODO.md` and `BENCHMARKS.md` |
| M11.1 follow-up | `88a45dd` `docs(architecture): update roadmap, checklist, ADRs, architecture, and upstream report for M11.1` | Updated `ROADMAP.md`, `RELEASE_CHECKLIST.md`, `ADR.md` (ADR-14/ADR-15), `ARCHITECTURE.md`, and `UPSTREAM.md` for verified M11.1 facts |
| M11.1 follow-up | `36b4a35` `test(cache): synchronize reservation check in panic shutdown test` | Fixed deterministic Windows test race from `Refactor CI` run `52121581603`; targeted test and full `connector::persistent_cache` module passed locally with `RUSTFLAGS="-D warnings"` (1 + 29 tests) |
| M11.1 Task 8 | Final qualification gate and M11.1 qualification report | Local 11-command gate passed on `3d63d7c`; final post-M11.1 cross-platform `Refactor CI` run `52123977769` on `36b4a35` passed on Linux `ubuntu-latest` (job `161175096478`, 5m51s), macOS `macos-15-intel` (job `161175096281`, 15m22s), and Windows `windows-latest` (job `161175096590`, 16m38s); manual GUI smoke tests still require human execution per `AGENTS.md` |
