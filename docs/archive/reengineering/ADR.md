# Architecture Decision Records

> Historical record. Results refer to the revisions named below. Use the [current documentation](../../README.md) for active architecture and procedures.

Status: accepted decisions for branch `refactor/enterprise-reengineering`
(baseline `931e6bd`). Related documents: [ARCHITECTURE.md](ARCHITECTURE.md),
[ROADMAP.md](ROADMAP.md), [UPSTREAM.md](UPSTREAM.md),
[UI_DESIGN_SYSTEM.md](UI_DESIGN_SYSTEM.md).

## ADR-01: Keep upstream paths and isolate Flowdepth seams

**Status:** Accepted (M1, M4, M5; decisions D5, D17)

**Context.** Flowdepth shares most of its core with upstream `flowsurface`.
Moving upstream-owned entry files would hide Flowdepth changes in rename history
and make upstream syncs harder.

**Decision.** Keep `src/chart/kline.rs`, `src/screen/dashboard.rs` and the other
upstream module paths in place. Add Flowdepth code in submodules beside them:
`src/chart/kline/overlay/` for kline overlays, `src/connector/gex/` for GEX
coordination, and `src/screen/dashboard/{stream_index,streams}.rs` for dashboard
routing and caching. Keep shared edits behind typed seams (`Event` variants,
`Pane` variants, indicator catalog entries, saved-state v1).

**Consequences.** Upstream files keep their history and API names. Flowdepth
features live in new files that upstream does not modify today. Conflicts in
shared files remain explicit and measurable; see [UPSTREAM.md](UPSTREAM.md).

**Evidence.** `51dc592`, `2f4e2ce`, `1afedbb`, `e998174`, `8dc7c1b`, `8dc7cd9`.

## ADR-02: Shared depth sync machine and streaming `DeOrder` visitor

**Status:** Accepted (M2; decisions D10–D13)

**Context.** Binance and MEXC duplicated snapshot/diff buffering, gap handling
and resync logic. Depth parsing also built an intermediate `serde_json::Value`
for every order.

**Decision.** Extract `DepthSyncMachine` behind a `DepthSyncPolicy` trait in
`exchange/src/adapter/depth_sync.rs`; venue wire diff types, sequence checks and
replay order stay in policies. Deduplicate interval aliases in
`timeframe_parse.rs`. Deserialize `DeOrder` with a streaming `Visitor` that
accepts array/object and numeric/string forms directly. Keep bounded-channel
drop telemetry explicit and preserve the `unbounded-channel` path.

**Consequences.** Venue behavior stays separate from shared state transitions.
The order parser avoids per-order JSON trees and keeps error precedence and
acceptance rules. Measured depth parse throughput improves; see
[BENCHMARKS.md](BENCHMARKS.md).

**Evidence.** `ce384f3`, `6daf4ca`, `1fb7636`, `23801a2`, `4d2d684`.

## ADR-03: Split GEX domain and precompute Black-Scholes scenario terms

**Status:** Accepted (M3; decisions D14, D16)

**Context.** `data/src/chart/gex.rs` mixed types, configuration, calculation,
metrics, flows, proxy mapping and zone tracking in one 4,458-line file. Scenario
evaluation repeated Black-Scholes validation, `sqrt`, `ln` and contract setup
for each grid price.

**Decision.** Split GEX into `types`, `config`, `calc`, `metrics`, `flows`,
`proxy`, `zones` and module tests under `data/src/chart/gex/`. Re-export every
former public item from `data::chart::gex`. Prepare per-contract Black-Scholes
terms once per snapshot, compute `ln(price)` once per grid price, and fuse
gamma/vega into one pass while preserving validation and tolerance rules.

**Consequences.** Import paths stay compatible and calculations stay numerically
compatible. The scenario hot path is about 2.2x faster on the recorded benchmark.
The `data::chart::gex` module is now a re-export facade over focused files.

**Evidence.** `09627a9`, `7116c20`, `8ec2af5`.

## ADR-04: Maintain incremental `StreamIndex` and dirty-flag `StreamCache`

**Status:** Accepted (M5; decision D18)

**Context.** Routing each market event scanned every pane, and the 16 ms tick
rebuilt stream specifications and GEX consumer lists even when dashboards did
not change.

