# Release Qualification Checklist and Operational Runbook

Status: M14.4 Workspace Domain Model, Coordinated Market Switching, and Workspace Management release
pack for branch `refactor/enterprise-reengineering` at latest verified code
commit `03cbd8c` (M14.4: 10 atomic commits `cef23df`..`03cbd8c` on top of
M14.3 documentation HEAD `b7286ff`; branch local, not pushed/merged/released;
remote `Refactor CI` pending push; previous M14.3 verified code commit
`e3a5e85`; previous M14.2L–N verified code commit
`86f77ae`; previous M14.2 code commit `34edd05`; previous M14.1 code commit
`1ef9d40`; M14 baseline code commit `a16675f`).
M14.4 is Done & Verified (complete local 14-command quality gate, AGY
20-render real-GPU wgpu headless visual verification, and isolated release
desktop capture; cross-platform `Refactor CI` pending push because the branch
remains local pending explicit push authorization). A live interactive
mouse/keyboard session against live exchange WebSocket/REST endpoints remains
pending explicit human execution. Local qualification platform: Windows x64,
`rustc 1.95.0`; local 14-command gate on `03cbd8c` with
`RUSTFLAGS="-D warnings"` and `--locked`: fmt/check/clippy passed default and
`--all-features` with zero warnings; 915 default passed / 0 failed / 17 ignored
(`448 bin + 3 workspace_architecture + 32 flowsurface-cache + 184+15
flowsurface-data + 105+11 flowsurface-exchange + 47 flowsurface-gex + 65+5
flowsurface-indicator-engine`); 894 all-features passed / 0 failed / 16 ignored
(`448 bin + 3 workspace_architecture + 32 flowsurface-cache + 184+15
flowsurface-data + 84+11 flowsurface-exchange + 47 flowsurface-gex + 65+5
flowsurface-indicator-engine`); 6 doctests; 9/9 core + 27/27 catalog indicator
sources; standalone `flowsurface-cache` 32/32, `flowsurface-gex` 47/47, and
`workspace_architecture` 3/3 tests.
`git diff b7286ff..HEAD -- Cargo.lock indicator-engine/ data/indicators/sources/
indicators/sources/` is empty (unchanged); saved-state v1 is preserved with no
schema version bump, and `market.redb` schema 3 / `FSCACHE1`,
`gex_option_chain_v1.json` schema 1, template v1, and indicator catalog v1 are
preserved. AGY inspected 20 real-GPU wgpu headless renders in
`render_m14_4_visual_snapshots` (`1280x720`, `1920x1080`, `2560x1440`; 100%,
125%, 150% scaling; Obsidian, Light, TokyoNight themes) and caught the blocking
`column_drag` zero-width defect, resolved in `03cbd8c` with
`DROPDOWN_WIDTH = 374.0`. The release desktop executable (`cargo build
--release --locked`) launched with an isolated `FLOWSURFACE_DATA_PATH` and was
captured cleanly at default and `1280x720` window dimensions. Previous M14.3
was qualified at `e3a5e85` (11 atomic commits `4bcfecb`..`e3a5e85`; local
14-command gate 851 default / 830 all-features, 0 failed; 6 doctests; 9/9 core
+ 27/27 catalog indicators; standalone `flowsurface-cache` 32/32,
`flowsurface-gex` 47/47, `workspace_architecture` 3/3; 11 renders in
`render_m14_3_visual_snapshots`; saved-state v1, `market.redb` schema 3, and
`gex_option_chain_v1.json` schema 1 preserved). Previous M14.2L–N was qualified
at `86f77ae` (3 atomic commits `d8fa09d`..`86f77ae` on top of M14.2 documentation
HEAD `2b99716`; local gate 807 default / 786 all-features / 6 doctests / 9+27
indicators; 31 renders; remote CI pending push); previous M14.2 was qualified at
`34edd05` (795 default / 774 all-features; 25 renders); previous M14.1 was
qualified at `1ef9d40` (771 default / 750 all-features); M14 was qualified at
`a16675f` (`Refactor CI` run `52429886641` passed Linux, Windows, and macOS).
M13 was qualified at `6ca3a05` (`Refactor CI` run `52382916696` passed Linux,
Windows, and macOS); M12 was qualified at `8932952` (final `Refactor CI` run
`52361919885` passed Linux, macOS, and Windows).

M14.4 workspace domain model, coordinated market switching, workspace previews,
switcher, template gallery, workspace manager, pane frame fix, and drawing
category chevrons are complete and verified on branch
`refactor/enterprise-reengineering` at `03cbd8c` (10 commits
`cef23df`..`03cbd8c`; branch local, not pushed/merged/released). The complete
14-command local quality gate (fmt/check/clippy default and `--all-features`
zero warnings; 915 default / 894 all-features passed, 0 failed; 6 doctests;
9/9 core + 27/27 catalog indicators; standalone `flowsurface-cache` 32/32,
`flowsurface-gex` 47/47, `workspace_architecture` 3/3), AGY 20-render real-GPU
wgpu headless visual inspection in `render_m14_4_visual_snapshots`, and the
isolated release desktop capture (`cargo build --release --locked` with
isolated `FLOWSURFACE_DATA_PATH` at default and `1280x720` dimensions) passed
on `03cbd8c`. Remote `Refactor CI` is pending push; a live interactive
mouse/keyboard session against live exchange WebSocket/REST endpoints remains
pending.

Related documents: [ARCHITECTURE.md](ARCHITECTURE.md), [ADR.md](ADR.md),
[UI_DESIGN_SYSTEM.md](UI_DESIGN_SYSTEM.md), [UPSTREAM.md](UPSTREAM.md),
[BENCHMARKS.md](BENCHMARKS.md), [ROADMAP.md](ROADMAP.md).

## 1. Final Release Qualification Checklist

### 1.1 Code quality and formatting

- [x] `cargo fmt --all -- --check` passed on `e3a5e85` (Windows x64, `rustc 1.95.0`, `RUSTFLAGS="-D warnings"`, `--locked`).
- [x] `cargo check --workspace --all-targets --locked` passed on `e3a5e85` (default features).
- [x] `cargo check --workspace --all-targets --all-features --locked` passed on `e3a5e85` (all features).
- [x] `cargo clippy --workspace --all-targets --locked -- -D warnings` passed (default features) on `e3a5e85`.
- [x] `cargo clippy --workspace --all-targets --all-features --locked -- -D warnings` passed (all features) on `e3a5e85`.
- [x] Zero warnings on the M14.3 local quality gate at `e3a5e85`; prior `#[allow(...)]` cleanup history: zero targeted `#[allow(...)]` regressions in `86f77ae`; M12J1 audited and cleaned stale allows, M13D narrowed cache/GEX public APIs and removed dead `quantwheel_expiry_filter`, M14I-2 resolved workspace Clippy lints with zero new `#[allow(...)]`, M14.1 fixed `clippy::unnecessary_find_map` in `src/ui_verification.rs`, M14.2H removed 5 dead legacy `style::button` helpers instead of adding `#[allow(dead_code)]`, M14.2L fixed `clippy::clone_on_copy` on `Seed`, and M14.2L–N introduced zero new `#[allow(...)]`.
- [x] `.github/workflows/develop-ci.yml` `quality` job hardened in `4ce0429` with default-features Clippy, tests, and doctests alongside the existing all-features steps, so PRs targeting `develop` run all bounded WebSocket tests.

- [x] M14.4 complete 14-command local quality gate on `03cbd8c`: fmt/check/clippy default and `--all-features` with `RUSTFLAGS="-D warnings"` and `--locked` passed with zero warnings; 915 passed, 0 failed, 17 ignored default; 894 passed, 0 failed, 16 ignored all-features; 6 doctests; 9/9 core + 27/27 catalog indicator sources; standalone `flowsurface-cache` 32/32, `flowsurface-gex` 47/47, `workspace_architecture` 3/3 (Windows x64; details in section 1.2).

### 1.2 Complete 14-command workspace quality gate

Verified locally at M14.4 `03cbd8c` (Windows x64, `rustc 1.95.0`) with
`RUSTFLAGS="-D warnings"` and `--locked` as used by CI:

| # | Command | Result |
| ---: | --- | --- |
| 1 | `cargo fmt --all -- --check` | PASS |
| 2 | `cargo check --workspace --all-targets --locked` | PASS |
| 3 | `cargo check --workspace --all-targets --all-features --locked` | PASS |
| 4 | `cargo clippy --workspace --all-targets --locked -- -D warnings` | PASS |
| 5 | `cargo clippy --workspace --all-targets --all-features --locked -- -D warnings` | PASS |
| 6 | `cargo test --workspace --all-targets --locked` | 915 passed, 0 failed, 17 ignored (`448 bin + 3 workspace_architecture + 32 flowsurface-cache + 184+15 flowsurface-data + 105+11 flowsurface-exchange + 47 flowsurface-gex + 65+5 flowsurface-indicator-engine`) |
| 7 | `cargo test --workspace --all-targets --all-features --locked` | 894 passed, 0 failed, 16 ignored (`448 bin + 3 workspace_architecture + 32 flowsurface-cache + 184+15 flowsurface-data + 84+11 flowsurface-exchange + 47 flowsurface-gex + 65+5 flowsurface-indicator-engine`) |
| 8 | `cargo test --workspace --doc --locked` | 6 passed, 0 failed, 0 ignored |
| 9 | `cargo test --test workspace_architecture --locked` | 3 passed, 0 failed |
| 10 | `cargo test -p flowsurface-cache --all-targets --locked` | 32 passed, 0 failed |
| 11 | `cargo test -p flowsurface-gex --all-targets --locked` | 47 passed, 0 failed |
| 12 | `flowsurface-indicator test data/indicators/sources --namespace core` | 9/9 passed |
| 13 | `flowsurface-indicator test indicators/sources --namespace catalog` | 27/27 passed |
| 14 | `git diff b7286ff..HEAD -- Cargo.lock indicator-engine/ data/indicators/sources/ indicators/sources/` | Empty (unchanged) |

#### Test breakdown

| Configuration | Result |
| --- | --- |
| Default features (`--all-targets --locked`) | **915 passed, 0 failed, 17 ignored** |
| All features (`--all-targets --all-features --locked`) | **894 passed, 0 failed, 16 ignored** |
| Doctests (`--workspace --doc --locked`) | **6 passed, 0 failed, 0 ignored** |
| Indicator engine sources | **9/9 core + 27/27 catalog passed** |
| Standalone `flowsurface-cache` (`--all-targets --locked`) | **32 passed, 0 failed** |
| Standalone `flowsurface-gex` (`--all-targets --locked`) | **47 passed, 0 failed** |
| Root architecture tests (`--test workspace_architecture --locked`) | **3 passed, 0 failed** |

Default breakdown: 448 bin + 3 `workspace_architecture` + 32 `flowsurface-cache` +
184+15 `flowsurface-data` + 105+11 `flowsurface-exchange` + 47 `flowsurface-gex` +
65+5 `flowsurface-indicator-engine`. All-features breakdown: 448 bin + 3
`workspace_architecture` + 32 `flowsurface-cache` + 184+15 `flowsurface-data` +
84+11 `flowsurface-exchange` + 47 `flowsurface-gex` + 65+5
`flowsurface-indicator-engine`.

Doctests: 6 passed, 0 failed, 0 ignored. Indicator engine sources: 9/9 core
and 27/27 catalog passed.

#### Ignored and opt-in tests

These tests are excluded from the default 14-command gate and were not counted
in the pass totals above (the standalone `flowsurface-cache` and
`flowsurface-gex` runs report 0 ignored tests):

- GPU/live/opt-in tests in `flowsurface` (13 ignored in both runs: 9 pre-existing
  plus the M14.1, M14.2, M14.3, and M14.4 opt-in GPU headless snapshot tests):
  - `chart::news::live_news_sources`
  - `chart::news::reaction::live_market_reaction`
  - `chart::news::preview::render_news_tracker_preview`
  - `config_verification::saved_configurations_preserve_layouts_markets_and_settings`
  - `config_verification::render_saved_layouts_and_upstream_indicator_configuration`
  - `config_verification::render_existing_dashboard_with_window_level_indicator_browser`
  - `indicators::tests::indicator_browser_gpu_layouts_and_pointer_interactions`
  - `screen::dashboard::pane::render_gex_responsive_header`
  - `bench_replay::run_end_to_end_app_replay_benchmarks` (opt-in release replay benchmark)
  - `ui_verification::render_m14_1_visual_qualification_snapshots` (opt-in GPU headless visual qualification; requires GPU rendering and `FLOWSURFACE_VISUAL_OUT`)
  - `ui_verification::render_m14_2_visual_snapshots` (opt-in GPU headless visual verification for M14.2; requires GPU rendering and `FLOWSURFACE_VISUAL_OUT`)
  - `ui_verification::render_m14_3_visual_snapshots` (opt-in GPU headless visual verification for M14.3; requires GPU rendering and `FLOWSURFACE_VISUAL_OUT`; the 12th ignored test in the `flowsurface` bin)
  - `ui_verification::render_m14_4_visual_snapshots` (opt-in GPU headless visual verification for M14.4; requires GPU rendering and `FLOWSURFACE_VISUAL_OUT`; 20 deterministic snapshots)
- `flowsurface-exchange` (2 ignored with default features / 1 ignored with
  `--all-features`):
  - `options::deribit::sol_live_chain_contains_only_sol_options` (live Deribit API)
  - `adapter::ws::ws_backpressure_replay_benchmark` (opt-in release replay benchmark)
- `flowsurface-indicator-engine` (2 ignored in both runs):
  - `flat_open_zones_handle_dense_10k_history_under_untrusted_limits`
  - `volume_pivot_zones_handle_dense_10k_history_under_untrusted_limits`

The two opt-in release replay benchmarks run explicitly with:

```sh
cargo test --release --bin flowsurface --all-features --locked bench_replay -- --ignored --nocapture
cargo test --release -p flowsurface-exchange --locked ws_backpressure_replay_benchmark -- --ignored --nocapture
cargo test --bin flowsurface --locked render_m14_1_visual_qualification_snapshots -- --ignored
cargo test --bin flowsurface --locked render_m14_2_visual_snapshots -- --ignored
cargo test --bin flowsurface --locked render_m14_3_visual_snapshots -- --ignored
cargo test --bin flowsurface --locked render_m14_4_visual_snapshots -- --ignored
```

