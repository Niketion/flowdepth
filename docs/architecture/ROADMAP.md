# Flowdepth Re-engineering Roadmap

Living tracker for the enterprise refactoring of Flowdepth. Started from `931e6bd` on branch
`refactor/enterprise-reengineering`. Currently realigned with `origin/develop` at `af06eb9`
(M8, merge commit `338343f`).

Status values: `Planned`, `In progress`, `Done`, `Blocked`.
Related documents: [ARCHITECTURE.md](ARCHITECTURE.md), [ADR.md](ADR.md), [UPSTREAM.md](UPSTREAM.md), [BENCHMARKS.md](BENCHMARKS.md).

## Milestones

| ID | Milestone | Main deliverables | Exit criteria | Status |
| --- | --- | --- | --- | --- |
| M1 | Branch setup, architecture documentation, characterization tests and release performance baseline | Docs, integration tests, doctests, zero-dependency release benchmarks | Full quality gate passes, benchmarks recorded, branch history clean | Done |
| M2 | Exchange layer generalization and hot-path optimization | Shared `DepthSyncMachine` with venue policies, deduplicated interval parsing and `AdapterHandles` dispatch, bounded-channel drop telemetry, measured `depth`/`DeOrder` hot-path optimization | Unit tests + characterization tests pass in both feature configs; clippy/fmt clean; before/after benchmarks recorded | Done |
| M3 | Data crate decomposition and GEX hot-path optimization | Split `data/src/chart/gex.rs` into `chart/gex/` modules; extract saved-state persistence, migration/sanitization and cleanup into `persistence/`; optimize the GEX scenario hot path with measured results | Public `data` exports/import paths preserved; saved-state v1/backup semantics unchanged; fmt/clippy/tests/doctests clean; before/after benchmarks recorded and docs updated | Done |
| M4 | Kline chart and overlay modularization | Extract FlowDepth GEX, VWAP and Session Profile overlays from `src/chart/kline.rs` (8,104 LOC) into `src/chart/kline/overlay/{mod,gex,vwap,session_profile}.rs` (2,553 LOC); keep `src/chart/kline.rs` at its upstream path; replace raw parameter bags with shared render contexts | Public kline APIs unchanged; existing kline tests pass; fmt/clippy clean; overlay `too_many_arguments` allows removed | Done |
| M5 | Dashboard routing, application shell decomposition and hot-path cleanup | Extract dashboard stream routing/cache modules and `src/app/` handlers from `Flowsurface::update`; box large pane content variants; remove stale `large_enum_variant` allows; skip iceberg orderflow clones when inactive | Public dashboard/pane APIs unchanged; fmt/clippy/tests pass; `src/main.rs` 2,905 → 1,839 LOC; `Flowsurface::update` 1,163 → 101 LOC; no `large_enum_variant` allows remain | Done |
| M6 | Non-blocking persistence, cache I/O and heatmap buffer optimization | Split `src/connector/gex.rs` into `gex/{coordinator,fetch,persistence,tests}.rs`; debounced background atomic GEX snapshot writes; worker-thread redb cache reads/writes and async cache clear; bounded `Arc<Depth>` heatmap pause buffer | GEX v1 JSON schema and atomic writes preserved; UI/async workers never run redb I/O; fmt/clippy/tests pass; pause buffer stays bounded and replays | Done |
| M7 | Hardening, observability, release qualification and upstream merge readiness | ADRs, upstream merge simulation and compatibility report, CI default-features check and workspace doctests, final architecture/roadmap consolidation, full workspace quality gate | All 8 quality-gate commands pass; merge-tree conflicts measured before/after and documented; contracts and lockfile/indicator-engine invariance confirmed | Done |
| M8 | Upstream realignment and post-merge reconciliation (Phase II) | Merge `origin/develop` (`af06eb9`): resolve library and `src/` conflicts; keep kline overlay modules, `src/app/` handlers, offloaded redb cache and `StreamIndex`/`StreamCache`; integrate `TickerStore`/`MarketData`, partial-coverage fetches, unified kline sync, native popout docking and `modal::settings` | fmt/check/clippy/tests pass; clean merge commit `338343f`; architecture and roadmap updated | Done |
| M9 | Post-merge stabilization and upstream parity validation (Phase II) | Run full workspace `--all-features` clippy/tests; validate native popout docking and metadata-refresh cache invalidation; refresh upstream merge-tree report and ADRs for `TickerStore`/`MarketData`; fix any M8 regressions | All workspace quality gates pass; stream routing, policy cache and docking show no regressions; upstream boundary docs current | Planned |
| M10 | Live-store performance and retention calibration (Phase II) | Benchmark `TickerStore`/`MarketData` ingest, policy sync cadence, `StreamIndex` subscriber routing and retention/backfill paths; tune budgets and record comparisons | Release benchmarks recorded with no regression; retention budgets validated | Planned |
| M11 | Release qualification and upstream sync cadence (Phase II) | CI matrix on hosting platforms, release checklist, runbook notes, final architecture/ADR consolidation | CI green on all release targets; release candidate signed off; docs complete | Planned |

