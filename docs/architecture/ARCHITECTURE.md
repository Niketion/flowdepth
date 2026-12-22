# Flowdepth Architecture

Status: Milestone 1 baseline (branch `refactor/enterprise-reengineering`, based on `931e6bd`).
This document describes the current system (AS-IS), the target structure (TO-BE), and the rules
that keep Flowdepth-specific work separate from upstream `flowsurface`.

Related documents:

- [ROADMAP.md](ROADMAP.md) — milestone tracker and decisions.
- [BENCHMARKS.md](BENCHMARKS.md) — reproducible release benchmark baseline.

## 1. AS-IS architecture

### 1.1 Workspace and dependency direction

The repository is one Cargo workspace with four packages. The root package is a binary
(`flowsurface`); the three library crates have no UI framework dependency except `data`, which
uses `iced_core` for `Size`/`Point` types.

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

| Crate | Responsibility | Key modules |
| --- | --- | --- |
| `flowsurface-exchange` | Venue-neutral market data types, five venue adapters (REST + WebSocket), options data clients, normalized order-flow events | `adapter/{client,http,ws}.rs`, `adapter/hub/{binance,bybit,hyperliquid,okex,mexc}/`, `depth.rs`, `unit/`, `options/`, `orderflow.rs` |
| `flowsurface-data` | Domain state, saved-state persistence and migration, layouts, chart calculations, aggregation, indicator catalog, news model, iceberg detector | `lib.rs`, `config/`, `layout/`, `chart/{kline,gex,heatmap,ticks,comparison}.rs`, `aggr/{time,ticks}.rs`, `orderflow/iceberg.rs`, `news.rs` |
| `flowsurface-indicator-engine` | `.ind` scripting language: parser, compiler, runtime, intrinsics, limits, CLI (`new`, `check`, `test`, `catalog`) | `lib.rs`, `runtime.rs`, `parser/compiler/`, `intrinsic.rs`, `bin/flowsurface-indicator.rs` |
| `flowsurface` (root) | iced desktop application: event loop, dashboard and panes, market-data orchestration, GEX coordination, custom wgpu heatmap, widgets, modals | `main.rs`, `screen/dashboard/`, `chart/`, `widget/chart/`, `connector/`, `indicators/`, `modal/`, `layout.rs`, `debug_terminal.rs`, `market_service.rs` |

### 1.2 Runtime and data flows

```mermaid
flowchart LR
    subgraph Venues["Market data venues"]
        WS["WebSocket feeds"]
        REST["REST / archive / Arrow server"]
    end

    subgraph Exchange["exchange adapters"]
        HUB["AdapterHandles + venue hubs"]
        OPT["Options clients (Deribit, Derive, QuantWheel, GEX Monitor)"]
    end

    subgraph App["Application (iced runtime)"]
        SUB["Subscription::run_with
        (depth / trades / klines, max 100 tickers per stream)"]
        UPD["Flowsurface::update"]
        CONN["MarketConnectivity
        + reconnect backfill"]
        ICE["IcebergDetectorRegistry"]
        DASH["Dashboard ingest / tick"]
        PANE["Pane content
        charts, ladder, T&S, news, GEX"]
        FETCH["connector::fetcher
        RequestHandler + Task::perform"]
        GEX["GexDataCoordinator"]
    end

    subgraph Store["Local storage (FLOWSURFACE_DATA_PATH)"]
        REDB["redb market cache
        market_data/cache/market.redb"]
        STATE["saved-state.json
        + backups"]
        GEXJSON["gex_option_chain_v1.json"]
        META["metadata-cache.json"]
    end

    WS --> HUB
    HUB -->|"Event channel (512 bounded, or unbounded feature)"| SUB
    SUB -->|"Message::MarketWsEvent"| UPD
    UPD --> CONN
    UPD --> ICE
    UPD --> DASH
    DASH --> PANE
    PANE -->|"Action::RequestFetch"| FETCH
    FETCH <--> REDB
    FETCH --> HUB
    HUB --> REST
    REST --> FETCH
    UPD --> GEX
    GEX <--> OPT
    GEX <--> GEXJSON
    GEX <--> REDB
    UPD <--> STATE
    App --> META
```

Data flow summary:

1. `Flowsurface::subscription` builds iced subscriptions from the dashboard stream specs.
   Depth is one subscription per ticker; trades and klines are chunked to at most 100 tickers
   per stream.
