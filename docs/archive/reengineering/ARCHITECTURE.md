# Flowdepth Architecture

> Historical record. Results refer to the revisions named below. Use the [current documentation](../../README.md) for active architecture and procedures.

Status: Phase II M9–M15 implemented on Windows x64 (branch
`refactor/enterprise-reengineering`, latest verified code commit `84383de`,
M15 brand, Neri mascot, and motion design system complete: 8 atomic commits
`5df8a22`..`84383de` on top of M14.5 baseline HEAD `5fc5163`; reviewed before publication; remote CI was not run for this snapshot). M15 is Done &
Verified (complete 14-command local quality gate 981 default / 960 all-features,
0 failed, 6 doctests, 9/9 core + 27/27 catalog indicators; 18 real-GPU wgpu
headless renders in `render_m15_visual_snapshots` plus live isolated Windows 11
desktop A/B/C/D verification; release replay and live desktop benchmarks in
[BENCHMARKS.md](BENCHMARKS.md); Linux/macOS runtime GUI, non-Windows OS
reduced-motion detection, Linux package installation, live exchange session,
and trademark legal search pending). Previous M14.5 baseline HEAD `5fc5163`.
Previous M14.4 is Done & Verified (complete 14-command local
quality gate, AGY 20-render real-GPU wgpu headless visual verification, and
isolated release desktop capture at default and `1280x720` dimensions; live
interactive exchange WebSocket/REST session pending human execution). Previous
M14.3 verified code commit `e3a5e85` (11 atomic commits `4bcfecb`..`e3a5e85` on
top of M14.2L–N documentation HEAD `689c232`) is Done & Verified (local
14-command quality gate and AGY 11-render real-GPU visual verification).
Previous M14.2L–N verified code commit
`86f77ae` (3 atomic commits `d8fa09d`, `5a964fd`, `86f77ae`). Previous M14
code commit `a16675f` (16 atomic commits `c3bbcd7`..`a16675f`) is Done &
Verified (automated cross-platform qualification; manual GUI smoke test
pending human execution). `Refactor CI` run `52429886641` passed on
Linux, Windows, and macOS: Linux `ubuntu-latest` job `162186415149` passed in
12m03s, Windows `windows-latest` job `162186415314` passed in 12m46s, and macOS
`macos-15-intel` job `162186415429` passed in 18m04s. Previous M13 verified code
commit `6ca3a05` (4 atomic commits `c3f8276`, `dfc88d4`, `fb6b6d3`, `6ca3a05`) is
Done & Verified; `Refactor CI` run `52382916696` passed on Linux, Windows, and
macOS: Linux `ubuntu-latest` job `162037061709` passed in 8m12s, Windows
`windows-latest` job `162037060907` passed in 15m03s, and macOS `macos-15-intel`
job `162037059193` passed in 16m18s on its rerun after the initial queued job
`162027771508` was cancelled in the runner queue before starting any step. M12 is
Done & Verified (final M12 `Refactor CI` run `52361919885` passed Linux, macOS,
and Windows at `8932952`). M11.1 was qualified at `36b4a35`; realigned with
`origin/develop` at `af06eb9` by merge commit `338343f`; upstream reference
`upstream/main` at `1db6b67`, tag `v0.9.1`. Manual GUI smoke test and live
GitHub/exchange API runtime checks still require human execution per `AGENTS.md`. Cross-platform CI is configured in
`.github/workflows/refactor-ci.yml`; `.github/workflows/develop-ci.yml` runs
default-features Clippy, tests, and doctests alongside all-features steps.
This document describes the implemented architecture, the upstream isolation
boundary, and the measured size reductions against the baseline (`931e6bd`).

Related documents:

- [ADR.md](ADR.md): accepted architecture decisions (M1–M14).
- [UI_DESIGN_SYSTEM.md](UI_DESIGN_SYSTEM.md): M14 FlowDepth Obsidian design system, shell, command palette, liquidity palettes and GEX Exposure Heatmap overlay specification.
- [UPSTREAM.md](UPSTREAM.md): isolated upstream merge simulation and compatibility report.
- [ROADMAP.md](ROADMAP.md): milestone tracker, decisions and change log.
- [BENCHMARKS.md](BENCHMARKS.md): reproducible release benchmark baseline, comparisons and replay benchmarks.
- [RELEASE_CHECKLIST.md](RELEASE_CHECKLIST.md): release checklist.

## 1. Implemented architecture

### 1.1 Workspace and dependency direction

The repository is one Cargo workspace with six packages. The root package is the
`flowsurface` binary; `exchange`, `data`, `indicator-engine`, `cache` and `gex`
are libraries.

```mermaid
flowchart TD
    App["flowsurface (binary, src/)"] --> Cache["flowsurface-cache (cache/)"]
    App --> Gex["flowsurface-gex (gex/)"]
    App --> Data["flowsurface-data (data/)"]
    App --> Exchange["flowsurface-exchange (exchange/)"]
    App --> Engine["flowsurface-indicator-engine (indicator-engine/)"]
    Gex --> Cache
    Gex --> Data
    Gex --> Exchange
    Cache --> Data
    Cache --> Exchange
    Data --> Exchange
    Data --> Engine
    Data --> IcedCore["iced_core (external)"]
    Cache -. "transitive only via data" .-> IcedCore
    Gex -. "transitive only via data" .-> IcedCore
    Exchange -. "no internal dependencies" .-> Exchange
    Engine -. "no internal dependencies" .-> Engine
```

Solid arrows show normal dependencies. Dev-only dependencies: `flowsurface` and
`flowsurface-gex` use `flowsurface-cache` with the opt-in `test-support` feature;
`flowsurface-gex` and `flowsurface-cache` use `uuid` in dev builds. Neither
`flowsurface-cache` nor `flowsurface-gex` has any direct GUI/rendering
dependency (`iced`, `iced_core`, `iced_wgpu`, `iced_runtime`, `iced_widget`,
`wgpu`, `winit`, `rfd`); both inherit a transitive `iced_core` dependency
through `flowsurface-data`.

| Crate | Responsibility | Implemented key modules |
| --- | --- | --- |
| `flowsurface-exchange` | Venue-neutral market data types, five venue adapters (REST + WebSocket), options clients, order-flow events | `adapter/ws.rs` (94-line facade over `adapter/ws/{event_queue,raw_queue,heartbeat,transport,session,tests}`; bounded raw-frame transport and event-aware backpressure), `adapter/{client,http}.rs`, `adapter/depth_sync.rs`, `adapter/timeframe_parse.rs`, `adapter/hub/{binance,bybit,hyperliquid,okex,mexc}/`, `depth.rs`, `unit/`, `options/`, `orderflow.rs`, `adapter.rs` (shared `oi_request_limit`), `benches/` |
| `flowsurface-data` | Domain state, saved-state persistence and migration, layouts, chart calculations, aggregation, indicator catalog, news, iceberg detector, live market-state store | `lib.rs` (30-line facade), `persistence/{mod,state_io,migration,cleanup}.rs`, `store.rs` (`TickerStore`, keyed by `Ticker`), `store/{depth,klines,trades,tick_cursor}.rs`, `chart/gex/{mod,types,config,calc,metrics,flows,proxy,zones}.rs` (M14 `GexVisualizationMode`, `GexHeatmapPalette`, `GexHeatmapCellRun`, `build_gex_heatmap_runs`), `chart/heatmap.rs` (`HistoricalDepth` discontinuities; M14 `HeatmapColorScheme`), `config/` (`theme.rs` FlowDepth Obsidian default), `layout/`, `chart/{kline,ticks,comparison}.rs`, `aggr/{time,ticks}.rs`, `orderflow/iceberg.rs`, `news.rs`, `benches/e2e_replay.rs` |
| `flowsurface-cache` | Persistent redb market-data cache and bounded cache worker; single authoritative owner of `CACHE`, `CACHE_EPOCH`, `CACHE_WORKER` and `market.redb` schema 3 / `FSCACHE1` | `cache/src/{lib,codec,coverage,database,error,gex,worker,tests}.rs`; private internal modules/singletons; opt-in `test-support` feature for cross-crate bench/test hooks (`#[doc(hidden)]`, excluded from default features); dev-dependency `uuid` |
| `flowsurface-gex` | GEX coordinator, provider state owners, fetch and persistence; single authoritative owner of `gex_option_chain_v1.json` schema 1 atomic writer, `GEX_WRITER`, `NEXT_PERSISTENCE_OWNER`, `NEXT_PERSISTENCE_EPOCH`, `TEMP_FILE_SEQUENCE` | `gex/src/{lib,coordinator,fetch,persistence,tests}.rs` + `gex/src/coordinator/{cache_load,chain,derive,failure,proxy,quantwheel}.rs`; reuses `flowsurface-cache` and `flowsurface-data`; private internal modules/singletons; dev-dependencies `flowsurface-cache` (`test-support`) and `uuid` |
| `flowsurface-indicator-engine` | `.ind` scripting language: parser, compiler, runtime, intrinsics, limits, CLI | Unchanged upstream-shared crate (`lib.rs`, `runtime.rs`, `parser/`, `compiler/`, `intrinsic.rs`, `bin/flowsurface-indicator.rs`) |
| `flowsurface` (root) | iced desktop application: message dispatch, dashboard/panes, market-data orchestration (`MarketData`), GEX coordination, custom wgpu heatmap, widgets, modals, native popout docking | `main.rs`, `app/{mod,market_events,tick,layout_window,modals}.rs` + `app/state.rs` (8 concrete state groups), `style/tokens.rs` (`UiTokens`, `readable_text_on`, re-exported by `style.rs`), `layout/presets.rs` (`WorkspacePreset`), `screen/shell.rs` (global header, data-health status bar, and dismissible update banner), `screen/dashboard.rs` + `screen/dashboard/{stream_index,streams,backfill,gex,ingestion,docking,layout,sidebar}.rs`, `screen/dashboard/pane.rs` + `pane/{content,gex,view,setup,update,tests}` (responsive pane headers and `Modal::Controls` overflow), `modal/command_palette.rs` (`CommandPalette`, `Ctrl+K`), `widget/tooltip.rs` (`SmartTooltip`), `update.rs` (native GitHub Releases/Tags update checker and `UpdateState`), `ui_verification.rs` (headless UI verification suite), `connector/market.rs`, `connector/iceberg.rs` (`IcebergDetectorRegistry`), `connector/{fetcher,persistent_cache}.rs`, `connector/fetcher/{format,policy,types,handler,request,oi,kline,trades}.rs`, `connector/persistent_cache.rs` (14-line pure compatibility re-export facade over `flowsurface-cache`), `connector/gex.rs` (8-line pure compatibility re-export facade over `flowsurface-gex`), `window/docking.rs`, `window/docking/{peer,overlay}.rs`, `chart/kline.rs` + `chart/kline/{state,fetch,render}.rs` alongside `overlay/` (`overlay/gex.rs` GEX Exposure Heatmap renderer; `GexVisualizationMode`, `GexHeatmapPalette`, `GexHeatmapCellRun`), `drawing` (`Chart::left_rail` fixed `36px` Candlestick rail, `DrawingToolCategory`, favorites), `tpo`, `chart/heatmap.rs` + `chart/heatmap/{state,render}.rs`, `widget/chart/heatmap/scene/uniform.rs` + `shaders/heatmap_tex.wgsl` (`HeatmapColorScheme` GPU uniform `params.depth.w`), `screen/settings_page.rs` (Settings Page, unified action rows, Updates section), `modal/settings.rs`, `widget/chart/`, `indicators/` (`indicators/editors/gex.rs`) |