## Milestone 1 — detailed checklist

- [x] Create branch `refactor/enterprise-reengineering` from `931e6bd`.
- [x] Add `docs/architecture/ARCHITECTURE.md` (AS-IS, TO-BE, boundaries, data flows, directory plan).
- [x] Add `docs/architecture/ROADMAP.md` (this tracker).
- [x] Add `exchange/tests/depth_and_market_data.rs` (depth snapshot/diff invariants, rounding,
      normalization, ordering/duplicates, market data contracts, seeded stress sequences).
- [x] Add `data/tests/persistence_and_domain.rs` (saved-state v1 lifecycle, GEX invariants,
      time/tick aggregation and footprint invariants).
- [x] Add doctests for public `exchange` and `data` contracts.
- [x] Add `exchange/benches/market_data.rs` and `data/benches/domain_hotpaths.rs` with
      `harness = false`, deterministic workloads, warmup, median/p95/p99 and throughput.
- [x] Run release benchmarks and record baseline in `docs/architecture/BENCHMARKS.md`.
- [x] Run the full quality gate and record results in the milestone report.

## Milestone 2 — detailed checklist

- [x] Extract `DepthSyncMachine` + `DepthSyncPolicy` to `exchange/src/adapter/depth_sync.rs`;
      migrate Binance and MEXC; add unit tests for buffering, gap detection, duplicate/stale
      discard and resync (`ce384f3`).
- [x] Deduplicate `string_to_timeframe` into `exchange/src/adapter/timeframe_parse.rs`
      with Bybit/MEXC alias tables and unit tests (`ce384f3`).
- [x] Simplify five-venue dispatch in `AdapterHandles` with internal macros, keeping all
      public signatures and error behavior unchanged (`6daf4ca`).
- [x] Count bounded-channel event drops and log at most once per 5 s in
      `exchange/src/adapter/ws.rs`; keep the `unbounded-channel` path unchanged, with
      tests for both configs (`1fb7636`).
- [x] Add `depth_payload_parse` workload (`23801a2`) and optimize `DeOrder` parsing,
      tick-step hoisting, `qty_norm` branch specialisation, shared snapshot builder and
      exact price/qty scale factors (`4d2d684`).
- [x] Record M2 before/after measurements in [BENCHMARKS.md](BENCHMARKS.md).
- [x] Run the quality gate in both default and `--all-features` configurations and check
      the downstream `flowsurface-data` crate.

## Milestone 3 — detailed checklist

- [x] Split `data/src/chart/gex.rs` (4,481 LOC) into cohesive submodules under
      `data/src/chart/gex/` (`mod.rs`, `types.rs`, `config.rs`, `calc.rs`, `metrics.rs`,
      `flows.rs`, `proxy.rs`, `zones.rs`, `tests.rs`) and re-export 100% of existing public
      items from `data::chart::gex` (`09627a9`, `7116c20`).
- [x] Extract saved-state persistence, atomic file writes, rolling/timestamped backups,
      migration/sanitization and `cleanup_old_market_data` from `data/src/lib.rs` into
      `data/src/persistence/` (`mod.rs`, `state_io.rs`, `migration.rs`, `cleanup.rs`,
      `tests.rs`), preserving all `data::*` public exports and saved-state v1/backup
      semantics (`f45bdcb`).
- [x] Optimize GEX scenario grid evaluation: precompute static per-contract Black-Scholes
      terms once per snapshot, compute `ln(price)` once per scenario point, reuse prepared
      contracts for gamma-flip bisection, skip bisection for models without `gamma_flip`,
      and fuse gamma/vega into one Black-Scholes pass (`8ec2af5`).
- [x] Record M3 before/after measurements and caveats in [BENCHMARKS.md](BENCHMARKS.md).
- [x] Run the quality gate: `cargo fmt --all -- --check`, clippy and tests with
      `--all-features` and `-D warnings`, doctests with `TEMP`/`TMP=target/tmp`, and the
      `domain_hotpaths` release benchmark.

