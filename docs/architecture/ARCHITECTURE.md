# Flowdepth Architecture

Status: Phase II M9–M12 implemented on Windows x64 (branch
`refactor/enterprise-reengineering`, commit `8932952`); M12 is Done & Verified
(automated cross-platform qualification; manual GUI smoke test pending human
execution). `Refactor CI` run `52342082838` passed Linux `ubuntu-latest`, macOS
`macos-15-intel`, and Windows `windows-latest` at `8f8a9d2`; final M12
`Refactor CI` run `52361919885` passed Linux `ubuntu-latest` (job `161955794319`,
5m15s), macOS `macos-15-intel` (job `161955794350`, 15m01s), and Windows
`windows-latest` (job `161955793693`, 9m58s) at `8932952`. M11.1 was qualified
at `36b4a35`; realigned with `origin/develop` at `af06eb9` by merge commit
`338343f`; upstream reference `upstream/main` at `1db6b67`, tag `v0.9.1`. Cross-platform CI is configured in
`.github/workflows/refactor-ci.yml`; `.github/workflows/develop-ci.yml` runs
default-features Clippy, tests, and doctests alongside all-features steps.
This document describes the implemented architecture, the upstream isolation
boundary, and the measured size reductions against the baseline (`931e6bd`).

Related documents:

- [ADR.md](ADR.md) — accepted architecture decisions (M1–M12).
- [UPSTREAM.md](UPSTREAM.md) — isolated upstream merge simulation and compatibility report.
- [ROADMAP.md](ROADMAP.md) — milestone tracker, decisions and change log.
- [BENCHMARKS.md](BENCHMARKS.md) — reproducible release benchmark baseline, comparisons and replay benchmarks.
- [RELEASE_CHECKLIST.md](RELEASE_CHECKLIST.md) — release checklist.

## 1. Implemented architecture

### 1.1 Workspace and dependency direction

The repository is one Cargo workspace with four packages. The root package is the
`flowsurface` binary; `exchange`, `data` and `indicator-engine` are libraries.

```mermaid
flowchart TD
    App["flowsurface (binary, src/)"] --> Data["flowsurface-data (data/)"]
    App --> Exchange["flowsurface-exchange (exchange/)"]
    App --> Engine["flowsurface-indicator-engine (indicator-engine/)"]
    Data --> Exchange
    Data --> Engine
    Exchange -. "no internal dependencies" .-> Exchange
    Engine -. "no internal dependencies" .-> Engine
```

| Crate | Responsibility | Implemented key modules |
| --- | --- | --- |
| `flowsurface-exchange` | Venue-neutral market data types, five venue adapters (REST + WebSocket), options clients, order-flow events | `adapter/ws.rs` (94-line facade over `adapter/ws/{event_queue,raw_queue,heartbeat,transport,session,tests}`; bounded raw-frame transport and event-aware backpressure), `adapter/{client,http}.rs`, `adapter/depth_sync.rs`, `adapter/timeframe_parse.rs`, `adapter/hub/{binance,bybit,hyperliquid,okex,mexc}/`, `depth.rs`, `unit/`, `options/`, `orderflow.rs`, `adapter.rs` (shared `oi_request_limit`), `benches/` |
| `flowsurface-data` | Domain state, saved-state persistence and migration, layouts, chart calculations, aggregation, indicator catalog, news, iceberg detector, live market-state store | `lib.rs` (30-line facade), `persistence/{mod,state_io,migration,cleanup}.rs`, `store.rs` (`TickerStore`, keyed by `Ticker`), `store/{depth,klines,trades,tick_cursor}.rs`, `chart/gex/{mod,types,config,calc,metrics,flows,proxy,zones}.rs`, `chart/heatmap.rs` (`HistoricalDepth` discontinuities), `config/`, `layout/`, `chart/{kline,ticks,comparison}.rs`, `aggr/{time,ticks}.rs`, `orderflow/iceberg.rs`, `news.rs`, `benches/e2e_replay.rs` |
| `flowsurface-indicator-engine` | `.ind` scripting language: parser, compiler, runtime, intrinsics, limits, CLI | Unchanged upstream-shared crate (`lib.rs`, `runtime.rs`, `parser/`, `compiler/`, `intrinsic.rs`, `bin/flowsurface-indicator.rs`) |
| `flowsurface` (root) | iced desktop application: message dispatch, dashboard/panes, market-data orchestration (`MarketData`), GEX coordination, custom wgpu heatmap, widgets, modals, native popout docking | `main.rs`, `app/{mod,market_events,tick,layout_window,modals}.rs` + `app/state.rs` (8 concrete state groups), `screen/dashboard.rs` + `screen/dashboard/{stream_index,streams,backfill,gex,ingestion,docking,layout}.rs`, `screen/dashboard/pane.rs` + `pane/{content,gex,view,setup,update,tests}`, `connector/market.rs`, `connector/iceberg.rs` (`IcebergDetectorRegistry`), `connector/{fetcher,persistent_cache}.rs`, `connector/fetcher/{format,policy,types,handler,request,oi,kline,trades}.rs`, `connector/persistent_cache/{error,codec,coverage,worker,database,gex,tests}.rs`, `window/docking.rs`, `window/docking/{peer,overlay}.rs`, `chart/kline.rs` + `chart/kline/{state,fetch,render}.rs` alongside `overlay/`, `drawing`, `tpo`, `chart/heatmap.rs` + `chart/heatmap/{state,render}.rs`, `connector/gex/{coordinator,fetch,persistence}.rs` + `connector/gex/coordinator/{failure,proxy,derive,chain,quantwheel,cache_load}.rs`, `modal/settings.rs`, `widget/chart/`, `indicators/` |