#### Key market-data components

| Component | Location | Responsibility |
| --- | --- | --- |
| `TickerStore` | `data/src/store.rs`, `data/src/store/{depth,klines,trades,tick_cursor}.rs` | Live in-memory market-state store keyed by `Ticker`: klines, trades, depth subscriptions with `Live`/`Heatmap` retention, trade coverage and cursors, pinned tickers and memory budgets. Historical and live data persist through the redb cache. |
| `MarketData` | `src/connector/market.rs` | Application wrapper around `TickerStore`: tracks per-stream connectivity and disconnect gaps (`stream_connected`/`stream_disconnected`), applies `MarketPolicy` (depth retention merged with `max`), merges live and historical trades through `LiveTradeCursor`, and inserts live klines and depth. |
| `StreamIndex` | `src/screen/dashboard/stream_index.rs` | Maps every canonical `StreamRouteKey` to subscribed `PaneKey`s and reconciles main-window and popout panes (`PaneKey::main` / `PaneKey::popout`). Live ingest pull-syncs only panes returned by `subscribers(...)`. |
| `StreamCache` | `src/screen/dashboard/streams.rs` | Dirty-flag cache for metadata-aware `UniqueStreams`, GEX consumers and `MarketPolicy`; invalidated on pane stream/content changes. |
| Backfill tracking | `src/screen/dashboard/backfill.rs` | Canonical backfill watermarks and pending backfill tracking keyed by `StreamRouteKey`. |
| `IcebergDetectorRegistry` | `src/connector/iceberg.rs` | Canonical ticker matching and retargeting for iceberg detection. |
| `SmartTooltip` | `src/widget/tooltip.rs` | Tooltip widget with explicit suppression, click-to-dismiss, leave/re-enter reset, and flip-before-clamp viewport bounds. |
| Update checker | `src/update.rs` | Native GitHub Releases/Tags checker for `https://api.github.com/repos/Niketion/flowdepth` (`https://github.com/Niketion/flowdepth`): SemVer 2.0 + `develop-<7-char-sha>` channel comparison, draft filtering, `SourceTagOnly` tag fallback, ETag/304/rate-limit/offline handling, non-blocking startup and 6 h periodic checks, and browser-only open/download validation. |
| Candlestick drawing rail | `src/chart.rs`, `src/chart/kline/drawing.rs`, `data/src/chart/kline.rs` | `Chart::left_rail()` renders a fixed `36px` rail outside the canvas only for Candlestick charts: `DrawingToolCategory` popovers (`Lines & Levels`, `Shapes & Retracements`, `Volume & Range`, `Annotations`), persistent deduplicated `favorite_drawing_tools`, and a dedicated `3px` scrollbar gutter. |
| Heatmap iceberg indicator | `data/src/chart/indicator.rs`, `src/chart/heatmap.rs`, `src/screen/dashboard.rs`, `src/connector/iceberg.rs` | `HeatmapIndicator::IcebergDetection` is the single source of truth in the Heatmap Indicator Manager and drives `iceberg_detector.enabled` for the existing `IcebergDetectorRegistry` pipeline; inactive detectors keep zero overhead. |
| Independent pane interaction | `src/screen/dashboard/pane/{view,gex,setup,update}.rs`, `src/screen/dashboard.rs`, `data/src/layout/pane.rs`, `data/src/persistence/migration.rs` | Runtime linked-pane cross-pane switching is removed; the global market selector acts on the focused compatible pane. `StreamIndex`, `TickerStore`, stream deduplication, `PaneKey`, subscription ownership, and workspace persistence are preserved; legacy `LinkGroup`/`link_group` values sanitize to `None`. |

### 1.2 Runtime and data flows

```mermaid
flowchart LR
    subgraph Venues["Market data venues"]
        WS["WebSocket feeds"]
        REST["REST / archive / Arrow server"]
    end

    subgraph Exchange["exchange adapters"]
        HUB["AdapterHandles + venue hubs"]
        SYNC["DepthSyncMachine + policies"]
        WSTRANS["WebSocket transport\nRAW_FRAME_QUEUE_CAPACITY = 512\n8 MiB cap + per-event bounded EventQueue"]
        OPT["Options clients (Deribit, Derive, QuantWheel, GEX Monitor)"]
    end

    subgraph App["Application (iced runtime)"]
        SUB["Subscription::run_with\n(depth / trades / klines, max 100 tickers per stream)"]
        UPD["Flowsurface::update\n+ src/app handlers"]
        CONN["MarketConnectivity\n+ reconnect backfill"]
        ICE["IcebergDetectorRegistry\ncanonical match + retargeting"]
        INDEX["StreamIndex (StreamRouteKey)\n+ StreamCache"]
        MARKET["MarketData\nconnectivity, retention policy, live state"]
        TSTORE["TickerStore (Ticker-keyed)\nklines, trades, depth, coverage"]
        DASH["Dashboard ingest / tick / backfill"]
        PANE["Pane content\ncharts, ladder, T&S, news, GEX"]
        FETCH["connector::fetcher\nformat.rs + policy.rs\nRequestHandler + Task::perform"]
        GEX["GexDataCoordinator\nepoch ownership"]
    end

    subgraph Store["Local storage (FLOWSURFACE_DATA_PATH)"]
        REDB["redb market cache\nmarket_data/cache/market.redb"]
        STATE["saved-state.json\n+ backups"]
        GEXJSON["gex_option_chain_v1.json\natomic replacement"]
        META["metadata-cache.json"]
    end

    WS --> WSTRANS
    WSTRANS --> HUB
    HUB --> SYNC
    SYNC -->|"EventQueue (bounded per event; unbounded-channel opt-in)"| SUB
    SUB -->|"Message::MarketWsEvent"| UPD
    UPD --> CONN
    UPD --> ICE
    UPD --> INDEX
    UPD --> DASH
    DASH --> MARKET
    MARKET --> TSTORE
    TSTORE -->|"pull sync via StreamIndex"| PANE
    DASH --> PANE
    PANE -->|"Action::RequestFetch"| FETCH
    FETCH -->|"bounded cache worker (CACHE_WORKER_QUEUE_CAPACITY)"| REDB
    FETCH --> HUB
    HUB --> REST
    REST --> FETCH
    UPD --> GEX
    GEX <--> OPT
    GEX -->|"debounced epoch-tagged atomic save"| GEXJSON
    GEX <--> REDB
    UPD <--> STATE
    App --> META
```

Data flow summary:

1. `Flowsurface::subscription` builds iced subscriptions from cached stream specs.
   Depth uses one subscription per ticker; trades and klines are chunked to at
   most 100 tickers per stream.
2. Each subscription opens a venue adapter stream. WebSocket transport bounds
   the raw frame queue at `RAW_FRAME_QUEUE_CAPACITY = 512` and an `8 MiB` byte
   cap, admits oversized frames when the queue is empty, uses a
   heartbeat-preserving backpressure timeout, sends non-blocking `OpCode::Ping`,
   guards child I/O tasks with `AbortOnDrop`, and delivers parsed events through
   a per-event bounded `EventQueue` (`unbounded-channel` remains a documented
   opt-in). M11.1 keeps the strict `queue.len() <= slot_capacity` invariant,
   bounds `BookDelta` levels and truncates disconnect reasons, preserves
   flap/quality signal through lossless compaction, uses `capacity_waker` +
   `send_critical_async` with a bounded connected critical wait that preserves
   heartbeat liveness, and isolates Binance multi-market raw orderflow trades
   per ticker (global cap, isolated shedding/gap markers, zero-alloc homogeneous
   fast path, mixed-batch partitioning, guaranteed multi-market `Reconnect`
   delivery). Sessions parse messages with the streaming `DeOrder` visitor for
   depth and batch trades every 33.3 ms (`ADAPTER_TICK_INTERVAL`).
