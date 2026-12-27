# FlowDepth Enterprise Re-engineering — Current Status & TODO

- **Branch:** `refactor/enterprise-reengineering` (tracking `origin/refactor/enterprise-reengineering`)
- **Latest verified code commit:** `36b4a35` (M11.1 Done & Verified for automated cross-platform qualification; manual GUI smoke test pending human execution)
- **Aligned `origin/develop` base:** `af06eb9` (merged via `338343f`)
- **Upstream reference:** `upstream/main` at `1db6b67` (tag `v0.9.1`)
- **Phase II status:** M9A–M10 Done & Verified; M11.1 Done & Verified for automated cross-platform qualification — local Windows 11-command gate passed on `3d63d7c`; final post-M11.1 `Refactor CI` run `52123977769` on `36b4a35` passed on Linux, macOS, and Windows; manual GUI smoke test still requires human execution per `AGENTS.md`
- **Active Freebuff persistent conversation IDs:** `2026-12-26T23-08-44.378Z` (M11.1 Tasks 1–6); `2026-12-27T13-38-19.237Z` (M11.1 Tasks 7–8)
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
