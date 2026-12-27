# FlowDepth Enterprise Re-engineering — Current Status & TODO

- **Branch:** `refactor/enterprise-reengineering` (tracking `origin/refactor/enterprise-reengineering`)
- **Latest verified code commit:** `36b4a35` (M11.1 Done & Verified for automated cross-platform qualification; manual GUI smoke test pending human execution)
- **Aligned `origin/develop` base:** `af06eb9` (merged via `338343f`)
- **Upstream reference:** `upstream/main` at `1db6b67` (tag `v0.9.1`)
- **Phase II status:** M9A–M10 Done & Verified; M11.1 Done & Verified for automated cross-platform qualification — local Windows 11-command gate passed on `3d63d7c`; final post-M11.1 `Refactor CI` run `52123977769` on `36b4a35` passed on Linux, macOS, and Windows; manual GUI smoke test still requires human execution per `AGENTS.md`
- **Active Freebuff persistent conversation IDs:** `2026-12-26T23-08-44.378Z` (M11.1 Tasks 1–6); `2026-12-27T13-38-19.237Z` (M11.1 Tasks 7–8); `2026-12-27T16-08-03.004Z` (M12)
- **Detailed docs:** `docs/architecture/{ARCHITECTURE,ROADMAP,BENCHMARKS,ADR,UPSTREAM,RELEASE_CHECKLIST}.md`

---

## Completed Milestones

### Phase I (M0 – M7) — Done & Verified
- **M0–M1 (`d83ce64`, `130cd69`, `0302187`, `a365795`, `e92bd50`, `1371863`):** Deep discovery, baseline quality gate, architecture docs, 26 integration/characterization tests (`exchange/tests/`, `data/tests/`), 6 doctests, and zero-dependency release microbenchmarks (`exchange/benches/market_data.rs`, `data/benches/domain_hotpaths.rs`).
- **M2 (`ce384f3`, `6daf4ca`, `1fb7636`, `23801a2`, `4d2d684`, `3a4004f`):** Extracted `DepthSyncMachine<P: DepthSyncPolicy>` (`depth_sync.rs`), deduplicated interval parsing (`timeframe_parse.rs`), simplified `AdapterHandles` dispatch macros, added bounded WS drop telemetry (`EventSender`), and optimized `DeOrder` streaming visitor + `depth.rs` hot paths (~2.8x faster 100-level parse; -52% on 2,000-level snapshot replace).
- **M3 (`09627a9`, `f45bdcb`, `8ec2af5`, `7116c20`, `421a617`):** Split `data/src/chart/gex.rs` (4,481 LOC) into 9 submodules under `data/src/chart/gex/`; extracted `data/src/persistence/` reducing `data/src/lib.rs` to a facade; optimized GEX scenario Black-Scholes terms (~2.2–2.3x faster on 200 and 1,000 strikes).
- **M4 (`51dc592`, `2f4e2ce`, `2ba816c`):** Extracted GEX, VWAP, and Session Profile overlays into `src/chart/kline/overlay/` (keeping `src/chart/kline.rs` in place for upstream merge compatibility; 8,104 → 5,680 LOC).
- **M5 (`1afedbb`, `e998174`, `8dc7c1b`, `8b75807`, `2b2fe70`, `dd222a3`, `168aa13`):** Boxed large `Pane::Content` / `Message` variants; added O(subscribers) `StreamIndex` and dirty-flag `StreamCache`; extracted `Flowsurface::update` handlers into `src/app/{market_events,tick,layout_window,modals}.rs`; skipped inactive-iceberg `OrderFlow` clones/allocations.
- **M6 (`8dc7cd9`, `b1e34e8`, `8fd2bb5`, `03403f0`, `4ae852c`, `e3bbaee`):** Split `src/connector/gex/` into `coordinator`, `fetch`, `persistence`, `tests`; debounced async GEX persistence; offloaded `redb` cache I/O off UI/async worker threads; bounded `Arc<Depth>` in `HeatmapChart::pause_buffer`; cleanup of stale allows, dead DTO fields and noisy comments.
- **M7 (`7b2ce01`, `5ba8b61`):** Humanization pass, CI hardening (`.github/workflows/develop-ci.yml` adds default-features check + workspace doctests), ADRs (`ADR.md`), and isolated `git merge-tree` upstream report (`UPSTREAM.md`).