#### Key market-data components

| Component | Location | Responsibility |
| --- | --- | --- |
| `TickerStore` | `data/src/store.rs`, `data/src/store/{depth,klines,trades,tick_cursor}.rs` | Live in-memory market-state store keyed by `Ticker`: klines, trades, depth subscriptions with `Live`/`Heatmap` retention, trade coverage and cursors, pinned tickers and memory budgets. Historical and live data persist through the redb cache. |
| `MarketData` | `src/connector/market.rs` | Application wrapper around `TickerStore`: tracks per-stream connectivity and disconnect gaps (`stream_connected`/`stream_disconnected`), applies `MarketPolicy` (depth retention merged with `max`), merges live and historical trades through `LiveTradeCursor`, and inserts live klines and depth. |
| `StreamIndex` | `src/screen/dashboard/stream_index.rs` | Maps every canonical `StreamRouteKey` to subscribed `PaneKey`s and reconciles main-window and popout panes (`PaneKey::main` / `PaneKey::popout`). Live ingest pull-syncs only panes returned by `subscribers(...)`. |
| `StreamCache` | `src/screen/dashboard/streams.rs` | Dirty-flag cache for metadata-aware `UniqueStreams`, GEX consumers and `MarketPolicy`; invalidated on pane stream/content changes. |
| Backfill tracking | `src/screen/dashboard/backfill.rs` | Canonical backfill watermarks and pending backfill tracking keyed by `StreamRouteKey`. |
| `IcebergDetectorRegistry` | `src/connector/iceberg.rs` | Canonical ticker matching and retargeting for iceberg detection. |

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
| `saved-state.json` | JSON `data::State`, `saved_state_version = 1` | Atomic write (temp file + sync + rename), rolling `saved-state.backup.json`, timestamped backups, retention 5, migration and sanitization on load |
| `*.flowsurface-template.json` | JSON, format `flowsurface-dashboard-template`, version 1 | Limits: 5 MiB, 128 panes, depth 32 |
| `market_data/cache/market.redb` | redb, schema 3, magic `FSCACHE1` | `TickerStore`-backed cache for bucketed klines/trades/OI/bubbles/GEX history/Derive trades with bincode + CRC32 and semantic validation; corrupt database is quarantined and recreated |
| `gex_option_chain_v1.json` | JSON snapshot cache, schema 1 | Debounced background atomic replacement with `(owner_id, epoch)` ownership, epoch-tagged fetches and non-blocking UI invalidation; interrupted replacement preserves the prior valid file; corrupt file is ignored and reported |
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
- `indicator-engine` is shared with upstream, unchanged on this branch and
  identical to `origin/develop` (`af06eb9`).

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
        GEX["GEX stack\nexchange/src/options/*, data/src/chart/gex/*,\nsrc/connector/gex/*"]
        OVERLAY["Kline overlays\nsrc/chart/kline/overlay/*"]
        APP["Application handlers + routing\nsrc/app/*, src/screen/dashboard/{stream_index,streams,backfill}.rs"]
        ICE["Iceberg stack\nexchange/src/orderflow.rs, data/src/orderflow/iceberg.rs,\nsrc/connector/iceberg.rs"]
        NEWS["News Tracker\ndata/src/news*.rs, src/chart/news*.rs"]
        CACHE["Resilience layer\nsrc/connector/persistent_cache.rs, src/market_service.rs"]
        TOOLS["Developer/QA tools\nsrc/debug_terminal.rs, src/config_verification.rs,\nsrc/indicators/*, src/windowing.rs, src/power_guard.rs"]
    end

    Flowdepth --> Seams
    Seams --> Upstream
    Upstream --- Flowdepth
