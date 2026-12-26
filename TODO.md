# FlowDepth Enterprise Re-engineering — Current Status & TODO

- **Branch:** `refactor/enterprise-reengineering` (tracking `origin/refactor/enterprise-reengineering`)
- **Latest code commit:** `0cd1ca8`
- **Aligned `origin/develop` base:** `af06eb9` (merged via `338343f`)
- **Upstream reference:** `upstream/main` at `73ab359`
- **Freebuff persistent conversation ID:** `2026-08-19T09-43-05.526Z`
- **Detailed docs:** `docs/architecture/{ARCHITECTURE,ROADMAP,BENCHMARKS,ADR,UPSTREAM}.md`

---

## Completed Milestones

### Phase I (M0 – M7) — Done & Reviewed
- **M0–M1:** Deep discovery, baseline quality gate, architecture docs, 26 integration/characterization tests (`exchange/tests/`, `data/tests/`), 6 doctests, and zero-dependency release microbenchmarks (`exchange/benches/market_data.rs`, `data/benches/domain_hotpaths.rs`).
- **M2 (`exchange/`):** Extracted `DepthSyncMachine<P: DepthSyncPolicy>` (`depth_sync.rs`), deduplicated interval parsing (`timeframe_parse.rs`), simplified `AdapterHandles` dispatch macros, added bounded WS drop telemetry (`EventSender`), and optimized `DeOrder` streaming visitor + `depth.rs` hot paths (~2.8x faster 100-level parse; -52% on 2,000-level snapshot replace).
- **M3 (`data/`):** Split `data/src/chart/gex.rs` (4,481 LOC) into 9 submodules under `data/src/chart/gex/`; extracted `data/src/persistence/` reducing `data/src/lib.rs` to a facade; optimized GEX scenario Black-Scholes terms (~2.2–2.3x faster on 200 and 1,000 strikes).
- **M4 (`src/chart/kline/`):** Extracted GEX, VWAP, and Session Profile overlays into `src/chart/kline/overlay/` (keeping `src/chart/kline.rs` in place for upstream merge compatibility; 8,104 → 5,680 LOC).
- **M5 (`src/screen/dashboard/`, `src/app/`):** Boxed large `Pane::Content` / `Message` variants; added O(subscribers) `StreamIndex` and dirty-flag `StreamCache`; extracted `Flowsurface::update` handlers into `src/app/{market_events,tick,layout_window,modals}.rs`; skipped inactive-iceberg `OrderFlow` clones/allocations.
- **M6 (`src/connector/`, `src/chart/heatmap.rs`):** Split `src/connector/gex/` into `coordinator`, `fetch`, `persistence`, `tests`; debounced async GEX persistence; offloaded `redb` cache I/O off UI/async worker threads; bounded `Arc<Depth>` in `HeatmapChart::pause_buffer`.
- **M7:** Humanization pass (`#[allow(...)]` reduced from 21 → 2), CI hardening (`.github/workflows/develop-ci.yml` adds default-features check + workspace doctests), ADRs (`ADR.md`), and isolated `git merge-tree` upstream report (`UPSTREAM.md`).

### Phase II — M8 Done & Reviewed
- **M8 (`338343f`, `6965b0b`):** Merged `origin/develop` (`af06eb9`) cleanly into `refactor/enterprise-reengineering` without rewriting history. Reconciled `TickerStore` / `MarketData` with `StreamIndex`, `StreamCache` (now caching `MarketPolicy`), `kline/overlay/`, `src/app/` handlers (including native popout docking and `modal::settings`), and offloaded `redb` cache. Updated `ARCHITECTURE.md` and `ROADMAP.md`.

### Phase II — M9A Committed (Pending Architect Review & Final Verification)
The following 4 commits were landed on `refactor/enterprise-reengineering` right before the session was paused and **must be reviewed and verified** (`fmt`, `clippy`, `test` for both default and `--all-features`) upon resuming:
- `38f82e3` `fix(cache): replace per-request redb thread spawning with bounded worker queue`
- `03446b9` `fix(gex): guard async persistence against stale writes, invalidation races, and shutdown loss`
- `aaec7ce` `fix(heatmap): track pause buffer overflow and reconcile state on resume`
- `0cd1ca8` `fix(dashboard): guarantee StreamIndex and StreamCache invalidation on metadata and layout changes`

---

## Remaining Work (TODO)

### 1. Finish M9 — Correctness, Stability & Performance
- [ ] **Review & validate M9A commits** (`38f82e3`..`0cd1ca8`): inspect diffs and run `cargo fmt`, `cargo clippy`, and `cargo test` with both default features and `--all-features`.
- [ ] **M9B — Bounded WS Channel Backpressure & Resync Policy (`exchange/src/adapter/ws.rs`)**:
  - Differentiate critical control/state events (`Connected`, `Disconnected`, snapshots/resync) from high-rate coalescible events (`DepthReceived`, `TradesReceived`).
  - Ensure drops on high-rate streams trigger explicit gap/resync signaling or coalescing rather than silent desynchronization.
  - Add deterministic concurrency tests under both default features and `--all-features`.
- [ ] **M9B — Updated & End-to-End Replay Benchmarks**:
  - Re-run existing `exchange` and `data` release benchmarks post-M8/M9.
  - Add realistic end-to-end replay benchmarks covering `TickerStore` + `StreamIndex` routing + depth/trade/kline bursts + GEX, measuring median/p95/p99 latency, throughput, frame-budget impact, and memory footprint.
  - Record results in `docs/architecture/BENCHMARKS.md` and mark M9 Done in `docs/architecture/ROADMAP.md`.

### 2. M10 — Phase II Discovery & Deep Architectural Re-engineering
- [ ] Perform a fresh discovery across the post-merge (`af06eb9` + M1–M9) codebase (including `data/src/store/`, `src/docking/`, `src/widget/chart/`, `src/screen/dashboard/pane.rs`, `src/connector/fetcher.rs`, `exchange/src/adapter/hub/*`).
- [ ] Identify and implement high-impact modularization, generalization, and extensibility improvements (overlays, rendering pipelines, indicators, exchange adapters, market data / `TickerStore`, aggregation, persistence, visualizations) using idiomatic Rust patterns while preserving contracts and upstream mergeability.
- [ ] Extend `docs/architecture/ROADMAP.md` with any additional milestones uncovered during M10 discovery.

### 3. M11 — Final Validation, Upstream Check & Review
- [ ] Update `docs/architecture/ARCHITECTURE.md`, `docs/architecture/ADR.md`, `docs/architecture/BENCHMARKS.md`, and `docs/architecture/ROADMAP.md`.
- [ ] Re-run isolated `git merge-tree --write-tree` simulation against updated `upstream/main` (`73ab359`) and refresh `docs/architecture/UPSTREAM.md`.
- [ ] Verify functional compatibility with `origin/develop` and main GUI workflows (documenting automated vs manual verification clearly).
- [ ] Run the complete CI quality gate (`fmt`, default-features `check`, all-features `check`, `clippy -D warnings`, workspace `test`, workspace `--doc`, and `flowsurface-indicator` tests for `core` and `catalog`).
- [ ] Remove or archive this root `TODO.md` before opening the final PR if not meant to stay in the repository root.