#### Not yet executed

- [x] M14 `Refactor CI` run `52429886641` on `a16675f`: Linux `ubuntu-latest`
  (job `162186415149`, 12m03s) passed; Windows `windows-latest` (job
  `162186415314`, 12m46s) passed; macOS `macos-15-intel` (job `162186415429`,
  18m04s) passed.
- [ ] M14.4 remote `Refactor CI` has not yet been pushed; the branch remains
  local pending explicit push authorization (M14.4 commits `cef23df`..`03cbd8c`,
  M14.3 commits `4bcfecb`..`e3a5e85`, M14.2L–N commits `d8fa09d`..`86f77ae`,
  M14.2 commits `bafffdf`..`34edd05`, and M14.1 commits also remain local).
- [ ] Interactive manual GUI smoke tests and live GitHub/exchange API runtime verification still require human execution (not launched per `AGENTS.md`; automated real-GPU wgpu headless visual verification is recorded in section 1.3):
  - M14.3: responsive pane headers and `...` overflow menu, fixed `36px` Candlestick drawing rail with category popovers and persistent favorites, Settings → Workspaces & Layouts action rows, Heatmap Indicator Manager with Iceberg Detection, Settings → About → Updates, and downloadable/source-tag-only update banners.
  - Live GitHub API verification for update checking (release/tag discovery, ETag/304, rate-limit, and offline behavior) and browser-only open/download actions.
  - FlowDepth Obsidian visuals (default dark theme, surfaces, borders, text hierarchy, accent/focus states, semantic data colors).
  - Global Header, navigation rail, and data-health Status Bar.
  - `Ctrl+K` Command Palette (open/dismiss, keyboard navigation, actions).
  - Workspace Presets (four presets, editable copies, no overwrite of user layouts).
  - Liquidity Heatmap color schemes (`ThemeSemantic`, `AmberThermal`, `OceanContrast`) in canvas and GPU shader rendering.
  - GEX Exposure Heatmap overlay (`GexVisualizationMode` / `GexHeatmapPalette`, temporal runs, tooltips, editor, projection/proxy labels) visually.
  - Native popout docking on Windows.
  - Live feed reconnect/backfill visual verification.
  - Heatmap and shader-heatmap visual gap rendering.
  - Clean exit and restart with persisted cache.
- [x] Non-Windows compilation of the Windows-only native popout docking guards
  verified by Linux `ubuntu-latest` and macOS `macos-15-intel` on `a16675f`
  (`Refactor CI` run `52429886641`) and by previous Linux/macOS runs.

### 1.3 Visual qualification evidence (M14.1, M14.2, M14.3, and M14.4)

Real GPU rendering evidence was collected on Windows 11 Pro x64 with an NVIDIA
GeForce RTX 5070 and isolated `FLOWSURFACE_DATA_PATH`:

- **Live desktop executable (`release` profile, built from verified commits):**
  audited across all 4 presets (`Full Workspace` 4-column 27%/28%/17%/28%,
  `Scalping / Order Flow`, `Market Structure`, `Options Intelligence`), all 8
  view types (Liquidity Heatmap, Candlestick, Footprint, DOM/Ladder, Time &
  Sales, GEX Options, Market Comparison, News Tracker), modals (Settings,
  Layout Manager, Command Palette, Indicator Manager, Markets Drawer),
  maximize/restore, native popout window, and themes (`FlowDepth Obsidian`,
  `Classic`, `Light`, `Custom`).
- **Opt-in GPU headless verification:**
  `cargo test --bin flowsurface --locked render_m14_1_visual_qualification_snapshots -- --ignored`
  verified 13 real wgpu renders: all 3 GEX overlay modes (`Classic`, `Zones`,
  `ExposureHeatmap`) and both palettes (`Signed`, `ThermalIntensity`) across a
  16-hour continuous multi-regime series with VWAP, Volume Bubbles, a fading
  strike, an honest 2-hour temporal gap, a dashed active projection, a
  dynamic-width hover tooltip, a synthetic `Proxy` badge, and `Stale`
  suppression; plus Full Workspace at `2560×1440`, `3840×2160`, `1920×1080` at
  `125%` (`2400×1350`) and `150%` (`2880×1620`) DPI, `Classic`, and `Custom`
  themes.
- **M14.2L–N automated real-GPU wgpu headless verification (AGY, NVIDIA GeForce
  RTX 5070, `86f77ae`):** **31 real wgpu renders passed** across
  `render_m14_2_visual_snapshots` (18 renders, including 7 Appearance gallery
  renders: Obsidian + keyboard focus ring at `1920×1080`, Light at `1920×1080`,
  Tokyo Night at `1920×1080`, `1280×720`, `960×720` 2-column, `760×720`
  1-column, and `1920×1080` at `125%` DPI; plus the updated Command Palette
  showing `Appearance`) and `render_m14_1_visual_qualification_snapshots`
  (13 renders, including `full_light_1920x1080` and all 7 GEX overlay
  modes/palettes/states: `gex_heatmap_thermal`, `gex_heatmap_thermal_hover`,
  `gex_heatmap_signed`, `gex_heatmap_thermal_proxy`, `gex_heatmap_thermal_stale`,
  `gex_zones`, `gex_classic`) using deterministic fixtures. Previous M14.2
  verification at `34edd05` passed 25 renders across the same suites.
- **M14.3 automated real-GPU wgpu headless verification (AGY, Windows 11 Pro x64 /
  NVIDIA GeForce RTX 5070, `e3a5e85`):** **11 real wgpu renders passed** in
  `render_m14_3_visual_snapshots` (`ui_verification::render_m14_3_visual_snapshots`,
  the 12th ignored test in the `flowsurface` bin) using deterministic fixtures:
  `m14_3_full_workspace_1920x1080.png`, `m14_3_full_workspace_1280x720.png`,
  `m14_3_full_workspace_dpi125.png`, `m14_3_overflow_menu_open_1280x720.png`,
  `m14_3_heatmap_indicator_manager_iceberg.png`,
  `m14_3_settings_workspaces_layouts_1280x720.png`,
  `m14_3_candlestick_categories_and_favorites_1280x720.png`,
  `m14_3_candlestick_short_pane_favorites_640x320.png`,
  `m14_3_settings_about_updates_1280x720.png`,
  `m14_3_update_banner_downloadable_1280x720.png`, and
  `m14_3_update_banner_source_tag_1280x720.png`.
- **M14.4 automated snapshot suite and isolated release desktop verification (`03cbd8c`):** AGY inspected **20 real-GPU wgpu headless renders** in `render_m14_4_visual_snapshots` (`cargo test --bin flowsurface --locked render_m14_4_visual_snapshots -- --ignored`) at `1280x720`, `1920x1080`, and `2560x1440`, 100%/125%/150% scaling, and Obsidian/Light/TokyoNight themes, covering the workspace switcher (multi previews, context menu, duplicate-with-market), template gallery, workspace manager, market switcher dropdown/filtered/`125%` DPI, selected workspace panes (BTC candlestick, ETH with independent BTC), pane market source settings, unsupported GEX market state, selected non-chart pane frame, fullscreen candlestick, drawing toolbar category menu/favorites, and `2560×1440` Full Workspace. Visual inspection caught the blocking `column_drag` zero-width defect, resolved in `03cbd8c` along with `DROPDOWN_WIDTH = 374.0`. The release desktop executable (`cargo build --release --locked`) was launched with an isolated `FLOWSURFACE_DATA_PATH` and captured cleanly at default and `1280x720` window dimensions. Automated wgpu headless renders and the isolated desktop capture remain distinct from a live interactive mouse/keyboard session and live exchange API checks.
- **Honesty statement (automated rendering vs manual testing):** The M14.4
  20 renders, M14.3 11 renders, and M14.2L–N 31 renders are automated real-GPU
  wgpu headless visual verification against deterministic fixtures. The M14.4
  release desktop capture used an isolated `FLOWSURFACE_DATA_PATH` and did not
  exercise live exchange endpoints. These checks are not a live interactive
  mouse/keyboard session and not live GitHub/exchange API runtime verification,
  which remain pending explicit human execution.
- **Limits:** M14.1 live desktop captures were taken on 1920×1080 physical
  displays (`1920×1032` work area and `1280×720` resized); `2560×1440`,
  `3840×2160`, `125%`, and `150%` DPI were verified through real `wgpu` headless
  GPU rendering. Cross-platform remote `Refactor CI` for M14.4 at `03cbd8c`,
  M14.3 at `e3a5e85` (and M14.2L–N at `86f77ae`) is pending push; the branch
  remains local (not pushed/merged/released).

### 1.4 Compatibility and invariants

| Check | Result |
| --- | --- |
| M14.3 invariants at `e3a5e85` | `git diff 689c232..e3a5e85 -- Cargo.lock indicator-engine/ data/indicators/sources indicators/sources` is empty (0 lines; zero new external dependencies); saved-state v1, `market.redb` schema 3, and `gex_option_chain_v1.json` schema 1 preserved |
| M14.3 compatibility decisions | (1) Legacy linked-pane metadata: `LinkGroup`/`link_group` deserializes cleanly and sanitizes to `None`; GEX `liquidity_reference_follow_link_group` is retained with `#[serde(default)] = false` and ignored at runtime. (2) Iceberg configuration migration: legacy `iceberg_detector.enabled: true` migrates to `HeatmapIndicator::IcebergDetection` retaining parameters; single source of truth. (3) Drawing-toolbar state migration: floating/collapsible toolbar state is removed cleanly; existing drawings serialization is 100% preserved. (4) Persistent drawing favorites: `favorite_drawing_tools` uses `#[serde(default)]`, is deduplicated, and excludes `Select`. (5) Default-enabled update checking: `automatic_update_checks` defaults to `true` for new and legacy saved states; `dismissed_update_version` is persisted; never auto-downloads/installs. (6) Release and tag version-comparison rules: SemVer 2.0 + `develop-<7-char-sha>` channel rules, draft filtering, `SourceTagOnly` fallback never claiming a binary download, and `CannotCompare` for untagged/feature builds |
| M14.4 invariants at `03cbd8c` | Saved-state v1 preserved with **no schema version bump** (`CURRENT_SAVED_STATE_VERSION = 1`); new fields are backward-compatible: workspace `market` (`exchange::SerTicker`) and `template_source` (`WorkspaceTemplateId`) omitted when absent, pane `MarketSource` defaults to `Workspace`, Candlestick `drawings_by_ticker` omitted when empty, `auto_save_workspaces` and `restore_last_workspace` default `true`; `migrate_legacy_workspace_market_context` infers the workspace market from the most common pane ticker and marks mismatched panes `Independent`; linked panes stay removed; `market.redb` schema 3 / `FSCACHE1`, `gex_option_chain_v1.json` schema 1, template v1, and indicator catalog v1 preserved; `Cargo.lock`, `indicator-engine/`, and indicator sources unchanged (`git diff b7286ff..HEAD -- Cargo.lock indicator-engine/ data/indicators/sources/ indicators/sources/` is empty) |
| M14.2L–N invariants at `86f77ae` | `git diff 2b99716..86f77ae -- Cargo.lock indicator-engine/ data/indicators/sources indicators/sources` is empty (0 bytes); saved-state v1, `market.redb` schema 3, and `gex_option_chain_v1.json` schema 1 preserved; Settings Page state (including `focused_theme_index`) is never serialized into `saved-state.json` |
| `Cargo.lock` vs `origin/develop` (`af06eb9`) | At `86f77ae`, `git diff origin/develop..86f77ae -- Cargo.lock` adds only the two new local workspace packages (`flowsurface-cache`, `flowsurface-gex`) and updates the `flowsurface` dependency list; zero external dependencies were added, upgraded, or removed; `git diff 2b99716..86f77ae -- Cargo.lock` is empty (zero M14.2L–N drift) |
| `indicator-engine/` vs `origin/develop` (`af06eb9`) | `git diff origin/develop..86f77ae -- indicator-engine/` is empty; `git diff 2b99716..86f77ae -- indicator-engine/` is empty (zero M14.2L–N drift) |
| `data/indicators/sources` and `indicators/sources` vs `origin/develop` (`af06eb9`) | Both paths are unchanged at `86f77ae` and their M14.2L–N diffs vs `2b99716` are empty |
| Workspace dependency boundaries | `cargo test --test workspace_architecture --locked` 3/3 passed on `03cbd8c` (and previously on `e3a5e85` and `86f77ae`); `flowsurface-cache` and `flowsurface-gex` have no direct GUI/rendering dependencies, do not depend on `flowsurface`, and inherit a transitive `iced_core` dependency through `flowsurface-data`; compatibility facades are pure re-exports; internal crate modules/singletons are private; cache `default` features exclude `test-support` |
| Saved state | `saved-state.json` v1 preserved; M14 additions are backward-compatible (legacy GEX configs default to `GexVisualizationMode::Classic`, heatmap configs default to `HeatmapColorScheme::ThemeSemantic`, legacy `"flowsurface"` theme deserializes to `FlowDepth Obsidian` with `"Flowsurface Classic"` preserved as a selectable preset, and `VisualConfig::Kline(Box<kline::Config>)` is JSON-identical); legacy `"custom_theme"` and/or `"selected_theme"` payloads (`"custom"`, `{"name": "custom"}`, or `{"name": "custom", "palette": ...}` including partial/unknown palette fields) deserialize cleanly via `StateLoadOutcome::Loaded` to `FlowDepth Obsidian` while preserving unrelated settings and saved layouts; M14.2 Settings Page state (`SettingsPageState`, including `focused_theme_index`) is never serialized into `saved-state.json`; M14.3 saved-state additions are backward-compatible: `favorite_drawing_tools` (`#[serde(default)]`, deduplicated, `Select` excluded), `automatic_update_checks` (default `true` for new and legacy saved states), and `dismissed_update_version`; legacy linked-pane/iceberg/toolbar state migrates cleanly per the M14.3 compatibility decisions row |
| Market cache | `market.redb` schema 3 / `FSCACHE1` preserved |
| GEX snapshot cache | `gex_option_chain_v1.json` schema 1 preserved |
| Dashboard templates | Template v1 preserved; internal `flowsurface` identifiers, `.flowsurface-template.json`, and `FLOWSURFACE_DATA_PATH` retained while user-facing branding is `Flowdepth` |
| Indicator catalog | Indicator catalog v1 preserved; indicator sources unchanged |
| Upstream merge-tree | `a16675f` vs `upstream/main` (`1db6b67`, tag `v0.9.1`): merge tree OID `86c421bd8de7195b0d132af77369b9a678e81fce`; 117 conflicting paths / 119 conflict notices (59 content, 5 add/add, 53 modify/delete, 2 other); +1 path/notice vs M13 `6ca3a05` (116 / 118; merge tree OID `043008013d57c357bb840a9ffa253e485fa601b7`) from shared upstream UI paths reworked by M14; M14 adds zero new branch-introduced conflict paths, and the new M14 files (`src/style/tokens.rs`, `src/layout/presets.rs`, `src/screen/shell.rs`, `src/modal/command_palette.rs`, `src/ui_verification.rs`, `docs/architecture/UI_DESIGN_SYSTEM.md`) do not conflict with `upstream/main`; the 3 branch-introduced conflicts remain `exchange/Cargo.toml`, `exchange/src/adapter/hub/bybit/stream.rs`, `exchange/src/adapter/hub/mexc/stream.rs` (M11.1); see [UPSTREAM.md](UPSTREAM.md) |