## Milestone 4 — detailed checklist

- [x] Extract GEX overlay construction, drawing, tooltips, markers, hit-testing and unit tests
      into `src/chart/kline/overlay/gex.rs`, with `overlay::gex` delegation calls in
      `KlineChart::draw` (`51dc592`).
- [x] Extract VWAP session calculation, drawing and `vwap_required_from` fetch helper into
      `src/chart/kline/overlay/vwap.rs`, and Session Profile calculation/drawing (session and
      fixed-range volume profiles) into `src/chart/kline/overlay/session_profile.rs`.
- [x] Add shared `OverlayViewport`, `ChartMapping` and `align_session_start` helpers in
      `src/chart/kline/overlay/mod.rs`, plus GEX, tooltip and session-profile render context
      structs; remove 10 `#[allow(clippy::too_many_arguments)]` attributes (the remaining one
      is the non-overlay volume-bubble builder).
- [x] Keep `src/chart/kline.rs` at its upstream path (submodules under `src/chart/kline/`),
      reducing it from 8,104 to 5,680 lines; overlay modules total 2,553 lines (`gex.rs`
      1,696, `session_profile.rs` 548, `vwap.rs` 191, `mod.rs` 118).
- [x] Add focused unit tests for the shared viewport/mapping/session helpers and a session
      profile bin/value-area/VWAP test; keep all existing kline, GEX and VWAP tests passing.
- [x] Run the quality gate: `cargo fmt --all -- --check`, clippy with `--tests --all-features
      --locked -- -D warnings`, and `cargo test --bin flowsurface --all-features --locked kline`
      (53 tests pass).

## Milestone 5 — detailed checklist

- [x] Extract stream-to-pane routing index and dirty-flag stream/GEX consumer cache from
      `src/screen/dashboard.rs` into `stream_index.rs` and `streams.rs`, and box large
      `pane::Content` chart variants so `src/screen/dashboard/pane.rs` needs no
      `large_enum_variant` allow (`1afedbb`, `e998174`, `8dc7c1b`).
- [x] Extract message-family handlers from `Flowsurface::update` into
      `src/app/{mod,market_events,tick,layout_window,modals}.rs`; leave `update` as a
      101-line dispatcher and reduce `src/main.rs` from 2,905 to 1,839 LOC (`8b75807`).
- [x] Remove the remaining stale `large_enum_variant` allows in `src/main.rs` (`Message`)
      and `data/src/layout/pane.rs` (`VisualConfig`); workspace count is now zero.
- [x] Skip `OrderFlowEvent` clone and `OrderFlowTrades` `flat_map(...).collect()` when
      `IcebergDetectorRegistry::has_active_detectors()` is false; add registry unit test
      (`2b2fe70`).
- [x] Run the quality gate: `cargo fmt --all -- --check`, clippy with `--tests --all-features
      --locked -- -D warnings`, and `cargo test --bin flowsurface --all-features --locked`.

## Milestone 6 — detailed checklist

- [x] Split `src/connector/gex.rs` (2,854 LOC) into `src/connector/gex.rs` with
      `gex/{coordinator,fetch,persistence,tests}.rs`, preserving all public exports (`8dc7cd9`).
- [x] Replace synchronous GEX snapshot writes in `Flowsurface::update` with a debounced dirty
      flag (`PERSISTENT_SAVE_DEBOUNCE_MS`), background worker atomic write and completion
      message; keep `gex_option_chain_v1.json` schema v1 and temp+rename semantics (`b1e34e8`).
      Add debounce/coalescing/atomic persistence test.
- [x] Offload `InvalidateMarketDataCache` `clear_all()` from the UI thread via `Task::perform`
      and run redb reads/writes on worker threads (`std::thread::spawn` + `oneshot`, no
      `Cargo.lock` or tokio feature change) from async fetch paths (`8fd2bb5`).
- [x] Store `Arc<Depth>` in `HeatmapChart::pause_buffer`, cap it at 2,048 snapshots, and add a
      bounding/replay test (`03403f0`).
- [x] Run the quality gate: `cargo fmt --all -- --check`, clippy with `--tests --all-features
      --locked -- -D warnings`, and `cargo test --bin flowsurface --all-features --locked`.

## Milestone 7 — detailed checklist

- [x] Add `docs/architecture/ADR.md` covering the major M1–M7 decisions
      (upstream paths, depth sync/`DeOrder`, GEX split/math, stream index/cache,
      boxed variants, async persistence/cache I/O, heatmap pause buffer and
      zero-dependency benchmarks).