**Decision.** Maintain a reverse stream-to-pane `StreamIndex` in
`src/screen/dashboard/stream_index.rs` that updates only changed pane
subscriptions. Cache derived stream specs and GEX consumers in `StreamCache`
with independent dirty flags in `src/screen/dashboard/streams.rs`.

**Consequences.** Event routing visits only matching subscribers. Rebuilds happen
after explicit invalidation (pane changes, layout changes or GEX consumer
changes), not on every frame. Routing is O(subscribers) for the affected stream.

**Evidence.** `1afedbb`, `e998174`, `8dc7c1b`.

## ADR-05: Box large `Pane::Content`, `Message` and visual config variants

**Status:** Accepted (M5; decision D18)

**Context.** Large inline enum variants increased the memory footprint of every
pane and message and caused stale `clippy::large_enum_variant` allowances.

**Decision.** Box large chart payloads in `Pane::Content`, large `Message`
payloads, and the large `VisualConfig` payload. Remove the remaining
`large_enum_variant` allows instead of suppressing the lint.

**Consequences.** The workspace has zero `#[allow(clippy::large_enum_variant)]`
attributes. Enum sizes are bounded while public variant names stay unchanged.

**Evidence.** `1afedbb`, `8b75807`, `dd222a3`.

## ADR-06: Debounce GEX snapshots and offload redb work from UI/async threads

**Status:** Accepted (M5, M6; decision D19)

**Context.** GEX snapshot writes ran synchronously on the UI thread, and
historical fetch futures ran synchronous redb reads/writes on async executor
threads. Adding Tokio runtime features would change `Cargo.lock`.

**Decision.** Split `src/connector/gex.rs` into `coordinator`, `fetch`,
`persistence` and tests. Persist snapshots with a dirty revision, a 1,000 ms
debounce, one in-flight save, and a background worker that writes a temp file
and renames it atomically. Share snapshots as `Arc<RawOptionChainSnapshot>`.
Run redb cache work on `std::thread::spawn` workers with
`tokio::sync::oneshot` replies; run cache invalidation through an async task.
Flush pending GEX saves on exit and restart.

**Consequences.** UI and async worker threads do not wait on blocking disk I/O.
`gex_option_chain_v1.json` stays schema v1 compatible; `market.redb` stays
schema 3. `Cargo.lock` and Tokio features are unchanged.

**Evidence.** `8dc7cd9`, `b1e34e8`, `8fd2bb5`.

## ADR-07: Bound the heatmap pause buffer with shared `Arc<Depth>`

**Status:** Accepted (M6; decision D19)

**Context.** When the heatmap viewport is away from the live edge, incoming
depth snapshots are buffered for replay. Storing full `Depth` values without a
limit could grow memory with paused time; cloning them on every ingest copies
the order book.

**Decision.** Store `VecDeque<(UnixMs, Arc<Depth>)>` in
`HeatmapChart::pause_buffer`, cap it at 2,048 snapshots, drop the oldest entry
when full, and replay sorted by timestamp. Pass `&Arc<Depth>` through
`Dashboard::ingest_depth` and clone the `Arc` only for the heatmap pane.

**Consequences.** Paused memory is bounded and replay preserves order. One
book copy is shared among subscribers during ingest. A unit test covers the
cap, pointer identity and replay behavior.

**Evidence.** `03403f0`.

## ADR-08: Zero-dependency release benchmarks with an untouched lockfile

**Status:** Accepted (M1–M3; decisions D2, D3, D8, D9)

**Context.** Regression checks need repeatable numbers without adding criterion
or another benchmark crate, and dependency churn must stay zero.

**Decision.** Add `harness = false` benches in `exchange/benches/` and
`data/benches/` using only `std::time::Instant`, `std::hint::black_box` and a
fixed-seed xorshift RNG. Report median, p95, p99 and throughput. Exit early when
run with `--test` so `cargo test` stays fast. Keep `Cargo.lock` unchanged.

**Consequences.** `cargo bench` runs deterministic release workloads with no new
dependencies. Baseline and M2/M3 comparisons live in
[BENCHMARKS.md](BENCHMARKS.md). Automated threshold enforcement remains a
post-M7 follow-up.

**Evidence.** `e92bd50`, `23801a2`, `4d2d684`, `8ec2af5`.

## ADR-09: Canonical market-data identity

**Status:** Accepted (M9A, M9B)

**Context.** Routing, store identity, depth retention, iceberg detection and
backfill watermarks must agree on one canonical market-data identity.