### 1.5 Release and PR readiness

- [x] M14 commits through `a16675f` were pushed and the cross-platform
  `.github/workflows/refactor-ci.yml` quality-only workflow verified: M14
  `Refactor CI` run `52429886641` on `a16675f` passed Linux `ubuntu-latest`
  (job `162186415149`, 12m03s), Windows `windows-latest` (job `162186415314`,
  12m46s), and macOS `macos-15-intel` (job `162186415429`, 18m04s). Previous
  M13 run `52382916696` on `6ca3a05` passed Linux, Windows, and macOS; final
  M12 run `52361919885` on `8932952` passed Linux, macOS, and Windows.
- [ ] M14.3 commits `4bcfecb`..`e3a5e85` remain local and have not yet been
  pushed; remote `Refactor CI` is pending explicit push authorization (M14.2L–N
  commits `d8fa09d`..`86f77ae`, M14.2 commits `bafffdf`..`34edd05`, and M14.1
  commits were also pending push).
- [ ] Interactive manual GUI smoke testing and live GitHub/exchange API runtime
  verification with an isolated `FLOWSURFACE_DATA_PATH` still require human
  execution (do not launch the GUI without an explicit user request); record the
  built commit, platform, and any manual limitations. This includes M14.3 UI
  checks (responsive pane headers and overflow menu, fixed Candlestick drawing
  rail with categories and favorites, Settings Updates section and update
  banners, Heatmap Indicator Manager iceberg toggle) and live GitHub release/tag
  update checks (ETag/304, rate-limit, offline, browser-only open/download).
  Automated real-GPU wgpu headless visual verification for M14.1, M14.2, and
  M14.3 is recorded in section 1.3.
- [ ] Write the PR description using
  [`.github/PULL_REQUEST_TEMPLATE.md`](../../.github/PULL_REQUEST_TEMPLATE.md)
  with explicit AI-assistance disclosure: AGY as architect/reviewer and
  Freebuff MCP as implementation agent. Include compatibility impact.
- [ ] Decide whether to remove or archive the root `TODO.md` before the final PR.
- [x] Local 14-command workspace quality gate, compatibility invariants, visual
  verification evidence, and release checklist/runbook are complete for
  `03cbd8c`; M14.4 is Done & Verified (local quality gate and real GPU visual
  verification complete; remote CI pending push).
- [x] Local 14-command workspace quality gate, compatibility invariants, visual
  verification evidence, and release checklist/runbook are complete for
  `e3a5e85`; M14.3 is Done & Verified (local quality gate and real GPU visual
  verification complete; remote CI pending push).
- [x] Previous M14.2L–N local 14-command gate, compatibility invariants, visual
  verification evidence, and release checklist/runbook were complete for
  `86f77ae` (remote CI pending push).

- [x] M14.4 complete 14-command local quality gate, 20-render real-GPU wgpu
  headless visual qualification, and isolated release desktop capture passed
  on `03cbd8c`.
- [ ] M14.4 commits `cef23df`..`03cbd8c` are local and unpushed; remote
  `Refactor CI` is pending explicit push authorization.
- [ ] M14.4 manual checks remain pending human execution as a live interactive
  mouse/keyboard session against live exchange WebSocket/REST endpoints:
  workspace switcher and market switcher keyboard behavior, drag reorder in the
  switcher and Workspace Manager, duplicate-with-market, reset-to-template
  provenance gating, `Ctrl+1–9` workspace switching, workspace auto-save/startup
  restore, and live market switching across workspace-following and independent
  panes.

## 2. Operational Runbook

### 2.1 Diagnostic log telemetry tags and remediation playbook

| Telemetry tag(s) | Meaning | Remediation |
| --- | --- | --- |
| `WS EventQueuePressure` | WebSocket event pressure telemetry: high watermark, coalesced depth/kline/trade batches, orderflow gaps, and overflow resyncs. | Expected under sustained feed bursts; coalescing and resync protect state. If `overflow_resyncs` keeps increasing, reduce active subscriptions or panes, check link/venue latency, and verify backfill coverage after reconnect. |
| `WebSocket raw frame queue overflow (backpressure)` | Raw frame queue reached its slot/byte bound (`RAW_FRAME_QUEUE_CAPACITY = 512`, `8 MiB` cap). Oversized frames are admitted only when the queue is empty. | Let the session drain and resync; check for a slow consumer or large bursts. If repeated, reduce stream count or inspect the venue feed for oversized frames. |
| `WebSocket event queue overflow (backpressure)` | Per-event bounded `EventQueue` overflowed and the session applies backpressure/resync rather than silent desync. | Confirm the session resyncs and backfill repairs gaps; inspect `WS EventQueuePressure` counters. Reduce concurrent high-rate streams if persistent. |
| `CACHE WorkerQueueFull` | Persistent cache worker queue reached `CACHE_WORKER_QUEUE_CAPACITY` and shed work. | Back off concurrent cache work and let the worker drain; avoid overlapping large backfills. Work is refetchable from the venue or archive. If frequent, inspect saturation replay thresholds in [BENCHMARKS.md](BENCHMARKS.md). |
| `CACHE WorkerBudgetFull` | Persistent cache write exceeded the worker byte budget and was shed. | Same as queue saturation; retry after pending writes drain. If persistent, split large fetch ranges or verify cache pressure against the documented byte budget. |
| `CACHE ControlQueueWaiting` | A cache control/invalidation job waited for worker capacity instead of being dropped. | Expected during saturation; control invalidation still executes. If frequent, reduce background cache load. |
| `CACHE WriteRejected` | A cache write was rejected because its epoch is stale (`reason=stale_epoch`). | Expected after cache invalidation or epoch change. No action if it follows a clear/invalidation; if continuous, verify epoch bumps are not looping and refetch affected ranges. |
| `CACHE WriteSkipped` | A stale-epoch write was skipped before queue insertion. | Same as `WriteRejected`; stale work is intentionally ignored so old data cannot overwrite new cache state. |
| `CACHE JobPanicked` | A persistent cache worker job panicked; panic isolation keeps the worker available. | Capture the log with operation context and report a bug. Restart if needed; for a persistent failure, test with an isolated `FLOWSURFACE_DATA_PATH` and quarantine the cache as described below. |
| `GEX SaveSkipped` | GEX snapshot save skipped because its generation or revision is stale. | Expected when a newer snapshot or invalidation supersedes the write. No action unless it repeats without newer data appearing; then check invalidation/revision churn. |
| `GEX PersistentInvalidated` | Persisted GEX snapshot was invalidated for the recorded `owner`/`epoch`; the next valid snapshot rewrites it. | Expected after owner/epoch changes. If it repeats while GEX data never appears, verify fetch completion and retargeting/epoch handling. |
| `GEX FetchCompletionIgnored` | A GEX fetch completion arrived for a stale epoch and was ignored. | Expected after invalidation, retargeting, or underlying change. If all completions are ignored, inspect epoch transitions and the fetch owner. |
| `GEX WriterPanicked` | GEX persistence writer panicked; panic isolation leaves the prior valid file intact. | Capture the log and restart. The atomic replacement keeps the prior valid `gex_option_chain_v1.json`; if the file is repeatedly rejected, move it aside in an isolated data directory and refetch. |
| `HEATMAP PauseBufferOverflow` | Heatmap pause buffer exceeded its bound (`MAX_PAUSE_BUFFER_SNAPSHOTS = 2,048`); history is preserved with an explicit discontinuity marker (`action=preserve_history_mark_discontinuity`). | Expected after a long pause away from the live edge. Replay is bounded (`MAX_PAUSE_REPLAY_PER_STEP = 256`) and timestamp-ordered; resume to the live edge or reduce pause duration. The discontinuity markers explain the gap. |

### 2.2 Cache quarantine, invalidation, and isolated testing

`data::data_path` checks `FLOWSURFACE_DATA_PATH` first and then falls back to
the platform data directory under `flowsurface/`. Never run destructive cleanup
against the normal data directory when testing.

#### Isolated test setup

1. Create a throwaway directory outside the real data directory.
2. Set `FLOWSURFACE_DATA_PATH` for the test process only. In PowerShell:
   `$env:FLOWSURFACE_DATA_PATH = "C:\temp\flowdepth-m11-test"`. In bash:
   `export FLOWSURFACE_DATA_PATH="/tmp/flowdepth-m11-test"`.
3. Launch only the build requested for the test and confirm it uses the isolated
   directory. Expect `saved-state.json`, `metadata-cache.json`,
   `market_data/cache/market.redb`, `gex_option_chain_v1.json`, and `logs/` in
   that directory.
4. When finished, close the application and delete the throwaway directory.

#### Cache invalidation and quarantine

- Normal invalidation: use the application's cache clear action. Cache work is
  handed to the bounded worker; an epoch bump makes in-flight stale writes log
  `CACHE WriteRejected` or `CACHE WriteSkipped` and be ignored. The cache is
  rebuilt on demand.
- Manual reset in an isolated directory: close the application first, then
  rename or remove `market_data/cache/market.redb`. Restarting recreates the
  schema 3 cache. Do not delete the database while the application is running.
- Corrupt database: the cache performs semantic validation; an invalid or
  corrupt `market.redb` is quarantined and recreated. Check the log for the
  quarantine event and inspect the isolated data directory for the quarantined
  file before reporting a defect.
- GEX snapshot reset: close the application, then move
  `gex_option_chain_v1.json` aside in the isolated directory. The next GEX
  fetch writes a fresh schema 1 snapshot atomically; an interrupted replacement
  preserves the prior valid file.
- Saved-state reset: close the application and back up `saved-state.json` and
  its backups before removing them from the isolated directory. Saved-state v1
  remains compatible.

## 3. Independent AGY Review Log (Phase II: M9A – M14.3)

AGY acted as architect/reviewer; Freebuff MCP acted as implementation agent.
Completed tasks either passed independent review on the first pass (`APPROVED`
after independent diff review and validation) or had concrete
`REQUEST_CHANGES` findings fixed before `APPROVED`, as recorded in the
`Review cycle` column below. The M11 documentation pack was committed with
`495b6f1` and `88a45dd`. The M12 documentation pack was committed in
`00afd48`. The M13 documentation pack was committed in `c7fa474`
(`docs(architecture): synchronize M13 workspace docs, benchmarks, and green CI
run 52382916696 [skip-ci]`). The M14 documentation pack is synchronized for
verified code `a16675f` (M14J-2 docs completion, conversation
`2026-12-29T02-37-17.215Z`). The M14.1 documentation pack is synchronized for
verified code `1ef9d40` (8 atomic commits `cd34cc8`..`1ef9d40` on top of M14
documentation HEAD `69c9064`). The M14.2 documentation pack was synchronized for
verified code `34edd05` (13 atomic commits `bafffdf`..`34edd05` on top of M14.1
documentation HEAD `f8783a0`; all APPROVED after AGY review, with
`REQUEST_CHANGES` fixed first on M14.2D-2, M14.2E-3, and M14.2H). The M14.2L–N
documentation pack is synchronized for verified code `86f77ae` (3 atomic commits
`d8fa09d`..`86f77ae` on top of M14.2 documentation HEAD `2b99716`; all APPROVED
after AGY review, with `REQUEST_CHANGES` fixed first on M14.2L and first-pass
`APPROVED` on M14.2M and M14.2N; Freebuff persistent conversation IDs:
`2026-12-30T13-43-47.440Z` (M14.2L initial); `2026-12-30T14-03-28.871Z`
(M14.2L revision, M14.2M, M14.2N, docs)). The M14.3 documentation pack is
synchronized for verified code `e3a5e85` (11 atomic commits `4bcfecb`..`e3a5e85`
on top of M14.2L–N documentation HEAD `689c232`; all APPROVED after AGY review,
with `REQUEST_CHANGES` fixed first on M14.3A, M14.3B, M14.3D, M14.3E, M14.3H,
M14.3I, and M14.3J-1, and first-pass `APPROVED` on M14.3C, M14.3F, M14.3G, and
M14.3J-1b).

### M9A: Correctness remediation

Freebuff persistent conversation ID: `2026-12-26T18-11-14.069Z`