2. Each subscription opens a venue adapter stream. WebSocket sessions parse messages and batch
   trades every 33.3 ms (`ADAPTER_TICK_INTERVAL`). Events enter a `futures::mpsc` channel.
3. `Flowsurface::update` handles `Message::MarketWsEvent`:
   - `Connected` / `Disconnected` go to `MarketConnectivity`; restored connectivity starts
     gap backfill.
   - `OrderFlow` / `OrderFlowTrades` go to the iceberg registry, then to heatmap panes.
   - `DepthReceived`, `TradesReceived`, `KlineReceived` go to `Dashboard::ingest_depth`,
     `ingest_trades`, `update_latest_klines`.
4. Dashboard routing visits every pane (`iter_all_panes_mut`) and compares the event stream
   with the pane stream.
5. Pane ticks and user actions produce fetch requests. `connector::fetcher` checks the redb
   cache for coverage, fetches missing ranges from exchange REST/archives or the optional Arrow
   server, and writes validated buckets back.
6. The 16 ms `Message::Tick` runs connectivity sync, GEX consumer sync, GEX fetch scheduling,
   startup checks, iceberg garbage collection, and `Dashboard::tick`.
7. Rendering uses iced widgets, iced canvas programs with caches, and a custom wgpu pipeline for
   `HeatmapShader` (WGSL shaders under `src/widget/chart/heatmap/shaders/`).

### 1.3 Concurrency model

- The UI state lives in `Flowsurface` and is mutated only in `Flowsurface::update`.
- WebSocket sessions run as tokio tasks inside iced subscriptions; each session owns a
  frame-reader task and aborts both when the subscription is dropped.
- `exchange` HTTP adapters use a per-venue worker task with a bounded command channel (128) and
  `oneshot` replies. Rate limiting is per venue.
- Historical fetches run through `Task::perform` (tokio). Redb cache access is synchronous
  inside those futures.
- Blocking work on the UI thread includes GEX snapshot persistence (`save_persistent`) and
  market cache invalidation (`clear_all`).
- Background OS threads: startup file cleanup and the logger writer thread. Log writes also go
  through the debug-terminal ring buffer.

### 1.4 Persistence and contracts

`data::data_path` resolves `FLOWSURFACE_DATA_PATH` first, then the platform data directory
under `flowsurface/`.

| Artifact | Format | Contract |
| --- | --- | --- |
| `saved-state.json` | JSON `data::State`, `saved_state_version = 1` | Atomic write (temp file + sync + rename), rolling `saved-state.backup.json`, timestamped backups, retention 5, migration and sanitization on load |
| `*.flowsurface-template.json` | JSON, format `flowsurface-dashboard-template`, version 1 | Limits: 5 MiB, 128 panes, depth 32 |
| `market_data/cache/market.redb` | redb, schema 3, magic `FSCACHE1` | Bucketed klines/trades/OI/bubbles/GEX history/Derive trades with bincode + CRC32 and semantic validation; corrupt database is quarantined and recreated |
| `gex_option_chain_v1.json` | JSON snapshot cache | Atomic write, corrupt file is ignored and reported |
| `metadata-cache.json` | JSON ticker metadata | 24 h refresh |
| `logs/flowsurface-current.log` | Text log | `FLOWSURFACE_LOG_DIR`, `FLOWSURFACE_LOG_LEVEL` / `RUST_LOG` |
| `indicators/sources/*.ind`, `data/indicators/sources/*.ind` | `.ind` source files | Validated by `flowsurface-indicator test` / `check`; catalog JSON schema 1 |
| Proxy credentials | OS keychain, service `flowsurface.proxy` | Never stored in saved state |

Cross-crate contracts:

- `exchange::Event` is the only market-data event type consumed by the app.
- `exchange::StreamKind` and `StreamConfig` identify subscriptions. Stream specs keep a stable
  order so subscription identity does not depend on map iteration.
- `data::chart::indicator::catalog` is the single registration point for indicator metadata,
  runtime adapter selection, and settings editors.
- The indicator engine is shared with upstream; only the CLI catalog command and docs differ.

### 1.5 Known architectural tensions

1. **Large mixed-concern modules**: `src/chart/kline.rs` (GEX, VWAP and profile overlays inside
   the kline chart), `src/main.rs` (a ~1,300-line `update`), `src/screen/dashboard*.rs`
   (routing, subscriptions, backfill, tick), `data/src/chart/gex.rs`, `src/connector/fetcher.rs`.