**Decision.** Use `StreamRouteKey` in `StreamIndex`, key `TickerStore` by
`Ticker`, merge depth retention in `MarketPolicy` with `max`, match canonical
tickers in `IcebergDetectorRegistry` with retargeting, and use canonical
backfill watermarks.

**Consequences.** Routing, storage, retention, iceberg detection and backfill
share one canonical identity model.

**Evidence.** `04cc9d8`, `4ca47d4`, `4e91140`.

## ADR-10: Bounded persistent cache worker and atomic GEX persistence

**Status:** Accepted (M9A)

**Context.** Persistent cache work must stay off the UI thread, remain bounded
under load and reject stale work. GEX snapshot writes must not block the UI and
must keep a valid file if a write is interrupted.

**Decision.** Use an event-driven bounded persistent cache worker with
`CACHE_WORKER_QUEUE_CAPACITY`, a byte budget, `Notify` + `Semaphore` control
invalidation, epoch gating, panic isolation, shutdown drain and zero direct UI
redb calls. Persist GEX snapshots with `(owner_id, epoch)` ownership,
epoch-tagged fetches, non-blocking UI invalidation and cross-platform atomic
replacement that preserves the prior valid file.

**Consequences.** Cache queues, byte usage and worker lifetime are bounded.
Epoch gating rejects stale work, panic isolation contains worker failures,
shutdown drains pending work and the UI makes no direct redb calls. GEX
persistence rejects stale owners and epochs and keeps the prior valid file on
interrupted replacement.

**Evidence.** `42e4928`, `37ca5fd`.

## ADR-11: Heatmap discontinuities and bounded incremental pause replay

**Status:** Accepted (M9A, M9B)

**Context.** Paused heatmap replay and depth disconnects can hide gaps in the
depth sequence when buffered history is limited.

**Decision.** Track discontinuities explicitly in `HistoricalDepth` with an O(1)
gap-bridging guard and bounded discontinuity history. Replay paused snapshots
incrementally in timestamp order with `MAX_PAUSE_BUFFER_SNAPSHOTS = 2,048` and
`MAX_PAUSE_REPLAY_PER_STEP = 256`. Propagate depth-disconnect discontinuities
downstream.

**Consequences.** Gaps are explicit in the historical depth sequence, replay is
bounded and timestamp-ordered, and downstream consumers receive depth-disconnect
discontinuities.

**Evidence.** `7f08286`, `4ca47d4`.

## ADR-12: Bounded WebSocket transport and event-aware backpressure

**Status:** Accepted (M9B)

**Context.** WebSocket feeds can produce frames faster than the application
consumes them. Transport buffers and event queues need bounds, while the
connection must stay alive under backpressure.

**Decision.** Bound WebSocket transport with `RAW_FRAME_QUEUE_CAPACITY = 512`, an
`8 MiB` byte cap and empty-queue oversized-frame admission. Use a
heartbeat-preserving backpressure timeout, non-blocking `OpCode::Ping`, an
`AbortOnDrop` child I/O task guard and per-event bounded `EventQueue`. Keep and
document the `unbounded-channel` opt-in.

**Consequences.** Raw-frame buffering is bounded by count and bytes, oversized
frames are admitted when the queue is empty, heartbeats continue under
backpressure, child I/O tasks stop when dropped and event queues are bounded
per event. The unbounded path remains an explicit opt-in.

**Evidence.** `75f18ce`.

## ADR-13: Phase II cohesive modularization, replay benchmarks and cross-platform CI

**Status:** Accepted (M9C, M10, M11)

**Context.** Phase II adds smaller cohesive modules, repeatable end-to-end replay
benchmarks and cross-platform quality checks.

**Decision.** Split cohesive modules into `dashboard/backfill.rs`,
`fetcher/{format,policy}.rs` and `kline/overlay/bubbles.rs`; share
`oi_request_limit`; enforce the `KlineIndicator::ALL` catalog contract. Add
zero-dependency end-to-end replay benchmarks and a quality-only cross-platform
CI workflow in `.github/workflows/refactor-ci.yml`.

**Consequences.** Phase II modules are cohesive, replay benchmarks run without
new dependencies, and Windows, Linux and macOS quality checks are configured in
`.github/workflows/refactor-ci.yml`.

**Evidence.** `2cd9e24`, `4e91140`, `f37d22b`, `f3e989b`, `15453b9`, `49fd1e3`.