| Task | Commit(s) and subject | Changed files | Review cycle | Verified tests |
| --- | --- | --- | --- | --- |
| M9A-1 | `04cc9d8` `fix(dashboard): canonicalize market-data routing, store identity, and watermarks` | `data/src/store.rs`, `data/src/store/depth.rs`, `data/src/store/klines.rs`, `data/src/store/tests.rs`, `data/src/store/tick_cursor.rs`, `data/src/store/trades.rs`, `src/chart/heatmap.rs`, `src/chart/kline.rs`, `src/connector/market.rs`, `src/screen/dashboard.rs`, `src/screen/dashboard/stream_index.rs` | `REQUEST_CHANGES` (test helper ticksize/qty order + Heatmap cross-metadata test) -> `APPROVED` | Store/dashboard/heatmap unit tests; M9A closure quality gate (631 passed, 0 failed, 11 ignored; 6 doctests; 9 core + 27 catalog sources) |
| M9A-2 | `42e4928` `fix(cache): bound persistent cache worker resources, epoch gating, and async GEX cache I/O` | `src/app/market_events.rs`, `src/app/tick.rs`, `src/connector/fetcher.rs`, `src/connector/gex.rs`, `src/connector/gex/coordinator.rs`, `src/connector/gex/tests.rs`, `src/connector/persistent_cache.rs`, `src/main.rs` | `REQUEST_CHANGES` (clippy redundant closure, stale allow, saturated `clear_market_cache_async` control lane & upfront `StaleEpoch` rejection) -> `APPROVED` | Cache worker and GEX unit tests (`src/connector/persistent_cache.rs`, `src/connector/gex/tests.rs`); M9A closure quality gate |
| M9A-3 | `37ca5fd` `fix(gex): harden persistence epochs, async invalidation, and atomic replacement` | `src/app/layout_window.rs`, `src/app/market_events.rs`, `src/app/modals.rs`, `src/app/tick.rs`, `src/connector/gex.rs`, `src/connector/gex/coordinator.rs`, `src/connector/gex/fetch.rs`, `src/connector/gex/persistence.rs`, `src/connector/gex/tests.rs`, `src/main.rs` | `APPROVED` (first pass) | GEX persistence/epoch unit tests (`src/connector/gex/tests.rs`); M9A closure quality gate |
| M9A-4 | `7f08286` `fix(heatmap): preserve depth history across pause overflow with explicit discontinuities and bounded replay` | `data/src/chart/heatmap.rs`, `src/chart/heatmap.rs` | `REQUEST_CHANGES` (O(1) discontinuity-bridging guard for absent levels & drop frames `< last_snapshot_time`) -> `APPROVED` | Heatmap discontinuity/pause-replay unit tests; M9A closure quality gate |
| M9A docs | `406c283` `docs(roadmap): record verified M9A completion and updated upstream reference` | `TODO.md`, `docs/architecture/ROADMAP.md` | `APPROVED` (first pass) | Documentation-only; no code tests required |

### M9B: End-to-end market-data backpressure

Freebuff persistent conversation ID: `2026-12-26T20-44-55.463Z`

| Task | Commit(s) and subject | Changed files | Review cycle | Verified tests |
| --- | --- | --- | --- | --- |
| M9B transport | `75f18ce` `feat(exchange): enforce bounded WS transport and event-aware backpressure` | `exchange/Cargo.toml`, `exchange/src/adapter/ws.rs` | `REQUEST_CHANGES` (non-blocking `OpCode::Ping` & empty-queue oversized-frame admission) -> `APPROVED` | Deterministic WebSocket backpressure/resync tests under default features and `--all-features`; `ws_backpressure_replay_benchmark` opt-in benchmark |
| M9B propagation | `4ca47d4` `fix(dashboard): propagate orderflow gaps and depth discontinuities downstream` | `src/chart/heatmap.rs`, `src/connector/iceberg.rs`, `src/screen/dashboard.rs` | `APPROVED` (first pass) | Dashboard/orderflow/heatmap discontinuity tests; M9 workspace quality gate |

### M9C: Release and replay benchmarks

Freebuff persistent conversation ID: `2026-12-26T21-25-50.813Z`

| Task | Commit(s) and subject | Changed files | Review cycle | Verified tests |
| --- | --- | --- | --- | --- |
| M9C-1 | `2cd9e24` `perf(bench): add deterministic end-to-end replay, backpressure, and saturation benchmarks` | `data/Cargo.toml`, `data/benches/e2e_replay.rs`, `exchange/src/adapter/ws.rs`, `src/bench_replay.rs`, `src/connector/persistent_cache.rs`, `src/main.rs`, `src/screen/dashboard.rs` | `REQUEST_CHANGES` (bench format arg & clippy lints in `e2e_replay.rs` / `ws.rs`) -> `APPROVED` | Release replay benchmarks executed (`e2e_replay`, `bench_replay`, `ws_backpressure_replay_benchmark`); results and thresholds recorded in [BENCHMARKS.md](BENCHMARKS.md) |
| M9C docs | `3a8bde7` `docs(benchmarks): record M9C replay benchmarks, develop comparison, and thresholds` | `TODO.md`, `docs/architecture/BENCHMARKS.md`, `docs/architecture/ROADMAP.md` | `APPROVED` (first pass) | Documentation-only; benchmark results reproduced and recorded |

### M10: Deep architectural re-engineering

Freebuff persistent conversation ID: `2026-12-26T22-12-09.290Z`

| Task | Commit(s) and subject | Changed files | Review cycle | Verified tests |
| --- | --- | --- | --- | --- |
| M10-1 (M10B) | `4e91140` `refactor(dashboard): extract reconnect backfill state and policies into dashboard::backfill` | `src/screen/dashboard.rs`, `src/screen/dashboard/backfill.rs` | `APPROVED` (first pass) | Dashboard backfill/reconnect unit tests; final local gate on `49fd1e3` |
| M10-2 (M10D) | `f37d22b` `refactor(fetcher): extract diagnostic formatters and pure fetch policies into submodules` | `src/connector/fetcher.rs`, `src/connector/fetcher/format.rs`, `src/connector/fetcher/policy.rs` | `APPROVED` (first pass) | Fetcher format/policy unit tests; final local gate on `49fd1e3` |
| M10-3 (M10C) | `f3e989b` `refactor(charts): extract volume bubbles overlay from kline into kline::overlay::bubbles` | `src/chart/kline.rs`, `src/chart/kline/overlay/bubbles.rs`, `src/chart/kline/overlay/mod.rs` | `APPROVED` (first pass) | Kline overlay unit tests; final local gate on `49fd1e3` |
| M10-4 (CI + M10E + M10F) | `15453b9` `ci(quality): add cross-platform quality-only workflow for refactor branches`; `49fd1e3` `refactor(exchange): share OI limit helper and verify indicator catalog invariants` | `.github/workflows/refactor-ci.yml`; `data/src/chart/indicator.rs`, `data/src/chart/indicator/catalog.rs`, `exchange/src/adapter.rs`, `exchange/src/adapter/hub/binance/fetch.rs`, `exchange/src/adapter/hub/bybit/fetch.rs` | `APPROVED` (first pass) | OI limit unit tests, indicator catalog invariant tests, and local 11-command gate on `49fd1e3` (659 passed / 13 ignored default; 647 passed / 12 ignored all-features; 6 doctests; 9 core + 27 catalog sources); later verified cross-platform by final post-M11.1 `Refactor CI` run `52123977769` on `36b4a35` |

### M11: Final qualification and upstream compatibility

Freebuff persistent conversation ID: `2026-12-26T23-08-44.378Z`

| Task | Commit(s) and subject | Changed files | Review cycle | Verified tests |
| --- | --- | --- | --- | --- |
| M11 docs (this pack) | `495b6f1` `docs(benchmarks): record M11.1 persistent soak and interleaved A/B results`; `88a45dd` `docs(architecture): update roadmap, checklist, ADRs, architecture, and upstream report for M11.1` | `docs/architecture/ADR.md`, `docs/architecture/ARCHITECTURE.md`, `docs/architecture/UPSTREAM.md`, `docs/architecture/RELEASE_CHECKLIST.md`, `docs/architecture/ROADMAP.md`, `TODO.md` | `REQUEST_CHANGES` (review polish) -> `APPROVED` | Documentation-only; `git diff --check`; local 11-command gate on `49fd1e3` recorded in section 1.2; final post-M11.1 `Refactor CI` run `52123977769` passed on all three platforms; manual GUI smoke test pending human execution |

### M11.1: Final stabilization and acceptance

Freebuff persistent conversation IDs: `2026-12-26T23-08-44.378Z` (Tasks 1–6); `2026-12-27T13-38-19.237Z` (Tasks 7–8)

| Task | Commit(s) and subject | Review / verification |
| --- | --- | --- |
| M11.1 Task 1 | `ea8ae11` `docs(todo): add M11.1 stabilization tracking section`; `b75b742` `fix(app): guard Windows-only Arc import in layout_window` | Verified green on Linux `ubuntu-latest`, macOS `macos-15-intel`, Windows `windows-latest` (`Refactor CI` run `52102695781`) |
| M11.1 Task 2 | `c2d2a46` `fix(exchange): enforce genuinely bounded websocket event queues` | Strict queue invariant, bounded `BookDelta`/disconnect reasons, lossless compaction, `capacity_waker` + `send_critical_async`, bounded critical wait preserving heartbeat liveness |
| M11.1 Task 3 | `fcf104f` `fix(binance): isolate multi-market raw orderflow trade batches and gaps` | Per-ticker `TradeAdapter` buffering with global cap and isolated shedding/gap markers, homogeneous fast path + mixed-batch partitioning, guaranteed multi-market `Reconnect` delivery |
| M11.1 Task 4 | `64ef482` `fix(gex): track async cache load states and recover from transient failures` | Typed `CacheReadError`, `CacheLoadState`, bounded exponential backoff retries from `take_cache_load_requests(now)`, stale-epoch/invalidation protection |
| M11.1 Task 5 | `4078fa9` `fix(cache): add bounded explicit shutdown and restart flush for cache worker` | `shutdown_with_timeout` + `flush_with_timeout` on `CACHE_WORKER`, `CACHE_WORKER_SHUTDOWN_TIMEOUT = 3s`, wired on exit/restart/startup exit/post-`daemon.run()` |
| M11.1 Task 6 | `e13d330` `fix(heatmap): propagate depth coalescing and resync discontinuities end-to-end` | `Event::DepthDiscontinuous` (`Coalesced`/`Resynced`), `DepthSyncMachine::take_resynced`, `TickerStore::mark_depth_discontinuity`, `ShaderHeatmap`/`GridRing` gap clearing, both heatmap types marked on disconnect |
| M11.1 Task 7 | `3d63d7c` `perf(bench): add persistent-instance sustained-session soak benchmarks` | Persistent-instance soak benchmarks + `TickerStore::approx_bytes`; local 11-command gate on `3d63d7c` passed (688 default / 667 all-features / 6 doctests / 9+27 indicators); upstream merge-tree 118 notices vs `origin/develop` 115 (+3, zero new by M11.1) |
| M11.1 Task 7 (CI) | `4ce0429` `ci(develop): run default-features clippy, tests, and doctests on develop PRs` | Added default-features Clippy, tests, and doctests to the `quality` job so PRs targeting `develop` run all bounded WebSocket tests |
| M11.1 follow-up | `495b6f1` `docs(benchmarks): record M11.1 persistent soak and interleaved A/B results` | Recorded M11.1 persistent-instance soak and 3-round interleaved A/B benchmark results; updated `TODO.md` and `BENCHMARKS.md` |
| M11.1 follow-up | `88a45dd` `docs(architecture): update roadmap, checklist, ADRs, architecture, and upstream report for M11.1` | Updated `ROADMAP.md`, `RELEASE_CHECKLIST.md`, `ADR.md` (ADR-14/ADR-15), `ARCHITECTURE.md`, and `UPSTREAM.md` for verified M11.1 facts |
| M11.1 follow-up | `36b4a35` `test(cache): synchronize reservation check in panic shutdown test` | Fixed deterministic Windows test race from `Refactor CI` run `52121581603`; targeted test and full `connector::persistent_cache` module passed locally with `RUSTFLAGS="-D warnings"` (1 + 29 tests) |
| M11.1 Task 8 | Final qualification gate and M11.1 qualification report | Local 11-command gate passed on `3d63d7c`; final post-M11.1 cross-platform `Refactor CI` run `52123977769` on `36b4a35` passed on Linux `ubuntu-latest` (job `161175096478`, 5m51s), macOS `macos-15-intel` (job `161175096281`, 15m22s), and Windows `windows-latest` (job `161175096590`, 16m38s); manual GUI smoke tests still require human execution per `AGENTS.md` |

### M12: Deep architectural decomposition & decoupling - Done & Verified (automated cross-platform qualification; manual GUI smoke test pending human execution)

Freebuff persistent conversation IDs: `2026-12-27T16-08-03.004Z` (M12A, M12C-0); `2026-12-27T16-49-04.333Z` (M12B1–B2); `2026-12-27T17-19-41.320Z` (M12C1–D1); `2026-12-27T17-45-45.939Z` (M12D2); `2026-12-27T18-02-33.164Z` (M12D3–E1); `2026-12-27T18-21-11.288Z` (M12E2–E3); `2026-12-27T18-39-17.811Z` (M12F1 initial); `2026-12-27T18-55-22.871Z` (M12F1 continuation, M12F2); `2026-12-27T19-14-17.627Z` (M12G1); `2026-12-28T17-11-35.916Z` (M12G2–H1); `2026-12-28T17-36-29.371Z` (M12H2–H3); `2026-12-28T18-04-56.749Z` (M12I1 initial); `2026-12-28T18-21-23.996Z` (M12I1 continuation, M12I2–J1); `2026-12-28T18-52-57.048Z` (M12K docs)