- [x] Run the isolated read-only `git merge-tree --write-tree --name-only`
      comparison against `upstream/main`: baseline `931e6bd` has 61 conflicts;
      `7b2ce01` has 62 conflicts, with the only added conflict being
      `data/src/lib.rs` (intentional re-export facade seam). No paths were removed.
- [x] Confirm `git diff 931e6bd..HEAD -- Cargo.lock` and
      `git diff 931e6bd..HEAD -- indicator-engine/` are empty, and document
      preserved formats/APIs in `docs/architecture/UPSTREAM.md`.
- [x] Add `cargo check --workspace --all-targets --locked` and
      `cargo test --workspace --doc --all-features --locked` to the `quality` job
      in `.github/workflows/develop-ci.yml` (`7b2ce01`).
- [x] Update `docs/architecture/ARCHITECTURE.md` with the implemented structure,
      LOC reductions, quality attributes and known limitations.
- [x] Run the complete 8-command workspace quality gate and record exact results
      in the M7B report.

## Phase II — post-merge roadmap (M8–M11)

### Milestone 8 — detailed checklist (Done)

- [x] Merge `origin/develop` (`af06eb9`) into `refactor/enterprise-reengineering` and
      resolve the four `src/` conflicts (`src/chart/kline.rs`, `src/connector/fetcher.rs`,
      `src/main.rs`, `src/screen/dashboard.rs`) plus the library conflicts.
- [x] Keep `src/chart/kline/overlay/`, offloaded `redb` cache (`run_market_cache_blocking`),
      `StreamIndex` + `StreamCache`, and `src/app/` handlers; integrate `TickerStore`,
      `MarketData`, partial-coverage fetch, unified kline sync, native popout docking,
      template import and `modal::settings`.
- [x] Write live data into `MarketData` first, pull-sync only `StreamIndex::subscribers`
      panes, keep popout panes registered via `PaneKey::popout` and `reconcile_panes`, and
      cache `MarketPolicy` in `StreamCache`.
- [x] Preserve `market_streams_connected`/`market_streams_disconnected` and reconnect
      backfill; confirm no `#[allow(clippy::large_enum_variant)]` or conflict markers return;
      confirm `indicator-engine/` is unchanged.
- [x] Validate `cargo fmt --all -- --check`, workspace check, bin clippy (`--tests
      --all-features --locked -D warnings`) and bin tests (`--all-features --locked`):
      264 passed, 8 ignored, 0 failed.
- [x] Complete merge commit `338343f` and update `ARCHITECTURE.md` (with `TickerStore`
      and `MarketData`) and this roadmap.

### Milestone 9 — detailed checklist (Planned)

- [ ] Run the full workspace clippy and test commands with `--all-features --locked`.
- [ ] Verify toggle/all-feature builds and non-Windows compilation of docking guards.
- [ ] Validate metadata refresh invalidates `StreamCache::market_streams` and
      `MarketPolicy` when ticker resolution changes.
- [ ] Refresh [UPSTREAM.md](UPSTREAM.md) merge-tree simulation and ADRs after M8.

### Milestone 10 — detailed checklist (Planned)

- [ ] Benchmark `TickerStore` ingest, retention budgets, `MarketPolicy` sync and
      `StreamIndex` subscriber routing against the pre-merge baseline.
- [ ] Tune depth/trade retention and budget enforcement from measured results.

### Milestone 11 — detailed checklist (Planned)

- [ ] Run CI quality gates on all hosting platforms.
- [ ] Finalize release checklist, runbooks and architecture/ADR consolidation.

## Decisions

