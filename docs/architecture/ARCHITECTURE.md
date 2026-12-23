# Flowdepth Architecture

Status: Milestone 7 complete (branch `refactor/enterprise-reengineering`, based on
`931e6bd`). This document describes the implemented architecture, the upstream
isolation boundary, and the measured size reductions against the baseline.

Related documents:

- [ADR.md](ADR.md) — accepted architecture decisions (M1–M7).
- [UPSTREAM.md](UPSTREAM.md) — isolated upstream merge simulation and compatibility report.
- [ROADMAP.md](ROADMAP.md) — milestone tracker, decisions and change log.
- [BENCHMARKS.md](BENCHMARKS.md) — reproducible release benchmark baseline and comparisons.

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
| `flowsurface-exchange` | Venue-neutral market data types, five venue adapters (REST + WebSocket), options clients, order-flow events | `adapter/{client,http,ws}.rs`, `adapter/depth_sync.rs`, `adapter/timeframe_parse.rs`, `adapter/hub/{binance,bybit,hyperliquid,okex,mexc}/`, `depth.rs`, `unit/`, `options/`, `orderflow.rs` |
| `flowsurface-data` | Domain state, saved-state persistence and migration, layouts, chart calculations, aggregation, indicator catalog, news, iceberg detector | `lib.rs` (facade), `persistence/{mod,state_io,migration,cleanup}.rs`, `chart/gex/{mod,types,config,calc,metrics,flows,proxy,zones}.rs`, `config/`, `layout/`, `chart/{kline,heatmap,ticks,comparison}.rs`, `aggr/{time,ticks}.rs`, `orderflow/iceberg.rs`, `news.rs` |
| `flowsurface-indicator-engine` | `.ind` scripting language: parser, compiler, runtime, intrinsics, limits, CLI | Unchanged upstream-shared crate (`lib.rs`, `runtime.rs`, `parser/`, `compiler/`, `intrinsic.rs`, `bin/flowsurface-indicator.rs`) |
| `flowsurface` (root) | iced desktop application: message dispatch, dashboard/panes, market-data orchestration, GEX coordination, custom wgpu heatmap, widgets, modals | `main.rs`, `app/{mod,market_events,tick,layout_window,modals}.rs`, `screen/dashboard.rs`, `screen/dashboard/{stream_index,streams}.rs`, `chart/kline.rs`, `chart/kline/overlay/*`, `connector/gex/{coordinator,fetch,persistence}.rs`, `connector/{fetcher,persistent_cache}.rs`, `widget/chart/`, `indicators/` |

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
        OPT["Options clients (Deribit, Derive, QuantWheel, GEX Monitor)"]
    end

    subgraph App["Application (iced runtime)"]
        SUB["Subscription::run_with\n(depth / trades / klines, max 100 tickers per stream)"]
        UPD["Flowsurface::update\n+ src/app handlers"]
        CONN["MarketConnectivity\n+ reconnect backfill"]
        ICE["IcebergDetectorRegistry"]
        INDEX["StreamIndex + StreamCache"]
        DASH["Dashboard ingest / tick"]
        PANE["Pane content\ncharts, ladder, T&S, news, GEX"]
        FETCH["connector::fetcher\nRequestHandler + Task::perform"]
        GEX["GexDataCoordinator"]
    end

    subgraph Store["Local storage (FLOWSURFACE_DATA_PATH)"]
        REDB["redb market cache\nmarket_data/cache/market.redb"]
        STATE["saved-state.json\n+ backups"]
        GEXJSON["gex_option_chain_v1.json"]
        META["metadata-cache.json"]
    end

    WS --> HUB
    HUB --> SYNC
    SYNC -->|\"Event channel (512 bounded, or unbounded feature)\"| SUB
    SUB -->|\"Message::MarketWsEvent\"| UPD
    UPD --> CONN
    UPD --> ICE
    UPD --> INDEX
    UPD --> DASH
    DASH --> PANE
    PANE -->|\"Action::RequestFetch\"| FETCH
    FETCH -->|\"worker thread\"| REDB
    FETCH --> HUB
    HUB --> REST
    REST --> FETCH
    UPD --> GEX
    GEX <--> OPT
    GEX -->|\"debounced worker\"| GEXJSON
    GEX <--> REDB
    UPD <--> STATE
    App --> META