| Task | Commit(s) and subject | Conversation ID | Review cycle | Verified tests / evidence |
| --- | --- | --- | --- | --- |
| M12A | `628e691` `docs(todo): add evidence-based M12 architectural decomposition roadmap` | `2026-12-27T16-08-03.004Z` | `APPROVED` (first pass) | Documentation-only; baseline hotspots, scope exclusions, and atomic M12 checklist |
| M12C-0 | `7ed758a` `fix(cache): distinguish storage, corrupt, and missing GEX cache reads` | `2026-12-27T16-08-03.004Z` | `APPROVED` (first pass) | 32/32 cache + 104/104 GEX tests; missing, corrupt, storage-error, worker-error, and bucket-preservation paths |
| M12B1 | `4413e44` `refactor(exchange): extract ws event queue, raw frame queue, and tests` | `2026-12-27T16-49-04.333Z` | `APPROVED` (first pass) | Default and `--all-features` tests passed |
| M12B2 | `1e6ce6f` `refactor(exchange): extract ws heartbeat, transport, and session lifecycle` | `2026-12-27T16-49-04.333Z` | `APPROVED` (first pass) | Default and `--all-features` tests passed |
| M12C1 | `c6b35d9` `refactor(cache): extract persistent cache error, codec, and coverage modules` | `2026-12-27T17-19-41.320Z` | `APPROVED` (first pass) | Covered by M12 local 11-command gate on `8932952` |
| M12C2 | `8d311ff` `refactor(cache): extract persistent cache worker, database, gex store, and tests` | `2026-12-27T17-19-41.320Z` | `APPROVED` (first pass) | Covered by M12 local 11-command gate on `8932952` |
| M12D1 | `588d2bb` `refactor(dashboard): extract GEX sync and liquidity reconciliation into dashboard::gex` | `2026-12-27T17-19-41.320Z` | `APPROVED` (first pass) | Covered by M12 local 11-command gate on `8932952` |
| M12D2 | `66e029b` `refactor(dashboard): extract market-data ingestion and trade fetch tracker` | `2026-12-27T17-45-45.939Z` | `APPROVED` (first pass) | Covered by M12 local 11-command gate on `8932952` |
| M12D3 | `1f248d1` `refactor(dashboard): extract popout docking and layout lifecycle modules` | `2026-12-27T18-02-33.164Z` | `APPROVED` (first pass) | Covered by M12 local 11-command gate on `8932952` |
| M12E1 | `db7002f` `refactor(pane): extract pane content model and GEX asset helpers` | `2026-12-27T18-02-33.164Z` | `APPROVED` (first pass) | Covered by M12 local 11-command gate on `8932952` |
| M12E2 | `35f21a8` `refactor(pane): extract pane view rendering and controls` | `2026-12-27T18-21-11.288Z` | `APPROVED` (first pass) | Covered by M12 local 11-command gate on `8932952` |
| M12E3 | `4ac47c1` `refactor(pane): separate pane setup, stream planning, and event handling` | `2026-12-27T18-21-11.288Z` | `REQUEST_CHANGES` (`clippy::question_mark` in `pane/update.rs:606`) -> `APPROVED` | Covered by M12 local 11-command gate on `8932952` |
| M12F1 | `5ad5f63` `refactor(gex): extract failure backoff, proxy, and derive state owners` | `2026-12-27T18-39-17.811Z`, `2026-12-27T18-55-22.871Z` | `APPROVED` after wiring completion | Covered by M12 local 11-command gate on `8932952` |
| M12F2 | `a96f98d` `refactor(gex): extract chain, quantwheel, and cache-load state owners` | `2026-12-27T18-55-22.871Z` | `APPROVED` (first pass) | Covered by M12 local 11-command gate on `8932952` |
| M12G1 | `8f8a9d2` `refactor(fetcher): extract fetch types and request handler state` | `2026-12-27T19-14-17.627Z` | `APPROVED` (first pass) | Verified cross-platform in `Refactor CI` run `52342082838` on `8f8a9d2` |
| M12G2 | `f05598e` `refactor(fetcher): separate request admission and domain fetch tasks` | `2026-12-28T17-11-35.916Z` | `REQUEST_CHANGES` (`clippy::ptr_arg` in `trades.rs` + `clippy::items_after_test_module` in `kline.rs`) -> `APPROVED` | Covered by M12 local 11-command gate on `8932952` |
| M12H1 | `5e0797d` `refactor(charts): separate kline state transitions and fetch planning` | `2026-12-28T17-11-35.916Z` | `APPROVED` (first pass) | Covered by M12 local 11-command gate on `8932952` |
| M12H2 | `b614e73` `refactor(charts): separate kline canvas rendering into kline::render` | `2026-12-28T17-36-29.371Z` | `REQUEST_CHANGES` (`clippy::needless_bool` in `kline/render.rs:540`) -> `APPROVED` | Covered by M12 local 11-command gate on `8932952` |
| M12H3 | `621bf7d` `refactor(charts): separate heatmap state machine from canvas rendering` | `2026-12-28T17-36-29.371Z` | `APPROVED` (first pass) | Covered by M12 local 11-command gate on `8932952` |
| M12I1 | `3b33c9c` `refactor(app): group window, docking, and workspace state ownership` | `2026-12-28T18-04-56.749Z`, `2026-12-28T18-21-23.996Z` | `REQUEST_CHANGES` (`clippy::derivable_impls` on `DockingState`) -> `APPROVED` | Covered by M12 local 11-command gate on `8932952` |
| M12I2 | `20e3248` `refactor(app): group market, gex, and modal state and narrow handlers` | `2026-12-28T18-21-23.996Z` | `APPROVED` (first pass) | Covered by M12 local 11-command gate on `8932952` |
| M12J1 | `8932952` `refactor(workspace): tighten visibility, deduplicate chart helpers, and clean stale allows` | `2026-12-28T18-21-23.996Z` | `APPROVED` (first pass) | Full 11-command local gate on `8932952` passed (694 default / 673 all-features / 6 doctests / 9+27 indicators); release benchmarks and persistent soak comparison recorded |
| M12K docs | Verified code `8932952`; docs committed in `00afd48` | `2026-12-28T18-52-57.048Z` | Done & Verified (automated cross-platform qualification; manual GUI smoke test pending human execution) | Local gate on `8932952` passed; checkpoint `52342082838` green on Linux/macOS/Windows; final `52361919885` passed Linux `ubuntu-latest` (job `161955794319`, 5m15s), macOS `macos-15-intel` (job `161955794350`, 15m01s), and Windows `windows-latest` (job `161955793693`, 9m58s); `git diff --check` and cross-doc invariants checked |

### M13: Cargo workspace extraction of `flowsurface-cache` and `flowsurface-gex` - Done & Verified (automated cross-platform qualification; manual GUI smoke test pending human execution)

Freebuff persistent conversation IDs: `2026-12-28T19-36-12.881Z` (M13A–M13D); `2026-12-28T20-42-21.214Z` (M13E, M13F docs)

| Task | Commit(s) and subject | Conversation ID | Review cycle | Verified tests / evidence |
| --- | --- | --- | --- | --- |
| M13A | No commit (read-only baseline and dependency discovery) | `2026-12-28T19-36-12.881Z` | `APPROVED` | 3-round strictly interleaved A/B (M11.1 `3d63d7c` vs M12 `8932952`): all 6 previously reported discrepancies converge within host noise (−0.49% to +3.91% median-of-3) with identical soak/queue/memory invariants; transitive `iced_core` through `flowsurface-data` verified |
| M13B | `c3f8276` `refactor(cache): extract flowsurface-cache workspace crate` | `2026-12-28T19-36-12.881Z` | `APPROVED` (first pass) | 32/32 standalone tests; `cache/` (`lib,codec,coverage,database,error,gex,worker,tests`); pure re-export facade in `src/connector/persistent_cache.rs`; `redb`, `bincode`, `tokio` promoted to `[workspace.dependencies]`; direct `redb`/`bincode` removed from root binary |
| M13C | `dfc88d4` `refactor(gex): extract flowsurface-gex workspace crate` | `2026-12-28T19-36-12.881Z` | `APPROVED` (first pass) | 47/47 standalone tests; `gex/` (`lib,coordinator,coordinator/{cache_load,chain,derive,failure,proxy,quantwheel},fetch,persistence,tests`); pure 8-line facade in `src/connector/gex.rs`; `GexDataCoordinator`, provider state owners and GEX persistence ownership moved to `flowsurface-gex`; 14-line `persistent_cache.rs` facade |
| M13D | `fb6b6d3` `refactor(workspace): narrow cache and gex public APIs` | `2026-12-28T19-36-12.881Z` | `APPROVED` (first pass) | `MarketDataCache::clear_all` narrowed to `pub(super)`; `GexDataCoordinator::new` and internal fetch/persistence fields/constants narrowed to `pub(crate)`; test-only methods moved to `#[cfg(test)]`; dead `quantwheel_expiry_filter` removed; default and `--all-features` feature propagation verified (`unbounded-channel`, `test-support`, `debug`) |
| M13E | `6ca3a05` `test(architecture): enforce M13 workspace dependency and facade invariants` | `2026-12-28T20-42-21.214Z` | `APPROVED` (first pass) | 3/3 root architecture tests (`workspace_dependency_boundaries_and_acyclicity`, `compatibility_facades_contain_no_duplicated_implementation`, `extracted_crates_keep_internal_modules_and_singletons_private`); clippy `--test workspace_architecture` passed with default features and `--all-features` |
| M13 local qualification | Verified code `6ca3a05` | -- | Verified | Complete 11-command Windows gate (Windows x64, `rustc 1.95.0`, `RUSTFLAGS="-D warnings"`): 697 default passed / 0 failed / 13 ignored; 676 all-features passed / 0 failed / 12 ignored; 6 doctests; 9/9 core + 27/27 catalog; standalone `flowsurface-cache` 32/32 and `flowsurface-gex` 47/47; release benchmarks, soak, and crate build times recorded |
| M13 compatibility invariants | `6ca3a05` vs `origin/develop` (`af06eb9`) and `upstream/main` (`1db6b67`) | -- | Verified | `Cargo.lock` adds only the two local workspace packages with zero external dependency changes; `indicator-engine/`, `data/indicators/sources`, `indicators/sources` unchanged; all persistence formats preserved; upstream merge-tree OID `043008013d57c357bb840a9ffa253e485fa601b7`, 116 conflicting paths / 118 notices vs `origin/develop` 113 / 115 (zero new by M13) |
| M13 cross-platform CI | `6ca3a05`, `Refactor CI` run `52382916696` | -- | PASSED on Linux, Windows, and macOS | Linux `ubuntu-latest` (job `162037061709`) passed in 8m12s; Windows `windows-latest` (job `162037060907`) passed in 15m03s; macOS `macos-15-intel` (job `162037059193`) passed in 16m18s (rerun after initial queued job `162027771508` was cancelled in the runner queue before starting any step) |
| M13F docs | Verified code `6ca3a05`; docs committed in `c7fa474` (`docs(architecture): synchronize M13 workspace docs, benchmarks, and green CI run 52382916696 [skip-ci]`) | `2026-12-28T20-42-21.214Z` | Committed in `c7fa474` | Seven documentation files updated; `git diff --check` clean; cross-platform CI run `52382916696` passed on Linux, Windows, and macOS |

### M14: Flowdepth Professional UI/UX Redesign - Done & Verified (automated cross-platform qualification; manual GUI smoke test pending human execution)

Freebuff persistent conversation IDs: `2026-12-28T22-09-34.046Z` (M14A–M14D1); `2026-12-28T23-10-09.389Z` (M14D1–M14F2); `2026-12-29T00-16-21.630Z` (M14F2–M14G2); `2026-12-29T00-57-13.480Z` (M14G2–M14H1); `2026-12-29T01-13-56.667Z` (M14H1–M14H2); `2026-12-29T01-27-45.114Z` (M14H2–M14I1); `2026-12-29T01-45-04.362Z` (M14I1–M14J); `2026-12-29T02-37-17.215Z` (M14J-2 docs)