## ADR-14: Genuinely bounded WS critical queues and per-market orderflow isolation

**Status:** Accepted (M11.1)

**Context.** High-rate WebSocket events can exceed queue bounds or lose signal
while critical control/state events must not be blocked by burst traffic.
Binance multi-market raw orderflow batches can also mix markets or shed data
without per-market gap markers.

**Decision.** Keep the strict `queue.len() <= slot_capacity` invariant in
`exchange/src/adapter/ws.rs`, bound `BookDelta` levels and truncate disconnect
reasons, preserve flap/quality signal through lossless compaction, and add
`capacity_waker` + `send_critical_async` with a bounded connected critical wait
that preserves heartbeat liveness. Isolate Binance multi-market raw orderflow
trades through per-ticker `TradeAdapter` buffers with a global cap, isolated
shedding/gap markers, a zero-allocation homogeneous fast path, mixed-batch
per-ticker partitioning, and guaranteed multi-market `Reconnect` delivery on
disconnect.

**Consequences.** Transport and event queues remain bounded under pressure,
critical control/state delivery stays live without starving heartbeats, and
multi-market orderflow trades cannot contaminate another market or lose their
gap accounting. The `unbounded-channel` path remains an explicit opt-in.

**Evidence.** `c2d2a46`, `fcf104f`.

## ADR-15: Explicit depth discontinuity propagation and bounded cache worker shutdown/recovery

**Status:** Accepted (M11.1)

**Context.** Depth coalescing and snapshot resync can hide gaps if discontinuities
are not propagated to stored depth and rendered heatmaps. GEX cache loading and
cache worker shutdown/restart also need explicit recovery and drain paths so
transient failures or process lifecycle events cannot hang or lose consistency.

**Decision.** Emit `Event::DepthDiscontinuous { stream, time, depth, reason }`
with `DepthDiscontinuityReason::{Coalesced, Resynced}`, expose
`DepthSyncMachine::take_resynced`, and propagate through
`TickerStore::mark_depth_discontinuity` to both `Heatmap` and `ShaderHeatmap`
(including `market_streams_disconnected` marking and `ShaderHeatmap`/`GridRing`
gap-column clearing). For GEX cache loads, add typed `CacheReadError` and
`CacheLoadState` (`NotRequested`/`Loading`/`Loaded`/`LoadedEmpty`/
`TemporaryFailure`) with bounded exponential backoff retries from
`take_cache_load_requests(now)` and stale-epoch/invalidation protection. Add
explicit `&self` `shutdown_with_timeout` and `flush_with_timeout` on
`CACHE_WORKER` with `CACHE_WORKER_SHUTDOWN_TIMEOUT = 3s`, wired on exit,
restart, startup exit and post-`daemon.run()`.

**Consequences.** Depth gaps are explicit end-to-end in stored depth and both
heatmap renderers without bridging. GEX transient failures recover with bounded
retries while stale results are rejected, and the cache worker drains or
restarts within a bounded timeout without leaking reservations.

**Evidence.** `e13d330`, `64ef482`, `4078fa9`.

## ADR-16: M12 Deep Architectural Decomposition, Typed Cache Read Outcomes, and Explicit State Ownership

**Status:** Accepted (M12)

**Context.** Large upstream entry files mixed unrelated responsibilities, GEX cache
loading could swallow cache errors, and handlers took `&mut Dashboard` /
`&mut Flowsurface` as broad state access.

**Decision.** Keep all 9 upstream entry paths in place (Rust 2018+ adjacent
submodules, zero `foo.rs -> foo/mod.rs` renames). Fix GEX cache error-swallowing
with typed `CacheRecord<T>` / `CacheInvalidKind` / `CacheStorageError` /
`CacheLoadState::Invalid`. Move state ownership into concrete structs
(`TradeFetchTracker`, `ChainState`/`QuantWheelState`/`ProxyState`/`DeriveState`/`FailureState`,
`WindowState`/`DockingState`/`WorkspaceState`/`MarketServices`/`GexServices`/`ModalState`/`SettingsState`)
with narrow handler parameters instead of `&mut Dashboard` / `&mut Flowsurface`.
Separate chart calculations/state from canvas rendering
(`kline/{state,fetch,render}.rs`, `heatmap/{state,render}.rs`). Add zero
unnecessary provider traits, zero service locators/DI containers, and zero new
Cargo crates in M12.