```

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

### 3.1 Before-and-after LOC (`8932952`)

"Before M12" is the M11.1 (`3d63d7c`) state unless marked as baseline (`931e6bd`).

| File / area | Before M12 lines | M12 lines (`8932952`) | Note |
| --- | ---: | ---: | --- |
| `exchange/src/adapter/ws.rs` | 5,176 | 94 facade | + `ws/{event_queue,raw_queue,heartbeat,transport,session,tests}` |
| `src/connector/persistent_cache.rs` | 4,312 | 348 facade | + `persistent_cache/{error,codec,coverage,worker,database,gex,tests}` |
| `src/screen/dashboard.rs` | 4,954 | 2,535 | 1,658 prod + 877 test; + `dashboard/{gex,ingestion,docking,layout}` |
| `src/screen/dashboard/pane.rs` | 4,507 | 298 | + `pane/{content,gex,view,setup,update,tests}` |
| `src/connector/gex/coordinator.rs` | 2,314 | 716 | + `coordinator/{failure,proxy,derive,chain,quantwheel,cache_load}` |
| `src/connector/fetcher.rs` | 2,729 | 74 facade | + `fetcher/{types,handler,request,oi,kline,trades}` alongside `format`, `policy` |
| `src/chart/kline.rs` | 5,143 | 1,603 | 1,154 prod + 449 test; + `kline/{state,fetch,render}` alongside `overlay/`, `drawing`, `tpo` |
| `src/chart/heatmap.rs` | 2,493 | 1,292 | 377 prod + 915 test; + `heatmap/{state,render}` |
| `src/main.rs` | 1,657 | 1,618 | `Flowsurface` holds 8 concrete state groups in `src/app/state.rs`; zero `&mut Flowsurface` in `src/app/*` |
| `src/connector/gex.rs` | 2,854 (baseline) | 27 facade | Coordinator, fetch, persistence and tests in `src/connector/gex/` |
| `data/src/lib.rs` | 1,787 (baseline) | 30 facade | Persistence code in `data/src/persistence/` |

### 3.2 Quality attributes and operations

| Attribute | Measure |
| --- | --- |
| Correctness | Unit tests, characterization tests (`exchange/tests`, `data/tests`), deterministic concurrency/backpressure tests, workspace doctests |
| Performance | Release microbenchmarks (`exchange/benches`, `data/benches`) and zero-dependency end-to-end replay benchmarks (`data/benches/e2e_replay.rs`) recorded in `BENCHMARKS.md`; GEX scenario ~2.2x faster than M3 before-state |
| Compatibility | Saved-state v1 tests, `market.redb` schema 3 / `FSCACHE1` validation, template v1 limits, GEX snapshot schema 1, indicator catalog v1 and `.ind` CLI validation; `Cargo.lock` and `indicator-engine/` identical to `origin/develop` (`af06eb9`); upstream compatibility in [UPSTREAM.md](UPSTREAM.md) |
| Maintainability | Cohesive M12 modules (facades plus adjacent submodules for ws, persistent_cache, dashboard, pane, GEX coordinator, fetcher, kline and heatmap), explicit state ownership, shared render contexts and `oi_request_limit`, `KlineIndicator::ALL` catalog contract, ADRs 01–16 and upstream seam inventory |
| Operability | Logger levels, debug terminal, connectivity state machine, bounded cache worker, event-aware WebSocket backpressure, canonical backfill watermarks |
| CI | [develop-ci.yml](../../.github/workflows/develop-ci.yml) quality job: fmt, default-features check, all-features check, default-features and all-features clippy/tests/doctests, core and catalog indicator validation; [.github/workflows/refactor-ci.yml](../../.github/workflows/refactor-ci.yml) quality-only cross-platform workflow (Ubuntu, Windows, macOS) configured for `refactor/**`; `Refactor CI` run `52342082838` passed all three at `8f8a9d2`; final M12 run `52361919885` passed Linux, macOS, and Windows on `8932952`; release procedure in [RELEASE_CHECKLIST.md](RELEASE_CHECKLIST.md) |

### 3.3 Known limitations

- Phase II M9–M12 is implemented on Windows x64. M12 is Done & Verified
  (automated cross-platform qualification; manual GUI smoke test pending human
  execution). M11.1 automated qualification was verified (`Refactor CI` runs
  `52102695781` and `52123977769` passed on Linux `ubuntu-latest`, macOS
  `macos-15-intel`, and Windows `windows-latest`). M12 `Refactor CI` run
  `52342082838` passed all three platforms at `8f8a9d2`, including non-Windows
  compilation of the Windows-only native popout docking guards; final M12 run
  `52361919885` passed Linux `ubuntu-latest`, macOS `macos-15-intel` (job
  `161955794350`, 15m01s), and Windows `windows-latest` on `8932952`.
- Manual GUI smoke tests still require human execution (GUI not launched per
  `AGENTS.md`). Automated validation does not replace manual GUI testing or
  live API checks; manual checks include native popout docking on Windows,
  live feed reconnect/backfill visuals, heatmap/shader-heatmap visual gap
  rendering, and clean exit/restart with persisted cache.
- The branch has the same `Cargo.lock`, `indicator-engine/`,
  `data/indicators/sources` and `indicators/sources` as `origin/develop`
  (`af06eb9`). Against `upstream/main` (`1db6b67`, tag `v0.9.1`), the read-only
  merge-tree comparison at `8932952` reports 116 conflicting paths / 118 conflict
  notices, 3 more conflicting paths than `origin/develop` (113 / 115); M12
  introduces zero new conflicts. All 3 added conflicts are `CONFLICT (content)`
  in `exchange/Cargo.toml`, Bybit stream and MEXC stream; M12 moves the
  pre-existing `src/screen/dashboard/pane/content.rs` conflict from
  `modify/delete` to `CONFLICT (content)` without changing the totals;
  `Event::DepthReceived` is kept unchanged in upstream adapters (`bybit`,
  `hyperliquid`, `okex`) to minimize merge surface; see
  [UPSTREAM.md](UPSTREAM.md).
- Backpressure is event-aware: raw frames are bounded at 512 slots / 8 MiB,
  per-event queues keep the strict `queue.len() <= slot_capacity` invariant,
  critical control delivery uses `send_critical_async` without starving
  heartbeats, Binance multi-market raw orderflow is isolated per ticker, and
  `unbounded-channel` is a documented opt-in.
- Automated benchmark thresholds and fuzz/property-test suites are follow-ups;
  benchmarks currently provide recorded comparisons.

## M13 Candidate Cargo Crates Evaluation (Design Input Only — No Crates Created in M12)

M12 created zero new Cargo crates. The verified dependency boundaries below are
design input for M13:

- **#1 Strong Candidate — `flowsurface-cache`** (`src/connector/persistent_cache*`,
  7 prod files, 2,745 prod + 1,972 test LOC): zero `crate::` binary deps, zero
  `iced`/`wgpu` deps, only `exchange` + `data` + `redb` + `bincode` + `tokio`;
  zero upstream conflicts; enables headless CLI/soak/cache-repair tools and
  faster incremental builds without compiling `iced`/`wgpu`.
- **#2 Strong Candidate — `flowsurface-gex`** (`src/connector/gex*`, 10 prod
  files + 2,864 test LOC): zero `iced`/`wgpu` deps; the only binary dep is
  `persistent_cache` (so once `flowsurface-cache` exists, zero binary coupling);
  zero upstream conflicts; enables headless GEX coordinator testing and
  collectors.
- **#3 Conditional — `flowsurface-connector` (or folding `market`/`iceberg` into
  `data`)**: `connector/{market,iceberg}.rs` + `market_service.rs` have zero
  `crate::` and zero `iced` deps; `fetcher/{format,policy,types,handler}.rs` have
  zero `iced` deps, while `fetcher/{request,oi,kline,trades}.rs` couple only to
  `iced::Task`/`sipper` (moving behind a tokio channel with a thin
  `src/connector/fetcher.rs` facade preserves upstream path compatibility).
- **Explicitly Keep In Place (Do NOT Extract in M13)**: `ws/*` (already in
  library crate `flowsurface-exchange`; splitting requires extracting
  `exchange-types` first and adds upstream churn), `dashboard/{stream_index,backfill}.rs`
  & `pane/*` (coupled to `iced::widget::pane_grid` & upstream dashboard),
  `kline/{state,fetch,render}` & `heatmap/{state,render}` (coupled to chart
  widgets/upstream paths), `app/*` (binary shell by definition).

## 4. Change control

- Update this file when a boundary, dependency rule or persisted contract changes.
- Record major decisions in [ADR.md](ADR.md) and update [ROADMAP.md](ROADMAP.md)
  after each milestone.
- Re-run the benchmark suite after any change to a hot path and append results to
  [BENCHMARKS.md](BENCHMARKS.md).
- Re-run the isolated upstream merge simulation and update [UPSTREAM.md](UPSTREAM.md)
  after an upstream sync.