### Phase II — M8 Done & Verified
- **M8 (`338343f`, `6965b0b`):** Merged `origin/develop` (`af06eb9`) cleanly into `refactor/enterprise-reengineering` without rewriting history. Reconciled `TickerStore` / `MarketData` with `StreamIndex`, `StreamCache` (now caching `MarketPolicy`), `kline/overlay/`, `src/app/` handlers (including native popout docking and `modal::settings`), and offloaded `redb` cache. Updated `ARCHITECTURE.md` and `ROADMAP.md`.

### Phase II — M9 Done & Verified (Correctness, Stability & Performance)
M9 (M9A + M9B + M9C) is Done & Verified on `refactor/enterprise-reengineering` with commits `04cc9d8`, `42e4928`, `37ca5fd`, `7f08286`, `406c283`, `75f18ce`, `4ca47d4`, `2cd9e24`, `3a8bde7`:

**M9A — Correctness remediation:**
- `04cc9d8` `fix(dashboard): canonicalize market-data routing, store identity, and watermarks`
- `42e4928` `fix(cache): bound persistent cache worker resources, epoch gating, and async GEX cache I/O`
- `37ca5fd` `fix(gex): harden persistence epochs, async invalidation, and atomic replacement`
- `7f08286` `fix(heatmap): preserve depth history across pause overflow with explicit discontinuities and bounded replay`
- `406c283` `docs(roadmap): record verified M9A completion and updated upstream reference`

**M9B — End-to-end market-data backpressure:**
- `75f18ce` `feat(exchange): enforce bounded WS transport and event-aware backpressure`
- `4ca47d4` `fix(dashboard): propagate orderflow gaps and depth discontinuities downstream`

**M9C — Release & replay benchmarks:**
- `2cd9e24` `perf(bench): add deterministic end-to-end replay, backpressure, and saturation benchmarks`
- `3a8bde7` `docs(benchmarks): record M9C replay benchmarks, develop comparison, and thresholds`
- Post-M9B release benchmarks (`4ca47d4` existing benches, `2cd9e24` replay benches), the `origin/develop` (`af06eb9`) comparison and regression thresholds are recorded in `docs/architecture/BENCHMARKS.md`.

M9A closure gate results: **631 tests passed, 0 failed, 11 ignored**; **6/6 doctests**; **9/9 core + 27/27 catalog `.ind` indicator sources**; `Cargo.lock` and `indicator-engine/` unchanged. Final local gate on `49fd1e3`: **659 passed / 0 failed / 13 ignored** default; **647 passed / 0 failed / 12 ignored** `--all-features`; **6/6 doctests**; **9/9 core + 27/27 catalog `.ind` sources**.

### Phase II — M10 Done & Verified (Deep Architectural Re-engineering)
M10 is Done & Verified on `refactor/enterprise-reengineering` with commits `4e91140`, `f37d22b`, `f3e989b`, `15453b9`, `49fd1e3`:
- `4e91140` `refactor(dashboard): extract reconnect backfill state and policies into dashboard::backfill`
- `f37d22b` `refactor(fetcher): extract diagnostic formatters and pure fetch policies into submodules`
- `f3e989b` `refactor(charts): extract volume bubbles overlay from kline into kline::overlay::bubbles`
- `15453b9` `ci(quality): add cross-platform quality-only workflow for refactor branches`
- `49fd1e3` `refactor(exchange): share OI limit helper and verify indicator catalog invariants`

---

## Remaining Work (TODO)

### M11 — Final Qualification & Upstream Compatibility (Phase II) — Done & Verified (automated qualification; manual GUI smoke test pending human execution)