**Consequences.** Upstream paths stay intact and upstream merge conflicts do not
increase. Cache failures are explicit and typed. State ownership and handler
dependencies are visible in concrete structs and narrow parameters. Chart
calculation and state can be tested without canvas rendering. Dependency
boundaries stay unchanged and `Cargo.lock` stays identical to `origin/develop`.

**Evidence.** `7ed758a`, `4413e44`, `1e6ce6f`, `c6b35d9`, `8d311ff`, `588d2bb`,
`66e029b`, `1f248d1`, `db7002f`, `35f21a8`, `4ac47c1`, `5ad5f63`, `a96f98d`,
`8f8a9d2`, `f05598e`, `5e0797d`, `b614e73`, `621bf7d`, `3b33c9c`, `20e3248`,
`8932952`.

## ADR-17: M13 Cargo Workspace Extraction of `flowsurface-cache` and `flowsurface-gex`

**Status:** Accepted (M13)

**Context.** The persistent redb cache and GEX coordinator lived inside the
`flowsurface` desktop binary. Feature code could reach cache/GEX internals
without a compiler-enforced boundary, cache and GEX tests required building the
full `iced`/`wgpu` binary, and cache/GEX statics and workers had no single
enclosing crate. Both areas had zero direct GUI/rendering dependencies, but
`flowsurface-data` depends on `iced_core`, so any extracted crate would inherit
a transitive `iced_core` dependency.

**Decision.** Extract two workspace crates with pure compatibility facades:

- `flowsurface-cache` (`cache/`: `lib`, `codec`, `coverage`, `database`,
  `error`, `gex`, `worker`, `tests`) is the single authoritative owner of
  `CACHE`, `CACHE_EPOCH`, `CACHE_WORKER` and the `market.redb` schema 3 /
  `FSCACHE1` contract. Its internal modules and singletons are private. An
  opt-in `test-support` feature exposes only the three `#[doc(hidden)]`
  cross-crate bench/test hooks (`CACHE_EPOCH_TEST_LOCK`,
  `bump_cache_epoch_for_bench`, and `CacheWorkerBenchHandle`); it is not part of
  the crate's default features and is enabled only through dev-dependencies.
- `flowsurface-gex` (`gex/`: `lib`, `coordinator`,
  `coordinator/{cache_load,chain,derive,failure,proxy,quantwheel}`, `fetch`,
  `persistence`, `tests`) owns `GexDataCoordinator`, the provider state owners,
  the `gex_option_chain_v1.json` schema 1 atomic writer, `GEX_WRITER`,
  `NEXT_PERSISTENCE_OWNER`, `NEXT_PERSISTENCE_EPOCH` and
  `TEMP_FILE_SEQUENCE`. It reuses `flowsurface-cache` and `flowsurface-data`.
- `src/connector/persistent_cache.rs` (14 lines) and `src/connector/gex.rs` (8
  lines) stay as pure re-export compatibility facades with no duplicated
  implementation.
- Normal workspace dependencies form an acyclic graph: `flowsurface` ->
  `flowsurface-cache`, `flowsurface-gex`, `flowsurface-data`,
  `flowsurface-exchange`, `flowsurface-indicator-engine`; `flowsurface-gex` ->
  `flowsurface-cache`, `flowsurface-data`, `flowsurface-exchange`;
  `flowsurface-cache` -> `flowsurface-data`, `flowsurface-exchange`;
  `flowsurface-data` -> `flowsurface-exchange`,
  `flowsurface-indicator-engine`, `iced_core`. `flowsurface-cache` and
  `flowsurface-gex` must not depend on `flowsurface` or declare direct GUI or
  rendering dependencies (`iced`, `iced_core`, `iced_wgpu`, `iced_runtime`,
  `iced_widget`, `wgpu`, `winit`, `rfd`). Both inherit a transitive `iced_core`
  dependency through `flowsurface-data`; they are not completely
  UI-dependency-free.
- M13D narrows the extracted APIs: `MarketDataCache::clear_all` becomes
  `pub(super)` so callers cannot bypass epoch bumping; `GexDataCoordinator::new`
  and internal fetch/persistence fields/constants become `pub(crate)`; test-only
  coordinator/persistence methods are `#[cfg(test)]`; dead
  `quantwheel_expiry_filter` is removed.