| ID | Date | Decision | Rationale |
| --- | --- | --- | --- |
| D1 | 2026-12-22 | Work only on `refactor/enterprise-reengineering`; `develop` and `build/develop-931e6bd` stay untouched | Isolates the refactoring from active development |
| D2 | 2026-12-22 | No new external dependencies in M1; keep `Cargo.lock` unchanged | Reproducible builds and minimal supply-chain change |
| D3 | 2026-12-22 | Benchmarks use `harness = false` with a small in-file timing harness (std `Instant`, `std::hint::black_box`, fixed-seed xorshift RNG) | Zero dependencies, deterministic workloads, clear baseline |
| D4 | 2026-12-22 | Characterization tests use only public APIs and temp directories under `std::env::temp_dir()` with unique names | No production behavior change and no user data access |
| D5 | 2026-12-22 | Shared upstream code stays close to upstream; Flowdepth features live behind typed seams (`Event` variants, `Pane` variants, indicator catalog, saved-state v1) | Reduces merge cost and keeps the upstream boundary explicit |
| D6 | 2026-12-22 | Architecture documents live in `docs/architecture/` and use Mermaid diagrams | Diagrams stay reviewable in the repository |
| D7 | 2026-12-22 | Doctests document real public contracts for `exchange` and `data` | `cargo test --doc` exercises executable examples |
| D8 | 2026-12-22 | Benchmark output columns: units per call, median, p95, p99, throughput; environment recorded in `BENCHMARKS.md` | Comparable regression baseline |
| D9 | 2026-12-22 | Bench targets exit early when run by `cargo test` (`--test` argument) | Keeps the quality gate fast while `cargo bench` runs measured workloads |
| D10 | 2026-12-22 | `depth_sync.rs` owns the snapshot/buffer/resync skeleton behind a `DepthSyncPolicy` trait; venue wire diff types, sequence checks and replay ordering stay in policies | Removes duplicated machines without leaking exchange-specific sequencing into the shared code |
| D11 | 2026-12-22 | Kline interval aliases live in explicit per-venue tables in `timeframe_parse.rs` | One parser, exact preservation of Bybit/MEXC wire aliases |
| D12 | 2026-12-22 | Bounded event-channel drops are counted and warned on a 5 s interval; disconnected sends are ignored; unbounded path unchanged | Makes backpressure loss observable without log flooding |
| D13 | 2026-12-22 | `DeOrder` uses a streaming `Visitor` (no `serde_json::Value` per order) and keeps array/object plus numeric/string acceptance and error precedence | Largest measured hot-path win with no public API change |
| D14 | 2026-12-22 | GEX is split by concern (`types`, `config`, `calc`, `metrics`, `flows`, `proxy`, `zones`) with `mod.rs` re-exporting every former public item | Keeps the single-file `gex.rs` split reviewable without changing any downstream import path |
| D15 | 2026-12-22 | Saved-state IO, migrations/sanitization, backups and cleanup live in a private `persistence` module with root `data::*` re-exports; tests stay alongside persistence | Separates storage concerns from the crate root while preserving `saved-state.json` v1 and backup behavior |
| D16 | 2026-12-22 | GEX scenario evaluation prepares per-contract Black-Scholes terms once and evaluates each grid price with a single `ln(price)`; gamma/vega share one Black-Scholes pass | Removes O(points x contracts) repeated `sqrt`/`ln`/validation work (~1M calls for 1000 strikes x 512 samples) while keeping validation and numerical results within existing tolerances |
| D17 | 2026-12-23 | Keep `src/chart/kline.rs` at its existing path and add `mod overlay` submodules under `src/chart/kline/overlay/`; FlowDepth overlays take shared viewport/mapping/render context structs | Preserves upstream rename/merge history for `kline.rs` while isolating FlowDepth-specific overlays and removing `too_many_arguments` parameter bags |
| D18 | 2026-12-23 | `src/app/` handlers are free `pub(crate)` functions taking `&mut Flowsurface`; orderflow market events sync iceberg requirements then return early when no detector is active | Keeps `Flowsurface::update` a readable dispatcher without moving state ownership, and removes per-event clone/collect allocations on the no-iceberg fast path |
| D19 | 2026-12-23 | Use `std::thread::spawn` + `tokio::sync::oneshot` for cache/GEX blocking work instead of adding Tokio runtime features; GEX snapshots share `Arc<RawOptionChainSnapshot>` in the background save request; heatmap pause buffer stores `Arc<Depth>` capped at 2,048 entries | Avoids `Cargo.lock` changes and keeps UI/async executor threads free of blocking I/O while bounding paused depth memory |
| D20 | 2026-12-23 | Keep upstream-owned paths (`src/chart/kline.rs`, `src/screen/dashboard.rs`, `data/src/lib.rs`) and add Flowdepth modules under adjacent paths; accept the measured `data/src/lib.rs` merge conflict | Keeps public APIs and upstream history stable while making the only added merge-tree conflict an explicit, documented re-export seam (61 → 62 conflicts) |
| D21 | 2026-12-23 | Realign with `origin/develop` `af06eb9`: write live data into `MarketData`/`TickerStore` first, pull-sync only `StreamIndex::subscribers` panes, cache `MarketPolicy` in `StreamCache`, keep popouts registered through `PaneKey::popout`/`reconcile_panes`, and preserve the `src/app/` handlers and kline overlay modules | Integrates upstream unified chart, partial-coverage fetches and native docking without losing FlowDepth routing/caching or blocking redb offload; `Deferred<T>` is not present in `af06eb9`, so `modal::settings::Settings` plain fields are used |