Local Windows qualification complete on `49fd1e3` (Windows x64, `rustc 1.95.0`):
- [x] Complete local 11-command workspace quality gate with `RUSTFLAGS="-D warnings"`: fmt/check/clippy passed; default tests 659 passed / 0 failed / 13 ignored; all-features tests 647 passed / 0 failed / 12 ignored; doctests 6 passed / 0 failed; indicator sources 9/9 core + 27/27 catalog.
- [x] Refresh [ARCHITECTURE.md](docs/architecture/ARCHITECTURE.md), [ADR.md](docs/architecture/ADR.md) (ADR-09–13), [UPSTREAM.md](docs/architecture/UPSTREAM.md) and [ROADMAP.md](docs/architecture/ROADMAP.md); create [RELEASE_CHECKLIST.md](docs/architecture/RELEASE_CHECKLIST.md) with runbook and AGY review log (committed with `495b6f1` and `88a45dd`).
- [x] Isolated read-only `git merge-tree` simulation against `upstream/main` at `1db6b67` (tag `v0.9.1`): 116 conflicting paths / 118 notices vs `origin/develop` 113 / 115; +3 content conflicts, zero removed.
- [x] Verify `Cargo.lock` and `indicator-engine/` unchanged vs `origin/develop` (`af06eb9`); saved-state v1, `market.redb` schema 3 / `FSCACHE1`, `gex_option_chain_v1.json` schema 1, template v1 and indicator catalog v1 preserved.

Release follow-ups:
- [x] Push `refactor/enterprise-reengineering` and run `.github/workflows/refactor-ci.yml`: final post-M11.1 `Refactor CI` run `52123977769` on `36b4a35` passed Linux `ubuntu-latest` (5m51s), macOS `macos-15-intel` (15m22s), and Windows `windows-latest` (16m38s), including non-Windows compilation of docking guards and multi-platform release checks.
- [ ] Optional manual GUI smoke test using an isolated `FLOWSURFACE_DATA_PATH` still requires human execution (GUI not launched per `AGENTS.md`).
- [ ] Decide whether to remove or archive this root `TODO.md` before the final PR.
- [ ] Write final PR description using `.github/PULL_REQUEST_TEMPLATE.md` with explicit AI-assistance disclosure (AGY as architect/reviewer + Freebuff MCP as implementation agent).

### M11.1 — Final Stabilization & Acceptance — Done & Verified (automated cross-platform qualification; manual GUI smoke test pending human execution)

- **Reference audit commit:** `cabc099`
- **Persistent Freebuff conversation IDs:** `2026-12-26T23-08-44.378Z` (Tasks 1–6); `2026-12-27T13-38-19.237Z` (Tasks 7–8)