2. **Repeated venue plumbing**: `AdapterHandles` repeats per-venue match arms; venue hubs repeat
   depth-sync and timeframe parsing logic.
3. **Per-event and per-tick scans**: dashboard routing is O(panes) per event; the 16 ms tick
   rebuilds stream/consumer lists and scans pane state even without changes.
4. **Synchronous persistence in UI paths**: GEX snapshot writes and cache invalidation run in
   `update`; redb operations block async worker threads.
5. **Bounded channel can drop events**: when the 512-slot WebSocket channel is full, events are
   dropped silently. The `unbounded-channel` feature is not enabled by release scripts.
6. **Upstream divergence**: 82 files were changed on both sides since the last merge base and
   still differ. Most are in `src/chart/*`, `src/widget/chart/*`, `src/chart/indicator/*`,
   `exchange/src/adapter/*`, `data/src/config/*` and `src/modal/*`.

## 2. Upstream isolation boundary

Flowdepth shares a large code base with `flowsurface-rs/flowsurface`. The refactoring keeps
the upstream surface small and explicit.

```mermaid
flowchart TB
    subgraph Upstream["Upstream-shared core (keep close to upstream/main)"]
        EX["exchange: domain types + adapters"]
        DATA["data: chart models, config, layout, indicator catalog seam"]
        ENG["indicator-engine (content identical except CLI/docs)"]
        CHARTS["chart + widget canvas charts"]
        MODALS["modal + settings UI"]
    end

    subgraph Seams["Integration seams (small, typed, tested)"]
        EVT["exchange::Event variants
        (OrderFlow, OrderFlowTrades)"]
        PANE["data::layout::pane::Pane + pane::Content"]
        CAT["data::chart::indicator::catalog"]
        STATE["data::State (saved-state v1)"]
    end

    subgraph Flowdepth["Flowdepth-specific modules"]
        GEX["GEX stack
        exchange/src/options/*, data/src/chart/gex.rs,
        src/chart/gex.rs, src/connector/gex.rs"]
        ICE["Iceberg stack
        exchange/src/orderflow.rs, data/src/orderflow/iceberg.rs,
        src/connector/iceberg.rs"]
        NEWS["News Tracker
        data/src/news*.rs, src/chart/news*.rs"]
        CACHE["Resilience layer
        src/connector/persistent_cache.rs, src/market_service.rs"]
        TOOLS["Developer/QA tools
        src/debug_terminal.rs, src/config_verification.rs,
        src/indicators/*, src/windowing.rs, src/power_guard.rs"]
    end

    Flowdepth --> Seams
    Seams --> Upstream
    Upstream --- Flowdepth
```

Rules for future changes:

1. Put Flowdepth-only features in dedicated modules. Add only small typed seams to shared files.
2. Prefer new `Event` variants or `Pane` variants over edits inside upstream parser or chart
   code where practical.
3. Keep persisted formats compatible: saved-state v1, redb cache schema 3, template format v1,
   indicator IDs and catalog schema 1.
4. Add characterization tests before touching shared code. Release benchmarks in
   `docs/architecture/BENCHMARKS.md` are the regression reference.
5. When upstream changes a shared file, re-apply Flowdepth seams instead of copying whole files.

## 3. TO-BE architecture

The target keeps the four crates and the public contracts, but separates domain logic,
persistence, rendering, and application orchestration.

```mermaid
flowchart TD
    subgraph Binary["flowsurface binary (thin composition root)"]
        BOOT["bootstrap: logger, data path, clients, windows"]
        LOOP["app loop: update handlers by message family"]
        SUBS["subscriptions: event-driven stream set"]
        ACTIONS["commands: fetch, GEX, cache, persistence"]
    end

    subgraph Rendering["Rendering layer"]
        CHARTS["charts:
        kline + overlay trait (GEX / VWAP / profile),
        heatmap (canvas + wgpu), gex, news, ticks, comparison"]
        WIDGETS["widgets, modals, indicator browser"]
    end

    subgraph Domain["Domain crates"]
        EXCH["exchange:
        market data types, venue capability traits, venue hubs"]
        DAT["data:
        state model, persistence codec, aggregation,
        GEX calculation, indicator catalog, news, iceberg"]
        ENG["indicator-engine (shared)"]
    end

    subgraph Infra["Infrastructure"]
        CACHE["cache service: redb worker / spawn_blocking, batched writes"]
        PERSIST["persistence service: debounced GEX snapshot, atomic files"]
        ROUTE["stream -> pane routing index"]
    end

    Binary --> Rendering
    Rendering --> Domain
    Binary --> Domain
    Binary --> Infra
    Infra --> Domain
    DAT --> EXCH
    DAT --> ENG
```