- `Cargo.lock` changes are limited to the local workspace: `git diff
  00afd48..6ca3a05 -- Cargo.lock` adds only `flowsurface-cache` and
  `flowsurface-gex` and updates the `flowsurface` dependency list (swapping
  direct `bincode`/`redb` for `flowsurface-cache` and adding
  `flowsurface-gex`). Zero external dependencies are added, upgraded, or
  removed.
- `tests/workspace_architecture.rs` enforces these invariants with three
  lightweight root integration tests using only `std` and `serde_json`:
  package set, cache/GEX dependency boundaries, acyclicity of the internal
  normal-dependency graph, absence of direct GUI/rendering dependencies in
  cache/GEX, `test-support` exclusion from cache default features, pure
  compatibility facades, and private crate modules/singletons.

**Consequences.** The workspace has six packages with compiler-enforced
boundaries: cache and GEX cannot depend on the root binary, internal modules and
singletons stay private to their owning crate, and compatibility facades keep
existing binary import paths. Cache and GEX tests build and run without the
desktop binary dependency graph: measured warm-dependency test builds took
5.91s for `flowsurface-cache` and 8.98s for `flowsurface-gex`, versus 43.61s for
`flowsurface` (7.3x and 4.8x faster); cold workspace builds were not separately
timed and remain dominated by `iced`/`wgpu`. `indicator-engine/` and indicator
sources remain unchanged, persistence contracts are preserved, the upstream
merge-tree stays at 116 conflicting paths / 118 notices (zero conflicts added by
M13; `cache/`, `gex/`, and `tests/workspace_architecture.rs` do not conflict
with `upstream/main`), and the workspace architecture test guards the
boundaries.

**Evidence.** `c3f8276`, `dfc88d4`, `fb6b6d3`, `6ca3a05`.

## ADR-18: M14 UI/UX Redesign: FlowDepth Obsidian Design System, Application Shell, and GEX Exposure Heatmap Overlay

**Status:** Accepted (M14, implemented and verified at `a16675f`)

**Context.** The desktop UI used hard-coded colors and duplicated local contrast
helpers, had ad-hoc pane chrome, and relied on a single heatmap color ramp. The
Candlestick GEX overlay rendered only classic levels, zones, active projection,
and synthetic proxy zones. M14 required a professional, tokenized redesign with
an application shell, four editable workspace presets, a keyboard-first command
palette, modernized charts and panels, and a priority GEX Exposure Heatmap
overlay. All work had to preserve Rust + Iced + wgpu, the six-crate workspace
boundaries, zero new external dependencies, saved-state v1 and all persisted
formats, internal `flowsurface` identifiers, `.flowsurface-template.json`, and
`FLOWSURFACE_DATA_PATH`.

**Decision.** Implement the M14 design system and UI redesign in four layers:

- **Design system (`data/src/config/theme.rs`, `src/style/tokens.rs`,
  `src/style.rs`):** FlowDepth Obsidian is the default dark theme using exact
  palette constants (`OBSIDIAN_APP_BG` `#0B1118`, `OBSIDIAN_PANEL_SURFACE`
  `#111922`, `OBSIDIAN_ELEVATED_SURFACE` `#1B2935`, `OBSIDIAN_TEXT_PRIMARY`
  `#E4EDF5`, `OBSIDIAN_ACCENT` `#51D8D2`, `OBSIDIAN_POSITIVE` `#38C99A`,
  `OBSIDIAN_NEGATIVE` `#E16B79`, `OBSIDIAN_HIGHLIGHT` `#E1BD65`).
  `default_theme()` returns `FlowDepth Obsidian`;
  `legacy_flowsurface_theme()` keeps `Flowsurface Classic` selectable; legacy
  saved-state theme `"flowsurface"` deserializes to `FlowDepth Obsidian` while
  `"flowsurface_classic"` resolves to `Flowsurface Classic`. `UiTokens::from_theme`
  derives semantic surfaces, borders, text hierarchy, interactive/focus tokens,
  and semantic data colors from any built-in or custom Iced theme. Spacing,
  radius, and sizing constants are compile-time asserted. The shared helper
  `readable_text_on(background, preferred, min_contrast)` in
  `src/style/tokens.rs` (re-exported by `src/style.rs`) replaces all local
  contrast helpers in ticks/axes, heatmap overlays, Time & Sales, Comparison,
  and GEX widgets (M14I-2).