3. `Flowsurface::update` is a small dispatcher in `src/main.rs`; handlers in
   `src/app/` process message families. `MarketWsEvent` handling updates
   connectivity, order-flow/iceberg state and dashboard ingest.
4. `StreamIndex` maps each canonical `StreamRouteKey` to its subscribed panes, so
   live market events reach only matching panes. `StreamCache` rebuilds stream
   specs, GEX consumers and `MarketPolicy` only after explicit invalidation.
5. Live depth, trades and klines are written into `MarketData` first, which keeps
   connectivity, disconnect gaps and `TickerStore` (`Ticker`-keyed depth/trade
   retention, kline state and coverage) current. `MarketPolicy` merges depth
   retention with `max`. `Dashboard` then pull-syncs subscribed panes from the
   store through `StreamIndex`; `dashboard/backfill.rs` tracks canonical backfill
   watermarks and trade-history fetches merge through `LiveTradeCursor`. Depth
   coalescing/resync propagates `Event::DepthDiscontinuous { stream, time, depth,
   reason }` (`Coalesced`/`Resynced`) through `DepthSyncMachine::take_resynced`,
   `TickerStore::mark_depth_discontinuity`, and both `Heatmap` and
   `ShaderHeatmap` panes; `ShaderHeatmap`/`GridRing` clear gap columns.
6. Pane ticks and actions produce fetch requests. `connector::fetcher`
   (`format.rs`, `policy.rs`) reads and writes the redb cache through the
   bounded persistent cache worker (`CACHE_WORKER_QUEUE_CAPACITY`, byte budget,
   `Notify` + `Semaphore` control invalidation, epoch gating, panic isolation,
   explicit `shutdown_with_timeout`/`flush_with_timeout` with
   `CACHE_WORKER_SHUTDOWN_TIMEOUT = 3s` wired on exit, restart, startup exit and
   post-`daemon.run()`, zero direct UI redb calls), fetches missing ranges from REST
   or archives, and writes validated buckets back.
7. The 16 ms tick runs connectivity sync, GEX fetch scheduling, startup checks,
   iceberg garbage collection and `Dashboard::tick` (including cached policy
   sync); unchanged stream/consumer/policy lists come from the dirty-flag cache.
   `IcebergDetectorRegistry` matches canonical tickers with retargeting. GEX
   async cache loads track `CacheLoadState` (`NotRequested`/`Loading`/`Loaded`/
   `LoadedEmpty`/`TemporaryFailure`) with typed `CacheReadError`, bounded
   exponential backoff retries driven from `take_cache_load_requests(now)`, and
   stale-epoch/invalidation protection.
8. Rendering uses iced widgets, canvas programs with caches, and the custom wgpu
   pipeline for `HeatmapShader` (WGSL shaders under
   `src/widget/chart/heatmap/shaders/`). `HistoricalDepth` tracks discontinuities
   with an O(1) gap-bridging guard and bounded discontinuity history; paused
   replay is incremental and timestamp-ordered (`MAX_PAUSE_BUFFER_SNAPSHOTS =
   2,048`, `MAX_PAUSE_REPLAY_PER_STEP = 256`).
9. M14.3 UI runtime: `SmartTooltip` (suppression, click-to-dismiss, leave/re-enter reset, flip-before-clamp bounds), width-measured all-or-nothing pane-header overflow, the fixed `36px` Candlestick `Chart::left_rail` with categorized popovers and persistent favorites, `HeatmapIndicator::IcebergDetection` as the single heatmap iceberg toggle, and independent pane switching; see Section 1.5.
10. Update checker flow: non-blocking startup and 6 h periodic GitHub release/tag checks (`src/update.rs`) update `UpdateState` for Settings → About → Updates and the dismissible banner; open/download actions are browser-only. See Section 1.5.

### 1.3 Concurrency model

- UI state lives in `Flowsurface` and is mutated only in `Flowsurface::update`
  and its `src/app/` handlers. `MarketData` and `TickerStore` are mutated only on
  the UI thread during ingest and tick; blocking redb cache I/O stays off that
  thread and the UI makes zero direct redb calls.
- WebSocket sessions run as tokio tasks inside iced subscriptions; each session
  owns a frame-reader task and uses an `AbortOnDrop` guard for child I/O tasks.
  Raw frames are bounded by `RAW_FRAME_QUEUE_CAPACITY = 512` slots and an
  `8 MiB` byte cap with empty-queue oversized-frame admission. Backpressure
  preserves heartbeats through a heartbeat-preserving timeout and non-blocking
  `OpCode::Ping`. Parsed events pass through a per-event bounded `EventQueue`
  with `queue.len() <= slot_capacity`, bounded `BookDelta`/disconnect payloads,
  lossless compaction, `capacity_waker` + `send_critical_async`, and a bounded
  connected critical wait that keeps heartbeats alive; `unbounded-channel` is a
  documented opt-in. Binance multi-market raw orderflow trades use isolated
  per-ticker buffers and mixed-batch partitioning.
- `exchange` HTTP adapters use a per-venue worker task with a bounded command
  channel (128) and `oneshot` replies. Rate limiting is per venue.
- Historical fetches run through `Task::perform` (tokio). Persistent cache work
  runs through the event-driven bounded cache worker: `CACHE_WORKER_QUEUE_CAPACITY`,
  a byte budget, `Notify` + `Semaphore` control invalidation, epoch gating,
  panic isolation, and explicit `shutdown_with_timeout`/`flush_with_timeout`
  with `CACHE_WORKER_SHUTDOWN_TIMEOUT = 3s` on exit, restart, startup exit and
  post-`daemon.run()` lifecycle paths. The async executor does not run blocking
  redb I/O.
- GEX snapshot saves are debounced (1,000 ms) behind a dirty revision. Persistence
  uses `(owner_id, epoch)` ownership, epoch-tagged fetches, non-blocking UI
  invalidation and cross-platform atomic replacement that preserves the prior
  valid file. Snapshots use shared `Arc<RawOptionChainSnapshot>` handles. Async
  GEX cache loads use typed `CacheReadError` and `CacheLoadState` values with
  bounded exponential backoff retries from `take_cache_load_requests(now)` and
  stale-epoch/invalidation protection.
- The heatmap tracks discontinuities explicitly in `HistoricalDepth` with an O(1)
  gap-bridging guard and bounded discontinuity history. Paused snapshots replay
  incrementally in timestamp order with `MAX_PAUSE_BUFFER_SNAPSHOTS = 2,048` and
  `MAX_PAUSE_REPLAY_PER_STEP = 256`. Depth coalescing/resync emits
  `Event::DepthDiscontinuous` (`Coalesced`/`Resynced`), `TickerStore` marks the
  discontinuity, and both `Heatmap` and `ShaderHeatmap` records mark the gap;
  `ShaderHeatmap`/`GridRing` clear gap columns without bridging.
- Background OS threads handle logger writes, startup cleanup, the bounded cache
  worker and the GEX persistence worker.

### 1.4 Persistence and contracts

`data::data_path` resolves `FLOWSURFACE_DATA_PATH` first, then the platform data
directory under `flowsurface/`.

| Artifact | Format | Contract |
| --- | --- | --- |
| `saved-state.json` | JSON `data::State`, `saved_state_version = 1` | Atomic write (temp file + sync + rename), rolling `saved-state.backup.json`, timestamped backups, retention 5, migration and sanitization on load; M14.3 adds backward-compatible `favorite_drawing_tools`, `automatic_update_checks` (default `true`), and `dismissed_update_version`; M14.4 adds backward-compatible workspace `market`/`template_source`, pane `market_source`, omitted-when-empty `drawings_by_ticker`, and `auto_save_workspaces`/`restore_last_workspace` (default `true`) with no schema version bump |
| `*.flowsurface-template.json` | JSON, format `flowsurface-dashboard-template`, version 1 | Limits: 5 MiB, 128 panes, depth 32 |
| `market_data/cache/market.redb` | redb, schema 3, magic `FSCACHE1` | `TickerStore`-backed cache for bucketed klines/trades/OI/bubbles/GEX history/Derive trades with bincode + CRC32 and semantic validation; corrupt database is quarantined and recreated; single authoritative owner is `flowsurface-cache` |
| `gex_option_chain_v1.json` | JSON snapshot cache, schema 1 | Debounced background atomic replacement with `(owner_id, epoch)` ownership, epoch-tagged fetches and non-blocking UI invalidation; interrupted replacement preserves the prior valid file; corrupt file is ignored and reported; single authoritative owner is `flowsurface-gex` |
| `metadata-cache.json` | JSON ticker metadata | 24 h refresh |
| `logs/flowsurface-current.log` | Text log | `FLOWSURFACE_LOG_DIR`, `FLOWSURFACE_LOG_LEVEL` / `RUST_LOG` |
| `indicators/sources/*.ind`, `data/indicators/sources/*.ind` | `.ind` source files | Validated by `flowsurface-indicator test` / `check`; catalog JSON schema 1 |
| Proxy credentials | OS keychain, service `flowsurface.proxy` | Never stored in saved state |

Cross-crate contracts:

- `exchange::Event` is the only market-data event type consumed by the app.
- Market-data identity is canonical: `StreamRouteKey` routes events in
  `StreamIndex`, `TickerStore` is keyed by `Ticker`, `MarketPolicy` merges depth
  retention with `max`, `IcebergDetectorRegistry` matches canonical tickers with
  retargeting, and backfill watermarks are canonical.
- Live market state flows through `MarketData` into `TickerStore`; `StreamIndex`
  routes subscriber updates to main and popout panes without full-pane scans.