## Open questions and follow-ups

- Post-M7: define automated benchmark regression thresholds after two consecutive baseline runs.
- Post-M7: onboard `upstream/main` by resolving the 61 pre-existing merge-tree conflicts plus
  the `data/src/lib.rs` facade seam documented in [UPSTREAM.md](UPSTREAM.md).
- Post-M7: port upstream `KlineChart` rewrite features (presets, catalog browser, multi-ticker
  Time and Sales, shader heatmap studies) and add fuzz/property-test suites.
- Post-M7: verify the CI quality gate on all hosting-platform runners.
- Post-M8 (M9): refresh the isolated upstream merge-tree report and ADRs now that the
  branch includes `af06eb9` (`TickerStore`/`MarketData`).
- Post-M8 (M9): confirm metadata refresh invalidates `StreamCache::market_streams` and
  `MarketPolicy` when trade-ticker resolution changes.
- Post-M8 (M9): validate native popout docking/redocking paths and non-Windows builds.
- Post-M8 (M9): upstream `af06eb9` has no `Deferred<T>` type; revisit if upstream adds one.

## Change log

- 2026-12-22 — M1 started: branch created, architecture and roadmap documents added.
- 2026-12-22 — M1 done: characterization tests and doctests (`130cd69`, `0302187`, `a365795`),
  zero-dependency release benchmarks (`e92bd50`), baseline recorded in [BENCHMARKS.md](BENCHMARKS.md).
- 2026-12-22 — M2 done: shared depth sync machine and interval parsing (`ce384f3`), macro-based
  venue dispatch (`6daf4ca`), bounded-channel drop telemetry (`1fb7636`), parse benchmark
  workload (`23801a2`), depth/order-parsing optimizations (`4d2d684`), and M2 benchmark
  comparison in [BENCHMARKS.md](BENCHMARKS.md).
- 2026-12-22 — M3 done: GEX domain split into cohesive submodules (`09627a9`, `7116c20`),
  saved-state persistence/migration/cleanup extracted to `data/src/persistence/` (`f45bdcb`),
  GEX scenario/Black-Scholes hot-path optimization (`8ec2af5`, about 2.2x faster on
  `gex_snapshot_compute`), and M3 benchmark comparison in [BENCHMARKS.md](BENCHMARKS.md).
- 2026-12-23 — M4 done: FlowDepth GEX, VWAP and Session Profile overlays extracted from
  `src/chart/kline.rs` (8,104 → 5,680 LOC) into `src/chart/kline/overlay/` (2,553 LOC),
  with shared viewport/mapping/render contexts, relocated overlay tests and 10
  `too_many_arguments` allows removed.
- 2026-12-23 — M5 done: dashboard `StreamIndex` routing and dirty-flag `StreamCache`
  (`1afedbb`, `e998174`, `8dc7c1b`), `src/app/` handler extraction (`8b75807`; `src/main.rs`
  2,905 → 1,839 LOC, `Flowsurface::update` 1,163 → 101 LOC), zero workspace
  `large_enum_variant` allows, and inactive-iceberg orderflow fast path (`2b2fe70`).
- 2026-12-23 — M6 done: `src/connector/gex/` module split (`8dc7cd9`), debounced
  background GEX snapshot saves (`b1e34e8`), worker-thread redb cache I/O off UI and async
  fetch paths (`8fd2bb5`), bounded `Arc<Depth>` heatmap pause buffer (`03403f0`), and
  cleanup of stale allows/dead DTO fields/comments (`e3bbaee`).
- 2026-12-23 — M7 done: CI default-features check and workspace doctests (`7b2ce01`),
  ADRs in [ADR.md](ADR.md), isolated upstream merge simulation in [UPSTREAM.md](UPSTREAM.md)
  (61 → 62 conflicts; only `data/src/lib.rs` added), final [ARCHITECTURE.md](ARCHITECTURE.md)
  update, and complete workspace quality gate.
- 2026-12-23 — M8 done: merged `origin/develop` (`af06eb9`) in `338343f`; resolved the
  four `src/` conflicts and reconciled `TickerStore`/`MarketData` with `StreamIndex`,
  `StreamCache` and `src/app/` handlers; updated AS-IS/TO-BE architecture and Phase II
  roadmap (M8 Done, M9–M11 Planned).