- **Shell, presets, and command palette (`src/screen/shell.rs`,
  `src/layout/presets.rs`, `src/modal/command_palette.rs`,
  `src/screen/dashboard/sidebar.rs`):** `shell.rs` provides the compact global
  header (`HeaderContext`/`header_view`) and data-health status bar
  (`StatusBarContext`/`status_bar_view`) derived only from real runtime state,
  with no fabricated latency or throughput. The Obsidian navigation rail lives
  in `src/screen/dashboard/sidebar.rs`. `WorkspacePreset::{ScalpingOrderFlow,
  MarketStructure, OptionsIntelligence, FullWorkspace}` builds editable linked
  dashboards (`build_dashboard`) and never overwrites user layouts; the Options
  Intelligence preset enables `GexVisualizationMode::ExposureHeatmap` on its
  Candlestick pane. `CommandPalette` (`PaletteContext`, `CommandAction`,
  `matching_entries`) is opened and dismissed with `Ctrl+K`; the keyboard
  subscription is keyed through `keyboard::listen().with(palette_open)` in
  `src/main.rs` and guarded by `dock_receiver_active` while Windows native
  docking is active.
- **Charts, heatmap palettes, and panels:** charts, pane headers, focus badges,
  linking pills, status indicators, DOM ladder, Time & Sales, Comparison,
  standalone GEX chart, News Tracker, and Indicator Manager consume `UiTokens`,
  `readable_text_on`, `AZERET_MONO` figures, and non-color-only state cues.
  `HeatmapColorScheme` (`ThemeSemantic` default, `AmberThermal`,
  `OceanContrast`) in `data/src/chart/heatmap.rs` is wired through
  `ParamsUniform.depth[3]` scheme codes `0.0` / `1.0` / `2.0`
  (`src/widget/chart/heatmap/scene/uniform.rs`) and
  `src/widget/chart/heatmap/shaders/heatmap_tex.wgsl` for GPU texture rendering,
  matching `HeatmapPalette::from_theme_and_scheme`
  (`src/widget/chart/heatmap/scene/depth_grid.rs`).
- **GEX Exposure Heatmap overlay (`data/src/chart/gex/`,
  `src/chart/kline/overlay/gex.rs`, `src/indicators/editors/gex.rs`):**
  `GexVisualizationMode::{Classic, Zones, ExposureHeatmap}` defaults to
  `Classic`; `GexHeatmapPalette::{Signed, ThermalIntensity}` defaults to
  `Signed`; display controls live on `GexLevelsConfig`
  (`visualization_mode`, `heatmap_palette`, `heatmap_opacity`,
  `heatmap_intensity`, `show_heatmap_legend`). `GexHeatmapCellRun` in
  `data/src/chart/gex/types.rs` and `build_gex_heatmap_runs` in
  `data/src/chart/gex/zones.rs` build contiguous temporal runs with symmetric,
  non-overlapping strike-interval bounds; runs stop at temporal gaps, split on
  strength/sign/state changes, never merge open QuantWheel intervals, and
  preserve exact Deribit bucket ends vs QuantWheel observation watermarks
  (`GexZoneFrame::interval_end`). `src/chart/kline/overlay/gex.rs` renders
  layer-1 exposure fills via `draw_gex_zone_background_heatmap` from
  `GexRenderCache`-cached merged runs (`cached_gex_heatmap_runs`), keeps
  viewport-invariant normalization (`gex_heatmap_effective_intensity`), hit-tests
  only real half-open run intervals (`gex_heatmap_run_hit_test`), exposes
  provenance in tooltips (`draw_gex_hover_tooltip`, `draw_gex_zone_tooltip`,
  `GexHeatmapTooltipData`; synthetic proxy visuals carry explicit `GEX Monitor
  synthetic zone` provenance and `Projection` markers), and gates
  `draw_gex_zone_cores` strictly to `GexVisualizationMode::Classic` so old
  foreground zone cores do not clash with `Zones` or `ExposureHeatmap`. The
  editor exposes mode, palette, opacity, intensity, and legend controls.
- **Compatibility and type layout:** `VisualConfig::Kline(Box<kline::Config>)`
  boxes the large variant for `clippy::large_enum_variant` while remaining
  JSON-identical. Legacy `GexLevelsConfig`, heatmap configs, and saved-state v1
  payloads deserialize with `Classic` / `ThemeSemantic` defaults. User-facing
  branding uses `Flowdepth`; internal Rust package names, `flowsurface`
  identifiers, `.flowsurface-template.json`, and `FLOWSURFACE_DATA_PATH` stay
  unchanged. `Cargo.lock` is unchanged in M14
  (`git diff c7fa474..a16675f -- Cargo.lock` empty), and `indicator-engine/`,
  `data/indicators/sources`, and `indicators/sources` are untouched.