- `exchange::StreamKind` and `StreamConfig` identify subscriptions; stream specs
  keep stable order so subscription identity does not depend on map iteration.
- `data::chart::indicator::catalog` is the single registration point for
  indicator metadata, runtime adapter selection and settings editors;
  `KlineIndicator::ALL` is the catalog contract.
- `data::chart::gex` and the `data::*` root re-exports keep the original import
  paths after the module split.
- M14.3 backward-compatible state and runtime contracts: saved-state v1 adds
  `favorite_drawing_tools` (`#[serde(default)]`, deduplicated, `Select` excluded),
  `automatic_update_checks` (default `true` for new and legacy saved states), and
  `dismissed_update_version`; legacy `LinkGroup`/`link_group` values deserialize
  and sanitize to `None`, GEX `liquidity_reference_follow_link_group` is retained
  with `#[serde(default)] = false` and ignored at runtime, and legacy
  `iceberg_detector.enabled: true` migrates to
  `HeatmapIndicator::IcebergDetection` with parameters retained.
- M14.4 workspace persistence stays backward-compatible at saved-state v1:
  persisted `Layout` records carry `market` (`exchange::SerTicker`),
  `template_source` (`WorkspaceTemplateId`), pane `MarketSource`
  (`Workspace` / `Independent`), and market-scoped Candlestick
  `drawings_by_ticker` (omitted when empty); `auto_save_workspaces` and
  `restore_last_workspace` default to `true`; `migrate_legacy_workspace_market_context`
  infers the workspace market from the most common pane ticker on legacy state
  and marks mismatched panes `Independent`; no schema version bump is required.
- `flowsurface-cache` is the single authoritative owner of the `market.redb`
  cache (schema 3 / `FSCACHE1`), `CACHE`, `CACHE_EPOCH` and `CACHE_WORKER`;
  `connector::persistent_cache` is a pure compatibility re-export facade.
- `flowsurface-gex` owns `GexDataCoordinator`, GEX provider state owners, the
  `gex_option_chain_v1.json` schema 1 atomic writer and its writer/epoch
  statics; `connector::gex` is a pure compatibility re-export facade.
- The internal workspace dependency graph is acyclic: `flowsurface` ->
  `flowsurface-cache`, `flowsurface-gex`, `flowsurface-data`,
  `flowsurface-exchange`, `flowsurface-indicator-engine`; `flowsurface-gex` ->
  `flowsurface-cache`, `flowsurface-data`, `flowsurface-exchange`;
  `flowsurface-cache` -> `flowsurface-data`, `flowsurface-exchange`;
  `flowsurface-data` -> `flowsurface-exchange`,
  `flowsurface-indicator-engine`, `iced_core`. Neither `flowsurface-cache` nor
  `flowsurface-gex` depends on `flowsurface` or has direct GUI/rendering
  dependencies; both inherit `iced_core` transitively through
  `flowsurface-data`.
- `indicator-engine` is shared with upstream, unchanged on this branch and
  identical to `origin/develop` (`af06eb9`).

### 1.5 M14.3 runtime components (`e3a5e85`)

| Component | Location | Responsibility |
| --- | --- | --- |
| `SmartTooltip` | `src/widget/tooltip.rs` | Tooltip with explicit suppression (`suppressed` / `SuppressedUntilLeave`), click-to-dismiss, leave/re-enter reset, and flip-before-clamp viewport bounds; used by pane controls and overflow triggers. |
| Update checker | `src/update.rs` | Native GitHub Releases/Tags checker for `https://github.com/Niketion/flowdepth` (`https://api.github.com/repos/Niketion/flowdepth`): SemVer 2.0 plus `develop-<7-char-sha>` channel comparison, draft filtering, `SourceTagOnly` tag fallback, ETag/304/rate-limit/offline handling, non-blocking startup and 6 h periodic checks, and manual browser-only open/download safety (trusted repository URL validation, no automatic install). |
| Update Settings and banner | `src/screen/settings_page.rs`, `src/screen/shell.rs` | Settings → About → Updates shows release channel, installed/latest known version, last check time in UTC, status, automatic-check toggle, manual check, and availability-specific actions (`View release`, `Download` only for downloadable binaries; `Source tag only · no binary release` otherwise). A discreet dismissible banner below the header distinguishes downloadable releases from `Source tag only · no binary release` and persists `dismissed_update_version`. |
| `Chart::left_rail` drawing rail | `src/chart.rs`, `src/chart/kline/drawing.rs`, `data/src/chart/kline.rs` | Fixed `36px` Obsidian drawing rail for Candlestick charts integrated outside the canvas (`DRAWING_TOOLBAR_WIDTH = 36.0`): non-draggable, non-collapsible, dedicated `3px` scrollbar gutter never covering icons, `DrawingToolCategory` popovers (`Lines & Levels`, `Shapes & Retracements`, `Volume & Range`, `Annotations`), persistent deduplicated `favorite_drawing_tools` (excluding `Select`), and permanently accessible `Select (Esc)`. |
| Heatmap iceberg indicator | `data/src/chart/indicator.rs`, `src/chart/heatmap.rs`, `src/screen/dashboard.rs`, `src/connector/iceberg.rs` | `HeatmapIndicator::IcebergDetection` is the single source of truth in the Heatmap Indicator Manager and drives `iceberg_detector.enabled` for the existing `IcebergDetectorRegistry` pipeline; legacy `iceberg_detector.enabled: true` migrates retaining parameters, and disabled detection keeps zero detector overhead. |
| Independent pane switching | `src/screen/dashboard/pane/{view,gex,setup,update}.rs`, `src/screen/dashboard.rs`, `data/src/layout/pane.rs`, `data/src/persistence/migration.rs` | Runtime Linked Pane cross-pane switching, link-group badges, and chain-link controls are removed; the global market selector acts on the focused compatible pane. `StreamIndex`, `TickerStore`, stream deduplication, `PaneKey`, subscription ownership, and workspace persistence are preserved; legacy `LinkGroup`/`link_group` deserializes cleanly and sanitizes to `None`. |

### 1.6 M14.4 workspace components (`03cbd8c`)

| Component | Location | Responsibility |
| --- | --- | --- |
| Workspace domain model | `data/src/layout.rs`, `data/src/layout/pane.rs`, `data/src/config/state.rs` | Persisted workspace record (`id`, `name`, `market: Option<SerTicker>`, `template_source: Option<WorkspaceTemplateId>`, `dashboard`) and per-pane `MarketSource::{Workspace, Independent}`; canonical `exchange::Ticker`/`SerTicker` identity preserves exchange, symbol, and Spot/Perp; `WorkspaceTemplateId` keeps template provenance. |
| Coordinated market switching | `src/screen/dashboard.rs`, `src/app/state.rs` | `Dashboard::switch_workspace_market` and `apply_workspace_market_to_pane` retarget only `MarketSource::Workspace` panes; independent panes stay untouched. GEX panes enter an `unsupported` state without an options source; News derives relevance from the workspace asset only when manual assets are empty; Comparison swaps a target that was already a secondary and deduplicates tickers; Candlestick drawings are stored per ticker in `drawings_by_ticker`; stale kline fetches are rejected by generation/request ID; shared streams stay deduplicated through `StreamIndex`. |
| Workspace previews | `src/widget/workspace_preview.rs` | `PreviewNode::{Split, Leaf}` projections from persisted panes, presets, live pane grids, or blank starter trees; native canvas rendering only, with no charts, subscriptions, streams, or network access. |
| Workspace switcher and market switcher | `src/modal/layout_manager.rs`, `src/modal/market_switcher.rs` | Redesigned workspace dropdown (`DROPDOWN_WIDTH = 374.0`) with native previews, search, drag reorder, context menu, and duplicate-with-market picker; global workspace market selector (`DROPDOWN_WIDTH = 420.0`) with ranked search, `All`/`Favorites`/`Perpetuals`/`Spot` filters, venue filter, and keyboard navigation. |
| Workspace manager and template gallery | `src/screen/settings_page.rs`, `src/screen/dashboard/sidebar.rs` | `WorkspacesTab::Saved` manager with drag reorder, duplicate, duplicate with market, provenance-gated Reset to template, export/delete, and Workspace Preferences (auto-save, startup restore, `Ctrl+1–9`); `WorkspacesTab::Templates` gallery from `WORKSPACE_TEMPLATE_CATALOG`; left-rail `Workspaces` entry opens the manager. |
| Pane frame and drawing rail polish | `src/screen/dashboard/pane/{view,gex}.rs`, `src/style.rs`, `src/chart/kline/drawing.rs` | `should_paint_pane_selection_outline` limits the selection outline to the focused pane in multi-pane normal mode; one outer `pane_background` frame with transparent `pane_title_bar` and 1px inset `pane_header_shell`/body across pane types; `DrawingRailControlKind` shows a `7 px` lower-right chevron on category controls only on the fixed `36 px` rail (pinned favorites stay chevron-free). |

### 1.7 M15 brand, mascot, and motion components (`84383de`)

