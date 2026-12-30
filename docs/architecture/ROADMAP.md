# Flowdepth Re-engineering Roadmap

Living tracker for the enterprise refactoring of Flowdepth. Started from `931e6bd` on branch
`refactor/enterprise-reengineering`. Currently realigned with `origin/develop` at `af06eb9`
(M8, merge commit `338343f`). Latest verified code commit: `86f77ae` (M14.2L–N Appearance palette gallery and theme system simplification complete: 3 atomic commits `d8fa09d`, `5a964fd`, `86f77ae` on top of M14.2 documentation HEAD `2b99716`; all APPROVED after AGY review, with `REQUEST_CHANGES` fixed first on M14.2L (`clippy::clone_on_copy` on `Seed`, card height `98->90` / gap `12->10` optical density, focus-state hygiene) and first-pass `APPROVED` on M14.2M and M14.2N. Local 14-command Windows quality gate on `86f77ae` (Windows x64, `rustc 1.95.0`, `RUSTFLAGS="-D warnings"`, `--locked`: fmt/check/clippy passed default and `--all-features`; 807 passed, 0 failed, 15 ignored default (`352 bin + 3 workspace_architecture + 32 flowsurface-cache + 172+15 flowsurface-data + 105+11 flowsurface-exchange + 47 flowsurface-gex + 65+5 flowsurface-indicator-engine`) / 786 passed, 0 failed, 14 ignored all-features (`352 bin + 3 workspace_architecture + 32 flowsurface-cache + 172+15 flowsurface-data + 84+11 flowsurface-exchange + 47 flowsurface-gex + 65+5 flowsurface-indicator-engine`); 6 doctests; 9+27 indicators; standalone `flowsurface-cache` 32/32, `flowsurface-gex` 47/47, `workspace_architecture` 3/3; `git diff 2b99716..86f77ae -- Cargo.lock indicator-engine/ data/indicators/sources indicators/sources` empty; saved-state v1, `market.redb` schema 3, `gex_option_chain_v1.json` schema 1, and non-serialized Settings Page state including `focused_theme_index` preserved). AGY automated real-GPU wgpu headless visual verification (NVIDIA GeForce RTX 5070) passed 31 renders across `render_m14_2_visual_snapshots` (18 renders, including 7 Appearance gallery renders: Obsidian + keyboard focus ring, Light, Tokyo Night at 1920×1080, 1280×720, 960×720 2-column, 760×720 1-column, and 125% DPI; plus Command Palette showing `Appearance`) and `render_m14_1_visual_qualification_snapshots` (13 renders, including `full_light_1920x1080` and all 7 GEX overlay modes/palettes/states) using deterministic fixtures; interactive manual GUI smoke testing and live exchange API runtime verification remain pending explicit human execution (desktop GUI not launched per `AGENTS.md`). Branch `refactor/enterprise-reengineering` remains local (not pushed/merged/released) and remote `Refactor CI` is pending push; M14.2L–N are Done & Verified (local quality gate and real GPU visual verification complete; remote CI pending push). Previous M14.2 verified code commit: `34edd05` (M14.2 UI/UX polish and functional alignment complete: 13 atomic commits `bafffdf`..`34edd05` on top of M14.1 documentation HEAD `f8783a0`; AGY review: all APPROVED, with `REQUEST_CHANGES` fixed first on M14.2D-2, M14.2E-3, and M14.2H; local 14-command gate 795 default / 774 all-features / 6 doctests / 9+27 indicators; standalone cache 32/32, gex 47/47, `workspace_architecture` 3/3; AGY 25 RTX 5070 renders; M14.2 status: Done & Verified (local quality gate and real GPU visual verification complete; remote CI pending push)). Previous M14.1 verified code commit: `1ef9d40` (M14.1 visual
qualification and UI/UX refinement complete: 8 atomic commits `cd34cc8`..`1ef9d40` on top of
M14 documentation HEAD `69c9064`; all APPROVED). Local 14-command Windows quality gate passed
on `1ef9d40` (Windows x64, `rustc 1.95.0`, `RUSTFLAGS="-D warnings"`, `--locked`: fmt/check/
clippy passed default and `--all-features`; 771 passed, 0 failed, 14 ignored default / 750
passed, 0 failed, 13 ignored all-features; 6 doctests; 9+27 indicators; standalone
`flowsurface-cache` 32/32, `flowsurface-gex` 47/47, `workspace_architecture` 3/3;
`Cargo.lock`, `indicator-engine/`, and indicator sources unchanged vs `69c9064`; saved-state
v1, `market.redb` schema 3, `gex_option_chain_v1.json` schema 1 preserved). Real GPU visual
qualification on Windows 11 Pro x64 / NVIDIA GeForce RTX 5070 with isolated
`FLOWSURFACE_DATA_PATH` audited the release desktop executable across all 4 presets, all 8
view types, modals, maximize/restore, native popout, and themes; opt-in GPU headless
verification (`render_m14_1_visual_qualification_snapshots`) verified 13 real wgpu renders
across 3 GEX overlay modes, 2 palettes, a 16-hour multi-regime series, and Full Workspace
`2560×1440`/`3840×2160`/125%/150% DPI/`Classic`/`Custom` themes (live captures on
1920×1080 displays, `1920×1032` work area and `1280×720` resized; high-resolution/DPI via
real wgpu headless GPU rendering). Cross-platform `Refactor CI` for M14.1 is not yet pushed;
the branch remains local pending explicit push authorization. M14.1 is Done & Verified
(local quality gate and real GPU visual qualification complete; remote CI pending push).
Previous M14 verified code commit: `a16675f` (16 atomic commits `c3bbcd7`..`a16675f`; M14
local 14-command gate 763 default / 742 all-features / 6 doctests / 9+27 indicators;
standalone cache 32/32, gex 47/47, `workspace_architecture` 3/3; 5 release benchmark suites
with zero confirmed regressions; `Refactor CI` run `52429886641` passed Linux, Windows, and
macOS). Previous M13 code commit: `6ca3a05` (4 atomic commits `c3f8276`, `dfc88d4`,
`fb6b6d3`, `6ca3a05`; M13A–M13E APPROVED; M13F documentation updates committed in `c7fa474`;
local 11-command gate 697 default / 676 all-features / 6 doctests / 9+27 indicators;
standalone cache 32/32, gex 47/47; `Refactor CI` run `52382916696` passed Linux, Windows, and
macOS). M12 was qualified at `8932952` (final `Refactor CI` run
`52361919885` passed Linux, macOS, and Windows); M11.1 was qualified at `36b4a35`.
Upstream reference: `upstream/main` at `1db6b67` (tag `v0.9.1`).

Status values: `Planned`, `In progress`, `Done`, `Done & Verified`, `Blocked`.
Related documents: [ARCHITECTURE.md](ARCHITECTURE.md), [ADR.md](ADR.md), [UPSTREAM.md](UPSTREAM.md), [BENCHMARKS.md](BENCHMARKS.md), [RELEASE_CHECKLIST.md](RELEASE_CHECKLIST.md), [UI_DESIGN_SYSTEM.md](UI_DESIGN_SYSTEM.md).

## Milestones

| ID | Milestone | Verified commits | Main deliverables | Exit criteria | Status |
| --- | --- | --- | --- | --- | --- |
| M1 | Branch setup, architecture documentation, characterization tests and release performance baseline | `d83ce64`, `130cd69`, `0302187`, `a365795`, `e92bd50`, `1371863` | Docs, integration tests, doctests, zero-dependency release benchmarks | Full quality gate passes, benchmarks recorded, branch history clean | Done & Verified |
| M2 | Exchange layer generalization and hot-path optimization | `ce384f3`, `6daf4ca`, `1fb7636`, `23801a2`, `4d2d684`, `3a4004f` | Shared `DepthSyncMachine` with venue policies, deduplicated interval parsing and `AdapterHandles` dispatch, bounded-channel drop telemetry, measured `depth`/`DeOrder` hot-path optimization | Unit tests + characterization tests pass in both feature configs; clippy/fmt clean; before/after benchmarks recorded | Done & Verified |
| M3 | Data crate decomposition and GEX hot-path optimization | `09627a9`, `f45bdcb`, `8ec2af5`, `7116c20`, `421a617` | Split `data/src/chart/gex.rs` into `chart/gex/` modules; extract saved-state persistence, migration/sanitization and cleanup into `persistence/`; optimize the GEX scenario hot path with measured results | Public `data` exports/import paths preserved; saved-state v1/backup semantics unchanged; fmt/clippy/tests/doctests clean; before/after benchmarks recorded and docs updated | Done & Verified |
| M4 | Kline chart and overlay modularization | `51dc592`, `2f4e2ce`, `2ba816c` | Extract FlowDepth GEX, VWAP and Session Profile overlays from `src/chart/kline.rs` (8,104 LOC) into `src/chart/kline/overlay/{mod,gex,vwap,session_profile}.rs` (2,553 LOC); keep `src/chart/kline.rs` at its upstream path; replace raw parameter bags with shared render contexts | Public kline APIs unchanged; existing kline tests pass; fmt/clippy clean; overlay `too_many_arguments` allows removed | Done & Verified |
| M5 | Dashboard routing, application shell decomposition and hot-path cleanup | `1afedbb`, `e998174`, `8dc7c1b`, `8b75807`, `2b2fe70`, `dd222a3`, `168aa13` | Extract dashboard stream routing/cache modules and `src/app/` handlers from `Flowsurface::update`; box large pane content variants; remove stale `large_enum_variant` allows; skip iceberg orderflow clones when inactive | Public dashboard/pane APIs unchanged; fmt/clippy/tests pass; `src/main.rs` 2,905 → 1,839 LOC; `Flowsurface::update` 1,163 → 101 LOC; no `large_enum_variant` allows remain | Done & Verified |
| M6 | Non-blocking persistence, cache I/O and heatmap buffer optimization | `8dc7cd9`, `b1e34e8`, `8fd2bb5`, `03403f0`, `4ae852c`, `e3bbaee` | Split `src/connector/gex.rs` into `gex/{coordinator,fetch,persistence,tests}.rs`; debounced background atomic GEX snapshot writes; worker-thread redb cache reads/writes and async cache clear; bounded `Arc<Depth>` heatmap pause buffer | GEX v1 JSON schema and atomic writes preserved; UI/async workers never run redb I/O; fmt/clippy/tests pass; pause buffer stays bounded and replays | Done & Verified |
| M7 | Hardening, observability, release qualification and upstream merge readiness | `7b2ce01`, `5ba8b61` | ADRs, upstream merge simulation and compatibility report, CI default-features check and workspace doctests, final architecture/roadmap consolidation, full workspace quality gate | All 8 quality-gate commands pass; merge-tree conflicts measured before/after and documented; contracts and lockfile/indicator-engine invariance confirmed | Done & Verified |
| M8 | Upstream realignment and post-merge reconciliation (Phase II) | `338343f`, `6965b0b` | Merge `origin/develop` (`af06eb9`): resolve library and `src/` conflicts; keep kline overlay modules, `src/app/` handlers, offloaded redb cache and `StreamIndex`/`StreamCache`; integrate `TickerStore`/`MarketData`, partial-coverage fetches, unified kline sync, native popout docking and `modal::settings` | fmt/check/clippy/tests pass; clean merge commit `338343f`; architecture and roadmap updated | Done & Verified |
| M9 | Correctness, stability and performance (Phase II) | `04cc9d8`, `42e4928`, `37ca5fd`, `7f08286`, `406c283`, `75f18ce`, `4ca47d4`, `2cd9e24`, `3a8bde7` | M9A canonical identity, bounded cache worker, atomic GEX persistence and heatmap discontinuities; M9B bounded WS transport and event-aware backpressure; M9C release and end-to-end replay benchmarks with `origin/develop` (`af06eb9`) comparison and regression thresholds. M9A closure gate passed with `RUSTFLAGS="-D warnings"` in default and `--all-features` (631 passed, 0 failed, 11 ignored; 6/6 doctests; 9/9 core + 27/27 catalog `.ind` sources) | All workspace quality gates pass in default and `--all-features`; backpressure/resync has deterministic concurrency tests; release and replay benchmarks recorded in `BENCHMARKS.md`; M9A, M9B and M9C verified | Done & Verified |
| M10 | Deep architectural re-engineering (Phase II) | `4e91140`, `f37d22b`, `f3e989b`, `15453b9`, `49fd1e3` | Dashboard reconnect backfill module, fetcher format/policy submodules, volume bubbles overlay, shared `oi_request_limit`, `KlineIndicator::ALL` catalog contract and cross-platform quality-only CI workflow | Discovery and approved improvements complete; fmt/clippy/tests/doctests/indicator validation pass in default and `--all-features`; upstream compatibility preserved | Done & Verified |
| M11 | Final qualification and upstream compatibility (Phase II) | `495b6f1`, `88a45dd` | Final validation, architecture/ADR/benchmark docs and upstream sync; isolated merge-tree simulation against `upstream/main` at `1db6b67` (tag `v0.9.1`); local 11-command gate on `49fd1e3` (659 passed default / 647 all-features, 0 failed; 6 doctests; 9 core + 27 catalog); [RELEASE_CHECKLIST.md](RELEASE_CHECKLIST.md) and runbook | Local Windows qualification complete; upstream compatibility report against `1db6b67` current; release checklist complete; final cross-platform `Refactor CI` run `52123977769` passed on Linux, macOS, and Windows; optional manual GUI check pending human execution | Done & Verified (automated qualification; manual GUI smoke test pending human execution) |
| M11.1 | Final stabilization and acceptance (Phase II) | `ea8ae11`, `b75b742`, `c2d2a46`, `fcf104f`, `64ef482`, `4078fa9`, `e13d330`, `3d63d7c`, `4ce0429`, `495b6f1`, `88a45dd`, `36b4a35` | Bounded WS critical queues and Binance multi-market trade isolation; GEX async cache recovery; bounded cache worker shutdown/restart flush; end-to-end depth discontinuity propagation; persistent-instance soak benchmarks; `develop-ci.yml` default-features Clippy/tests/doctests; final qualification docs and Windows CI reservation-test sync | Tasks 1–8 verified; local 11-command gate on `3d63d7c` passed (688 default / 667 all-features, 0 failed; 6 doctests; 9 core + 27 catalog); final post-M11.1 `Refactor CI` run `52123977769` on `36b4a35` passed Linux, macOS, and Windows; upstream merge-tree remains 118 notices vs `origin/develop` 115 (+3, zero new by M11.1); optional manual GUI smoke test pending human execution | Done & Verified (automated cross-platform qualification; manual GUI smoke test pending human execution) |
| M12 | Deep architectural decomposition and decoupling (Phase II) | `628e691`, `7ed758a`, `4413e44`, `1e6ce6f`, `c6b35d9`, `8d311ff`, `588d2bb`, `66e029b`, `1f248d1`, `db7002f`, `35f21a8`, `4ac47c1`, `5ad5f63`, `a96f98d`, `8f8a9d2`, `f05598e`, `5e0797d`, `b614e73`, `621bf7d`, `3b33c9c`, `20e3248`, `8932952` | Decompose `ws`, `persistent_cache`, `dashboard`, `pane`, GEX `coordinator`, `fetcher`, `kline`, `heatmap`, and `app` into facades/adjacent submodules with explicit state owners; typed GEX cache read errors and invalid state (M12C-0); `TradeFetchTracker`, coordinator state owners, `app/state.rs` (8 concrete state groups, zero `&mut Flowsurface` handlers); workspace visibility/helper cleanup; zero new Cargo crates | Local 11-command gate on `8932952` passed (694 default / 673 all-features, 0 failed, 6 doctests, 9 core + 27 catalog); checkpoint `Refactor CI` run `52342082838` on `8f8a9d2` passed Linux, macOS, and Windows; final M12 run `52361919885` on `8932952` passed Linux `ubuntu-latest`, macOS `macos-15-intel` (job `161955794350`, 15m01s), and Windows `windows-latest`; upstream merge-tree stays 116 conflicting paths / 118 notices vs `origin/develop` 113 / 115 (+3, zero new by M12); `Cargo.lock`, `indicator-engine/`, and indicator sources unchanged; manual GUI smoke test pending human execution | Done & Verified (automated cross-platform qualification; manual GUI smoke test pending human execution) |
| M13 | Cargo workspace extraction of `flowsurface-cache` and `flowsurface-gex` (Phase II) | `c3f8276`, `dfc88d4`, `fb6b6d3`, `6ca3a05` | Extract `cache/` (`flowsurface-cache`) and `gex/` (`flowsurface-gex`) workspace crates behind pure compatibility facades; single-authority cache/GEX statics and workers; narrow public APIs; opt-in `test-support` gated in dev-dependencies; root integration test `tests/workspace_architecture.rs`; zero external dependency churn; M13A read-only 3-round interleaved A/B investigation | Local 11-command gate on `6ca3a05` passed (697 default / 676 all-features, 0 failed, 6 doctests, 9 core + 27 catalog; standalone cache 32/32, gex 47/47); `Refactor CI` run `52382916696` passed Linux `ubuntu-latest` (job `162037061709`, 8m12s), Windows `windows-latest` (job `162037060907`, 15m03s), and macOS `macos-15-intel` (job `162037059193`, 16m18s; rerun after initial queued job `162027771508` was cancelled before starting); upstream merge-tree stays 116 conflicting paths / 118 notices vs `origin/develop` 113 / 115 (zero new by M13; merge tree OID `043008013d57c357bb840a9ffa253e485fa601b7`); `indicator-engine/` and indicator sources unchanged; `Cargo.lock` adds only the two local workspace packages with zero external dependency changes; manual GUI smoke test pending human execution | Done & Verified (automated cross-platform qualification; manual GUI smoke test pending human execution) |
| M14 | Flowdepth Professional UI/UX Redesign (Phase II) | `c3bbcd7`, `77b74d8`, `5a2edf6`, `c4dd24a`, `3094ee2`, `bc35585`, `cc83fb6`, `3ebadda`, `80632c4`, `fdfec55`, `264748f`, `b2e26ac`, `8e77277`, `8990731`, `83ce6ee`, `a16675f` | FlowDepth Obsidian default theme and `UiTokens`/`readable_text_on` design system; compact global header, data-health status bar, and navigation rail; four editable `WorkspacePreset` workspaces; `Ctrl+K` `CommandPalette`; modernized pane headers/focus/linking; core chart, footprint, axes, and drawing-toolbar redesign; `HeatmapColorScheme` liquidity palettes and shader scheme support; GEX Exposure Heatmap overlay (`GexVisualizationMode`, `GexHeatmapPalette`, `GexHeatmapCellRun`, renderer, tooltips, editor); DOM/T&S/Comparison/standalone GEX/News/Indicator Manager redesigns; `src/ui_verification.rs` suite; shared contrast helper consolidation, workspace Clippy cleanup, and `Flowdepth` branding alignment; specification in [UI_DESIGN_SYSTEM.md](UI_DESIGN_SYSTEM.md) | Local 14-command gate on `a16675f` passed (763 default / 742 all-features, 0 failed, 6 doctests, 9+27 indicators; standalone cache 32/32, gex 47/47, `workspace_architecture` 3/3; zero new `#[allow(...)]`); 5 release benchmark suites recorded in [BENCHMARKS.md](BENCHMARKS.md) with zero confirmed regressions; `Refactor CI` run `52429886641` passed Linux `ubuntu-latest` (job `162186415149`, 12m03s), Windows `windows-latest` (job `162186415314`, 12m46s), and macOS `macos-15-intel` (job `162186415429`, 18m04s); `Cargo.lock` diff `c7fa474..a16675f` empty and `indicator-engine/` + indicator sources unchanged; saved-state v1 and all formats preserved; upstream merge-tree 117 conflicting paths / 119 notices (59 content, 5 add/add, 53 modify/delete, 2 other; merge tree OID `86c421bd8de7195b0d132af77369b9a678e81fce`) vs M13 116 / 118 (+1 path/notice from shared upstream UI paths; new M14 files do not conflict); manual GUI smoke test pending human execution | Done & Verified (automated cross-platform qualification; manual GUI smoke test pending human execution) |
| M14.1 | Visual qualification and UI/UX refinement (Phase II) | `cd34cc8`, `7f4d889`, `79d53ae`, `a5de2a9`, `1e27ffa`, `0850375`, `658e065`, `1ef9d40` | 4-column Full Workspace (27%/28%/17%/28%), 44px header / 44px rail / 26px status bar, component titles on all 8 panes, neutral dark outlined modifier controls, modal/panel/axis fidelity fixes, 5-stop warm thermal GEX Exposure Heatmap palette (`#3D1A09` -> `#8F3B12` -> `#D97824` -> `#F5BC42` -> `#FFE89E`), dynamic-width tooltips, OHLC toolbar clearance, opt-in GPU headless visual qualification snapshots (`render_m14_1_visual_qualification_snapshots`), and ticker lookup Clippy cleanup | Local 14-command gate on `1ef9d40` passed (771 default / 750 all-features, 0 failed; 6 doctests; 9+27 indicators; standalone cache 32/32, gex 47/47, `workspace_architecture` 3/3); real GPU visual qualification verifies the release executable across all 4 presets, all 8 view types, modals, maximize/restore, native popout, and themes plus 13 real wgpu headless renders across GEX modes/palettes/16-hour series/High-DPI/themes; `Cargo.lock`, `indicator-engine/`, and indicator sources unchanged vs `69c9064`; saved-state v1, `market.redb` schema 3, `gex_option_chain_v1.json` schema 1 preserved; remote `Refactor CI` not yet pushed (branch remains local pending explicit push authorization) | Done & Verified (local quality gate and real GPU visual qualification; remote CI pending push) |
| M14.2 | UI/UX polish and functional alignment (Phase II) | `bafffdf`, `b8064f8`, `d4fe3ab`, `e357969`, `055f6f5`, `605f93b`, `4cffa8d`, `f08d397`, `a975882`, `883745e`, `98cc651`, `95a0ede`, `34edd05` | Bundle Inter v4.1 fonts and extend Obsidian tokens; 46 outline SVG icons and Obsidian control primitives; 44px header / 44px outline nav rail / 30px status bar / 32px pane headers; DOM ladder depth bars and Time & Sales polish; Footprint/Comparison/ladder-spread alignment; News Tracker compact table and GEX Options 4-KPI histogram; main-window Settings Page (10 categories, non-serialized `SettingsPageState`, preserves active workspace); unified secondary modals/Debug Terminal/Command Palette/Add View; GEX VWAP pill clearance, legend chip, and Obsidian tooltips; ladder depth routing and Binance rate-limit/cooldown hardening | Local 14-command gate on `34edd05` passed (795 default / 774 all-features, 0 failed, 6 doctests, 9+27 indicators; standalone cache 32/32, gex 47/47, `workspace_architecture` 3/3); all 13 commits APPROVED after AGY review (`REQUEST_CHANGES` fixed first on M14.2D-2, M14.2E-3, M14.2H); AGY real-GPU wgpu headless visual verification passed 25 RTX 5070 renders (Full Workspace 1280×720/1920×1080/2560×1440/3840×2160, 125%/150% DPI, Classic, Custom, Settings Page General/Appearance/Network, secondary surfaces, all 7 GEX overlay modes/palettes/states); `Cargo.lock` diff `f8783a0..34edd05` empty and `indicator-engine/` + indicator sources unchanged; saved-state v1, `market.redb` schema 3, `gex_option_chain_v1.json` schema 1 preserved and Settings Page state not serialized; branch local and remote `Refactor CI` pending push; interactive manual GUI and live API runtime verification pending human execution | Done & Verified (local quality gate and real GPU visual verification; remote CI pending push) |
| M14.2L–N | Appearance palette gallery and theme system simplification (Phase II) | `d8fa09d`, `5a964fd`, `86f77ae` | Responsive 24-theme palette gallery in Settings Page Appearance (3/2/1 columns, 8-swatch `UiTokens` previews, active badge, keyboard navigation); removal of the custom theme editor (`src/modal/theme_editor.rs`, `ThemeEditor`, `Menu::ThemeEditor`, embedded Custom Palette Editor, `Theme Editor` Command Palette command replaced by `Appearance` opening `SettingsCategory::Appearance`) with legacy custom themes falling back to `FlowDepth Obsidian`; shared `src/widget/color_picker.rs` preserved; simplified `SerTheme` (`{ name }`) and expanded 24-theme contrast and gallery regression tests | Local 14-command gate on `86f77ae` passed (807 default / 786 all-features, 0 failed, 6 doctests, 9+27 indicators; standalone cache 32/32, gex 47/47, `workspace_architecture` 3/3); M14.2L `REQUEST_CHANGES` fixed first on `clippy::clone_on_copy`, card height `98->90` / gap `12->10`, and focus-state hygiene, then `APPROVED`; M14.2M and M14.2N `APPROVED` first pass; AGY real-GPU wgpu headless visual verification passed 31 RTX 5070 renders (18 `render_m14_2_visual_snapshots` including 7 Appearance gallery renders and the updated Command Palette showing `Appearance`, plus 13 `render_m14_1_visual_qualification_snapshots`); `git diff 2b99716..86f77ae -- Cargo.lock indicator-engine/ data/indicators/sources indicators/sources` empty; saved-state v1, `market.redb` schema 3, `gex_option_chain_v1.json` schema 1, and non-serialized `SettingsPageState` (including `focused_theme_index`) preserved; branch local and remote `Refactor CI` pending push; interactive manual GUI and live API runtime verification pending human execution | Done & Verified (local quality gate and real GPU visual verification; remote CI pending push) |

## Milestone 1 — detailed checklist (Done & Verified)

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

## Milestone 2 — detailed checklist (Done & Verified)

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

## Milestone 3 — detailed checklist (Done & Verified)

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

## Milestone 4 — detailed checklist (Done & Verified)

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

## Milestone 5 — detailed checklist (Done & Verified)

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

## Milestone 6 — detailed checklist (Done & Verified)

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

## Milestone 7 — detailed checklist (Done & Verified)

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

### Milestone 8 — detailed checklist (Done & Verified)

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

### Milestone 9 — detailed checklist (Done & Verified)

- [x] **M9A Done & Verified** — approved remediation commits on `refactor/enterprise-reengineering`:
  - [x] `04cc9d8` `fix(dashboard): canonicalize market-data routing, store identity, and watermarks`
  - [x] `42e4928` `fix(cache): bound persistent cache worker resources, epoch gating, and async GEX cache I/O`
  - [x] `37ca5fd` `fix(gex): harden persistence epochs, async invalidation, and atomic replacement`
  - [x] `7f08286` `fix(heatmap): preserve depth history across pause overflow with explicit discontinuities and bounded replay`
  - [x] `406c283` `docs(roadmap): record verified M9A completion and updated upstream reference`
- [x] Complete the 11-command workspace quality gate with `RUSTFLAGS="-D warnings"` in default and `--all-features` configurations: 631 passed, 0 failed, 11 ignored; 6 doctests; 9 core + 27 catalog `.ind` sources; `Cargo.lock` and `indicator-engine/` unchanged.
- [x] **M9B — End-to-end market-data backpressure (Done & Verified):** bounded WS channel priority/coalescing/resync policy in `exchange/src/adapter/ws.rs`; critical control/state events remain distinct from high-rate coalescible depth/trade events; drops signal gaps or resync instead of silent desynchronization; deterministic concurrency tests pass under both default features and `--all-features`. Commits: `75f18ce` `feat(exchange): enforce bounded WS transport and event-aware backpressure`; `4ca47d4` `fix(dashboard): propagate orderflow gaps and depth discontinuities downstream`.
- [x] **M9C — Release and replay benchmarks (Done & Verified):** re-ran existing `exchange` and `data` release benchmarks; added end-to-end `TickerStore` + `StreamIndex` routing + depth/trade/kline bursts + GEX replay benchmarks with median/p95/p99 latency, throughput, frame-budget impact and memory footprint; recorded in [BENCHMARKS.md](BENCHMARKS.md) with the `origin/develop` (`af06eb9`) comparison and regression thresholds. Commits: `2cd9e24` `perf(bench): add deterministic end-to-end replay, backpressure, and saturation benchmarks`; `3a8bde7` `docs(benchmarks): record M9C replay benchmarks, develop comparison, and thresholds`.
- [x] **M9 Done & Verified** — commits `04cc9d8`, `42e4928`, `37ca5fd`, `7f08286`, `406c283`, `75f18ce`, `4ca47d4`, `2cd9e24`, `3a8bde7`; M9A, M9B and M9C verified.

### Milestone 10 — detailed checklist (Done & Verified)

- [x] Perform fresh discovery across the post-M8/M9A codebase (`data/src/store/`, `src/docking/`, `src/widget/chart/`, `src/screen/dashboard/pane.rs`, `src/connector/fetcher.rs`, `exchange/src/adapter/hub/*`).
- [x] **M10-1 (M10B) `4e91140`** `refactor(dashboard): extract reconnect backfill state and policies into dashboard::backfill`.
- [x] **M10-2 (M10D) `f37d22b`** `refactor(fetcher): extract diagnostic formatters and pure fetch policies into submodules`.
- [x] **M10-3 (M10C) `f3e989b`** `refactor(charts): extract volume bubbles overlay from kline into kline::overlay::bubbles`.
- [x] **M10-4 (CI + M10E + M10F) `15453b9`, `49fd1e3`** `ci(quality): add cross-platform quality-only workflow for refactor branches`; `refactor(exchange): share OI limit helper and verify indicator catalog invariants`.
- [x] Preserve contracts and upstream mergeability; the final local 11-command gate is verified on `49fd1e3` (details in M11 and [RELEASE_CHECKLIST.md](RELEASE_CHECKLIST.md)).
- [x] Update [ARCHITECTURE.md](ARCHITECTURE.md), [ADR.md](ADR.md), [BENCHMARKS.md](BENCHMARKS.md), [UPSTREAM.md](UPSTREAM.md) and this roadmap for Phase II.

### Milestone 11 — detailed checklist (Done & Verified — automated qualification; manual GUI smoke test pending human execution)

- [x] Update [ARCHITECTURE.md](ARCHITECTURE.md), [ADR.md](ADR.md), [BENCHMARKS.md](BENCHMARKS.md), [UPSTREAM.md](UPSTREAM.md), [RELEASE_CHECKLIST.md](RELEASE_CHECKLIST.md) and this roadmap (committed with `495b6f1` and `88a45dd`).
- [x] Re-run the isolated `git merge-tree --write-tree` simulation against `upstream/main` at `1db6b67` (tag `v0.9.1`) and refresh [UPSTREAM.md](UPSTREAM.md): 116 conflicting paths / 118 notices vs `origin/develop` 113 / 115, +3 content conflicts, zero removed.
- [x] Verify automated compatibility with `origin/develop` (`af06eb9`): `Cargo.lock` and `indicator-engine/` diffs are empty; saved-state v1, `market.redb` schema 3 / `FSCACHE1`, `gex_option_chain_v1.json` schema 1, template v1 and indicator catalog v1 preserved; see [RELEASE_CHECKLIST.md](RELEASE_CHECKLIST.md).
- [x] Verify default-features and `--all-features` builds locally on Windows x64 and run the complete 11-command CI quality gate on `49fd1e3` (`rustc 1.95.0`, `RUSTFLAGS="-D warnings"`): fmt/check/clippy passed; default tests 659 passed / 0 failed / 13 ignored; all-features tests 647 passed / 0 failed / 12 ignored; doctests 6 passed / 0 failed in both configs; indicator sources 9/9 core + 27/27 catalog.
- [x] Finalize release checklist and runbooks in [RELEASE_CHECKLIST.md](RELEASE_CHECKLIST.md), including the AGY review log, telemetry playbook and isolated-data test steps.
- [x] Push and run the remote Linux (`ubuntu-latest`), macOS (`macos-15-intel`), and Windows (`windows-latest`) runners in `.github/workflows/refactor-ci.yml`: final post-M11.1 `Refactor CI` run `52123977769` on `36b4a35` passed all three (including non-Windows compilation of docking guards and multi-platform release checks).
- [ ] Optional manual GUI smoke test with isolated `FLOWSURFACE_DATA_PATH` still requires human execution (GUI not launched per `AGENTS.md`).
- [ ] Remove or archive root `TODO.md` before the final PR if not meant to stay.

### Milestone 11.1 — detailed checklist (Done & Verified — automated cross-platform qualification; manual GUI smoke test pending human execution)

- [x] **Task 1 — `ea8ae11` `docs(todo): add M11.1 stabilization tracking section`; `b75b742` `fix(app): guard Windows-only Arc import in layout_window`** — verified green on Linux `ubuntu-latest`, macOS `macos-15-intel`, Windows `windows-latest` (`Refactor CI` run `52102695781`).
- [x] **Task 2 — `c2d2a46` `fix(exchange): enforce genuinely bounded websocket event queues`** — strict `queue.len() <= slot_capacity`, bounded `BookDelta` levels/truncated disconnect reasons, lossless flap/quality compaction, `capacity_waker` + `send_critical_async`, bounded connected critical wait preserving heartbeat liveness.
- [x] **Task 3 — `fcf104f` `fix(binance): isolate multi-market raw orderflow trade batches and gaps`** — per-ticker `TradeAdapter` buffering with global cap and isolated shedding/gap markers, zero-alloc homogeneous fast path + mixed-batch per-ticker partitioning in `ws.rs`, guaranteed multi-market `Reconnect` delivery.
- [x] **Task 4 — `64ef482` `fix(gex): track async cache load states and recover from transient failures`** — typed `CacheReadError`, `CacheLoadState` (`NotRequested`/`Loading`/`Loaded`/`LoadedEmpty`/`TemporaryFailure`), bounded exponential backoff retries from `take_cache_load_requests(now)`, stale-epoch/invalidation protection.
- [x] **Task 5 — `4078fa9` `fix(cache): add bounded explicit shutdown and restart flush for cache worker`** — `shutdown_with_timeout` + `flush_with_timeout` on `CACHE_WORKER`, `CACHE_WORKER_SHUTDOWN_TIMEOUT = 3s`, wired on exit, restart, startup exit, and post-`daemon.run()`.
- [x] **Task 6 — `e13d330` `fix(heatmap): propagate depth coalescing and resync discontinuities end-to-end`** — `Event::DepthDiscontinuous` (`Coalesced`/`Resynced`), `DepthSyncMachine::take_resynced`, `TickerStore::mark_depth_discontinuity`, `ShaderHeatmap`/`GridRing` gap-column clearing, `market_streams_disconnected` marking both `Heatmap` and `ShaderHeatmap`.
- [x] **Task 7 — `3d63d7c` `perf(bench): add persistent-instance sustained-session soak benchmarks`** — persistent-instance soak in `data/benches/e2e_replay.rs` and `src/bench_replay.rs` + `TickerStore::approx_bytes`.
- [x] Local 11-command quality gate on `3d63d7c` (Windows x64, `rustc 1.95.0`, `RUSTFLAGS="-D warnings"`): fmt/check/clippy PASS; 688 default tests passed (13 ignored); 667 all-features tests passed (12 ignored); 6 doctests; 9/9 core + 27/27 catalog `.ind` sources; `Cargo.lock` and `indicator-engine/` unchanged vs `af06eb9`.
- [x] **Qualification follow-ups** — `4ce0429` `ci(develop): run default-features clippy, tests, and doctests on develop PRs` (adds default-features Clippy, tests, and doctests to the `quality` job so PRs targeting `develop` run all bounded WebSocket tests); `495b6f1` `docs(benchmarks): record M11.1 persistent soak and interleaved A/B results`; `88a45dd` `docs(architecture): update roadmap, checklist, ADRs, architecture, and upstream report for M11.1`; `36b4a35` `test(cache): synchronize reservation check in panic shutdown test` (fixes the Windows test race from run `52121581603`).
- [x] **Task 8 — final qualification gate, final post-M11.1 cross-platform `Refactor CI` run, and M11.1 qualification report** — local 11-command quality gate passed on `3d63d7c` (688 default / 667 all-features / 6 doctests / 9+27 indicators); final post-M11.1 `Refactor CI` run `52123977769` on `36b4a35` passed on Linux `ubuntu-latest` (job `161175096478`, 5m51s), macOS `macos-15-intel` (job `161175096281`, 15m22s), and Windows `windows-latest` (job `161175096590`, 16m38s). Manual GUI smoke test still requires human execution per `AGENTS.md`.

### Milestone 12 — detailed checklist — Done & Verified (automated cross-platform qualification; manual GUI smoke test pending human execution)

Freebuff persistent conversation IDs are listed in [TODO.md](../../TODO.md) and [RELEASE_CHECKLIST.md](RELEASE_CHECKLIST.md) section 3.

- [x] **M12A — `628e691` `docs(todo): add evidence-based M12 architectural decomposition roadmap`** — `APPROVED` (first pass); evidence-based baseline hotspot table, secondary hotspot verdict, scope exclusions, and atomic M12 checklist added to [TODO.md](../../TODO.md).
- [x] **M12C-0 — `7ed758a` `fix(cache): distinguish storage, corrupt, and missing GEX cache reads`** — `APPROVED` (first pass); typed cache read outcomes, no silent `.ok().flatten()`, storage/corrupt/missing/worker-error regression tests (`32/32` cache + `104/104` gex).
- [x] **M12B1 — `4413e44` `refactor(exchange): extract ws event queue, raw frame queue, and tests`** — `APPROVED` (first pass); default and `--all-features` tests passed.
- [x] **M12B2 — `1e6ce6f` `refactor(exchange): extract ws heartbeat, transport, and session lifecycle`** — `APPROVED` (first pass); default and `--all-features` tests passed.
- [x] **M12C1 — `c6b35d9` `refactor(cache): extract persistent cache error, codec, and coverage modules`** — `APPROVED` (first pass).
- [x] **M12C2 — `8d311ff` `refactor(cache): extract persistent cache worker, database, gex store, and tests`** — `APPROVED` (first pass).
- [x] **M12D1 — `588d2bb` `refactor(dashboard): extract GEX sync and liquidity reconciliation into dashboard::gex`** — `APPROVED` (first pass).
- [x] **M12D2 — `66e029b` `refactor(dashboard): extract market-data ingestion and trade fetch tracker`** — `APPROVED` (first pass).
- [x] **M12D3 — `1f248d1` `refactor(dashboard): extract popout docking and layout lifecycle modules`** — `APPROVED` (first pass).
- [x] **M12E1 — `db7002f` `refactor(pane): extract pane content model and GEX asset helpers`** — `APPROVED` (first pass).
- [x] **M12E2 — `35f21a8` `refactor(pane): extract pane view rendering and controls`** — `APPROVED` (first pass).
- [x] **M12E3 — `4ac47c1` `refactor(pane): separate pane setup, stream planning, and event handling`** — `REQUEST_CHANGES` (`clippy::question_mark` in `pane/update.rs:606`) -> `APPROVED`.
- [x] **M12F1 — `5ad5f63` `refactor(gex): extract failure backoff, proxy, and derive state owners`** — `APPROVED` after wiring completion.
- [x] **M12F2 — `a96f98d` `refactor(gex): extract chain, quantwheel, and cache-load state owners`** — `APPROVED` (first pass).
- [x] **M12G1 — `8f8a9d2` `refactor(fetcher): extract fetch types and request handler state`** — `APPROVED` (first pass); checkpoint `Refactor CI` run `52342082838` passed Linux, macOS, and Windows.
- [x] **M12G2 — `f05598e` `refactor(fetcher): separate request admission and domain fetch tasks`** — `REQUEST_CHANGES` (`clippy::ptr_arg` in `trades.rs` + `clippy::items_after_test_module` in `kline.rs`) -> `APPROVED`.
- [x] **M12H1 — `5e0797d` `refactor(charts): separate kline state transitions and fetch planning`** — `APPROVED` (first pass).
- [x] **M12H2 — `b614e73` `refactor(charts): separate kline canvas rendering into kline::render`** — `REQUEST_CHANGES` (`clippy::needless_bool` in `kline/render.rs:540`) -> `APPROVED`.
- [x] **M12H3 — `621bf7d` `refactor(charts): separate heatmap state machine from canvas rendering`** — `APPROVED` (first pass).
- [x] **M12I1 — `3b33c9c` `refactor(app): group window, docking, and workspace state ownership`** — `REQUEST_CHANGES` (`clippy::derivable_impls` on `DockingState`) -> `APPROVED`.
- [x] **M12I2 — `20e3248` `refactor(app): group market, gex, and modal state and narrow handlers`** — `APPROVED` (first pass).
- [x] **M12J1 — `8932952` `refactor(workspace): tighten visibility, deduplicate chart helpers, and clean stale allows`** — `APPROVED` (first pass); full 11-command local gate, release benchmarks, and persistent soak comparison passed/recorded.
- [x] **Local qualification on `8932952` (Windows x64, `rustc 1.95.0`, `RUSTFLAGS="-D warnings"`):** fmt/check/clippy passed in default and `--all-features`; default tests 694 passed / 0 failed / 13 ignored (+6 M12C-0 regression tests vs M11.1's 688); all-features tests 673 passed / 0 failed / 12 ignored (+6 vs M11.1's 667); doctests 6 passed / 0 failed in both configs; indicator CLI 9/9 core + 27/27 catalog `.ind` sources passed. Benchmarks/soak results recorded in [BENCHMARKS.md](BENCHMARKS.md).
- [x] **Compatibility invariants:** `Cargo.lock`, `indicator-engine/`, `data/indicators/sources`, and `indicators/sources` unchanged vs `origin/develop` (`af06eb9`); saved-state v1, `market.redb` schema 3 / `FSCACHE1`, `gex_option_chain_v1.json` schema 1, template v1, and indicator catalog v1 preserved; upstream merge-tree at `8932952` vs `upstream/main` (`1db6b67`) stays 116 conflicting paths / 118 notices vs `origin/develop` 113 / 115 (+3, zero new conflicts by M12); see [UPSTREAM.md](UPSTREAM.md).
- [x] **Cross-platform checkpoint:** `Refactor CI` run `52342082838` on `8f8a9d2` (through M12G1) passed Linux `ubuntu-latest`, macOS `macos-15-intel`, and Windows `windows-latest`.
- [x] **Final M12 cross-platform CI — Linux and Windows:** `Refactor CI` run `52361919885` on `8932952` passed `ubuntu-latest` (job `161955794319`, 5m15s) and `windows-latest` (job `161955793693`, 9m58s).
- [x] **Final M12 cross-platform CI — macOS:** `Refactor CI` run `52361919885` on `8932952` passed `macos-15-intel` (job `161955794350`, 15m01s).
- [x] **M12K documentation and final qualification — Done & Verified (automated cross-platform qualification; manual GUI smoke test pending human execution):** synchronized [ARCHITECTURE.md](ARCHITECTURE.md), [BENCHMARKS.md](BENCHMARKS.md), [ADR.md](ADR.md) (ADR-16), [UPSTREAM.md](UPSTREAM.md), [RELEASE_CHECKLIST.md](RELEASE_CHECKLIST.md), [ROADMAP.md](ROADMAP.md), and [TODO.md](../../TODO.md) (committed in `00afd48`); final M12 `Refactor CI` run `52361919885` passed Linux, macOS, and Windows; manual GUI smoke test still requires human execution per `AGENTS.md`.

### Milestone 13 — detailed checklist — Done & Verified (automated cross-platform qualification; manual GUI smoke test pending human execution)

Freebuff persistent conversation IDs: `2026-12-28T19-36-12.881Z` (M13A–M13D); `2026-12-28T20-42-21.214Z` (M13E, M13F docs)

M13 extracted `flowsurface-cache` (`cache/`) and `flowsurface-gex` (`gex/`) as workspace crates behind pure compatibility facades. The conditional `flowsurface-connector` candidate (or folding `market`/`iceberg` into `data`) and the explicitly keep-in-place paths (`ws/*`, `dashboard/{stream_index,backfill}.rs`, `pane/*`, `kline/*`, `heatmap/*`, `app/*`) were not extracted in M13.

- [x] **M13A — read-only baseline and dependency discovery (no commit)** — `APPROVED`; 3-round strictly interleaved A/B benchmarks (M11.1 `3d63d7c` vs M12 `8932952`) proved all 6 previously reported discrepancies converge within host noise (−0.49% to +3.91% median-of-3) with identical soak/queue/memory invariants; verified transitive `iced_core` dependency through `flowsurface-data`.
- [x] **M13B — `c3f8276` `refactor(cache): extract flowsurface-cache workspace crate`** — `APPROVED` (first pass); `cache/` with `lib,codec,coverage,database,error,gex,worker,tests`; single authoritative owner of `CACHE`, `CACHE_EPOCH`, `CACHE_WORKER`, `market.redb` schema 3 / `FSCACHE1`; opt-in `test-support` feature (`#[doc(hidden)]`); pure re-export facade in `src/connector/persistent_cache.rs` (20 lines, pruned to 14 lines in M13C); `redb`, `bincode`, `tokio` promoted to `[workspace.dependencies]`; direct `redb`/`bincode` removed from root binary; 32/32 standalone tests.
- [x] **M13C — `dfc88d4` `refactor(gex): extract flowsurface-gex workspace crate`** — `APPROVED` (first pass); `gex/` with `lib,coordinator,coordinator/{cache_load,chain,derive,failure,proxy,quantwheel},fetch,persistence,tests`; reuses `flowsurface-cache` and `flowsurface-data`; owns `GexDataCoordinator`, provider state owners, `gex_option_chain_v1.json` schema 1 atomic writer, `GEX_WRITER`, `NEXT_PERSISTENCE_OWNER`, `NEXT_PERSISTENCE_EPOCH`, `TEMP_FILE_SEQUENCE`; pure 8-line re-export facade in `src/connector/gex.rs`; 47/47 standalone tests.
- [x] **M13D — `fb6b6d3` `refactor(workspace): narrow cache and gex public APIs`** — `APPROVED` (first pass); narrowed `MarketDataCache::clear_all` to `pub(super)`, narrowed `GexDataCoordinator::new` and internal fetch/persistence fields/constants to `pub(crate)`, moved test-only coordinator/persistence methods to `#[cfg(test)]`, removed dead `quantwheel_expiry_filter`; verified default and `--all-features` feature propagation (`unbounded-channel`, `test-support`, `debug`).
- [x] **M13E — `6ca3a05` `test(architecture): enforce M13 workspace dependency and facade invariants`** — `APPROVED` (first pass); added zero-new-dependency root integration test `tests/workspace_architecture.rs` with 3 tests (`workspace_dependency_boundaries_and_acyclicity`, `compatibility_facades_contain_no_duplicated_implementation`, `extracted_crates_keep_internal_modules_and_singletons_private`).
- [x] **Local qualification on `6ca3a05` (Windows x64, `rustc 1.95.0`, `RUSTFLAGS="-D warnings"`):** 11-command workspace gate passed (697 default tests passed / 0 failed / 13 ignored; 676 all-features tests passed / 0 failed / 12 ignored; 6 doctests; 9/9 core + 27/27 catalog `.ind` sources; standalone `flowsurface-cache` 32/32 and `flowsurface-gex` 47/47 tests); release benchmarks, soak, and measured crate build times recorded in [BENCHMARKS.md](BENCHMARKS.md).
- [x] **Compatibility invariants:** `git diff 00afd48..6ca3a05 -- Cargo.lock` adds only the two new local workspace packages (`flowsurface-cache`, `flowsurface-gex`) and updates the `flowsurface` dependency list; zero external dependencies added, upgraded, or removed. `indicator-engine/`, `data/indicators/sources`, and `indicators/sources` are unchanged vs `origin/develop` (`af06eb9`); saved-state v1, `market.redb` schema 3 / `FSCACHE1`, `gex_option_chain_v1.json` schema 1, template v1, indicator catalog v1, and `FLOWSURFACE_DATA_PATH` preserved.
- [x] **Upstream merge-tree at `6ca3a05` vs `upstream/main` (`1db6b67`, tag `v0.9.1`):** merge tree OID `043008013d57c357bb840a9ffa253e485fa601b7`; 116 conflicting paths / 118 notices (60 content, 5 add/add, 51 modify/delete, 2 other) vs `origin/develop` `af06eb9` (113 / 115) and M12 `8932952` (116 / 118); zero new conflicts introduced by M13; `cache/`, `gex/`, and `tests/workspace_architecture.rs` do not conflict with `upstream/main`.
- [x] **M13 cross-platform CI (`Refactor CI` run `52382916696` on `6ca3a05`):** Linux `ubuntu-latest` (job `162037061709`, 8m12s) passed; Windows `windows-latest` (job `162037060907`, 15m03s) passed; macOS `macos-15-intel` (job `162037059193`, 16m18s) passed on its rerun after initial queued job `162027771508` was cancelled in the runner queue before starting any step; M13 is Done & Verified (automated cross-platform qualification; manual GUI smoke test pending human execution).
- [x] **M13F documentation synchronization:** 7 documentation files committed in `c7fa474` (`docs(architecture): synchronize M13 workspace docs, benchmarks, and green CI run 52382916696 [skip-ci]`).
- [ ] Optional manual GUI smoke test still requires human execution per `AGENTS.md`.

### Milestone 14 — Flowdepth Professional UI/UX Redesign — Done & Verified (automated cross-platform qualification; manual GUI smoke test pending human execution)

Freebuff persistent conversation IDs: `2026-12-28T22-09-34.046Z`, `2026-12-28T23-10-09.389Z`, `2026-12-29T00-16-21.630Z`, `2026-12-29T00-57-13.480Z`, `2026-12-29T01-13-56.667Z`, `2026-12-29T01-27-45.114Z`, `2026-12-29T01-45-04.362Z`, `2026-12-29T02-37-17.215Z` (M14A–M14J; M14J-2 docs)

Baseline: branch `refactor/enterprise-reengineering` at `c7fa474` (M13F documentation committed; M13 verified code commit `6ca3a05`). M14 code complete at `a16675f` with 16 atomic commits `c3bbcd7`..`a16675f` (M14A–M14I APPROVED; M14J qualification complete). Specification and synchronized implemented record: [UI_DESIGN_SYSTEM.md](UI_DESIGN_SYSTEM.md). AGY independent review log: [RELEASE_CHECKLIST.md](RELEASE_CHECKLIST.md) section 3.

- [x] **M14A-1 — `c3bbcd7` `docs(architecture): reconcile M13F commit and define M14 UI/UX design system and roadmap`** — `APPROVED` (first pass): reconciled M13F references, added the M14 milestone section and atomic checklist, and created `docs/architecture/UI_DESIGN_SYSTEM.md`; documentation-only.
- [x] **M14B-1 — `77b74d8` `feat(style): introduce FlowDepth Obsidian theme and UiTokens design system`** — `REQUEST_CHANGES` (`pane_background` focus washout, `startup_backdrop` transparency, `add_view_card` pressed contrast) -> `APPROVED`: FlowDepth Obsidian palette constants plus `default_theme()`/`legacy_flowsurface_theme()` in `data/src/config/theme.rs`, semantic `UiTokens::from_theme` in `src/style/tokens.rs` re-exported in `src/style.rs`.
- [x] **M14C-1 — `5a2edf6` `feat(layout): add four editable workspace presets`** — `APPROVED` (first pass): `WorkspacePreset::{ScalpingOrderFlow, MarketStructure, OptionsIntelligence, FullWorkspace}` in `src/layout/presets.rs`; presets never overwrite user layouts.
- [x] **M14C-2 — `c4dd24a` `feat(shell): add global header, data-health status bar, and Obsidian navigation rail`** — `APPROVED` (first pass): `src/screen/shell.rs` header and data-health status bar from real runtime state only; Obsidian navigation rail in `src/screen/dashboard/sidebar.rs`.
- [x] **M14D-1 — `3094ee2` `feat(shell): add keyboard-first Ctrl+K command palette`** — `REQUEST_CHANGES` (Iced `keyboard::listen().with(palette_open)` subscription keying + Windows `dock_receiver_active` guard) -> `APPROVED`: `CommandPalette` in `src/modal/command_palette.rs`.
- [x] **M14D-2 — `bc35585` `feat(pane): modernize pane headers, focus badges, linking pills, and status indicators`** — `APPROVED` (first pass): responsive pane headers, focus badges, linking pills, and status indicators.
- [x] **M14E-1 — `cc83fb6` `feat(charts): redesign candlestick, footprint, axes, and drawing toolbar`** — `APPROVED` (first pass): tokenized chart chrome, `Azeret Mono` figures, axes, footprint cells, and drawing toolbar.
- [x] **M14E-2 — `3ebadda` `feat(heatmap): add configurable liquidity palettes, shader scheme support, and Obsidian overlays`** — `REQUEST_CHANGES` (wire `HeatmapColorScheme` into `ParamsUniform.depth[3]` & `heatmap_tex.wgsl` for `AmberThermal` & `OceanContrast` GPU texture rendering) -> `APPROVED`: `HeatmapColorScheme::{ThemeSemantic, AmberThermal, OceanContrast}` in `data/src/chart/heatmap.rs`, scheme codes 0/1/2 in `scene/uniform.rs` and `heatmap_tex.wgsl`, and Obsidian overlays.
- [x] **M14F-1 — `80632c4` `feat(gex): add visualization modes, heatmap palette config, and contiguous temporal runs`** — `REQUEST_CHANGES` (`clippy::neg_cmp_op_on_partial_ord` in `zones.rs` + box `VisualConfig::Kline(Box<kline::Config>)` for `clippy::large_enum_variant`) -> `APPROVED`: `GexVisualizationMode`, `GexHeatmapPalette`, `GexHeatmapCellRun`, and `build_gex_heatmap_runs`.
- [x] **M14F-2 — `fdfec55` `feat(gex): implement GEX Exposure Heatmap overlay renderer, tooltips, and editor`** — `REQUEST_CHANGES` (gate `draw_gex_zone_cores` strictly to `GexVisualizationMode::Classic` to prevent foreground clash with `Zones` / `ExposureHeatmap`) -> `APPROVED`: layered renderer, `GexRenderCache`, cached merged runs, tooltips, and editor controls.
- [x] **M14G-1 — `264748f` `feat(panels): redesign DOM ladder and Time & Sales with Obsidian tokens`** — `APPROVED` (first pass): tokenized DOM ladder and Time & Sales with monospaced figures.
- [x] **M14G-2 — `b2e26ac` `feat(comparison): redesign comparison chart with Obsidian tokens and contrast-checked legends`** — `APPROVED` (first pass): tokenized comparison chart with shared contrast-checked legends.
- [x] **M14H-1 — `8e77277` `feat(gex): redesign standalone GEX options chart with Obsidian tokens and KPI hierarchy`** — `REQUEST_CHANGES` (fix duplicate `format!` arg & rustfmt) -> `APPROVED`: standalone GEX options chart tokenized with KPI hierarchy.
- [x] **M14H-2 — `8990731` `feat(panels): redesign News Tracker and Indicator Manager with Obsidian tokens`** — `APPROVED` (first pass): tokenized News Tracker and Indicator Manager.
- [x] **M14I-1 — `83ce6ee` `test(ui): add cross-resolution, legacy saved-state, and linked-pane verification suite`** — `APPROVED` (first pass): `src/ui_verification.rs` (4 tests: legacy saved-state v1/themes/Classic defaults, linked-market switch isolation, cross-resolution/DPI/themes/data states, GEX modes/presets).
- [x] **M14I-2 — `a16675f` `refactor(ui): consolidate contrast helpers, resolve workspace clippy lints, and align branding`** — `APPROVED` (first pass): shared `readable_text_on` in `src/style/tokens.rs` (re-exported in `src/style.rs`) replaced local contrast helpers; resolved workspace Clippy lints with zero new `#[allow(...)]`; aligned user-facing `Flowdepth` branding while keeping internal `flowsurface` identifiers.
- [x] **Local qualification on `a16675f` (Windows x64, `rustc 1.95.0`, `RUSTFLAGS="-D warnings"`, `--locked`):** 14-command workspace gate passed (fmt/check/clippy; 763 default tests passed / 0 failed / 13 ignored with breakdown `316 bin + 3 workspace_architecture + 32 flowsurface-cache + 169+15 flowsurface-data + 100+11 flowsurface-exchange + 47 flowsurface-gex + 65+5 flowsurface-indicator-engine`; 742 all-features tests passed / 0 failed / 12 ignored; 6 doctests each; 9/9 core + 27/27 catalog `.ind` sources; standalone `flowsurface-cache` 32/32 and `flowsurface-gex` 47/47; `workspace_architecture` 3/3); five release benchmark suites (`exchange/market_data`, `data/domain_hotpaths`, `data/e2e_replay`, `ws_backpressure_replay_benchmark`, `flowsurface` `bench_replay`) recorded in [BENCHMARKS.md](BENCHMARKS.md) with zero confirmed regressions.
- [x] **Compatibility invariants:** `git diff c7fa474..a16675f -- Cargo.lock` empty (zero dependency changes in M14; vs `origin/develop` still only the two M13 local packages); `git diff c7fa474..a16675f -- indicator-engine/ data/indicators/sources indicators/sources` empty; saved-state v1 (`GexVisualizationMode::Classic`, `HeatmapColorScheme::ThemeSemantic`, `"flowsurface"` -> `FlowDepth Obsidian` with `"Flowsurface Classic"` preset, `VisualConfig::Kline(Box<kline::Config>)` JSON-identical), `market.redb` schema 3 / `FSCACHE1`, `gex_option_chain_v1.json` schema 1, template v1, indicator catalog v1, and `FLOWSURFACE_DATA_PATH` preserved.
- [x] **Upstream merge-tree at `a16675f` vs `upstream/main` (`1db6b67`, tag `v0.9.1`):** merge tree OID `86c421bd8de7195b0d132af77369b9a678e81fce`; 117 conflicting paths / 119 notices (59 content, 5 add/add, 53 modify/delete, 2 other) vs `origin/develop` `af06eb9` (113 / 115) and M13 `6ca3a05` (116 / 118; +1 path/notice from M14 UI redesign touching shared upstream UI paths); new M14 files (`src/style/tokens.rs`, `src/layout/presets.rs`, `src/screen/shell.rs`, `src/modal/command_palette.rs`, `src/ui_verification.rs`, `docs/architecture/UI_DESIGN_SYSTEM.md`) do not conflict with `upstream/main`.
- [x] **M14 cross-platform CI (`Refactor CI` run `52429886641` on `a16675f`):** Linux `ubuntu-latest` (job `162186415149`, 12m03s) passed; Windows `windows-latest` (job `162186415314`, 12m46s) passed; macOS `macos-15-intel` (job `162186415429`, 18m04s) passed; M14 is Done & Verified (automated cross-platform qualification; manual GUI smoke test pending human execution).
- [x] **M14J documentation synchronization:** `TODO.md` and `docs/architecture/{ROADMAP,ARCHITECTURE,ADR,BENCHMARKS,UPSTREAM,RELEASE_CHECKLIST,UI_DESIGN_SYSTEM}.md` synchronized for verified code `a16675f`; AGY independent review log recorded in [RELEASE_CHECKLIST.md](RELEASE_CHECKLIST.md) section 3.
- [ ] Optional manual GUI smoke test still requires human execution per `AGENTS.md`.

### Milestone 14.1 — Visual Qualification & UI/UX Refinement — Done & Verified (local quality gate and real GPU visual qualification; remote CI pending push)

- **Baseline & commits:** M14 documentation HEAD `69c9064`; branch `refactor/enterprise-reengineering` at verified code `1ef9d40` with 8 atomic commits `cd34cc8`..`1ef9d40` (all APPROVED after AGY review). Specification and synchronized record: [UI_DESIGN_SYSTEM.md](UI_DESIGN_SYSTEM.md). AGY independent review log: [RELEASE_CHECKLIST.md](RELEASE_CHECKLIST.md) section 3.
- [x] **M14.1-1 — `cd34cc8` `fix(ui): clip workspace bounds, lower pane min size, and make GEX pane height-responsive`** — `APPROVED` after live GPU visual verification of 1280×720 header/split + compact GEX strike table.
- [x] **M14.1-2 — `7f4d889` `feat(shell): align 4-column Full Workspace preset, header, rail, and status bar to Obsidian target`** — `REQUEST_CHANGES` (unused `phase_label`) -> `APPROVED` after live 4-column 1920×1032 & 1280×720 visual verification.
- [x] **M14.1-3 — `79d53ae` `feat(pane): add component titles, neutral Obsidian controls, and centered starter view`** — `REQUEST_CHANGES` (inverted `modifier` polarity + narrow-pane header overlap) -> `APPROVED` after live v2 visual verification.
- [x] **M14.1-4 — `a5de2a9` `fix(modal): improve active-state contrast, preset discoverability, settings hierarchy, and palette alignment`** — `APPROVED` after live modal/settings/palette visual verification.
- [x] **M14.1-5 — `1e27ffa` `feat(panels): align Time & Sales, DOM ladder, GEX, comparison, news, and X-axis to Obsidian target`** — `REQUEST_CHANGES` (borrow + `clippy::needless_borrow` in `ticks.rs`) -> `APPROVED` after live 4-column visual verification.
- [x] **M14.1-6 — `0850375` `feat(gex): overhaul Exposure Heatmap thermal areas, tooltip sizing, and OHLC toolbar clearance`** — `REQUEST_CHANGES` (legend swatch spacing + dynamic tooltip width) -> `APPROVED` after live + 16-hour GPU headless visual verification.
- [x] **M14.1-7 — `658e065` `test(ui): add opt-in GPU headless visual qualification snapshots for GEX modes and HiDPI matrix`** — `APPROVED` after 13 RTX 5070 GPU headless renders verified.
- [x] **M14.1-8 — `1ef9d40` `test(ui): simplify ticker lookup in visual qualification helper`** — `APPROVED`; fixed `clippy::unnecessary_find_map` caught by workspace quality gate.
- [x] **Visual qualification evidence (real GPU rendering — Windows 11 Pro x64, NVIDIA GeForce RTX 5070, isolated `FLOWSURFACE_DATA_PATH`):** live release desktop executable audited across all 4 presets (`Full Workspace` 4-column 27%/28%/17%/28%, `Scalping / Order Flow`, `Market Structure`, `Options Intelligence`), all 8 view types (Liquidity Heatmap, Candlestick, Footprint, DOM/Ladder, Time & Sales, GEX Options, Market Comparison, News Tracker), modals (Settings, Layout Manager, Command Palette, Indicator Manager, Markets Drawer), maximize/restore, native popout window, and themes (`FlowDepth Obsidian`, `Classic`, `Light`, `Custom`); opt-in GPU headless verification (`cargo test --bin flowsurface --locked render_m14_1_visual_qualification_snapshots -- --ignored`) verified 13 real wgpu renders across all 3 GEX overlay modes (`Classic`, `Zones`, `ExposureHeatmap`) + both palettes (`Signed`, `ThermalIntensity`) on a 16-hour continuous multi-regime series with VWAP, Volume Bubbles, fading strike, honest 2-hour temporal gap, dashed active projection, dynamic-width hover tooltip, synthetic `Proxy` badge, and `Stale` suppression, plus Full Workspace at `2560×1440`, `3840×2160`, `1920×1080` at `125%` (`2400×1350`) and `150%` (`2880×1620`) DPI, `Classic`, and `Custom` themes. Live captures used 1920×1080 physical displays (`1920×1032` work area and `1280×720` resized); high-resolution/DPI variants were verified via real wgpu headless GPU rendering. Cross-platform remote `Refactor CI` for M14.1 has not yet been pushed; branch remains local pending explicit push authorization.
- [x] **Local qualification on `1ef9d40` (Windows x64, `rustc 1.95.0`, `RUSTFLAGS="-D warnings"`, `--locked`):** complete 14-command workspace gate passed — fmt; check workspace `--all-targets --locked` and `--all-features --locked`; clippy workspace `--all-targets --locked -- -D warnings` and `--all-features --locked -- -D warnings`; tests default **771 passed, 0 failed, 14 ignored**; tests all-features **750 passed, 0 failed, 13 ignored**; doctests **6 passed, 0 failed** each; indicator suites **9/9 core + 27/27 catalog** `.ind` sources; standalone `flowsurface-cache` **32 passed**, `flowsurface-gex` **47 passed**, `workspace_architecture` **3 passed**.
- [x] **Invariants:** `git diff 69c9064..HEAD -- Cargo.lock indicator-engine/ data/indicators/sources indicators/sources` empty; saved-state v1, `market.redb` schema 3, and `gex_option_chain_v1.json` schema 1 preserved.
- [ ] Remote cross-platform `Refactor CI` for the M14.1 commits is pending explicit push authorization; the branch remains local.

### Milestone 14.2 — UI/UX Polish & Functional Alignment — Done & Verified (local quality gate and real GPU visual verification; remote CI pending push)

- **Baseline & commits:** M14.1 documentation HEAD `f8783a0`; branch `refactor/enterprise-reengineering` at verified code `34edd05` with 13 atomic commits `bafffdf`..`34edd05` (all APPROVED after AGY review; `REQUEST_CHANGES` fixed first on M14.2D-2, M14.2E-3, and M14.2H). Specification and synchronized record: [UI_DESIGN_SYSTEM.md](UI_DESIGN_SYSTEM.md). AGY independent review log: [RELEASE_CHECKLIST.md](RELEASE_CHECKLIST.md) section 3.
- [x] **M14.2A — `bafffdf` `fix(runtime): route ladder depth cleanly and harden binance rate limiting`** — `APPROVED` (first pass): explicit `Ladder(_)` depth handling and uninitialized valid consumers in `src/screen/dashboard/ingestion.rs` (+4 tests), `DynamicBucket` UTC minute-window rollover and `Retry-After` 429/418 cooldowns in `exchange/src/adapter/limiter.rs` and `http.rs` (+7 tests), and process-wide Binance spot 429/418 cooldown gate in `src/chart/news/reaction.rs`.
- [x] **M14.2B — `b8064f8` `test(ui): populate all eight workspace views and secondary snapshots for M14.2`** — `APPROVED` (first pass): `NewsTracker::seed_visual_fixture`, tick-aligned depth/trades/footprint/comparison/news fixtures in `src/ui_verification.rs`, and opt-in GPU snapshot test `render_m14_2_visual_snapshots`.
- [x] **M14.2C-1 — `d4fe3ab` `feat(style): bundle Inter font and extend Obsidian semantic design tokens`** — `APPROVED` (first pass): bundled Inter v4.1 (SIL OFL 1.1, zero Cargo changes), `UI_FONT`/`UI_FONT_MEDIUM`/`UI_FONT_SEMIBOLD`/`UI_FONT_BOLD`, and extended `UiTokens`, `text_size`, and `sizing` in `src/style/tokens.rs`.
- [x] **M14.2C-2 — `e357969` `feat(style): add unified outline SVG icon system and Obsidian control primitives`** — `APPROVED` (first pass): `src/style/icons.rs` (46 uniform 20×20 outline SVG icons, cached handles) and `src/style/controls.rs` (button variants, inputs, pick_list + menu, checkbox, toggler, cards, badges, status dots); global Obsidian outlined `widget::pick_list`.
- [x] **M14.2D-1 — `055f6f5` `feat(shell): align global header, outline nav rail, and status bar to Obsidian target`** — `APPROVED` (GPU verified at 1920×1080 & 1280×720): rebuilt 44px Global Header, 44px outline SVG Navigation Rail, and 30px Bottom Status Bar.
- [x] **M14.2D-2 — `605f93b` `feat(pane): unify 32px Obsidian pane headers and outline action controls`** — `REQUEST_CHANGES` (`pane_grid::TitleBar::controls` hid narrow titles -> single-row clipped left title + right controls in `TitleBar::new` + 1px bottom divider) -> `APPROVED` (GPU verified at 1920×1080, 1280×720, and `render_gex_responsive_header`).
- [x] **M14.2E-1 — `4cffa8d` `feat(panels): overhaul DOM ladder depth bars and polish Time & Sales table`** — `APPROVED` (GPU verified): fixed P0 invisible DOM/Ladder depth bars from Iced `frame.with_clip`; clean 3-column `Bid | Price | Ask` layout, proportional depth bars, best bid/ask highlight, centered `Spread` bar, 26px imbalance/bid%/ask% footer; polished Time & Sales 22px Inter header + 16px tabular rows + compact `B`/`S` badges.
- [x] **M14.2E-2 — `f08d397` `feat(charts): align footprint table, comparison legend/pills, and ladder spread to Obsidian target`** — `APPROVED` (GPU verified): default Footprint preset `ClusterKind::Table`, `show_spread: true` in ladder presets, single-line Market Comparison legend + non-overlapping right-axis current-value pills, compacted Candlestick drawing toolbar.
- [x] **M14.2E-3 — `a975882` `feat(panels): redesign News Tracker compact table and GEX Options 4-KPI histogram`** — `REQUEST_CHANGES` (8px width polish on GEX 5-digit strike labels `68px` and News time column `86px`) -> `APPROVED` (GPU verified at 1920×1080, 1280×720, 2560×1440).
- [x] **M14.2F — `883745e` `feat(settings): add dedicated main-window Settings Page preserving active workspace`** — `APPROVED` (GPU verified): `src/screen/settings_page.rs` (non-serialized `SettingsPageState`, 240px left nav + scrollable content, 10 categories, search filter, `← Back to Workspace`, preserves active workspace/panes/subscriptions without touching `SavedState`).
- [x] **M14.2G — `98cc651` `feat(settings): integrate Appearance, Layouts, Network, and Audio into Settings Page`** — `APPROVED` (GPU verified across all 10 Settings Page categories, embedded Theme Editor (removed in M14.2M), embedded Network/Proxy/TradeFetch/QuantWheel, and SizeUnit restart badge).
- [x] **M14.2H — `95a0ede` `feat(ui): unify secondary modals, debug terminal, command palette, and add-view with Obsidian controls`** — `REQUEST_CHANGES` (vertical button label alignment in `confirm_dialog_container` + remove 5 dead legacy `style::button` helpers instead of `#[allow(dead_code)]`) -> `APPROVED` (GPU verified across Debug Terminal, Command Palette, Add View, Confirm Dialog).
- [x] **M14.2I — `34edd05` `feat(gex): refine overlay VWAP clearance, legend chip, and Obsidian tooltips`** — `APPROVED` (GPU verified across all 7 GEX overlay renders + 4K, 150% HiDPI, Classic, Custom): `VWAP` pill label clear of the projection/marker rail, `UI_FONT_MEDIUM`/`AZERET_MONO` legend chip with 1px `border_default` and `radius::SM`, `overlay_bg`/`border_strong` tooltips with Inter title + Azeret Mono figures and zero edge clipping.
- [x] **Visual verification honesty (AGY automated real-GPU wgpu headless verification — Windows 11 Pro x64, NVIDIA GeForce RTX 5070):** 25 renders across `render_m14_2_visual_snapshots` and `render_m14_1_visual_qualification_snapshots` using deterministic fixtures for Full Workspace `1280×720`, `1920×1080`, `2560×1440`, `3840×2160`, `125%`/`150%` DPI, `Classic`, `Custom`, Settings Page General/Appearance/Network, secondary surfaces Debug Terminal/Command Palette/Add View/Confirm Dialog, and all 7 GEX overlay modes/palettes/states. Interactive manual GUI smoke testing and live exchange API runtime verification remain pending explicit human execution (desktop GUI was not launched per `AGENTS.md`).
- [x] **Local qualification on `34edd05` (Windows x64, `rustc 1.95.0`, `RUSTFLAGS="-D warnings"`, `--locked`):** complete 14-command workspace gate passed — fmt/check/clippy default and `--all-features`; tests default **795 passed, 0 failed, 15 ignored** (+24 passed / +1 ignored vs M14.1's 771/14: `343 bin + 3 workspace_architecture + 32 flowsurface-cache + 169+15 flowsurface-data + 105+11 flowsurface-exchange + 47 flowsurface-gex + 65+5 flowsurface-indicator-engine`); tests all-features **774 passed, 0 failed, 14 ignored** (+24 / +1 vs M14.1's 750/13: `343 bin + 3 workspace_architecture + 32 flowsurface-cache + 169+15 flowsurface-data + 84+11 flowsurface-exchange + 47 flowsurface-gex + 65+5 flowsurface-indicator-engine`); doctests **6 passed, 0 failed** each; indicators **9/9 core + 27/27 catalog**; standalone `flowsurface-cache` **32 passed**, `flowsurface-gex` **47 passed**, `workspace_architecture` **3/3 passed**. New ignored opt-in test: `ui_verification::render_m14_2_visual_snapshots`.
- [x] **Compatibility invariants:** `git diff f8783a0..34edd05 -- Cargo.lock indicator-engine/ data/indicators/sources indicators/sources` empty; saved-state v1, `market.redb` schema 3, and `gex_option_chain_v1.json` schema 1 preserved; Settings Page state is never serialized into `saved-state.json`.
- [ ] Remote cross-platform `Refactor CI` for the M14.2 commits is pending explicit push authorization; the branch remains local. Interactive manual GUI smoke testing and live exchange API runtime verification remain pending human execution.

### Milestone 14.2L–N — Appearance Redesign & Theme System Simplification — Done & Verified (local quality gate and real GPU visual verification; remote CI pending push)

- **Baseline & commits:** M14.2 documentation HEAD `2b99716`; branch `refactor/enterprise-reengineering` at verified code `86f77ae` with 3 atomic commits `d8fa09d`..`86f77ae`. Freebuff persistent conversation IDs: `2026-12-30T13-43-47.440Z` (M14.2L initial); `2026-12-30T14-03-28.871Z` (M14.2L revision, M14.2M, M14.2N, docs). Specification and synchronized record: [UI_DESIGN_SYSTEM.md](UI_DESIGN_SYSTEM.md). AGY independent review log: [RELEASE_CHECKLIST.md](RELEASE_CHECKLIST.md) section 3.
- [x] **M14.2L (Task B) — `d8fa09d` `feat(settings): replace theme dropdown with responsive palette gallery`** — `REQUEST_CHANGES` (`clippy::clone_on_copy` on `Seed`, card height `98 -> 90` / gap `12 -> 10` optical density, `Message::Open` and `Message::ThemeSelected` focus-state hygiene) -> `APPROVED` (GPU verified): responsive card gallery for all 24 predefined themes in `src/screen/settings_page.rs` (`theme_gallery_columns`: 3 columns `>= 660 px`, 2 columns `>= 420 px`, 1 column `< 420 px`; `90 px` card height, `12 px` padding, `10 px` gap, `6 px` radius), full-card buttons with 8-swatch `UiTokens` preview (`26 px` height, `3 px` radius), active badge with `UiIcon::CheckCircle`, keyboard focus ring and navigation, immediate dashboard notification without recreating workspaces/charts/subscriptions.
- [x] **M14.2M (Task C) — `5a964fd` `refactor(theme): remove custom theme editor and fall back legacy custom themes to Obsidian`** — `APPROVED` (first pass; GPU verified across 7 Appearance renders: Obsidian + focus ring, Light, Tokyo Night, 1280×720, 960×720 2-col, 760×720 1-col, 125% DPI): removed `src/modal/theme_editor.rs`, `ThemeEditor`, `Menu::ThemeEditor`, embedded Custom Palette Editor, and `Theme Editor` Command Palette command (replaced by `Appearance` opening `SettingsCategory::Appearance`); legacy `"custom"`, `{"name":"custom"}`, and `{"name":"custom","palette":...}` payloads deserialize cleanly to `FlowDepth Obsidian`; shared `src/widget/color_picker.rs` preserved.
- [x] **M14.2N (Task D-1) — `86f77ae` `refactor(theme): simplify theme serialization and expand palette gallery tests`** — `APPROVED` (first pass): `SerTheme` simplified to `{ name: String }`, unused `from_hsv_degrees` removed, legacy unknown-palette payload case added, 24-theme contrast invariant test added in `src/style/tokens.rs`, and gallery single-match/legacy-search/`color_picker` regression test added in `src/screen/settings_page.rs`.
- [x] **Local qualification on `86f77ae` (Windows x64, `rustc 1.95.0`, `RUSTFLAGS="-D warnings"`, `--locked`):** complete 14-command workspace gate passed — fmt/check/clippy default and `--all-features` (zero warnings, zero new `#[allow(...)]`); tests default **807 passed, 0 failed, 15 ignored** (+12 vs `34edd05`'s 795: `352 bin + 3 workspace_architecture + 32 flowsurface-cache + 172+15 flowsurface-data + 105+11 flowsurface-exchange + 47 flowsurface-gex + 65+5 flowsurface-indicator-engine`); tests all-features **786 passed, 0 failed, 14 ignored** (+12 vs `34edd05`'s 774: `352 bin + 3 workspace_architecture + 32 flowsurface-cache + 172+15 flowsurface-data + 84+11 flowsurface-exchange + 47 flowsurface-gex + 65+5 flowsurface-indicator-engine`); doctests **6 passed, 0 failed** each; indicators **9/9 core + 27/27 catalog**; standalone `flowsurface-cache` **32 passed**, `flowsurface-gex` **47 passed**, `workspace_architecture` **3/3 passed**.
- [x] **Compatibility invariants:** `git diff 2b99716..86f77ae -- Cargo.lock indicator-engine/ data/indicators/sources indicators/sources` empty; saved-state v1, `market.redb` schema 3, and `gex_option_chain_v1.json` schema 1 preserved; Settings Page state (including `focused_theme_index`) is never serialized into `saved-state.json`.
- [x] **Visual verification honesty (AGY automated real-GPU wgpu headless verification — Windows 11 Pro x64, NVIDIA GeForce RTX 5070):** **31 renders passed** across `render_m14_2_visual_snapshots` (18 renders, including 7 Appearance gallery renders: Obsidian + keyboard focus ring, Light, and Tokyo Night at `1920×1080`, `1280×720`, `960×720` 2-column, `760×720` 1-column, and `1920×1080` at `125%` DPI; plus the updated Command Palette showing `Appearance`) and `render_m14_1_visual_qualification_snapshots` (13 renders, including `full_light_1920x1080` and all 7 GEX overlay modes/palettes/states) using deterministic fixtures. These are automated real-GPU wgpu headless renders against deterministic fixtures, distinct from interactive manual GUI smoke testing and live exchange API runtime verification (desktop GUI not launched per `AGENTS.md`), which remain pending explicit human execution.
- [ ] Remote cross-platform `Refactor CI` for the M14.2L–N commits is pending explicit push authorization; the branch remains local (not pushed/merged/released). Interactive manual GUI smoke testing and live exchange API runtime verification remain pending human execution.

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
| D22 | 2026-12-28 | Extract `flowsurface-cache` (`cache/`) and `flowsurface-gex` (`gex/`) as workspace crates behind pure compatibility facades; gate test hooks behind an opt-in `test-support` feature enabled only in dev-dependencies; keep `Cargo.lock` external dependencies unchanged | Compiler-enforced boundaries, single-authority cache/GEX statics and workers, private crate internals, headless crate tests, and 7.3x/4.8x faster incremental cache/GEX test builds without new external dependencies or new upstream conflicts |
| D23 | 2026-12-29 | Adopt FlowDepth Obsidian as the default dark theme with `UiTokens::from_theme` semantic tokens derived from any Iced theme; share `readable_text_on(background, preferred, min_contrast)` for contrast-checked text; keep `Classic` GEX and `ThemeSemantic` heatmap defaults, legacy `"flowsurface"` saved theme, `VisualConfig::Kline(Box<kline::Config>)`, and all persistence formats backward-compatible | Provides a cohesive default palette, readable contrast across themes, and non-color-only state cues without adding dependencies or changing persistence contracts |

## Open questions and follow-ups

- Post-M7: regression thresholds are defined in [BENCHMARKS.md](BENCHMARKS.md) from M9C measurements; automate the +30% median alert in CI.
- M11.1: automated qualification is complete — final post-M11.1 `Refactor CI` run `52123977769` on `36b4a35` passed on Linux, macOS, and Windows; optional manual GUI smoke test remains pending human execution per `AGENTS.md`.
- M11: decide whether to remove or archive root `TODO.md` before the final PR.
- M11: optional manual GUI smoke test with isolated `FLOWSURFACE_DATA_PATH` still requires human execution (not launched per `AGENTS.md`).
- Upstream onboarding: resolve the 113 pre-existing merge-tree conflicts from `origin/develop` (`af06eb9`) plus the 3 added content conflicts documented in [UPSTREAM.md](UPSTREAM.md) against `upstream/main` at `1db6b67` (tag `v0.9.1`).
- Post-M7: port upstream `KlineChart` rewrite features (presets, catalog browser, multi-ticker Time and Sales, shader heatmap studies) and add fuzz/property-test suites.
- Post-M9A: validate native popout docking/redocking paths and non-Windows builds.
- Post-M9A: upstream `af06eb9` has no `Deferred<T>` type; revisit if upstream adds one.
- M13: macOS `Refactor CI` rerun verified for run `52382916696` on `6ca3a05` (job `162037059193`, 16m18s; Linux, Windows, and macOS all passed); M13 documentation pack synchronized in `c7fa474`.
- M14: automated qualification is complete on `a16675f` (`Refactor CI` run `52429886641`); optional human GUI smoke test remains pending per `AGENTS.md`.
- M14.1: local 14-command gate and real GPU visual qualification are complete on `1ef9d40` (live release executable on Windows 11 Pro x64 / NVIDIA RTX 5070 + 13 real wgpu headless renders); cross-platform `Refactor CI` for M14.1 has not been pushed because the branch remains local pending explicit push authorization.
- Post-M13: conditional extraction candidates (`flowsurface-connector` or folding `market`/`iceberg` into `data`) were not part of M13; they remain design options.
- M14.2: local 14-command gate and AGY real-GPU wgpu headless visual verification (25 renders) are complete on `34edd05`; interactive manual GUI smoke testing and live exchange API runtime verification remain pending human execution, and remote `Refactor CI` is pending push because the branch remains local.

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
- 2026-12-26 — M9A done & verified: approved commits `04cc9d8`, `42e4928`, `37ca5fd`,
  `7f08286` passed the 11-command workspace quality gate with `RUSTFLAGS="-D warnings"`
  in default and `--all-features` (631 passed, 0 failed, 11 ignored; 6 doctests; 9 core +
  27 catalog `.ind` sources; `Cargo.lock` and `indicator-engine/` unchanged). M9 is In
  progress: M9B end-to-end market-data backpressure next, then M9C release and replay
  benchmarks; M10 deep architectural re-engineering; M11 final qualification and upstream
  compatibility against `upstream/main` at `1db6b67` (tag `v0.9.1`).
- 2026-12-26 — M9 done & verified: M9B (`75f18ce`, `4ca47d4`) and M9C (`2cd9e24`)
  completed M9 on `refactor/enterprise-reengineering`; full commit set `04cc9d8`,
  `42e4928`, `37ca5fd`, `7f08286`, `75f18ce`, `4ca47d4`, `2cd9e24`. Post-M9B
  release benchmarks, the `origin/develop` (`af06eb9`) comparison and regression
  thresholds are recorded in [BENCHMARKS.md](BENCHMARKS.md). M10 deep architectural
  re-engineering is In progress (next active milestone); M11 remains Planned.
- 2026-12-26 — M10 done & verified: `4e91140` (`dashboard::backfill`), `f37d22b`
  (`fetcher::{format,policy}`), `f3e989b` (`kline::overlay::bubbles`), `15453b9`
  (cross-platform quality-only workflow) and `49fd1e3` (shared `oi_request_limit`
  and indicator catalog invariants). Local 11-command gate on `49fd1e3` (Windows x64,
  `rustc 1.95.0`): 659 passed / 0 failed / 13 ignored default, 647 passed / 0 failed /
  12 ignored all-features, 6 doctests, 9/9 core + 27/27 catalog sources.
- 2026-12-26 — M11 in progress: refreshed `ARCHITECTURE.md`, `ADR.md` (ADR-09–13) and
  `UPSTREAM.md` (merge-tree simulation against `1db6b67`); added `RELEASE_CHECKLIST.md`
  with runbook and AGY review log; reconciled `ROADMAP.md`/`TODO.md` (documentation pack
  committed with `495b6f1` and `88a45dd`). Local Windows qualification complete; remote
  cross-platform CI qualification followed in M11.1 (`52123977769`); optional manual GUI
  check remains pending human execution.
- 2026-12-27 — M11.1 Done & Verified: `ea8ae11`, `b75b742`, `c2d2a46`, `fcf104f`,
  `64ef482`, `4078fa9`, `e13d330`, `3d63d7c`, `4ce0429`, `495b6f1`, `88a45dd`,
  `36b4a35`; local 11-command gate on `3d63d7c` passed (688 default / 667 all-features /
  6 doctests / 9 core + 27 catalog); final post-M11.1 cross-platform `Refactor CI` run
  `52123977769` on `36b4a35` passed Linux `ubuntu-latest`, macOS `macos-15-intel`, and
  Windows `windows-latest`; manual GUI smoke test pending human execution.
- 2026-12-28 — M12 Done & Verified (automated cross-platform qualification; manual GUI
  smoke test pending human execution): deep architectural decomposition across `ws`,
  `persistent_cache`, `dashboard`, `pane`, `coordinator`, `fetcher`, `kline`, `heatmap`,
  and `app` (`628e691`..`8932952`, 22 commits including M12A and the M12C-0 typed cache
  error fix); local 11-command gate on `8932952` passed (694 default / 673 all-features /
  6 doctests / 9 core + 27 catalog); checkpoint `Refactor CI` run `52342082838` on
  `8f8a9d2` passed Linux, macOS, and Windows; final `Refactor CI` run `52361919885` on
  `8932952` passed Linux `ubuntu-latest` (job `161955794319`, 5m15s), macOS
  `macos-15-intel` (job `161955794350`, 15m01s), and Windows `windows-latest` (job
  `161955793693`, 9m58s); upstream merge-tree stays 116 conflicting paths / 118 notices
  vs `origin/develop` 113 / 115 (+3, zero new by M12); `Cargo.lock`, `indicator-engine/`,
  `data/indicators/sources`, and `indicators/sources` unchanged vs `af06eb9`; manual GUI
  smoke test pending human execution.
- 2026-12-28 — M13 Done & Verified at `6ca3a05` (automated cross-platform
  qualification; manual GUI smoke test pending human execution): 4 atomic commits
  `c3f8276`, `dfc88d4`, `fb6b6d3`, `6ca3a05`; M13A baseline + M13B–M13E
  `APPROVED`; extracted `flowsurface-cache` (`cache/`) and `flowsurface-gex`
  (`gex/`) workspace crates behind pure compatibility facades, narrowed public
  APIs, and added `tests/workspace_architecture.rs`; local 11-command gate
  passed (697 default / 676 all-features / 6 doctests / 9 core + 27 catalog;
  standalone cache 32/32, gex 47/47); `Refactor CI` run `52382916696` passed
  Linux `ubuntu-latest` (job `162037061709`, 8m12s), Windows `windows-latest`
  (job `162037060907`, 15m03s), and macOS `macos-15-intel` (job `162037059193`,
  16m18s; rerun after initial queued job `162027771508` was cancelled before
  starting any step); upstream merge-tree at
  `6ca3a05` remains 116 conflicting paths / 118 notices (zero new by M13;
  merge tree OID `043008013d57c357bb840a9ffa253e485fa601b7`); `Cargo.lock` adds
  only the two local workspace packages with zero external dependency changes;
  `indicator-engine/` and indicator sources unchanged; M13F docs synchronized
  and committed in `c7fa474`.
- 2026-12-28 — M14 started (In progress): reconciled M13F documentation commit
  `c7fa474` in `TODO.md`, `ROADMAP.md`, and `RELEASE_CHECKLIST.md`; added the M14
  milestone section and M14A–M14J atomic checklist and created
  `docs/architecture/UI_DESIGN_SYSTEM.md`; M14A completed and approved (AGY
  review); M14B–M14J planned.
- 2026-12-29 — M14 Done & Verified at `a16675f` (automated cross-platform
  qualification; manual GUI smoke test pending human execution): 16 atomic commits
  `c3bbcd7`..`a16675f` (M14A–M14I APPROVED; M14J qualification complete); M14I-2
  consolidated `readable_text_on`, resolved workspace Clippy lints without new
  `#[allow(...)]`, and aligned `Flowdepth` branding; local 14-command gate passed
  on `a16675f` (763 default / 742 all-features / 6 doctests / 9+27 indicators;
  standalone cache 32/32, gex 47/47, `workspace_architecture` 3/3); 5 release
  benchmark suites recorded in [BENCHMARKS.md](BENCHMARKS.md) with zero confirmed
  regressions; `Refactor CI` run `52429886641` passed Linux `ubuntu-latest` (job
  `162186415149`, 12m03s), Windows `windows-latest` (job `162186415314`, 12m46s),
  and macOS `macos-15-intel` (job `162186415429`, 18m04s); upstream merge-tree at
  `a16675f` is 117 conflicting paths / 119 notices (59 content, 5 add/add, 53
  modify/delete, 2 other; merge tree OID
  `86c421bd8de7195b0d132af77369b9a678e81fce`), +1 path/notice vs M13 `6ca3a05`
  (116 / 118) from shared upstream UI paths, with new M14 files not conflicting;
  `Cargo.lock`, `indicator-engine/`, and indicator sources unchanged in M14; M14J
  documentation synchronized across `TODO.md` and `docs/architecture/*` and the
  M14 AGY review log recorded in [RELEASE_CHECKLIST.md](RELEASE_CHECKLIST.md).
- 2026-12-29 — M14.1 Done & Verified at `1ef9d40` (local quality gate and real GPU visual qualification; remote CI pending push): 8 atomic commits `cd34cc8`..`1ef9d40` on top of M14 docs HEAD `69c9064`; 4-column Full Workspace 27%/28%/17%/28%, 44px header / 44px rail / 26px status bar, component titles on all 8 panes, neutral dark outlined modifier controls, modal/panel/axis fidelity fixes, warm 5-stop GEX Exposure Heatmap thermal palette, dynamic-width tooltips, OHLC toolbar clearance, and opt-in GPU headless snapshot suite (`render_m14_1_visual_qualification_snapshots`, 13 real wgpu renders); live Windows 11 Pro x64 / RTX 5070 release audit covered all 4 presets, all 8 view types, modals, maximize/restore, native popout, and themes (live captures on 1920×1080 displays; 2560×1440, 3840×2160, 125%, and 150% DPI via real wgpu headless rendering); local 14-command gate on `1ef9d40` passed (771 default / 750 all-features, 0 failed; 6 doctests; 9+27 indicators; standalone cache 32/32, gex 47/47, `workspace_architecture` 3/3); `Cargo.lock`, `indicator-engine/`, and indicator sources unchanged vs `69c9064`; saved-state v1, `market.redb` schema 3, and `gex_option_chain_v1.json` schema 1 preserved; cross-platform `Refactor CI` not yet pushed.
- 2026-12-30 — M14.2 Done & Verified at `34edd05` (local quality gate and real GPU visual verification; remote CI pending push): 13 atomic commits `bafffdf`..`34edd05` on top of M14.1 documentation HEAD `f8783a0` (all APPROVED after AGY review; `REQUEST_CHANGES` fixed first on M14.2D-2, M14.2E-3, M14.2H); bundled Inter v4.1, 46 outline SVG icons and Obsidian controls, 44px header / 44px nav rail / 30px status bar / 32px pane headers, DOM ladder depth bars and Time & Sales polish, Footprint/Comparison/ladder-spread alignment, News Tracker compact table and GEX Options 4-KPI histogram, main-window Settings Page (10 categories, non-serialized state preserving active workspace), secondary modal unification, and GEX overlay VWAP pill/legend chip/Obsidian tooltip polish; local 14-command gate on `34edd05` passed (795 default / 774 all-features, 0 failed; 6 doctests; 9+27 indicators; standalone cache 32/32, gex 47/47, `workspace_architecture` 3/3); `git diff f8783a0..34edd05 -- Cargo.lock indicator-engine/ data/indicators/sources indicators/sources` empty; saved-state v1 and formats preserved; AGY real-GPU wgpu headless verification passed 25 RTX 5070 renders; interactive manual GUI smoke testing and live exchange API verification pending human execution; remote `Refactor CI` pending push.
- 2026-12-30 — M14.2L–N Appearance redesign Done & Verified at `86f77ae` (local quality gate and real GPU visual verification; remote CI pending push): 3 atomic commits `d8fa09d`..`86f77ae` on top of M14.2 documentation HEAD `2b99716` (M14.2L `REQUEST_CHANGES` on `clippy::clone_on_copy`, card optical density, and focus-state hygiene -> `APPROVED`; M14.2M and M14.2N `APPROVED` first pass); responsive 24-theme palette gallery in Appearance, custom theme editor removal with legacy custom-theme fallback to `FlowDepth Obsidian`, preserved shared `src/widget/color_picker.rs`, simplified `SerTheme`, and 24-theme contrast/gallery regression tests; local 14-command gate on `86f77ae` passed (807 default / 786 all-features, 0 failed; 6 doctests; 9+27 indicators; standalone cache 32/32, gex 47/47, `workspace_architecture` 3/3); `git diff 2b99716..86f77ae -- Cargo.lock indicator-engine/ data/indicators/sources indicators/sources` empty; saved-state v1 and formats preserved; AGY real-GPU wgpu headless verification passed 31 RTX 5070 renders (18 `render_m14_2_visual_snapshots` including 7 Appearance renders and the updated Command Palette, plus 13 `render_m14_1_visual_qualification_snapshots`); interactive manual GUI smoke testing and live exchange API verification pending human execution; remote `Refactor CI` pending push.