- [x] **Task 1 (P0): Fix cross-platform CI (Linux/macOS `Refactor CI`)** — `b75b742` (plus `ea8ae11` TODO tracking); verified green on Linux/macOS/Windows (`Refactor CI` run `52102695781`).
- [x] **Task 2 (P1): Enforce genuinely bounded WebSocket queues (`exchange/src/adapter/ws.rs`)** — `c2d2a46`; bounded WS queues + compaction + async backpressure.
- [x] **Task 3 (P1): Fix Binance multi-market raw trade handling (`exchange/src/adapter/hub/binance/stream.rs`, `exchange/src/adapter/ws.rs`)** — `fcf104f`; Binance multi-market raw trade isolation + WS mixed-batch partitioning.
- [x] **Task 4 (P1): Fix GEX asynchronous cache recovery (`src/connector/gex/coordinator.rs`)** — `64ef482`; GEX async cache load state machine + typed `CacheReadError` + bounded retries.
- [x] **Task 5 (P2): Verify and harden persistent cache worker shutdown** — `4078fa9`; bounded explicit cache worker shutdown & in-process restart flush.
- [x] **Task 6 (P2): Audit heatmap continuity and data-quality semantics across depth coalescing** — `e13d330`; `Event::DepthDiscontinuous` (`Coalesced`/`Resynced`), `ShaderHeatmap`/`GridRing` gap clearing, and `TickerStore` propagation.
- [x] **Task 7 (P2): Improve performance qualification (persistent-instance soak test + depth/clone A/B regression investigation against `origin/develop`)** — `3d63d7c`; persistent-instance soak benchmarks + 3-round interleaved A/B `market_data` investigation.
- [x] **Task 8 (P0): Final qualification gate, cross-platform CI verification, and M11.1 qualification report** — local 11-command quality gate passed on `3d63d7c`: 688 default / 667 all-features / 6 doctests / 9+27 indicators; final post-M11.1 `Refactor CI` run `52123977769` on `36b4a35` passed all three platforms — `ubuntu-latest` (job `161175096478`, 5m51s), `macos-15-intel` (job `161175096281`, 15m22s), and `windows-latest` (job `161175096590`, 16m38s). Follow-up commits: `4ce0429` (`ci(develop): run default-features clippy, tests, and doctests on develop PRs`), `495b6f1` (`docs(benchmarks): record M11.1 persistent soak and interleaved A/B results`), `88a45dd` (`docs(architecture): update roadmap, checklist, ADRs, architecture, and upstream report for M11.1`), and `36b4a35` (`test(cache): synchronize reservation check in panic shutdown test`, which fixed the Windows CI race from run `52121581603`). Manual GUI smoke test still requires human execution per `AGENTS.md`.

### M12 — Deep Architectural Decomposition & Decoupling (Planned)

- **Baseline:** HEAD `9f1a475`; working-tree edits pending AGY review (no M12 commits yet).
- **Path convention:** keep all upstream entry files in place (`exchange/src/adapter/ws.rs`, `src/connector/persistent_cache.rs`, `src/connector/fetcher.rs`, `src/connector/gex/coordinator.rs`, `src/screen/dashboard.rs`, `src/screen/dashboard/pane.rs`, `src/chart/kline.rs`, `src/chart/heatmap.rs`); extracted submodules go in adjacent directories (`ws/`, `persistent_cache/`, `fetcher/`, `coordinator/`, `dashboard/`, `pane/`, `kline/`, `heatmap/`) using Rust 2018+ module style (no `foo.rs` -> `foo/mod.rs` renames).
- **Preserved formats:** saved-state v1, `market.redb` schema 3 / `FSCACHE1`, `gex_option_chain_v1.json` schema 1, template v1, indicator catalog v1.
- **Scope exclusions confirmed:** `indicator-engine/` needs zero changes (imports only internal `crate::*` modules; no dependency on moved UI/connector files); `Cargo.lock` stays untouched (no dependency changes); indicator source directories stay untouched.

**Verified baseline hotspot table (HEAD `9f1a475`, exact LOC):**

| Target hotspot | Total LOC | Prod | Test | Longest functions / evidence |
|---|---:|---:|---:|---|
| `exchange/src/adapter/ws.rs` | 5,176 | 2,810 | 2,366 | `WsSession::run_with_config` (~320L session/reconnect loop); `WsConnection` impl (~220L) |
| `src/connector/persistent_cache.rs` | 4,312 | 2,409 | 1,903 | `MarketDataCache` coverage read-modify-write (`read_records`/`store_records`); `CacheWorker` queue admission/shutdown impl (lines 587–888) |
| `src/connector/fetcher.rs` | 2,729 | 2,458 | 271 | `fetch_trades_batched` (542L); `request_fetch` (376L); `add_request_with_id` (330L) |
| `src/connector/gex/coordinator.rs` | 2,314 | 2,285 | 29 (+ `gex/tests.rs` 2,864 test) | `complete_cache_load` (244L); `complete_quantwheel_with_metadata` (107L); `take_cache_load_requests` (104L) |
| `src/screen/dashboard.rs` | 4,954 | 3,822 | 1,132 | `update` (401L); `backfill_disconnected_streams` (281L); `apply_backfill_update` (240L); `distribute_fetched_data` (172L) |
| `src/screen/dashboard/pane.rs` | 4,507 | 3,650 | 857 | `view` (692L); `update` (574L); `set_content_and_streams` (364L) |
| `src/chart/kline.rs` | 5,143 | 4,699 | 444 | `draw_clusters` (~445L); `canvas::Program::draw` (~405L); `new` (~228L); `draw_candle_dp` (~210L) |
| `src/chart/heatmap.rs` | 2,493 | 1,579 | 914 | `canvas::Program::draw` (677L); `draw_volume_profile` (~126L) |
| `src/main.rs` (+ `src/app/*`) | 1,657 | 1,627 | 30 | `Flowsurface::new` (~220L); `view_with_modal` (~175L); `view` (~168L); `update` (~127L); all `app/*` handlers take `&mut Flowsurface` |