| Component | Location | Responsibility |
| --- | --- | --- |
| Brand registry | `src/style/brand.rs` | Canonical `BRAND_NAME`, `BRAND_WORDMARK_UPPER`, `BRAND_TAGLINE`, `LOGO_MIN_SIZE_PX`, and `MARK_ASPECT_RATIO`; embedded primary/light/dark SVG marks and app icon; theme-aware `mark_variant_for_theme`; native startup brand reveal on the single `UiTokens::from_theme` color source. |
| Motion preference | `data/src/config/motion.rs` | `MotionPreference::{Standard, Reduced motion, Disabled}` (`snake_case`) with labels, descriptions, and capability helpers; saved as backward-compatible optional `motion_preference` in saved-state v1. |
| Motion system | `src/style/motion.rs` | `os_prefers_reduced_motion()` (Windows `SPI_GETCLIENTAREAANIMATION`; `false` fallback elsewhere), `effective_preference`, `MotionContext`, `mascot_phase`, and accessibility-gated `UiTransition` with immediate-snap paths. |
| Neri mascot | `src/widget/mascot.rs` | Eight-state theme-safe vector registry (`NeriState`, `NERI_SVGS`, `LIGHT_ACCESSORY_RECOLOR`), cached SVG handles, light-surface accessory recolor, static/animated `NeriWidget` with zero-MSAA `fill_quad` and integer-snapped bounds, and strict non-overlay surface rule. |
| Motion reveal and toasts | `src/widget/motion_reveal.rs`, `src/widget/toast.rs`, `src/app/tick.rs` | `reveal()` 6 px entry translation with layout-neutral bounds, frame-timestamp `RedrawRequested(now)` animation checks, gated toast transitions, and 80 ms (12.5 FPS) ambient mascot cadence only when a decorative surface is active. |
| Brand guide | `docs/BRAND_IDENTITY.md` | Strategy, asset layers, Neri states, motion preferences and lifecycle, deviations, licensing, and cross-platform verification status. |

## 2. Upstream isolation boundary

Flowdepth shares a large code base with `flowsurface-rs/flowsurface`. The
refactoring keeps upstream-owned paths in place and places Flowdepth-specific
work in new modules.

```mermaid
flowchart TB
    subgraph Upstream["Upstream-shared core (keep close to upstream/main)"]
        EX["exchange: domain types + adapters"]
        DATA["data: root facade, chart models, config, layout, indicator catalog seam"]
        ENG["indicator-engine (unchanged)"]
        CHARTS["shared chart + widget canvas files"]
        MODALS["modal + settings UI"]
    end

    subgraph Seams["Integration seams (small, typed, tested)"]
        EVT["exchange::Event variants\n(OrderFlow, OrderFlowTrades)"]
        PANE["data::layout::pane::Pane + pane::Content"]
        CAT["data::chart::indicator::catalog"]
        STATE["data::State (saved-state v1)"]
    end

    subgraph Flowdepth["Flowdepth-specific modules"]
        GEX["GEX stack\nexchange/src/options/*, data/src/chart/gex/*,\ngex/src/* (flowsurface-gex), src/connector/gex.rs (facade)"]
        OVERLAY["Kline overlays\nsrc/chart/kline/overlay/*"]
        APP["Application handlers + routing\nsrc/app/*, src/screen/dashboard/{stream_index,streams,backfill}.rs"]
        ICE["Iceberg stack\nexchange/src/orderflow.rs, data/src/orderflow/iceberg.rs,\nsrc/connector/iceberg.rs"]
        NEWS["News Tracker\ndata/src/news*.rs, src/chart/news*.rs"]
        CACHE["Resilience layer\ncache/src/* (flowsurface-cache), src/connector/persistent_cache.rs (facade), src/market_service.rs"]
        UI["M14 UI/UX redesign\nsrc/style/tokens.rs, src/layout/presets.rs,\nsrc/screen/shell.rs, src/screen/dashboard/sidebar.rs,\nsrc/modal/command_palette.rs, src/ui_verification.rs"]
        GEXHEAT["M14 GEX Exposure Heatmap + liquidity palettes\ndata/src/chart/heatmap.rs (HeatmapColorScheme),\ndata/src/chart/gex/{config,types,zones}.rs\n(GexVisualizationMode, GexHeatmapPalette, GexHeatmapCellRun),\nsrc/chart/kline/overlay/gex.rs,\nsrc/widget/chart/heatmap/scene/uniform.rs (params.depth.w)\n+ shaders/heatmap_tex.wgsl"]
        TOOLS["Developer/QA tools\nsrc/debug_terminal.rs, src/config_verification.rs,\nsrc/indicators/*, src/windowing.rs, src/power_guard.rs"]
    end

    Flowdepth --> Seams
    Seams --> Upstream
    Upstream --- Flowdepth
```

The M14 UI/UX modules (`src/style/tokens.rs`, `src/layout/presets.rs`,
`src/screen/shell.rs`, `src/screen/dashboard/sidebar.rs`,
`src/modal/command_palette.rs`, `src/ui_verification.rs`) and the GEX Exposure
Heatmap / `HeatmapColorScheme` implementation (`GexVisualizationMode`,
`GexHeatmapPalette`, `GexHeatmapCellRun`, GPU uniform `params.depth.w`) are
Flowdepth-specific. The new M14 files do not conflict with `upstream/main`; see
[UPSTREAM.md](UPSTREAM.md).

Rules for future changes:

1. Put Flowdepth-only features in dedicated modules. Add only small typed seams to
   shared files.
2. Keep `src/chart/kline.rs`, `src/screen/dashboard.rs` and `data/src/lib.rs` at
   their upstream paths; add submodules beside them instead of moving entry files.
3. Prefer new `Event` variants or `Pane` variants over edits inside upstream
   parser or chart code where practical.
4. Keep persisted formats compatible: saved-state v1, redb cache schema 3
   (`FSCACHE1`), template format v1, GEX snapshot schema 1, indicator catalog
   schema 1 and indicator IDs.
5. Re-apply Flowdepth seams after an upstream sync; see [UPSTREAM.md](UPSTREAM.md)
   for the measured merge-tree conflict delta and resolution rules.
6. Re-run characterization tests and release benchmarks after touching shared
   hot paths.
7. Respect workspace crate boundaries enforced by `tests/workspace_architecture.rs`:
   `flowsurface-cache` and `flowsurface-gex` must not depend on the `flowsurface`
   binary or declare direct GUI/rendering crates, their internal modules and
   singletons stay private, and `src/connector/{persistent_cache,gex}.rs` stay
   pure compatibility facades.

## 3. Implemented structure and deviations from the planned layout

The planned M1 TO-BE structure was largely implemented, with these concrete
paths and scope-adjusted deviations:

| Area | Baseline (`931e6bd`) | Implemented result |
| --- | --- | --- |
| Exchange depth sync | Duplicated in venue hubs | `exchange/src/adapter/depth_sync.rs` with `DepthSyncMachine` and `DepthSyncPolicy`; venue wire/sequence rules stay in policies |
| Exchange interval parsing | Duplicated per venue | `exchange/src/adapter/timeframe_parse.rs` with explicit Bybit/MEXC alias tables |
| Exchange dispatch | Repeated per-venue match arms | Macro-based dispatch in `exchange/src/adapter.rs`; shared `oi_request_limit`; `AdapterHandles` public surface unchanged |
| WebSocket transport | Bounded event channel with drop telemetry | `exchange/src/adapter/ws.rs` bounds raw frames (`RAW_FRAME_QUEUE_CAPACITY = 512`, `8 MiB` byte cap, empty-queue oversized-frame admission), enforces strict `queue.len() <= slot_capacity`, bounded `BookDelta` levels and truncated disconnect reasons, lossless flap/quality compaction, `capacity_waker` + `send_critical_async`, bounded connected critical wait preserving heartbeat liveness, per-ticker Binance orderflow trade isolation, and a per-event bounded `EventQueue` with documented `unbounded-channel` opt-in |
| GEX domain | `data/src/chart/gex.rs` (4,458 lines) | `data/src/chart/gex/{mod,types,config,calc,metrics,flows,proxy,zones,tests}.rs` with full public re-exports |
| Saved-state persistence | Mixed into `data/src/lib.rs` (1,787 lines) | `data/src/persistence/{mod,state_io,migration,cleanup,tests}.rs`; `data/src/lib.rs` is a 30-line facade |
| Kline overlays | Inside `src/chart/kline.rs` (8,104 lines) | `src/chart/kline/overlay/{mod,gex,vwap,session_profile,bubbles}.rs`; `kline.rs` stays at its upstream path (4,660 lines) and uses shared viewport/mapping/render contexts |
| Application shell | One large `Flowsurface::update` in `src/main.rs` (2,905 lines) | `src/app/{mod,market_events,tick,layout_window,modals}.rs`; `src/main.rs` is 1,526 lines; `update` remains a thin dispatcher |
| Dashboard routing | Per-event pane scans and per-tick rebuilds | `src/screen/dashboard/{stream_index,streams,backfill}.rs`; `dashboard.rs` stays at its upstream path (4,372 lines) and writes to `MarketData` (`src/connector/market.rs`) backed by `TickerStore` (`data/src/store.rs`) |
| Market state | Venue events handled directly per pane with fetcher cache only | Canonical identity across `StreamRouteKey` in `StreamIndex`, `Ticker`-keyed `TickerStore`, `MarketPolicy` depth retention `max` merge, `IcebergDetectorRegistry` canonical ticker match + retargeting, and canonical backfill watermarks; `StreamCache` caches metadata-aware streams, GEX consumers and `MarketPolicy` |
| GEX connector | One `src/connector/gex.rs` (2,854 lines) | `src/connector/gex.rs` re-export facade (27 lines) plus `coordinator.rs`, `fetch.rs`, `persistence.rs` and test-only `tests.rs`; async cache loads track `CacheLoadState` with typed `CacheReadError`, bounded backoff retries and stale-epoch protection |
| Cache I/O | Synchronous redb calls in fetcher futures and UI clear | Event-driven bounded persistent cache worker in `src/connector/persistent_cache.rs` (`CACHE_WORKER_QUEUE_CAPACITY`, byte budget, `Notify` + `Semaphore` control invalidation, epoch gating, panic isolation, explicit `shutdown_with_timeout`/`flush_with_timeout` with `CACHE_WORKER_SHUTDOWN_TIMEOUT = 3s`); zero direct UI redb calls; `src/connector/fetcher.rs` (2,533 lines) with `format.rs` and `policy.rs` extracted |
| GEX snapshot persistence | Synchronous write in `update` | Atomic GEX persistence with `(owner_id, epoch)` ownership, epoch-tagged fetches, non-blocking UI invalidation and cross-platform atomic replacement preserving the prior valid file; coordinator owns dirty revision and completion message |
| Charts / heatmap | Deep book clones and unbounded pause buffer | `HeatmapChart` stores bounded `Arc<Depth>` pause entries; `HistoricalDepth` tracks explicit discontinuities (O(1) gap-bridging guard, bounded history); incremental timestamp-ordered replay (`MAX_PAUSE_BUFFER_SNAPSHOTS = 2,048`, `MAX_PAUSE_REPLAY_PER_STEP = 256`); `Event::DepthDiscontinuous` propagates through `TickerStore::mark_depth_discontinuity` to both `Heatmap` and `ShaderHeatmap`, and `ShaderHeatmap`/`GridRing` clear gap columns |
| Phase II modularization | Logic spread across dashboard, fetcher and overlay files | `dashboard/backfill.rs`, `fetcher/{format,policy}.rs` and `kline/overlay/bubbles.rs`; shared `oi_request_limit`; `KlineIndicator::ALL` catalog contract |
| M12 deep decomposition | Monolithic entry files (`ws.rs` 5,176, `persistent_cache.rs` 4,312, `dashboard.rs` 4,954, `pane.rs` 4,507, `coordinator.rs` 2,314, `fetcher.rs` 2,729, `kline.rs` 5,143, `heatmap.rs` 2,493 lines) with broad `&mut Dashboard` / `&mut Flowsurface` handlers and untyped cache errors | 9 upstream entry paths kept as facades or thin modules with adjacent submodules (`ws/*`, `persistent_cache/*`, `dashboard/{gex,ingestion,docking,layout}.rs`, `pane/{content,gex,view,setup,update,tests}`, `coordinator/*`, `fetcher/{types,handler,request,oi,kline,trades}.rs`, `kline/{state,fetch,render}.rs`, `heatmap/{state,render}.rs`); typed `CacheRecord<T>` / `CacheInvalidKind` / `CacheStorageError` / `CacheLoadState::Invalid`; concrete state structs (`TradeFetchTracker`, `ChainState`/`QuantWheelState`/`ProxyState`/`DeriveState`/`FailureState`, `WindowState`/`DockingState`/`WorkspaceState`/`MarketServices`/`GexServices`/`ModalState`/`SettingsState`) and `app/state.rs` (8 concrete state groups, zero `&mut Flowsurface` in `src/app/*`); zero new Cargo crates |
| M13 workspace extraction | `persistent_cache` and GEX coordinator/fetch/persistence lived in the root binary; four workspace packages | Extracted `cache/` (`flowsurface-cache`) and `gex/` (`flowsurface-gex`) behind pure compatibility facades (`src/connector/persistent_cache.rs` 14 lines, `src/connector/gex.rs` 8 lines); six workspace packages; single-authority cache/GEX statics and workers; opt-in `test-support` feature gated in dev-dependencies only; zero external dependency additions, upgrades, or removals (`Cargo.lock` adds only the two local packages); root binary drops direct `redb`/`bincode` dependencies; invariant test `tests/workspace_architecture.rs` |
| M14 UI/UX redesign | Hard-coded colors, duplicated local contrast helpers, ad-hoc pane chrome, single heatmap color ramp, classic-only GEX overlay | `src/style/tokens.rs` (`UiTokens`, shared `readable_text_on`), `data/src/config/theme.rs` (FlowDepth Obsidian default theme with `Flowsurface Classic` selectable), `src/layout/presets.rs` (`WorkspacePreset`), `src/screen/shell.rs` (global header and data-health status bar), `src/screen/dashboard/sidebar.rs` (navigation rail), `src/modal/command_palette.rs` (`Ctrl+K` `CommandPalette`), `data/src/chart/heatmap.rs` (`HeatmapColorScheme`) with `widget/chart/heatmap/scene/uniform.rs`/`shaders/heatmap_tex.wgsl` (`params.depth.w`), `data/src/chart/gex/{config,types,zones}.rs` (`GexVisualizationMode`/`GexHeatmapPalette`/`GexHeatmapCellRun`/`build_gex_heatmap_runs`), `src/chart/kline/overlay/gex.rs` (layered GEX Exposure Heatmap renderer, `GexRenderCache`, tooltips), `src/indicators/editors/gex.rs`, `src/ui_verification.rs` (4 headless UI tests); zero new external dependencies, zero `Cargo.lock` / `indicator-engine/` M14 drift, preserved saved-state v1 and internal `flowsurface` identifiers |
| M14.3 UI hardening and update surfaces | Floating drawing toolbar, linked-pane switching, always-expanded pane headers, per-pane iceberg toggle | `SmartTooltip` + overflow lifecycle; width-measured all-or-nothing pane headers; fixed `36px` Candlestick drawing rail (`Chart::left_rail`) with `DrawingToolCategory` popovers and persistent `favorite_drawing_tools`; `HeatmapIndicator::IcebergDetection` single heatmap toggle; independent pane switching; native GitHub release/tag update checker (`src/update.rs`), Settings → About → Updates, and dismissible update banner; zero new external dependencies |

| M14.4 Workspace domain and UI | Unscoped workspace market, no layout previews, modal workspace switcher, inconsistent pane frames, no drawing category chevrons | `data/src/layout.rs` workspace market/template provenance, pane `MarketSource`, `migrate_legacy_workspace_market_context`; `Dashboard::{switch_workspace_market, apply_workspace_market_to_pane}`; `src/widget/workspace_preview.rs`; `src/modal/{layout_manager,market_switcher}.rs`; `WorkspacesTab::{Saved, Templates}` in `src/screen/settings_page.rs`; pane frame/outline fix and drawing category disclosure chevrons; zero new external dependencies and preserved saved-state v1 |

### 3.1 Before-and-after LOC (`6ca3a05`)

"Before M12" is the M11.1 (`3d63d7c`) state unless marked as baseline (`931e6bd`).
M12 lines are at `8932952`; M13 facade lines are at `6ca3a05`.

| File / area | Before M12 lines | M12 lines (`8932952`) | Note |
| --- | ---: | ---: | --- |
| `exchange/src/adapter/ws.rs` | 5,176 | 94 facade | + `ws/{event_queue,raw_queue,heartbeat,transport,session,tests}` |
| `src/connector/persistent_cache.rs` | 4,312 | 348 facade (M12); 14-line re-export facade (M13) | M12 submodules `persistent_cache/{error,codec,coverage,worker,database,gex,tests}` moved in M13 to `cache/src/` (`flowsurface-cache`: `lib,codec,coverage,database,error,gex,worker,tests`) |
| `src/screen/dashboard.rs` | 4,954 | 2,535 | 1,658 prod + 877 test; + `dashboard/{gex,ingestion,docking,layout}` |
| `src/screen/dashboard/pane.rs` | 4,507 | 298 | + `pane/{content,gex,view,setup,update,tests}` |
| `src/connector/gex/coordinator.rs` | 2,314 | 716 | + `coordinator/{failure,proxy,derive,chain,quantwheel,cache_load}`; moved in M13 to `gex/src/coordinator.rs` + `gex/src/coordinator/*` (`flowsurface-gex`) |
| `src/connector/fetcher.rs` | 2,729 | 74 facade | + `fetcher/{types,handler,request,oi,kline,trades}` alongside `format`, `policy` |
| `src/chart/kline.rs` | 5,143 | 1,603 | 1,154 prod + 449 test; + `kline/{state,fetch,render}` alongside `overlay/`, `drawing`, `tpo` |
| `src/chart/heatmap.rs` | 2,493 | 1,292 | 377 prod + 915 test; + `heatmap/{state,render}` |
| `src/main.rs` | 1,657 | 1,618 | `Flowsurface` holds 8 concrete state groups in `src/app/state.rs`; zero `&mut Flowsurface` in `src/app/*` |
| `src/connector/gex.rs` | 2,854 (baseline) | 27 facade (M12); 8-line re-export facade (M13) | M12 `src/connector/gex/{coordinator,fetch,persistence,tests}.rs` (including the 716-line `coordinator.rs`) moved in M13 to `gex/src/` (`flowsurface-gex`: `lib,coordinator,coordinator/{cache_load,chain,derive,failure,proxy,quantwheel},fetch,persistence,tests`) |
| `data/src/lib.rs` | 1,787 (baseline) | 30 facade | Persistence code in `data/src/persistence/` |

### 3.2 Quality attributes and operations