| Task | Commit(s) and subject | Conversation ID | Review cycle | Verified tests / evidence |
| --- | --- | --- | --- | --- |
| M14A-1 | `c3bbcd7` `docs(architecture): reconcile M13F commit and define M14 UI/UX design system and roadmap` | `2026-12-28T22-09-34.046Z` | `APPROVED` (first pass) | Documentation-only; reconciled M13F references, added the M14 roadmap/checklist, and created `docs/architecture/UI_DESIGN_SYSTEM.md` |
| M14B-1 | `77b74d8` `feat(style): introduce FlowDepth Obsidian theme and UiTokens design system` | `2026-12-28T22-09-34.046Z` | `REQUEST_CHANGES` (`pane_background` focus washout, `startup_backdrop` transparency, `add_view_card` pressed contrast) -> `APPROVED` | FlowDepth Obsidian palette constants and `default_theme()`/`legacy_flowsurface_theme()` in `data/src/config/theme.rs`; `UiTokens::from_theme` in `src/style/tokens.rs`, re-exported by `src/style.rs`; covered by M14 local gate on `a16675f` |
| M14C-1 | `5a2edf6` `feat(layout): add four editable workspace presets` | `2026-12-28T22-09-34.046Z` | `APPROVED` (first pass) | `WorkspacePreset::{ScalpingOrderFlow, MarketStructure, OptionsIntelligence, FullWorkspace}` in `src/layout/presets.rs`; presets instantiate editable copies and never overwrite user layouts |
| M14C-2 | `c4dd24a` `feat(shell): add global header, data-health status bar, and Obsidian navigation rail` | `2026-12-28T22-09-34.046Z` | `APPROVED` (first pass) | `src/screen/shell.rs` global header and data-health status bar derived from real runtime state only; Obsidian navigation rail in `src/screen/dashboard/sidebar.rs` |
| M14D-1 | `3094ee2` `feat(shell): add keyboard-first Ctrl+K command palette` | `2026-12-28T22-09-34.046Z`, `2026-12-28T23-10-09.389Z` | `REQUEST_CHANGES` (Iced `keyboard::listen().with(palette_open)` subscription keying + Windows `dock_receiver_active` guard) -> `APPROVED` | `CommandPalette`/`PaletteContext`/`CommandAction`/`matching_entries` in `src/modal/command_palette.rs`; covered by M14 local gate on `a16675f` |
| M14D-2 | `bc35585` `feat(pane): modernize pane headers, focus badges, linking pills, and status indicators` | `2026-12-28T23-10-09.389Z` | `APPROVED` (first pass) | Responsive pane headers, focus badges, link pills, and status indicators in `src/screen/dashboard/pane/view.rs` |
| M14E-1 | `cc83fb6` `feat(charts): redesign candlestick, footprint, axes, and drawing toolbar` | `2026-12-28T23-10-09.389Z` | `APPROVED` (first pass) | Tokenized chart chrome, `Azeret Mono` figures, axes, footprint cells, and drawing toolbar |
| M14E-2 | `3ebadda` `feat(heatmap): add configurable liquidity palettes, shader scheme support, and Obsidian overlays` | `2026-12-28T23-10-09.389Z` | `REQUEST_CHANGES` (wire `HeatmapColorScheme` into `ParamsUniform.depth[3]` and `heatmap_tex.wgsl` for `AmberThermal` & `OceanContrast` GPU texture rendering) -> `APPROVED` | `HeatmapColorScheme::{ThemeSemantic, AmberThermal, OceanContrast}` in `data/src/chart/heatmap.rs`; scheme codes 0/1/2 in `scene/uniform.rs` (`params.depth.w`) and `heatmap_tex.wgsl`; Obsidian heatmap overlays |
| M14F-1 | `80632c4` `feat(gex): add visualization modes, heatmap palette config, and contiguous temporal runs` | `2026-12-28T23-10-09.389Z` | `REQUEST_CHANGES` (`clippy::neg_cmp_op_on_partial_ord` in `zones.rs` + box `VisualConfig::Kline(Box<kline::Config>)` for `clippy::large_enum_variant`) -> `APPROVED` | `GexVisualizationMode::{Classic, Zones, ExposureHeatmap}`, `GexHeatmapPalette::{Signed, ThermalIntensity}`, `GexHeatmapCellRun`, and `build_gex_heatmap_runs`; 348 lines of GEX run tests added in `data/src/chart/gex/tests.rs` |
| M14F-2 | `fdfec55` `feat(gex): implement GEX Exposure Heatmap overlay renderer, tooltips, and editor` | `2026-12-28T23-10-09.389Z`, `2026-12-29T00-16-21.630Z` | `REQUEST_CHANGES` (gate `draw_gex_zone_cores` strictly to `GexVisualizationMode::Classic` to prevent foreground clash with `Zones` / `ExposureHeatmap`) -> `APPROVED` | Layered renderer, `GexRenderCache`, cached merged runs, tooltips, and settings editor controls in `src/chart/kline/overlay/gex.rs` and `src/indicators/editors/gex.rs` |
| M14G-1 | `264748f` `feat(panels): redesign DOM ladder and Time & Sales with Obsidian tokens` | `2026-12-29T00-16-21.630Z` | `APPROVED` (first pass) | Tokenized DOM ladder and Time & Sales with monospaced figures (`src/screen/dashboard/panel/{ladder,timeandsales}.rs`) |
| M14G-2 | `b2e26ac` `feat(comparison): redesign comparison chart with Obsidian tokens and contrast-checked legends` | `2026-12-29T00-16-21.630Z`, `2026-12-29T00-57-13.480Z` | `APPROVED` (first pass) | Tokenized comparison chart and shared contrast-checked legend text (`src/widget/chart/comparison.rs`) |
| M14H-1 | `8e77277` `feat(gex): redesign standalone GEX options chart with Obsidian tokens and KPI hierarchy` | `2026-12-29T00-57-13.480Z`, `2026-12-29T01-13-56.667Z` | `REQUEST_CHANGES` (fix duplicate `format!` arg & rustfmt) -> `APPROVED` | Standalone GEX options chart tokenized with KPI hierarchy (`src/widget/chart/gex.rs`) |
| M14H-2 | `8990731` `feat(panels): redesign News Tracker and Indicator Manager with Obsidian tokens` | `2026-12-29T01-13-56.667Z`, `2026-12-29T01-27-45.114Z` | `APPROVED` (first pass) | Tokenized News Tracker and Indicator Manager (`src/chart/news.rs`, `src/indicators/mod.rs`) |
| M14I-1 | `83ce6ee` `test(ui): add cross-resolution, legacy saved-state, and linked-pane verification suite` | `2026-12-29T01-27-45.114Z`, `2026-12-29T01-45-04.362Z` | `APPROVED` (first pass) | `src/ui_verification.rs`: 4 tests for legacy saved-state v1/themes/Classic GEX and heatmap defaults, linked-market switch isolation, cross-resolution/DPI/themes/data-state view construction, and GEX modes/preset opt-in |
| M14I-2 | `a16675f` `refactor(ui): consolidate contrast helpers, resolve workspace clippy lints, and align branding` | `2026-12-29T01-45-04.362Z` | `APPROVED` (first pass) | Shared `readable_text_on` in `src/style/tokens.rs` replaced local contrast helpers across ticks, heatmap overlays, Time & Sales, Comparison, and GEX widgets; workspace Clippy lints resolved with zero new `#[allow(...)]`; `Flowdepth` branding aligned while internal `flowsurface` identifiers, `.flowsurface-template.json`, and `FLOWSURFACE_DATA_PATH` are retained |
| M14 local qualification | Verified code `a16675f` | -- | Verified | 14-command Windows gate (Windows x64, `rustc 1.95.0`, `RUSTFLAGS="-D warnings"`, `--locked`): fmt/check/clippy passed; 763 default passed / 0 failed / 13 ignored (+66 vs M13's 697); 742 all-features passed / 0 failed / 12 ignored (+66 vs M13's 676); 6 doctests; 9/9 core + 27/27 catalog; standalone `flowsurface-cache` 32/32 and `flowsurface-gex` 47/47; `workspace_architecture` 3/3; zero new `#[allow(...)]`; five release benchmark suites recorded in [BENCHMARKS.md](BENCHMARKS.md) with zero confirmed regressions vs M13 `6ca3a05` |
| M14 compatibility invariants | `a16675f` vs `origin/develop` (`af06eb9`) and `upstream/main` (`1db6b67`) | -- | Verified | `git diff c7fa474..a16675f -- Cargo.lock` empty (zero M14 drift; vs `origin/develop` still only the two M13 local packages); `indicator-engine/`, `data/indicators/sources`, `indicators/sources` unchanged in M14 and vs `origin/develop`; saved-state v1 (backward-compatible `GexVisualizationMode::Classic`, `HeatmapColorScheme::ThemeSemantic`, `"flowsurface"` -> `FlowDepth Obsidian` with `"Flowsurface Classic"` preset, `VisualConfig::Kline(Box<kline::Config>)` JSON-identical), `market.redb` schema 3 / `FSCACHE1`, `gex_option_chain_v1.json` schema 1, template v1, and indicator catalog v1 preserved; upstream merge-tree OID `86c421bd8de7195b0d132af77369b9a678e81fce`, 117 conflicting paths / 119 notices (59 content, 5 add/add, 53 modify/delete, 2 other) vs M13 `6ca3a05` 116 / 118 (+1 path/notice from shared upstream UI paths; new M14 files do not conflict) |
| M14 cross-platform CI | `a16675f`, `Refactor CI` run `52429886641` | -- | PASSED on Linux, Windows, and macOS | Linux `ubuntu-latest` (job `162186415149`) passed in 12m03s; Windows `windows-latest` (job `162186415314`) passed in 12m46s; macOS `macos-15-intel` (job `162186415429`) passed in 18m04s |
| M14J docs | Verified code `a16675f`; M14J-2 documentation synchronization | `2026-12-29T02-37-17.215Z` | Done & Verified (documentation synchronized) | Synchronized `TODO.md` and `docs/architecture/{UI_DESIGN_SYSTEM,ADR,BENCHMARKS,ROADMAP,UPSTREAM,ARCHITECTURE,RELEASE_CHECKLIST}.md` for `a16675f`; `git diff --check` clean; manual GUI smoke test pending human execution per `AGENTS.md` |

### M14.1: Visual Qualification & UI/UX Refinement - Done & Verified (local quality gate and real GPU visual qualification; remote CI pending push)

Baseline: M14 documentation HEAD `69c9064`; verified code `1ef9d40` with 8 atomic commits `cd34cc8`..`1ef9d40`.

| Task | Commit(s) and subject | Conversation ID | Review cycle | Verified tests / evidence |
| --- | --- | --- | --- | --- |
| M14.1-1 | `cd34cc8` `fix(ui): clip workspace bounds, lower pane min size, and make GEX pane height-responsive` | -- | `APPROVED` | Live GPU visual verification of 1280×720 header/split + compact GEX strike table |
| M14.1-2 | `7f4d889` `feat(shell): align 4-column Full Workspace preset, header, rail, and status bar to Obsidian target` | -- | `REQUEST_CHANGES` (unused `phase_label`) -> `APPROVED` | Live 4-column 1920×1032 & 1280×720 visual verification |
| M14.1-3 | `79d53ae` `feat(pane): add component titles, neutral Obsidian controls, and centered starter view` | -- | `REQUEST_CHANGES` (inverted `modifier` polarity + narrow-pane header overlap) -> `APPROVED` | Live v2 visual verification |
| M14.1-4 | `a5de2a9` `fix(modal): improve active-state contrast, preset discoverability, settings hierarchy, and palette alignment` | -- | `APPROVED` | Live modal/settings/palette visual verification |
| M14.1-5 | `1e27ffa` `feat(panels): align Time & Sales, DOM ladder, GEX, comparison, news, and X-axis to Obsidian target` | -- | `REQUEST_CHANGES` (borrow + `clippy::needless_borrow` in `ticks.rs`) -> `APPROVED` | Live 4-column visual verification |
| M14.1-6 | `0850375` `feat(gex): overhaul Exposure Heatmap thermal areas, tooltip sizing, and OHLC toolbar clearance` | -- | `REQUEST_CHANGES` (legend swatch spacing + dynamic tooltip width) -> `APPROVED` | Live + 16-hour GPU headless visual verification |
| M14.1-7 | `658e065` `test(ui): add opt-in GPU headless visual qualification snapshots for GEX modes and HiDPI matrix` | -- | `APPROVED` | 13 RTX 5070 GPU headless renders verified |
| M14.1-8 | `1ef9d40` `test(ui): simplify ticker lookup in visual qualification helper` | -- | `APPROVED` | Fixed `clippy::unnecessary_find_map` caught by workspace quality gate |
| M14.1 visual qualification | Verified code `1ef9d40`; Windows 11 Pro x64 / NVIDIA GeForce RTX 5070, isolated `FLOWSURFACE_DATA_PATH` | -- | Verified | Release desktop executable audited across all 4 presets, all 8 view types, modals, maximize/restore, native popout, and themes; 13 real wgpu headless renders verified across GEX modes/palettes/16-hour series and Full Workspace `2560×1440`, `3840×2160`, `125%`, `150%` DPI, `Classic`, and `Custom`; live captures on 1920×1080 displays (`1920×1032` work area, `1280×720` resized); remote `Refactor CI` not yet pushed |
| M14.1 local qualification | Verified code `1ef9d40` | -- | Verified | Complete 14-command Windows gate (`rustc 1.95.0`, `RUSTFLAGS="-D warnings"`, `--locked`): fmt/check/clippy passed default and `--all-features`; 771 passed / 0 failed / 14 ignored default; 750 passed / 0 failed / 13 ignored all-features; 6 doctests each; 9/9 core + 27/27 catalog; standalone `flowsurface-cache` 32/32 and `flowsurface-gex` 47/47; `workspace_architecture` 3/3 |
| M14.1 compatibility invariants | `1ef9d40` vs `69c9064` | -- | Verified | `git diff 69c9064..HEAD -- Cargo.lock indicator-engine/ data/indicators/sources indicators/sources` empty; saved-state v1, `market.redb` schema 3, and `gex_option_chain_v1.json` schema 1 preserved |
| M14.1 docs | Verified code `1ef9d40`; M14.1 documentation synchronization | -- | Done & Verified (documentation synchronized) | Synchronized `TODO.md` and `docs/architecture/{ROADMAP,UI_DESIGN_SYSTEM,RELEASE_CHECKLIST}.md` for `1ef9d40`; `git diff --check` clean; remote `Refactor CI` not yet pushed |

### M14.2: UI/UX Polish & Functional Alignment - Done & Verified (local quality gate and real GPU visual verification; remote CI pending push)

Baseline: M14.1 documentation HEAD `f8783a0`; verified code `34edd05` with 13 atomic commits `bafffdf`..`34edd05` (all APPROVED after AGY review; `REQUEST_CHANGES` fixed first on M14.2D-2, M14.2E-3, and M14.2H). Follow-up M14.2L–N: M14.2 documentation HEAD `2b99716`; verified code `86f77ae` with 3 atomic commits `d8fa09d`..`86f77ae`; Freebuff persistent conversation IDs `2026-12-30T13-43-47.440Z` (M14.2L initial) and `2026-12-30T14-03-28.871Z` (M14.2L revision, M14.2M, M14.2N, docs).

