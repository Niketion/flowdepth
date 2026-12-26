# FlowDepth Enterprise Re-engineering — Current Status & TODO

- **Branch:** `refactor/enterprise-reengineering` (tracking `origin/refactor/enterprise-reengineering`)
- **Latest verified code commit:** `7f08286`
- **Aligned `origin/develop` base:** `af06eb9` (merged via `338343f`)
- **Upstream reference:** `upstream/main` at `1db6b67` (tag `v0.9.1`)
- **Active Freebuff persistent conversation ID:** `2026-12-26T18-11-14.069Z`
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

### Phase II — M9A Done & Verified (Correctness Remediation)
The four approved remediation commits landed on `refactor/enterprise-reengineering` and passed the complete 11-command workspace quality gate with `RUSTFLAGS="-D warnings"` across default features and `--all-features`:
- `04cc9d8` `fix(dashboard): canonicalize market-data routing, store identity, and watermarks`
- `42e4928` `fix(cache): bound persistent cache worker resources, epoch gating, and async GEX cache I/O`
- `37ca5fd` `fix(gex): harden persistence epochs, async invalidation, and atomic replacement`
- `7f08286` `fix(heatmap): preserve depth history across pause overflow with explicit discontinuities and bounded replay`

Verified quality gate results: **631 tests passed, 0 failed, 11 ignored**; **6/6 doctests**; **9/9 core + 27/27 catalog `.ind` indicator sources**; `Cargo.lock` and `indicator-engine/` unchanged.

---

## Remaining Work (TODO)

### 1. M9 — Correctness, Stability & Performance (In progress)
- [x] **M9A — Correctness remediation (Done & Verified):** approved commits `04cc9d8`, `42e4928`, `37ca5fd`, `7f08286` passed the full 11-command workspace quality gate with `RUSTFLAGS="-D warnings"` in default and `--all-features` configurations: 631 tests passed, 0 failed, 11 ignored; 6/6 doctests; 9/9 core + 27/27 catalog `.ind` sources; `Cargo.lock` and `indicator-engine/` unchanged.
- [ ] **M9B — End-to-End Market-Data Backpressure (next):**
  - Bounded WS channel backpressure and resync policy (`exchange/src/adapter/ws.rs`): differentiate critical control/state events (`Connected`, `Disconnected`, snapshots/resync) from high-rate coalescible events (`DepthReceived`, `TradesReceived`).
  - Ensure drops on high-rate streams trigger explicit gap/resync signaling or coalescing rather than silent desynchronization.
  - Add deterministic concurrency tests under both default features and `--all-features`.
- [ ] **M9C — Release & Replay Benchmarks (after M9B):**
  - Re-run existing `exchange` and `data` release benchmarks post-M8/M9A.
  - Add realistic end-to-end replay benchmarks covering `TickerStore` + `StreamIndex` routing + depth/trade/kline bursts + GEX, measuring median/p95/p99 latency, throughput, frame-budget impact, and memory footprint.
  - Record results in `docs/architecture/BENCHMARKS.md` and mark M9 Done in `docs/architecture/ROADMAP.md`.

### 2. M10 — Deep Architectural Re-engineering (Phase II)
- [ ] Perform a fresh discovery across the post-merge (`af06eb9` + M1–M9) codebase (including `data/src/store/`, `src/docking/`, `src/widget/chart/`, `src/screen/dashboard/pane.rs`, `src/connector/fetcher.rs`, `exchange/src/adapter/hub/*`).
- [ ] Identify and implement high-impact modularization, generalization, and extensibility improvements (overlays, rendering pipelines, indicators, exchange adapters, market data / `TickerStore`, aggregation, persistence, visualizations) using idiomatic Rust patterns while preserving contracts and upstream mergeability.
- [ ] Extend `docs/architecture/ROADMAP.md` with any additional milestones uncovered during M10 discovery.

### 3. M11 — Final Qualification & Upstream Compatibility (Phase II)
- [ ] Update `docs/architecture/ARCHITECTURE.md`, `docs/architecture/ADR.md`, `docs/architecture/BENCHMARKS.md`, and `docs/architecture/ROADMAP.md`.
- [ ] Re-run isolated `git merge-tree --write-tree` simulation against `upstream/main` at `1db6b67` (tag `v0.9.1`) and refresh `docs/architecture/UPSTREAM.md`.
- [ ] Verify functional compatibility with `origin/develop`, `upstream/main` at `1db6b67` (tag `v0.9.1`), and main GUI workflows (documenting automated vs manual verification clearly).
- [ ] Verify toggle/all-feature builds and non-Windows compilation of docking guards.
- [ ] Run the complete 11-command CI quality gate (`fmt`, default-features `check`, all-features `check`, `clippy -D warnings`, workspace `test`, workspace `--doc`, and `flowsurface-indicator` tests for `core` and `catalog`) and multi-platform release checks.
- [ ] Remove or archive this root `TODO.md` before opening the final PR if not meant to stay in the repository root.