**Consequences.** The UI uses one semantic token system and one contrast
helper, with readable text on any theme and non-color-only state cues. Presets
create editable linked workspaces without overwriting user layouts. The GEX
overlay gains an opt-in Exposure Heatmap mode while keeping `Classic` as the
compatible default and all GEX persistence at schema 1. The M14 suite adds 66
tests (763 default / 742 all-features; 4 tests in `src/ui_verification.rs`
covering legacy saved-state v1 themes and defaults, linked-market switch
isolation, cross-resolution/DPI/themes/data-state view construction, and GEX
modes/presets), with zero new `#[allow(...)]`. Local 14-command qualification
passed on `a16675f` (763 default, 742 all-features, 6 doctests, 9+27 indicators,
standalone cache 32/32, GEX 47/47, `workspace_architecture` 3/3), 5 release
benchmark suites show zero confirmed regressions, and cross-platform
`Refactor CI` run `52429886641` passed Linux (12m03s), Windows (12m46s), and
macOS (18m04s). The upstream merge-tree adds 1 conflicting path / 1 notice vs
M13 (117 / 119 at `a16675f` vs 116 / 118 at `6ca3a05`; merge tree OID
`86c421bd8de7195b0d132af77369b9a678e81fce`) from shared upstream UI paths; the
new M14 files `src/style/tokens.rs`, `src/layout/presets.rs`,
`src/screen/shell.rs`, `src/modal/command_palette.rs`,
`src/ui_verification.rs`, and `docs/architecture/UI_DESIGN_SYSTEM.md` do not
conflict with `upstream/main`. Manual GUI smoke testing remains pending human
execution per `AGENTS.md`.

**Evidence.** `c3bbcd7`, `77b74d8`, `5a2edf6`, `c4dd24a`, `3094ee2`,
`bc35585`, `cc83fb6`, `3ebadda`, `80632c4`, `fdfec55`, `264748f`, `b2e26ac`,
`8e77277`, `8990731`, `83ce6ee`, `a16675f`.

## Supporting decisions

| Area | Decision | Evidence |
| --- | --- | --- |
| Saved-state storage | Extract persistence, migration/sanitization, backups and cleanup into `data/src/persistence/`; keep `data::*` root re-exports and saved-state v1 | `f45bdcb` |
| Application shell | Move `Flowsurface::update` message families into free `pub(crate)` handlers under `src/app/`; skip iceberg clones when no detector is active | `8b75807`, `2b2fe70` |
| Cleanup | Remove stale targeted `#[allow(...)]` attributes, dead DTO fields and restating comments; no behavioral change | `e3bbaee` |
| Quality gate | Check default features and workspace doctests in CI beside all-features checks, clippy, tests and indicator validation | `7b2ce01` |
| M14 design system | FlowDepth Obsidian default dark theme, `UiTokens::from_theme`, shared `readable_text_on`, legacy `"flowsurface"` -> `FlowDepth Obsidian` with `Flowsurface Classic` preset | `77b74d8`, `a16675f` |
| M14 shell and presets | `shell.rs` header/status bar from real state, four editable `WorkspacePreset`s, `Ctrl+K` `CommandPalette` keyed by `with(palette_open)` with Windows `dock_receiver_active` guard | `5a2edf6`, `c4dd24a`, `3094ee2` |
| M14 charts and panels | Tokenized charts, footprint, axes, drawing toolbar, `HeatmapColorScheme` shader schemes, DOM/T&S/Comparison/standalone GEX/News/Indicator Manager | `cc83fb6`, `3ebadda`, `264748f`, `b2e26ac`, `8e77277`, `8990731` |
| M14 GEX Exposure Heatmap | Opt-in `ExposureHeatmap` mode with `Signed`/`ThermalIntensity` palettes, `GexHeatmapCellRun` temporal runs, `GexRenderCache`, Classic-only zone cores, editor controls | `80632c4`, `fdfec55` |
| M14 UI verification | `ui_verification.rs` legacy saved-state, linked-pane, cross-resolution, and GEX/preset tests; +66 tests (763/742) | `83ce6ee`, `a16675f` |