| Task | Commit(s) and subject | Review cycle | Verified tests / evidence |
| --- | --- | --- | --- |
| M14.2A | `bafffdf` `fix(runtime): route ladder depth cleanly and harden binance rate limiting` | `APPROVED` (first pass) | Explicit `Ladder(_)` depth handling and uninitialized valid consumers in `src/screen/dashboard/ingestion.rs` (+4 unit tests); `DynamicBucket` UTC minute-window rollover and `Retry-After` 429/418 cooldowns (clamped 1–300s, 60s/120s fallbacks; +7 unit tests) in `exchange/src/adapter/limiter.rs` and `http.rs`; process-wide Binance spot 429/418 cooldown gate in `src/chart/news/reaction.rs` |
| M14.2B | `b8064f8` `test(ui): populate all eight workspace views and secondary snapshots for M14.2` | `APPROVED` (first pass) | `NewsTracker::seed_visual_fixture`, tick-aligned depth/trades/footprint/comparison/news fixtures in `src/ui_verification.rs`, and opt-in GPU snapshot test `render_m14_2_visual_snapshots` |
| M14.2C-1 | `d4fe3ab` `feat(style): bundle Inter font and extend Obsidian semantic design tokens` | `APPROVED` (first pass) | Bundled Inter v4.1 (`assets/fonts/Inter-{Regular,Medium,SemiBold}.ttf`, SIL OFL 1.1 in `assets/fonts/LICENSE.txt`, zero Cargo changes); `UI_FONT`, `UI_FONT_MEDIUM`, `UI_FONT_SEMIBOLD`, `UI_FONT_BOLD`; extended `UiTokens`, `text_size`, `sizing` in `src/style/tokens.rs` |
| M14.2C-2 | `e357969` `feat(style): add unified outline SVG icon system and Obsidian control primitives` | `APPROVED` (first pass) | `src/style/icons.rs` (46 uniform 20×20 outline SVG `UiIcon`s, cached handles) and `src/style/controls.rs` (standard/primary/ghost/icon/danger/chip/segmented/nav buttons, inputs, pick_list + menu, checkbox, toggler, cards, badges, status dots); global Obsidian outlined `widget::pick_list` |
| M14.2D-1 | `055f6f5` `feat(shell): align global header, outline nav rail, and status bar to Obsidian target` | `APPROVED` (GPU verified at 1920×1080 & 1280×720) | Rebuilt 44px Global Header (brand, workspace selector, separator, market selector, real venue selector, price, signed % change, `Live` dot, layout/save/add actions, responsive Search `(Ctrl+K)`), 44px outline SVG Navigation Rail, and 30px Bottom Status Bar (venue/connection, backfill status, warnings, Logs toggle, Local + UTC clocks) |
| M14.2D-2 | `605f93b` `feat(pane): unify 32px Obsidian pane headers and outline action controls` | `REQUEST_CHANGES` (`pane_grid::TitleBar::controls` hid narrow titles) -> `APPROVED` | Fixed with single-row clipped left title + right controls in `TitleBar::new` + 1px bottom divider; GPU verified at 1920×1080, 1280×720, and `render_gex_responsive_header` |
| M14.2E-1 | `4cffa8d` `feat(panels): overhaul DOM ladder depth bars and polish Time & Sales table` | `APPROVED` (GPU verified) | Fixed P0 invisible DOM/Ladder depth bars from Iced `frame.with_clip`; clean 3-column `Bid \| Price \| Ask` layout, proportional depth bars (`0.38` alpha + 2px edge), best bid/ask highlight, centered `Spread` bar, 26px imbalance/bid%/ask% footer; polished Time & Sales 22px Inter header + 16px tabular rows + compact `B`/`S` badges |
| M14.2E-2 | `f08d397` `feat(charts): align footprint table, comparison legend/pills, and ladder spread to Obsidian target` | `APPROVED` (GPU verified) | Default Footprint preset `ClusterKind::Table`, `show_spread: true` in ladder presets, single-line Market Comparison legend + non-overlapping right-axis current-value pills, compacted Candlestick drawing toolbar |
| M14.2E-3 | `a975882` `feat(panels): redesign News Tracker compact table and GEX Options 4-KPI histogram` | `REQUEST_CHANGES` (8px width polish on GEX 5-digit strike labels `68px` and News time column `86px`) -> `APPROVED` | GPU verified at 1920×1080, 1280×720, 2560×1440 |
| M14.2F | `883745e` `feat(settings): add dedicated main-window Settings Page preserving active workspace` | `APPROVED` (GPU verified) | `src/screen/settings_page.rs` (non-serialized `SettingsPageState`, 240px left nav + scrollable content, 10 categories, search filter, `← Back to Workspace`, preserves active workspace/panes/subscriptions without touching `SavedState`) |
| M14.2G | `98cc651` `feat(settings): integrate Appearance, Layouts, Network, and Audio into Settings Page` | `APPROVED` (GPU verified) | Verified across General, Appearance with embedded Theme Editor (removed in M14.2M), Market Data & Connections with embedded Network/Proxy/TradeFetch/QuantWheel + SizeUnit restart badge, Workspaces & Layouts, Audio, Charts, Indicators, Storage & Cache, Diagnostics, About |
| M14.2H | `95a0ede` `feat(ui): unify secondary modals, debug terminal, command palette, and add-view with Obsidian controls` | `REQUEST_CHANGES` (vertical button label alignment in `confirm_dialog_container` + remove 5 dead legacy `style::button` helpers instead of `#[allow(dead_code)]`) -> `APPROVED` | GPU verified across Debug Terminal, Command Palette, Add View, Confirm Dialog; zero new `#[allow(...)]` |
| M14.2I | `34edd05` `feat(gex): refine overlay VWAP clearance, legend chip, and Obsidian tooltips` | `APPROVED` (GPU verified) | All 7 GEX overlay renders (`gex_heatmap_thermal`, `gex_heatmap_thermal_hover`, `gex_heatmap_signed`, `gex_heatmap_thermal_proxy`, `gex_heatmap_thermal_stale`, `gex_zones`, `gex_classic`) plus 4K, 150% HiDPI, Classic, and Custom renders passed; unit tests `vwap_label_pill_sits_left_of_anchor_and_above_the_line`, `gex_tooltip_stays_inside_bounds_near_every_edge`, `gex_tooltip_width_never_exceeds_bounds` |
| M14.2 visual verification | Verified code `34edd05`; AGY automated real-GPU wgpu headless verification (NVIDIA GeForce RTX 5070) | -- | Verified | 25 renders across `render_m14_2_visual_snapshots` and `render_m14_1_visual_qualification_snapshots` using deterministic fixtures: Full Workspace 1280×720/1920×1080/2560×1440/3840×2160, 125%/150% DPI, Classic, Custom; Settings Page General/Appearance/Network; Debug Terminal/Command Palette/Add View/Confirm Dialog; all 7 GEX overlay modes/palettes/states. Not interactive manual GUI smoke testing or live exchange API runtime verification (pending human execution; desktop GUI not launched per `AGENTS.md`) |
| M14.2 local qualification | Verified code `34edd05` | -- | Verified | Complete 14-command Windows gate (Windows x64, `rustc 1.95.0`, `RUSTFLAGS="-D warnings"`, `--locked`): fmt/check/clippy passed default and `--all-features` (zero warnings); 795 passed / 0 failed / 15 ignored default; 774 passed / 0 failed / 14 ignored all-features; 6 doctests each; 9/9 core + 27/27 catalog; standalone `flowsurface-cache` 32/32 and `flowsurface-gex` 47/47; `workspace_architecture` 3/3 |
| M14.2 compatibility invariants | `34edd05` vs `f8783a0` | -- | Verified | `git diff f8783a0..34edd05 -- Cargo.lock indicator-engine/ data/indicators/sources indicators/sources` empty; saved-state v1, `market.redb` schema 3, and `gex_option_chain_v1.json` schema 1 preserved; Settings Page state is never serialized into `saved-state.json` |
| M14.2 focused release benchmarks | Verified code `34edd05` (Windows x64, `rustc 1.95.0`, 2026-12-30) | -- | Verified | Focused release benchmarks recorded in [BENCHMARKS.md](BENCHMARKS.md); zero confirmed regressions vs M14 `a16675f` |
| M14.2 docs | Verified code `34edd05`; M14.2K-2 documentation synchronization | -- | Done & Verified (documentation synchronized; pending AGY diff review) | Synchronized `TODO.md` and `docs/architecture/{ROADMAP,UI_DESIGN_SYSTEM,BENCHMARKS,RELEASE_CHECKLIST}.md` for `34edd05`; `git diff --check` clean; branch local, remote `Refactor CI` pending push |
| M14.2L (Task B) | `d8fa09d` `feat(settings): replace theme dropdown with responsive palette gallery` | `REQUEST_CHANGES` (`clippy::clone_on_copy` on `Seed`, card height `98 -> 90` / gap `12 -> 10` optical density, `Message::Open` and `Message::ThemeSelected` focus-state hygiene) -> `APPROVED` | GPU verified; all 24 predefined themes in responsive 3/2/1-column gallery (`theme_gallery_columns`: 3 columns `>= 660 px`, 2 columns `>= 420 px`, 1 column `< 420 px`; `90 px` card height, `12 px` padding, `10 px` gap, `6 px` radius), full-card buttons (`style::controls::theme_gallery_card`) with theme name, 8-swatch `UiTokens` preview (`26 px` height, `3 px` radius), active accent border/tint + `Active` badge + `16 px` `UiIcon::CheckCircle`, `2 px` `focus_ring` border and keyboard navigation gated on `iced::event::Status::Ignored`; immediate dashboard notification via `layout_manager.iter_dashboards_mut()` without recreating workspaces/charts/subscriptions |
| M14.2M (Task C) | `5a964fd` `refactor(theme): remove custom theme editor and fall back legacy custom themes to Obsidian` | `APPROVED` (first pass) | GPU verified across 7 Appearance renders: Obsidian + keyboard focus ring, Light, Tokyo Night, 1280×720, 960×720 2-column, 760×720 1-column, 125% DPI; removed `src/modal/theme_editor.rs`, `ThemeEditor`, `Menu::ThemeEditor`, embedded Custom Palette Editor, and `Theme Editor` Command Palette command (replaced by `Appearance` opening `SettingsCategory::Appearance`); legacy `"custom"`, `{"name": "custom"}`, and `{"name": "custom", "palette": ...}` deserialize cleanly to `FlowDepth Obsidian`; shared `src/widget/color_picker.rs` preserved for chart drawing tools and comparison chart |
| M14.2N (Task D-1) | `86f77ae` `refactor(theme): simplify theme serialization and expand palette gallery tests` | `APPROVED` (first pass) | `SerTheme` simplified to `{ name: String }`; unused `from_hsv_degrees` and `RgbHue` import removed; legacy unknown-palette regression case added; 24-theme contrast invariant test in `src/style/tokens.rs`; gallery single-match/legacy-search/`color_picker` regression test in `src/screen/settings_page.rs` |
| M14.2L–N local qualification | Verified code `86f77ae` | -- | Verified | Complete 14-command Windows gate (Windows x64, `rustc 1.95.0`, `RUSTFLAGS="-D warnings"`, `--locked`): fmt/check/clippy passed default and `--all-features` (zero warnings, zero new `#[allow(...)]`); **807 passed / 0 failed / 15 ignored** default (+12 vs `34edd05`'s 795; `352 bin + 3 workspace_architecture + 32 flowsurface-cache + 172+15 flowsurface-data + 105+11 flowsurface-exchange + 47 flowsurface-gex + 65+5 flowsurface-indicator-engine`); **786 passed / 0 failed / 14 ignored** all-features (+12 vs `34edd05`'s 774; `352 bin + 3 workspace_architecture + 32 flowsurface-cache + 172+15 flowsurface-data + 84+11 flowsurface-exchange + 47 flowsurface-gex + 65+5 flowsurface-indicator-engine`); doctests 6 passed each (`3 flowsurface_data + 3 flowsurface_exchange`); 9/9 core + 27/27 catalog; standalone `flowsurface-cache` 32/32, `flowsurface-gex` 47/47, `workspace_architecture` 3/3 |
| M14.2L–N compatibility invariants | `86f77ae` vs `2b99716` | -- | Verified | `git diff 2b99716..86f77ae -- Cargo.lock indicator-engine/ data/indicators/sources indicators/sources` empty (0 bytes); saved-state v1, `market.redb` schema 3, `gex_option_chain_v1.json` schema 1, and non-serialized `SettingsPageState` (including `focused_theme_index`) preserved |
| M14.2L–N visual verification | Verified code `86f77ae`; AGY automated real-GPU wgpu headless verification (Windows 11 Pro x64 / NVIDIA GeForce RTX 5070) | -- | Verified | **31 real wgpu renders passed**: `render_m14_2_visual_snapshots` (18 renders, including 7 Appearance gallery renders: Obsidian + keyboard focus ring, Light, Tokyo Night at 1920×1080, 1280×720, 960×720 2-column, 760×720 1-column, and 1920×1080 at 125% DPI; plus updated Command Palette showing `Appearance`) and `render_m14_1_visual_qualification_snapshots` (13 renders, including `full_light_1920x1080` and all 7 GEX overlay modes/palettes/states); automated real-GPU wgpu headless renders against deterministic fixtures, distinct from interactive manual GUI smoke testing and live exchange API verification (desktop GUI not launched per `AGENTS.md`) |
| M14.2L–N docs | Verified code `86f77ae`; Appearance redesign documentation synchronization | -- | Done & Verified (documentation synchronized; pending AGY diff review) | Synchronized `TODO.md` and `docs/architecture/{UI_DESIGN_SYSTEM,ROADMAP,RELEASE_CHECKLIST}.md` for `86f77ae`; `git diff --check` clean; branch local, remote `Refactor CI` pending push |

### M14.3: Interaction Simplification, Drawing Tools & Update System

Baseline: M14.2L–N documentation HEAD `689c232`; verified code `e3a5e85` with 11 atomic commits `4bcfecb`..`e3a5e85` (all APPROVED after AGY review; `REQUEST_CHANGES` fixed first on M14.3A, M14.3B, M14.3D, M14.3E, M14.3H, M14.3I, and M14.3J-1; first-pass `APPROVED` on M14.3C, M14.3F, M14.3G, and M14.3J-1b). Branch `refactor/enterprise-reengineering` remains local (not pushed/merged/released); remote `Refactor CI` pending push.