**Secondary hotspots verdict:** keep cohesive (no M12 split): `exchange/src/adapter/hub/binance/stream.rs` (1,711; 1,148 prod / 563 test), `src/chart/kline/drawing.rs` (2,584), `src/screen/dashboard/tickers_table.rs` (2,013), `src/widget/chart/comparison.rs` (1,984; helper dedup only in J1), `src/widget/chart/gex.rs` (1,881; optional pure format/normalize extraction only if touched), `src/chart/news.rs` (1,712), `src/modal/pane/settings.rs` (1,654), `src/chart.rs` (1,277), `src/widget/chart/heatmap/` (`heatmap.rs` 1,151, `ui/overlay.rs` 1,192, `scene/depth_grid.rs` 1,224, `scene/pipeline.rs` 1,051), and `data/src/{chart/kline.rs,orderflow/iceberg.rs,chart/heatmap.rs}`.

**M12 atomic task checklist:**
Every atomic commit must build, pass clippy/tests, preserve public entry paths and on-disk formats, and keep behavior unchanged unless it is an explicit fix. Each task below lists explicit acceptance criteria.

- [ ] **M12C-0 (Standalone correctness fix — execute first; commit before any M12 file split):** distinguish found / missing / corrupt-invalid (decode, checksum, schema, key) / storage (redb) / transient worker errors in `persistent_cache.rs` GEX/Derive reads (`read_gex_history_detailed`, `read_gex_proxy_history`, `read_derive_maker_trades`) and `read_value`/`read_values`; make `store_gex_snapshot` return an error, check `bucket_start`, handle insert/retain/commit errors, and never overwrite an existing hourly bucket after a DB read error; update `execute_cache_load`/`complete_cache_load` so real DB/storage errors and corrupt-only results never become `LoadedEmpty` (retry storage/worker with bounded backoff; separate invalid state; log key and kind); add regression tests for missing, corrupt, storage-error, worker-error, and bucket-preservation paths. Acceptance: no silent `.ok().flatten()` in these reads; no ignored write/commit error; coordinator tests prove storage/corrupt outcomes never transition to `LoadedEmpty`; default and all-features tests + clippy pass.
- [ ] **M12B1:** extract `ws/raw_queue.rs`, `ws/event_queue.rs`, `ws/tests/`; move bounded/unbounded raw-frame and event queue code plus existing tests. Acceptance: `ws.rs` stays entry path and re-exports the same items; queue capacities, coalescing/eviction, critical-send, gap, and overflow semantics unchanged; default and `--features unbounded-channel` tests pass; no hot-path allocation/clone changes.
- [ ] **M12B2:** extract `ws/heartbeat.rs`, `ws/transport.rs`, `ws/session.rs`; decompose `WsSession::run_with_config` into focused helpers (connect/reconnect, session I/O loop, exit/cleanup) while preserving biased-select tick-before-frame priority, drain cap, backoff/reset rules, heartbeat policy, and drop semantics. Acceptance: both feature-set test suites pass; reconnect/backoff/log behavior identical; `ws.rs` only declares modules, re-exports, and shared constants/TLS helper.
- [ ] **M12C1:** extract `persistent_cache/{error,codec,coverage}.rs` (M12C-0 typed errors/results in `error.rs`, keys/buckets/checked encode-decode in `codec.rs`, coverage interval math in `coverage.rs`). Acceptance: `persistent_cache.rs` stays entry path; M12C-0 tests pass; on-disk format (`FSCACHE1`, schema 3, keys) byte-identical.
- [ ] **M12C2:** extract `persistent_cache/{worker,database,gex,tests}.rs` (worker queue/runtime helpers and lifecycle, DB open/quarantine and table read/write helpers, GEX/Derive stores, tests). Acceptance: same public crate API; cache, shutdown/flush, epoch gating, reservation-budget, and GEX/Derive tests pass; no `foo/mod.rs` rename.
- [ ] **M12D1:** extract `dashboard/gex.rs` (`gex_consumers`, `sync_gex`, liquidity-reference reconciliation). Acceptance: `dashboard.rs` stays entry path; GEX consumer/liquidity tests pass; new helpers take explicit dependencies, not `&mut Dashboard`.
- [ ] **M12D2:** extract `dashboard/ingestion.rs` with `TradeFetchTracker` owning `pending_trade_fetches` and fetch lifecycle, plus explicit-dependency ingest/sync/distribution helpers. Acceptance: trade/depth/iceberg routing, watermarks, and metadata-update tests unchanged; `TradeFetchTracker` owns pending-map mutation; no `&mut Dashboard` parameter.
- [ ] **M12D3:** extract `dashboard/docking.rs` and `dashboard/layout.rs` (pane grid/popout/docking export-import-transfer, layout save/load/startup/policy helpers); keep existing `stream_index.rs`, `streams.rs`, `backfill.rs`. Acceptance: redocking/popout/stream-index invalidation tests pass; saved-state v1 and docking behavior unchanged; update direct field readers in the same commit.
- [ ] **M12E1:** extract `pane/content.rs` (`Content` + config/indicator/study methods, re-exported from `pane.rs`) and `pane/gex.rs` (`GexChartAsset`, liquidity reference helpers, GEX header helpers). Acceptance: `pane.rs` stays entry path; `pane::Content` and public `State` fields unchanged; existing content/indicator/GEX tests pass.
- [ ] **M12E2:** extract `pane/view.rs` (header, content dispatch, stack/controls, modal pieces); keep `State::view` signature. Acceptance: no layout/popout/indicator behavior change; GEX responsive-header and popout-button tests pass; no `Box<dyn>` or trait dispatch introduced.
- [ ] **M12E3:** extract `pane/setup.rs` (split `set_content_and_streams` into per-kind setup + stream planning) and `pane/update.rs` (split `update` into handlers returning `Option<Effect>`). Acceptance: candlestick/gex-liquidity/trade-stream reconciliation/tape-restore tests pass; `Effect`/`Action` values and `State` fields unchanged; no dynamic dispatch.
- [ ] **M12F1:** extract `coordinator/{failure,proxy,derive}.rs` with concrete state owners (`FailureState` + backoff, proxy history state, derive instruments/trades state). Acceptance: no provider traits; `coordinator.rs` stays entry path; `gex/tests.rs` passes unchanged or with path-only updates.
- [ ] **M12F2:** extract `coordinator/{chain,quantwheel,cache_load}.rs` (chain/raw/derived/history state, QuantWheel state, `CacheLoadState`/request/result/`execute_cache_load`/retry helpers); coordinator becomes facade. Acceptance: public `GexDataCoordinator` methods and `pub(crate)` hooks preserved; persistence epochs/files unchanged; GEX, quantwheel, cache-load, and M12C-0 tests pass.
- [ ] **M12G1:** extract `fetcher/{types,handler}.rs` (`FetchedData`, `FetchRange`, `FetchTaskStatus`, `FetchUpdate` etc.; `RequestHandler`, `RequestStatus`, `FetchRequest`, `FetchSpec`, suppression and empty-range cache). Acceptance: `fetcher.rs` stays entry path; handler/suppression/generation tests pass; public re-exports stable.
- [ ] **M12G2:** extract `fetcher/{request,oi,kline,trades}.rs` (`request_fetch*`, `oi_fetch_task`, `kline_fetch_task`, `fetch_trades_batched`) reusing existing `format.rs`/`policy.rs`; keep domain differences explicit (OI single range, kline pagination/contiguity, trade batching/timeouts/gap coalescing). Acceptance: kline pagination and trade-fetch tests pass; no duplicated policy helpers; no provider trait/DI abstraction.
- [ ] **M12H1:** extract `kline/{state,fetch}.rs` (trade retention/dedup/overlap, live sync, request/generation/coverage/backfill transitions, history fetch planning). Acceptance: `kline.rs` stays entry path; `kline/overlay/`, `drawing.rs`, `tpo.rs` unchanged; all kline tests pass with no behavior change.
- [ ] **M12H2:** extract `kline/render.rs` (`canvas::Program` impl, `draw_*` functions, layout helpers); keep struct/new/accessors/module wiring in `kline.rs`; overlay draw order and clipping unchanged. Acceptance: build/tests pass; rendering constants and overlay API unchanged.
- [ ] **M12H3:** extract `heatmap/{state,render}.rs` (pause buffer/replay/cleanup/ingest/iceberg state; program impl + bubble/tooltip/profile drawing, splitting the 677L `draw` into private sub-functions). Acceptance: all pause/continuity/cleanup tests pass; no depth-history/discontinuity behavior change; `heatmap.rs` stays entry path.
- [ ] **M12I1:** group `WindowState`, `DockingState`, `WorkspaceState` on `Flowsurface` and narrow `layout_window` handlers to concrete state parameters; keep `Flowsurface::new`/`update`/`view` signatures. Acceptance: compile/tests pass; window/dock/layout/save/restart behavior unchanged; no service locator or DI container.
- [ ] **M12I2:** group `MarketServices`, `GexServices`, `ModalState`, `SettingsState` and narrow `modals`/`market_events`/`tick` phase handlers (for example data-folder/open-URL take only notifications; debug-terminal/audio/theme-editor/network-editor/sidebar/GEX handlers take only their needed state). Acceptance: all app tests pass; message routing identical; handler signatures expose only needed state.
- [ ] **M12J1:** workspace-wide consistency: dedup `comparison.rs` `align_floor`/`align_ceil` onto `widget::chart::domain`; audit the three `#[allow(...)]` attrs (`connector/gex.rs:14`, `connector/gex/coordinator.rs:122`, `widget/column_drag.rs:62`), removing/fixing stale ones; narrow over-broad visibility; remove dead code and stale comments; check `tickers_table.rs`, `modal/pane/settings.rs`, `widget/chart/gex.rs`, `chart/news.rs` for duplicated helpers/domain logic without unnecessary splits. Acceptance: clippy with `RUSTFLAGS="-D warnings"` clean; no behavior change; no duplicate helpers remain in targeted spots.
- [ ] **M12K (Final qualification & docs):** run full 11-command quality gate with `RUSTFLAGS="-D warnings"`; run benchmarks and persistent soak comparison vs M11.1 (`36b4a35`) and `origin/develop` (`af06eb9`) and record in `BENCHMARKS.md`; run cross-platform `Refactor CI` (Linux/macOS/Windows); run read-only upstream `git merge-tree` check and record in `UPSTREAM.md`; sync all `docs/architecture/*.md` (`ARCHITECTURE`, `ROADMAP`, `BENCHMARKS`, `ADR`, `UPSTREAM`, `RELEASE_CHECKLIST`) and write the final M12 qualification report. Acceptance: all gates pass or are explicitly reported as not run; no unexplained regression; `indicator-engine/` and `Cargo.lock` remain unchanged; manual GUI smoke test recorded as human-executed or pending.