### 3.1 Target dependency rules

- `exchange` owns market data types and venue transports. Venue differences are expressed
  through capability traits or a typed handle table, not repeated match blocks in callers.
- `data` owns pure state, calculations, and persistence codecs. It must not depend on runtime
  or UI types beyond simple geometry values; `iced_core` usage should be removed or isolated
  behind a small geometry type.
- `indicator-engine` stays upstream-shared.
- The binary owns orchestration only: message dispatch, subscription composition, task
  scheduling, and view wiring. It does not hold market-data algorithms.
- Flowdepth extensions use dedicated modules behind the seams described in section 2.

### 3.2 Planned directory reorganization

| Current location | Target location | Milestone |
| --- | --- | --- |
| `exchange/src/adapter/client.rs` repeated venue matches; `adapter/hub/*/stream.rs` duplicated depth/trade helpers | `exchange/src/adapter/venue/` capability traits + shared stream helpers | M2 |
| `src/chart/kline.rs` (GEX, VWAP, profile, drawing, footprint rendering) | `src/chart/kline/{chart,drawing,vwap,profile}.rs` + `src/chart/overlay/gex.rs` behind an overlay trait | M2–M3 |
| `src/chart/indicator/*`, `src/indicators/*` | `src/chart/indicator/` with a panel adapter trait and separate editor modules | M3 |
| `src/main.rs` `update` message families | `src/app/{market,gex,layout,modal,startup,cache}.rs` handlers | M4 |
| `src/screen/dashboard.rs` | `src/screen/dashboard/{ingest,streams,backfill,tick,gex}.rs` + stream routing index | M4 |
| GEX persistence in `src/connector/gex.rs`; redb calls inside async fetchers | `src/connector/{cache_service,gex_store}.rs` with worker/`spawn_blocking` and debounced writes | M5 |
| `src/connector/fetcher.rs` state machine, log helpers, fetch tasks | `src/connector/fetcher/{state,tasks,trades,format}.rs` | M4–M5 |
| `data/src/lib.rs` persistence + sanitization + cleanup | `data/src/persistence/{state,migrate,sanitize,fs}.rs` | M2 |
| `data/src/chart/gex.rs` | `data/src/chart/gex/{types,config,calculate,zones,metrics}.rs` | M2 |
| `docs/` | `docs/architecture/` (this directory) + feature docs unchanged | M1 |
| `exchange/Cargo.toml`, `data/Cargo.toml` bench entries | keep; bench sources under `benches/` | M1 |

### 3.3 Target runtime behavior

- **Event routing by index**: stream-to-pane subscribers are maintained on stream changes, so
  ingestion touches only matching panes.
- **Event-driven ticks**: pane ticks, stream spec rebuilds, and GEX consumer sync run on state
  changes or their own timers, not on every 16 ms frame tick.
- **Backpressure policy**: the channel policy is explicit at the app boundary. Active streams
  must not drop depth or trade events silently.
- **Non-blocking persistence**: cache reads/writes and GEX snapshot writes run off the UI
  thread; writes are batched and debounced.
- **Data-oriented market data**: depth books use contiguous sorted level storage with reusable
  buffers; hot per-event paths avoid cloning books and intermediate JSON values where the wire
  format allows.

### 3.4 Quality attributes

| Attribute | Measure |
| --- | --- |
| Correctness | In-file unit tests, integration characterization tests (`exchange/tests`, `data/tests`), doctests |
| Performance | Release microbenchmarks (`exchange/benches`, `data/benches`) recorded in `BENCHMARKS.md` |
| Compatibility | Saved-state migration tests, cache schema validation, template limits, `.ind` CLI validation |
| Maintainability | Module size limits, single-concern modules, upstream seam list kept current |
| Operability | Logger levels, debug terminal, connectivity state machine, cache diagnostics |

## 4. Change control

- Update this file when a boundary, dependency rule, or persisted contract changes.
- Update `ROADMAP.md` after each milestone.
- Re-run the benchmark suite after any change to a hot path and append results to
  `BENCHMARKS.md`.