| Attribute | Measure |
| --- | --- |
| Correctness | Unit tests, characterization tests (`exchange/tests`, `data/tests`), deterministic concurrency/backpressure tests, workspace doctests, headless M14 UI verification (`src/ui_verification.rs`, including opt-in GPU visual suites), and workspace architecture invariant tests (`tests/workspace_architecture.rs`, 3 tests) enforcing package boundaries, acyclicity, pure facades and private crate modules/singletons; at M14.3 `e3a5e85`, 851 default / 830 all-features tests pass (0 failed; 16/15 ignored; +44 passed in each configuration vs `86f77ae`'s 807 / 786), with 6 doctests, 9/9 core + 27/27 catalog indicator sources, standalone `flowsurface-cache` 32/32, `flowsurface-gex` 47/47, and `workspace_architecture` 3/3; AGY automated real-GPU wgpu headless visual verification passed 11 renders in `render_m14_3_visual_snapshots` (Windows 11 Pro x64 / NVIDIA GeForce RTX 5070) |
| Performance | Release microbenchmarks (`exchange/benches`, `data/benches`) and zero-dependency end-to-end replay benchmarks (`data/benches/e2e_replay.rs`) recorded in `BENCHMARKS.md`; GEX scenario ~2.2x faster than M3 before-state; measured warm-dependency crate test builds 7.3x faster (`flowsurface-cache`, 5.91s) and 4.8x faster (`flowsurface-gex`, 8.98s) than the desktop binary test build (43.61s); five M14 release benchmark suites on `a16675f` show zero confirmed regressions vs M13 `6ca3a05` |
| Compatibility | Saved-state v1 tests, `market.redb` schema 3 / `FSCACHE1` validation, template v1 limits, GEX snapshot schema 1, indicator catalog v1 and `.ind` CLI validation; at `a16675f`, `git diff c7fa474..a16675f -- Cargo.lock` is empty (zero M14 drift) and `Cargo.lock` vs `origin/develop` (`af06eb9`) adds only the two local workspace packages with zero external dependency additions, upgrades, or removals; `indicator-engine/`, `data/indicators/sources` and `indicators/sources` are unchanged at `a16675f` with empty M14 diffs vs `c7fa474`; all persistence contracts (including backward-compatible M14 defaults) and compatibility facade import paths are preserved; at M14.3 `e3a5e85`, `git diff 689c232..e3a5e85 -- Cargo.lock indicator-engine/ data/indicators/sources indicators/sources` is empty (0 lines; zero new external dependencies vs `86f77ae`), and the six M14.3 compatibility decisions preserve saved-state v1, `market.redb` schema 3 / `FSCACHE1`, `gex_option_chain_v1.json` schema 1, template v1, and indicator catalog v1; upstream compatibility in [UPSTREAM.md](UPSTREAM.md) |
| Maintainability | Six-package workspace with compiler-enforced boundaries; cohesive M12 modules (facades plus adjacent submodules for ws, persistent_cache, dashboard, pane, GEX coordinator, fetcher, kline and heatmap), explicit state ownership, shared render contexts and `oi_request_limit`, `KlineIndicator::ALL` catalog contract, M14 tokenized UI modules (`UiTokens`, `readable_text_on`, shell, command palette, workspace presets, GEX Exposure Heatmap); M14.3 `SmartTooltip`, fixed Candlestick drawing rail with categories/favorites, native update checker, `HeatmapIndicator::IcebergDetection` as the single heatmap toggle, and independent pane switching; ADRs 01–18, upstream seam inventory, and `tests/workspace_architecture.rs` invariants |
| Operability | Logger levels, debug terminal, connectivity state machine, bounded cache worker (`flowsurface-cache`), event-aware WebSocket backpressure, canonical backfill watermarks, native GitHub release/tag update checks (Settings → About → Updates, dismissible banner, browser-only open/download, no automatic install), and independent pane controls |
| CI | [develop-ci.yml](../../../.github/workflows/develop-ci.yml) quality job: fmt, default-features check, all-features check, default-features and all-features clippy/tests/doctests, core and catalog indicator validation; [.github/workflows/refactor-ci.yml](https://github.com/Niketion/flowdepth/blob/9b47284/.github/workflows/refactor-ci.yml) quality-only cross-platform workflow (Ubuntu, Windows, macOS) configured for `refactor/**`; M14 `Refactor CI` run `52429886641` on `a16675f` passed Linux `ubuntu-latest` (job `162186415149`, 12m03s), Windows `windows-latest` (job `162186415314`, 12m46s), and macOS `macos-15-intel` (job `162186415429`, 18m04s); M13 `Refactor CI` run `52382916696` on `6ca3a05` passed Linux `ubuntu-latest` (job `162037061709`, 8m12s), Windows `windows-latest` (job `162037060907`, 15m03s), and macOS `macos-15-intel` (job `162037059193`, 16m18s; rerun after initial queued job `162027771508` was cancelled before starting); final M12 run `52361919885` passed Linux, macOS, and Windows on `8932952`; M14.4 `03cbd8c` is verified by the local 14-command quality gate, AGY 20-render real-GPU wgpu headless visual verification, and isolated release desktop capture, with recorded before remote CI ran; M14.3 `e3a5e85` is verified by the local 14-command quality gate and AGY 11-render real-GPU wgpu headless visual verification only, with recorded before remote CI ran; release procedure in [RELEASE_CHECKLIST.md](RELEASE_CHECKLIST.md) |

### 3.3 Known limitations

- M15 is complete and verified on Windows x64 at `84383de` (8 commits
  `5df8a22`..`84383de` on top of M14.5 baseline `5fc5163`): canonical brand
  assets, Neri eight-state mascot with the non-overlay rule, `MotionPreference`
  and Windows reduced-motion detection, zero-MSAA native mascot motion at 80 ms
  ambient cadence, `render_m15_visual_snapshots` (18 real-GPU renders), and
  isolated live Windows 11 desktop A/B/C/D verification (Standard Active
  Working Set `186.61 MiB`, -96.32 MiB / -34.0% vs pre-M15; Dedicated GPU
  `85.77 MiB`, 0.00 MiB overhead). Local 14-command gate passed (981 default /
  960 all-features, 0 failed; 6 doctests; 9/9 core + 27/27 catalog; standalone
  `flowsurface-cache` 32/32, `flowsurface-gex` 47/47,
  `workspace_architecture` 3/3); zero dependency/lockfile drift (`Cargo.toml`,
  `Cargo.lock`, indicator engine and sources unchanged) and saved-state v1
  preserved with optional `motion_preference`. Remote `Refactor CI` pending
  push; Linux/macOS runtime GUI, non-Windows OS reduced-motion API detection,
  Linux package installation, live exchange session, and trademark legal
  search remain pending.
- M14.4 is complete and verified on Windows x64 at `03cbd8c` (10 commits
  `cef23df`..`03cbd8c`): workspace domain model with canonical market context
  and per-pane `MarketSource`, coordinated workspace market switching, native
  workspace previews, redesigned workspace switcher and global market switcher,
  dedicated template gallery and workspace manager, pane frame/outline fix,
  drawing category disclosure chevrons, legacy market-context migration, and the
  opt-in `render_m14_4_visual_snapshots` suite (20 real-GPU snapshots). The
  complete 14-command local quality gate passed (Windows x64, `rustc 1.95.0`,
  `RUSTFLAGS="-D warnings"`, `--locked`: fmt/check/clippy default and
  `--all-features` zero warnings; 915 passed, 0 failed, 17 ignored default;
  894 passed, 0 failed, 16 ignored `--all-features`; 6 doctests; 9/9 core +
  27/27 catalog indicators; standalone `flowsurface-cache` 32/32,
  `flowsurface-gex` 47/47, `workspace_architecture` 3/3). AGY inspected 20
  real-GPU wgpu headless renders (`1280x720`, `1920x1080`, `2560x1440`; 100%,
  125%, 150% scaling; Obsidian, Light, TokyoNight themes) and the blocking
  `column_drag` zero-width defect was fixed in `03cbd8c` with
  `DROPDOWN_WIDTH = 374.0`. The release desktop executable (`cargo build
  --release --locked`) launched with isolated `FLOWSURFACE_DATA_PATH` and was
  captured cleanly at default and `1280x720` window dimensions. Remote
  `Refactor CI` was not run for that revision; a live interactive exchange WebSocket/REST
  session remains pending. Saved-state v1 is preserved with no schema bump.
- Phase II M9–M14.3 is implemented on Windows x64. M14.3 is Done & Verified at
  `e3a5e85` (11 atomic commits `4bcfecb`..`e3a5e85` on top of M14.2L–N
  documentation HEAD `689c232`): complete 14-command local Windows quality gate
  passed (fmt/check/clippy default and `--all-features` with zero warnings;
  851 default / 830 all-features tests passed, 0 failed, 16/15 ignored; 6
  doctests; 9/9 core + 27/27 catalog indicator sources; standalone
  `flowsurface-cache` 32/32, `flowsurface-gex` 47/47, `workspace_architecture`
  3/3) and AGY automated real-GPU wgpu headless visual verification passed 11
  renders in `render_m14_3_visual_snapshots` (Windows 11 Pro x64 / NVIDIA
  GeForce RTX 5070). M14.3 adds zero new external dependencies (`git diff
  689c232..e3a5e85 -- Cargo.lock indicator-engine/ data/indicators/sources
  indicators/sources` is empty). the results were recorded before publication; remote CI was not run for this snapshot. Interactive
  manual GUI smoke testing and live GitHub/exchange API runtime verification
  remain pending human execution (desktop GUI not launched per `AGENTS.md`).
- M14 code is complete at
  `a16675f` and Done & Verified (automated cross-platform qualification; manual
  GUI smoke test pending human execution); `Refactor CI` run `52429886641`
  passed Linux `ubuntu-latest` (job `162186415149`, 12m03s), Windows
  `windows-latest` (job `162186415314`, 12m46s), and macOS `macos-15-intel`
  (job `162186415429`, 18m04s). M13 code is complete at `6ca3a05` and Done &
  Verified; `Refactor CI` run `52382916696` passed Linux `ubuntu-latest` (job
  `162037061709`, 8m12s), Windows `windows-latest` (job `162037060907`,
  15m03s), and macOS `macos-15-intel` (job `162037059193`, 16m18s; rerun after
  initial queued job `162027771508` was cancelled in the runner queue before
  starting any step). M12 is Done & Verified (final `Refactor CI` run
  `52361919885` passed Linux, macOS, and Windows at `8932952`); M11.1 automated
  qualification was verified (`52102695781`, `52123977769`).
- Manual GUI smoke tests still require human execution (GUI not launched per
  `AGENTS.md`). Automated validation does not replace manual GUI testing or
  live API checks; manual checks include native popout docking on Windows,
  live feed reconnect/backfill visuals, heatmap/shader-heatmap visual gap
  rendering, clean exit/restart with persisted cache, and the M14 visual checks
  (FlowDepth Obsidian theme, Global Header/Rail/Status Bar, `Ctrl+K` Command
  Palette, Workspace Presets, Liquidity Heatmap color schemes, and GEX Exposure
  Heatmap overlay), plus M14.3 checks (responsive pane headers and overflow
  menu, fixed Candlestick drawing rail with categories and favorites, Settings
  → About → Updates, and update banners). Live GitHub API runtime verification
  (release/tag discovery, ETag/304, rate-limit, and offline behavior) and live
  exchange API checks remain pending human execution.
- Against `origin/develop` (`af06eb9`), `Cargo.lock` at `a16675f` adds only the
  two new local workspace packages (`flowsurface-cache`, `flowsurface-gex`) and
  updates the `flowsurface` dependency list; zero external dependencies were
  added, upgraded, or removed, and `git diff c7fa474..a16675f -- Cargo.lock` is
  empty (zero M14 drift); at M14.3 `e3a5e85`,
  `git diff 689c232..e3a5e85 -- Cargo.lock indicator-engine/ data/indicators/sources indicators/sources`
  is empty (0 lines; zero new external dependencies). `indicator-engine/`,
  `data/indicators/sources` and `indicators/sources` are unchanged vs
  `origin/develop` (`af06eb9`) at `a16675f`, and their M14 diffs vs `c7fa474`
  are empty. Against `upstream/main`
  (`1db6b67`, tag `v0.9.1`), the read-only merge-tree comparison at `a16675f`
  (merge tree OID `86c421bd8de7195b0d132af77369b9a678e81fce`) reports 117
  conflicting paths / 119 conflict notices (59 content, 5 add/add, 53
  modify/delete, 2 other) vs M13 `6ca3a05` (116 / 118; merge tree OID
  `043008013d57c357bb840a9ffa253e485fa601b7`); M14 adds zero new
  branch-introduced conflict paths, and its single +1 path/notice delta comes
  from shared upstream UI paths reworked by the M14 UI redesign. The new M14
  files (`src/style/tokens.rs`, `src/layout/presets.rs`, `src/screen/shell.rs`,
  `src/modal/command_palette.rs`, `src/ui_verification.rs`,
  `docs/architecture/UI_DESIGN_SYSTEM.md`) do not conflict with `upstream/main`.
  The 3 branch-introduced conflicts remain `exchange/Cargo.toml`, Bybit stream
  and MEXC stream; `Event::DepthReceived` is kept unchanged in upstream adapters
  (`bybit`, `hyperliquid`, `okex`) to minimize merge surface; see
  [UPSTREAM.md](UPSTREAM.md).
- Update checking is covered by mocked-HTTP tests, SemVer/channel unit tests,
  and deterministic Update UI fixtures. Live GitHub API behavior and runtime
  browser open/download behavior remain pending human verification; updates are
  never automatically downloaded or installed, and open/download actions are
  browser-only.
- Backpressure is event-aware: raw frames are bounded at 512 slots / 8 MiB,
  per-event queues keep the strict `queue.len() <= slot_capacity` invariant,
  critical control delivery uses `send_critical_async` without starving
  heartbeats, Binance multi-market raw orderflow is isolated per ticker, and
  `unbounded-channel` is a documented opt-in.
- Automated benchmark thresholds and fuzz/property-test suites are follow-ups;
  benchmarks currently provide recorded comparisons.

## M13 Workspace Extraction: Implemented (`6ca3a05`)

M13 extracted `flowsurface-cache` and `flowsurface-gex` as workspace crates.
M12 created zero new Cargo crates; M13 adds the two local workspace packages
with zero external dependency churn.

| Package | Path | Normal workspace dependencies | Dev dependencies |
| --- | --- | --- | --- |
| `flowsurface` (binary) | `src/` | `flowsurface-cache`, `flowsurface-gex`, `flowsurface-data`, `flowsurface-exchange`, `flowsurface-indicator-engine` | `flowsurface-cache` with `test-support` |
| `flowsurface-gex` | `gex/` | `flowsurface-cache`, `flowsurface-data`, `flowsurface-exchange` | `flowsurface-cache` with `test-support`, `uuid` |
| `flowsurface-cache` | `cache/` | `flowsurface-data`, `flowsurface-exchange` | `uuid` |
| `flowsurface-data` | `data/` | `flowsurface-exchange`, `flowsurface-indicator-engine`, `iced_core` | -- |
| `flowsurface-exchange` | `exchange/` | none | -- |
| `flowsurface-indicator-engine` | `indicator-engine/` | none | -- |

- **Single-authority ownership:** `flowsurface-cache` owns `CACHE`,
  `CACHE_EPOCH`, `CACHE_WORKER` and the `market.redb` schema 3 / `FSCACHE1`
  contract; `flowsurface-gex` owns `GexDataCoordinator`, provider state owners,
  the `gex_option_chain_v1.json` schema 1 atomic writer, `GEX_WRITER`,
  `NEXT_PERSISTENCE_OWNER`, `NEXT_PERSISTENCE_EPOCH` and `TEMP_FILE_SEQUENCE`.
  Internal modules and singletons are private; the only test hook is
  `CACHE_EPOCH_TEST_LOCK`, gated by `#[cfg(any(test, feature = "test-support"))]`
  and `#[doc(hidden)]`.
- **Compatibility facades:** `src/connector/persistent_cache.rs` (14 lines) and
  `src/connector/gex.rs` (8 lines) are pure `use` re-export facades with no
  duplicated implementation.
- **UI dependency honesty:** neither `flowsurface-cache` nor `flowsurface-gex`
  has any direct GUI/rendering dependency (`iced`, `iced_core`, `iced_wgpu`,
  `iced_runtime`, `iced_widget`, `wgpu`, `winit`, `rfd`). Because
  `flowsurface-data` currently depends on `iced_core`, both extracted crates
  inherit a transitive `iced_core` dependency; they are not completely
  UI-dependency-free.
- **Lockfile:** `git diff 00afd48..6ca3a05 -- Cargo.lock` adds only the two new
  local workspace packages (`flowsurface-cache`, `flowsurface-gex`) and updates
  the `flowsurface` dependency list (swapping direct `bincode`/`redb` for
  `flowsurface-cache` and adding `flowsurface-gex`). Zero external dependencies
  were upgraded, added, or removed.
- **Enforcement:** `tests/workspace_architecture.rs` (3 zero-new-dependency
  integration tests) enforces the six-package boundary set, cache/GEX dependency
  rules, the acyclic internal normal-dependency graph, no direct GUI/rendering
  dependencies in cache/GEX, `test-support` exclusion from cache default
  features, pure compatibility facades and private crate modules/singletons.
- **Measured warm-dependency build times (Windows x64, `rustc 1.95.0`; `cargo
  clean -p <pkg>` then build):** `flowsurface-cache` `cargo check` 5.79s
  (5.88s wall) and `cargo test --no-run` 5.91s (6.02s wall);
  `flowsurface-gex` `cargo check` 2.50s (2.59s wall) and `cargo test --no-run`
  8.98s (9.14s wall); `flowsurface` desktop binary `cargo check --bin flowsurface`
  16.47s (16.57s wall) and `cargo test --bin flowsurface --no-run` 43.61s
  (43.71s wall). Incremental developer-loop test build speedup vs the desktop
  binary test build is 7.3x for `flowsurface-cache` (5.91s vs 43.61s) and 4.8x
  for `flowsurface-gex` (8.98s vs 43.61s). Cold workspace builds were not
  separately timed and remain dominated by `iced`/`wgpu`.
- **Verification:** complete local 11-command workspace quality gate passed on
  `6ca3a05` (Windows x64, `rustc 1.95.0`, `RUSTFLAGS="-D warnings"`: 697 default
  tests passed / 0 failed / 13 ignored; 676 all-features tests passed / 0 failed
  / 12 ignored; 6 doctests passed / 0 failed; 9/9 core + 27/27 catalog `.ind`
  sources passed; standalone `flowsurface-cache` 32/32 and `flowsurface-gex`
  47/47 tests passed). `Refactor CI` run `52382916696` passed Linux (job
  `162037061709`, 8m12s), Windows (job `162037060907`, 15m03s), and macOS (job
  `162037059193`, 16m18s; rerun after initial queued job `162027771508` was
  cancelled before starting); M13 is Done & Verified (automated cross-platform
  qualification; manual GUI smoke test pending human execution). Results are
  recorded in
  [BENCHMARKS.md](BENCHMARKS.md), decision record in [ADR.md](ADR.md) (ADR-17),
  and compatibility report in [UPSTREAM.md](UPSTREAM.md).

## 4. Change control

- Update this file when a boundary, dependency rule or persisted contract changes.
- Record major decisions in [ADR.md](ADR.md) and update [ROADMAP.md](ROADMAP.md)
  after each milestone.
- Re-run the benchmark suite after any change to a hot path and append results to
  [BENCHMARKS.md](BENCHMARKS.md).
- Re-run the isolated upstream merge simulation and update [UPSTREAM.md](UPSTREAM.md)
  after an upstream sync.
- Run `cargo test --test workspace_architecture --locked` when changing workspace
  dependencies, compatibility facades or extracted crate visibility.