```

Data flow summary:

1. `Flowsurface::subscription` builds iced subscriptions from cached stream specs.
   Depth uses one subscription per ticker; trades and klines are chunked to at
   most 100 tickers per stream.
2. Each subscription opens a venue adapter stream. WebSocket sessions parse
   messages (streaming `DeOrder` visitor for depth), batch trades every 33.3 ms
   (`ADAPTER_TICK_INTERVAL`) and send `Event` values through the event channel.
   The bounded path counts dropped events and warns at most once per 5 s.
3. `Flowsurface::update` is a small dispatcher in `src/main.rs`; handlers in
   `src/app/` process message families. `MarketWsEvent` handling updates
   connectivity, order-flow/iceberg state and dashboard ingest.
4. `StreamIndex` maps each stream to its subscribed panes, so market events reach
   only matching panes. `StreamCache` rebuilds stream specs and GEX consumers only
   after explicit invalidation.
5. Pane ticks and actions produce fetch requests. `connector::fetcher` reads and
   writes the redb cache on worker threads, fetches missing ranges from REST or
   archives, and writes validated buckets back.
6. The 16 ms tick runs connectivity sync, GEX fetch scheduling, startup checks,
   iceberg garbage collection and `Dashboard::tick`; unchanged stream/consumer
   lists come from the dirty-flag cache.
7. Rendering uses iced widgets, canvas programs with caches, and the custom wgpu
   pipeline for `HeatmapShader` (WGSL shaders under
   `src/widget/chart/heatmap/shaders/`).

### 1.3 Concurrency model

- UI state lives in `Flowsurface` and is mutated only in `Flowsurface::update`
  and its `src/app/` handlers.
- WebSocket sessions run as tokio tasks inside iced subscriptions; each session
  owns a frame-reader task and aborts both when the subscription is dropped.
- `exchange` HTTP adapters use a per-venue worker task with a bounded command
  channel (128) and `oneshot` replies. Rate limiting is per venue.
- Historical fetches run through `Task::perform` (tokio). Redb reads, writes and
  cache invalidation run on `std::thread::spawn` workers and return through
  `tokio::sync::oneshot`; the async executor does not run blocking redb I/O.
- GEX snapshot saves are debounced (1,000 ms) behind a dirty revision. At most
  one background save is in flight; it writes a temp file and renames it
  atomically. Snapshots use shared `Arc<RawOptionChainSnapshot>` handles.
- The heatmap pause buffer stores at most 2,048 shared `Arc<Depth>` snapshots and
  replays them in timestamp order when the viewport returns to the live edge.
- Background OS threads handle logger writes, startup cleanup and the blocking
  GEX/cache workers.

### 1.4 Persistence and contracts

`data::data_path` resolves `FLOWSURFACE_DATA_PATH` first, then the platform data
directory under `flowsurface/`.

| Artifact | Format | Contract |
| --- | --- | --- |
| `saved-state.json` | JSON `data::State`, `saved_state_version = 1` | Atomic write (temp file + sync + rename), rolling `saved-state.backup.json`, timestamped backups, retention 5, migration and sanitization on load |
| `*.flowsurface-template.json` | JSON, format `flowsurface-dashboard-template`, version 1 | Limits: 5 MiB, 128 panes, depth 32 |
| `market_data/cache/market.redb` | redb, schema 3, magic `FSCACHE1` | Bucketed klines/trades/OI/bubbles/GEX history/Derive trades with bincode + CRC32 and semantic validation; corrupt database is quarantined and recreated |
| `gex_option_chain_v1.json` | JSON snapshot cache, schema 1 | Debounced background atomic write, corrupt file is ignored and reported |
| `metadata-cache.json` | JSON ticker metadata | 24 h refresh |
| `logs/flowsurface-current.log` | Text log | `FLOWSURFACE_LOG_DIR`, `FLOWSURFACE_LOG_LEVEL` / `RUST_LOG` |
| `indicators/sources/*.ind`, `data/indicators/sources/*.ind` | `.ind` source files | Validated by `flowsurface-indicator test` / `check`; catalog JSON schema 1 |
| Proxy credentials | OS keychain, service `flowsurface.proxy` | Never stored in saved state |

Cross-crate contracts:

- `exchange::Event` is the only market-data event type consumed by the app.
- `exchange::StreamKind` and `StreamConfig` identify subscriptions; stream specs
  keep stable order so subscription identity does not depend on map iteration.
- `data::chart::indicator::catalog` is the single registration point for
  indicator metadata, runtime adapter selection and settings editors.
- `data::chart::gex` and the `data::*` root re-exports keep the original import
  paths after the module split.
- `indicator-engine` is shared with upstream and unchanged on this branch.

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
        APP["Application handlers + routing\nsrc/app/*, src/screen/dashboard/{stream_index,streams}.rs"]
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
4. Keep persisted formats compatible: saved-state v1, redb cache schema 3,
   template format v1, GEX snapshot v1, indicator IDs and catalog schema 1.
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
| Exchange dispatch | Repeated per-venue match arms | Macro-based dispatch in `exchange/src/adapter.rs`; `AdapterHandles` public surface unchanged |
| GEX domain | `data/src/chart/gex.rs` (4,458 lines) | `data/src/chart/gex/{mod,types,config,calc,metrics,flows,proxy,zones,tests}.rs` with full public re-exports |
| Saved-state persistence | Mixed into `data/src/lib.rs` (1,787 lines) | `data/src/persistence/{mod,state_io,migration,cleanup,tests}.rs`; `data/src/lib.rs` is a 29-line facade |
| Kline overlays | Inside `src/chart/kline.rs` (8,104 lines) | `src/chart/kline/overlay/{mod,gex,vwap,session_profile}.rs` (2,553 lines total); `kline.rs` stays at its upstream path (5,679 lines) and uses shared viewport/mapping/render contexts |
| Application shell | One large `Flowsurface::update` in `src/main.rs` (2,905 lines) | `src/app/{mod,market_events,tick,layout_window,modals}.rs` (1,304 lines total); `src/main.rs` is 1,850 lines and `update` is about 106 lines |
| Dashboard routing | Per-event pane scans and per-tick rebuilds | `src/screen/dashboard/stream_index.rs` (296 lines) and `src/screen/dashboard/streams.rs` (339 lines); `dashboard.rs` stays at its upstream path (3,488 lines) |
| GEX connector | One `src/connector/gex.rs` (2,854 lines) | `src/connector/gex.rs` re-export facade (27 lines) plus `coordinator.rs` (1,593), `fetch.rs` (249), `persistence.rs` (157) and test-only `tests.rs` (1,084) |
| Cache I/O | Synchronous redb calls in fetcher futures and UI clear | Worker-thread helpers inside `src/connector/persistent_cache.rs`; no separate `cache_service` crate/module was added, and `src/connector/fetcher.rs` remains a single file |
| GEX snapshot persistence | Synchronous write in `update` | Debounced background writer in `src/connector/gex/persistence.rs`; coordinator owns dirty revision and completion message |
| Charts / heatmap | Deep book clones and unbounded pause buffer | `HeatmapChart` stores bounded `Arc<Depth>` pause entries; other chart consumers borrow `&Depth` |

### 3.1 Size reductions against baseline

| File / area | Baseline lines | Current lines | Note |
| --- | ---: | ---: | --- |
| `src/main.rs` | 2,905 | 1,850 | Handlers extracted to `src/app/` (1,304 lines); `update` about 106 lines |
| `src/chart/kline.rs` | 8,104 | 5,679 | Overlay modules add 2,553 lines in separate files |
| `src/connector/gex.rs` | 2,854 | 27 facade (+ 2,026 production across submodules) | Module split; tests in `tests.rs` (1,084 lines) |
| `src/screen/dashboard.rs` | 3,514 | 3,488 | Routing/cache modules add 635 lines in separate files |
| `data/src/chart/gex.rs` | 4,458 | 9 focused files (3,175 production + 1,541 tests) | Public module root re-exports all items |
| `data/src/lib.rs` | 1,787 | 29 | Persistence module adds 1,069 production + 743 test lines |
| Targeted `#[allow(...)]` | 18 | 0 | `too_many_arguments` 8→0, `dead_code` 8→0, `unused_assignments` 2→0, `large_enum_variant` 0→0 |

### 3.2 Quality attributes and operations

| Attribute | Measure |
| --- | --- |
| Correctness | Unit tests, characterization tests (`exchange/tests`, `data/tests`), workspace doctests |
| Performance | Release microbenchmarks (`exchange/benches`, `data/benches`) recorded in `BENCHMARKS.md`; GEX scenario ~2.2x faster than M3 before-state |
| Compatibility | Saved-state v1 tests, cache schema 3 validation, template limits, GEX snapshot v1, `.ind` CLI validation |
| Maintainability | Focused modules, shared render contexts, zero targeted `#[allow(...)]`, ADRs and upstream seam inventory |
| Operability | Logger levels, debug terminal, connectivity state machine, bounded-channel drop telemetry, cache diagnostics |
| CI | `develop-ci.yml` quality job: fmt, default-features check, all-features check, clippy, all tests, doctests, core and catalog indicator validation |

### 3.3 Known limitations

- `upstream/main` already conflicts with the `931e6bd` baseline (61 conflicted
  paths). The refactoring adds one conflict (`data/src/lib.rs`, 62 total) and
  removes none; no upstream merge is attempted in this branch. See
  [UPSTREAM.md](UPSTREAM.md).
- Automated benchmark thresholds and fuzz/property-test suites are post-M7
  follow-ups; benchmarks currently provide recorded comparisons.
- CI checks are defined in the workflow; cross-platform runner results are
  verified when CI runs on the hosting platform.
- The bounded event channel can still drop events under sustained pressure; drops
  are counted and logged, and the optional `unbounded-channel` path is preserved.

## 4. Change control

- Update this file when a boundary, dependency rule or persisted contract changes.
- Record major decisions in [ADR.md](ADR.md) and update [ROADMAP.md](ROADMAP.md)
  after each milestone.
- Re-run the benchmark suite after any change to a hot path and append results to
  [BENCHMARKS.md](BENCHMARKS.md).
- Re-run the isolated upstream merge simulation and update [UPSTREAM.md](UPSTREAM.md)
  after an upstream sync.