| Task | Commit(s) and subject | Review cycle | Verified tests / evidence |
| --- | --- | --- | --- |
| M14.3A | `4bcfecb` `feat(pane): make pane-header controls responsive to available width` | `REQUEST_CHANGES` (`ModifierKind`/`tick_size()`, News Tracker `compose_stack_view`, 2 test clippy lints) -> `APPROVED` | Responsive pane-header controls measured from actual rendered width with all-or-nothing collapse to `...`, zero duplicate actions, and `Wrapping::None` on ticker/modifier pills; covered by M14.3 local gate on `e3a5e85` |
| M14.3B | `027b21e` `fix(ui): suppress trigger tooltip and harden pane overflow menu interaction` | `REQUEST_CHANGES` (exhaustive matches, `TooltipOverlay::layout` window bounds, centered placement, static redraw guard) -> `APPROVED` | `SmartTooltip` suppression (`SuppressedUntilLeave`), click-to-dismiss, leave/re-enter reset, flip-before-clamp viewport bounds, and hardened pane overflow-menu lifecycle; covered by local gate and GPU renders |
| M14.3C | `c3cd3c4` `feat(indicators): move iceberg detection into heatmap indicator manager` | `APPROVED` (first pass) | `HeatmapIndicator::IcebergDetection` as the single source of truth in the Heatmap Indicator Manager with dedicated editor (`src/indicators/editors/iceberg.rs`), custom iceberg SVG icon, legacy `iceberg_detector.enabled: true` migration retaining parameters, and zero detector overhead when disabled; covered by local gate and GPU render |
| M14.3D | `7a72ded` `fix(settings): align action buttons and unify button row geometry` | `REQUEST_CHANGES` (remove unused `ActionButtonTone::Primary`) -> `APPROVED` | Unified Settings action-row and `30px` centered button geometry with consistent destructive styling across Settings pages and embedded modals; covered by local gate and GPU render |
| M14.3E | `f69ebd2` `refactor(dashboard): remove linked-pane concept and enforce independent pane switching` | `REQUEST_CHANGES` (2 dead helpers `style::button::menu_body` / `widget::button_with_tooltip`, 3 legacy test assertions) -> `APPROVED` | Runtime linked-pane cross-pane switching removed with independent pane switching; `StreamIndex`, `TickerStore`, stream deduplication, `PaneKey`, subscription ownership, and workspace persistence preserved; legacy `LinkGroup`/`link_group` metadata sanitizes to `None`; covered by local gate |
| M14.3F | `f3e3230` `feat(charts): replace floating drawing toolbar with fixed Obsidian left rail` | `APPROVED` (first pass) | Fixed `36px` non-draggable, non-collapsible Candlestick `Chart::left_rail()` integrated outside the canvas with dedicated `3px` scrollbar gutter and zero overlap with OHLC/candles/GEX/VWAP; covered by local gate and GPU renders |
| M14.3G | `64f02bf` `feat(charts): add drawing tool categories and persistent favorite shortcuts` | `APPROVED` (first pass) | `DrawingToolCategory` popovers (`Lines & Levels`, `Shapes & Retracements`, `Volume & Range`, `Annotations`), persistent deduplicated `favorite_drawing_tools` (`Select` excluded), and permanently accessible `Select (Esc)`; covered by local gate and GPU renders |
| M14.3H | `664d3c2` `feat(update): add GitHub release discovery, SemVer comparison, and mocked-HTTP tests` | `REQUEST_CHANGES` (2 `clippy::needless_lifetimes` elisions) -> `APPROVED` | Native GitHub Releases/Tags update discovery for `https://github.com/Niketion/flowdepth`, SemVer 2.0 + `develop-<7-char-sha>` channel comparison, draft filtering, `SourceTagOnly` fallback, ETag/304/rate-limit/offline handling, and mocked-HTTP tests; covered by local gate |
| M14.3I | `e61df2a` `feat(update): integrate background update checks, settings UI, and notification banner` | `REQUEST_CHANGES` (3 misplaced `#[test]` attributes + banner button centering) -> `APPROVED` | Non-blocking startup and 6 h periodic checks, Settings → About → Updates UI, and discreet dismissible update banner distinguishing downloadable binaries from `Source tag only · no binary release`; manual browser-only open/download safety; covered by local gate and GPU renders |
| M14.3J-1 | `3230b5f` `test(ui): add M14.3 GPU visual verification suite and apply header/editor polish` | `REQUEST_CHANGES` (AGY visual inspection: `.wrapping(Wrapping::None)` on narrow pane pills + duplicate iceberg description in editor) -> `APPROVED` | Opt-in `render_m14_3_visual_snapshots` suite (11 real wgpu renders) and header/editor polish; `ui_verification::render_m14_3_visual_snapshots` is the 12th ignored test in the `flowsurface` bin; covered by local gate and GPU verification |
| M14.3J-1b | `e3a5e85` `test(gex): align legacy link-group config default after pane-linking removal` | `APPROVED` (first pass) | Legacy GEX `liquidity_reference_follow_link_group` default alignment (`#[serde(default)] = false`, ignored at runtime); covered by local gate on `e3a5e85` |
| M14.3 visual verification | Verified code `e3a5e85`; AGY automated real-GPU wgpu headless verification (Windows 11 Pro x64 / NVIDIA GeForce RTX 5070) | -- | Verified | **11 real wgpu renders passed** in `render_m14_3_visual_snapshots` using deterministic fixtures: `m14_3_full_workspace_1920x1080.png`, `m14_3_full_workspace_1280x720.png`, `m14_3_full_workspace_dpi125.png`, `m14_3_overflow_menu_open_1280x720.png`, `m14_3_heatmap_indicator_manager_iceberg.png`, `m14_3_settings_workspaces_layouts_1280x720.png`, `m14_3_candlestick_categories_and_favorites_1280x720.png`, `m14_3_candlestick_short_pane_favorites_640x320.png`, `m14_3_settings_about_updates_1280x720.png`, `m14_3_update_banner_downloadable_1280x720.png`, and `m14_3_update_banner_source_tag_1280x720.png`; automated real-GPU wgpu headless renders against deterministic fixtures, distinct from interactive manual GUI smoke testing and live GitHub/exchange API runtime verification (desktop GUI not launched per `AGENTS.md`) |
| M14.3 local qualification | Verified code `e3a5e85` | -- | Verified | Complete 14-command Windows gate (Windows x64, `rustc 1.95.0`, `RUSTFLAGS="-D warnings"`, `--locked`): fmt/check/clippy passed default and `--all-features` (zero warnings); **851 passed / 0 failed / 16 ignored** default (+44 vs `86f77ae`'s 807; `391 bin + 3 workspace_architecture + 32 flowsurface-cache + 177+15 flowsurface-data + 105+11 flowsurface-exchange + 47 flowsurface-gex + 65+5 flowsurface-indicator-engine`); **830 passed / 0 failed / 15 ignored** all-features (+44 vs `86f77ae`'s 786; `391 bin + 3 workspace_architecture + 32 flowsurface-cache + 177+15 flowsurface-data + 84+11 flowsurface-exchange + 47 flowsurface-gex + 65+5 flowsurface-indicator-engine`); doctests 6 passed / 0 failed each (`3 flowsurface_data + 3 flowsurface_exchange`); 9/9 core + 27/27 catalog indicator sources; standalone `flowsurface-cache` 32/32, `flowsurface-gex` 47/47, `workspace_architecture` 3/3 |
| M14.3 compatibility invariants | `e3a5e85` vs `689c232` | -- | Verified | `git diff 689c232..e3a5e85 -- Cargo.lock indicator-engine/ data/indicators/sources indicators/sources` empty (0 lines; zero new external dependencies); saved-state v1, `market.redb` schema 3 / `FSCACHE1`, `gex_option_chain_v1.json` schema 1 preserved; all 6 M14.3 compatibility decisions recorded in Section 1.4 (legacy linked-pane metadata -> `None` with GEX `liquidity_reference_follow_link_group` default `false` and ignored; iceberg enabled migration to `HeatmapIndicator::IcebergDetection`; floating toolbar state removal with drawings preserved; `favorite_drawing_tools` deduplicated and excluding `Select`; `automatic_update_checks` default `true` and `dismissed_update_version` persisted; SemVer + `develop-<7-char-sha>` release/tag rules with `SourceTagOnly` fallback and `CannotCompare`) |
| M14.3J-2 docs | Verified code `e3a5e85`; M14.3J-2 documentation synchronization | -- | Done & Verified (documentation synchronized) | Synchronized `docs/architecture/{ROADMAP,ARCHITECTURE,UI_DESIGN_SYSTEM,RELEASE_CHECKLIST}.md`, `docs/binance-iceberg-detector.md`, `docs/indicators.md`, and `TODO.md` for `e3a5e85`; `git diff --check` clean; branch local, remote `Refactor CI` pending push |

### M14.4: Workspace Domain Model, Coordinated Market Switching, and Workspace Management

Baseline: M14.3 documentation HEAD `b7286ff` (verified code `e3a5e85`); M14.4 implementation at `03cbd8c` with 10 commits `cef23df`..`03cbd8c` on branch `refactor/enterprise-reengineering` (branch local, not pushed/merged/released; remote `Refactor CI` pending push). AGY visual qualification approved the `column_drag` sizing fix and M14.4 snapshots and requested one polish (`DROPDOWN_WIDTH` 356 -> 374), applied in `03cbd8c` before commit. Complete 14-command local qualification, AGY 20-render real-GPU visual inspection, and isolated release desktop capture passed at `03cbd8c`.

| Task | Commit(s) and subject | Scope and evidence |
| --- | --- | --- |
| M14.4-1 | `cef23df` `feat(workspace): introduce workspace market context` | Workspace `market` (`exchange::SerTicker`), `WorkspaceTemplateId` provenance, pane `MarketSource::{Workspace, Independent}`, Candlestick `drawings_by_ticker`, `migrate_legacy_workspace_market_context`, backward-compatible defaults; regression tests in `data/src/persistence/tests.rs` covered by the local quality gate on `03cbd8c` |
| M14.4-2 | `abe1ccb` `feat(market): coordinate workspace market switching` | `Dashboard::switch_workspace_market` / `apply_workspace_market_to_pane`: workspace-only pane targeting, GEX unsupported state and recovery, News relevance with manual filter preservation, deterministic Comparison primary-secondary swap, market-scoped drawings, stale-fetch rejection, shared stream deduplication; dashboard tests covered by the local quality gate on `03cbd8c` |
| M14.4-3 | `ad9e92d` `feat(workspace): add dynamic layout previews` | `src/widget/workspace_preview.rs` (`PreviewNode::{Split, Leaf}`) native previews with zero chart subscriptions, streams, or network access |
| M14.4-4 | `a1ecde6` `feat(workspace): redesign workspace switcher` | Redesigned workspace switcher in `src/modal/layout_manager.rs`: native row previews, subtitle, search, drag reorder, row context menu, duplicate-with-market picker, `Browse templates` / `Manage workspaces` footer |
| M14.4-5 | `8450245` `feat(ui): redesign workspace market selector` | Global Workspace Market Switcher in `src/modal/market_switcher.rs` (`DROPDOWN_WIDTH = 420.0`): ranked search, `All`/`Favorites`/`Perpetuals`/`Spot` filters, venue filter, favorite toggle, keyboard navigation |
| M14.4-6 | `5d3e983` `feat(workspace): separate templates from saved workspaces` | Dedicated Workspace Template Gallery (`WorkspacesTab::Templates`, `WORKSPACE_TEMPLATE_CATALOG`) with five templates, previews, and name/market creation area |
| M14.4-7 | `cdeb28e` `feat(settings): improve workspace management and duplication` | Workspace Manager (`WorkspacesTab::Saved`, left-rail `Workspaces` entry, drag-reorder, Duplicate with market, provenance-gated Reset to template, Workspace Preferences: auto-save, startup restore, `Ctrl+1–9`) |
| M14.4-8 | `18a1cac` `fix(ui): correct pane selection frame and fullscreen styling` | `should_paint_pane_selection_outline` (focused pane in multi-pane normal mode only); outer `pane_background` frame, transparent `pane_title_bar`, and 1px inset `pane_header_shell`/body across pane types |
| M14.4-9 | `d5fade4` `fix(drawing): expose toolbar category disclosure indicators` | `DrawingRailControlKind` 7px lower-right `ChevronRight` on category controls only; fixed 36px rail preserved; pinned favorites chevron-free |
| M14.4-10 | `03cbd8c` `fix(workspace): size draggable workspace lists and add M14.4 visual suite` | Full-width `column_drag` workspace rows, `DROPDOWN_WIDTH = 374.0`, and opt-in `render_m14_4_visual_snapshots` suite (20 deterministic snapshots) |
| M14.4 local qualification | Verified code `03cbd8c` | Complete 14-command Windows gate (Windows x64, `rustc 1.95.0`, `RUSTFLAGS="-D warnings"`, `--locked`): fmt/check/clippy passed default and `--all-features` (zero warnings); **915 passed / 0 failed / 17 ignored** default (`448 bin + 3 workspace_architecture + 32 flowsurface-cache + 184+15 flowsurface-data + 105+11 flowsurface-exchange + 47 flowsurface-gex + 65+5 flowsurface-indicator-engine`); **894 passed / 0 failed / 16 ignored** all-features (`448 bin + 3 workspace_architecture + 32 flowsurface-cache + 184+15 flowsurface-data + 84+11 flowsurface-exchange + 47 flowsurface-gex + 65+5 flowsurface-indicator-engine`); 6 doctests passed; 9/9 core + 27/27 catalog indicator sources; standalone `flowsurface-cache` 32/32, `flowsurface-gex` 47/47, `workspace_architecture` 3/3; invariant diff empty |
| M14.4 visual and release desktop qualification | Verified code `03cbd8c`; AGY visual qualification | **20 real-GPU wgpu headless renders inspected** in `render_m14_4_visual_snapshots` (`1280x720`, `1920x1080`, `2560x1440`; 100%, 125%, 150% scaling; Obsidian, Light, TokyoNight themes); blocking `column_drag` zero-width defect caught and resolved in `03cbd8c` with `DROPDOWN_WIDTH = 374.0`; release desktop executable (`cargo build --release --locked`) launched with isolated `FLOWSURFACE_DATA_PATH` and captured cleanly at default and `1280x720` dimensions; distinct from a live interactive mouse/keyboard session against live exchange WebSocket/REST endpoints (pending) |
| M14.4 compatibility invariants | `03cbd8c` vs `b7286ff` | Saved-state v1 with no schema version bump; workspace `market`/`template_source`, pane `MarketSource`, `drawings_by_ticker`, and `auto_save_workspaces`/`restore_last_workspace` default `true` are backward-compatible; `git diff b7286ff..HEAD -- Cargo.lock indicator-engine/ data/indicators/sources/ indicators/sources/` is empty; `market.redb` schema 3 / `FSCACHE1`, `gex_option_chain_v1.json` schema 1, template v1, and indicator catalog v1 preserved |
| M14.4 docs | Verified code `03cbd8c`; documentation synchronization | `docs/architecture/{ROADMAP,ARCHITECTURE,UI_DESIGN_SYSTEM,RELEASE_CHECKLIST}.md` synchronized with the local 14-command quality gate, 20-render visual qualification, and isolated release desktop verification results; `git diff --check` clean; branch local, remote `Refactor CI` pending push |
