# Flowdepth UI Design System — M14 / M14.1 Implemented Specification

Status: Implemented & Verified at `1ef9d40` (M14.1 visual qualification and UI/UX refinement complete; local 14-command quality gate and real GPU visual qualification passed; remote `Refactor CI` pending push).
Branch: `refactor/enterprise-reengineering` at `1ef9d40` (M14.1: 8 atomic commits `cd34cc8`..`1ef9d40` on top of M14 documentation HEAD `69c9064`; baseline `c7fa474` / M13 code commit `6ca3a05`).
Scope: synchronized design system record for M14B–M14J and M14.1; implementation and verification evidence are recorded here and in [RELEASE_CHECKLIST.md](RELEASE_CHECKLIST.md).

Related documents: [ARCHITECTURE.md](ARCHITECTURE.md), [ROADMAP.md](ROADMAP.md), [ADR.md](ADR.md), [RELEASE_CHECKLIST.md](RELEASE_CHECKLIST.md).

## 1. FlowDepth Obsidian — Default Dark Palette

FlowDepth Obsidian is the default dark theme. Hex values are exact tokens.

| Token | Hex | Role |
| --- | --- | --- |
| Application background | `#0B1118` | Window background, empty pane grid area, header/rail base |
| Panel surface | `#111922` | Pane bodies, panels, input surfaces |
| Elevated surface / borders | `#1B2935` | Cards, popovers, pane borders, dividers, hover elevation |
| Primary text | `#E4EDF5` | Primary labels and values |
| Interactive accent | `#51D8D2` | Selection, focus rings, active navigation, links, primary actions |
| Positive / bid / buy | `#38C99A` | Positive delta, bid, buy, up move, call-side exposure |
| Negative / ask / sell | `#E16B79` | Negative delta, ask, sell, down move, put-side exposure |
| Analytical highlight | `#E1BD65` | GEX walls, key levels, warnings, analytical highlights |

Existing built-in and custom Iced themes remain selectable. FlowDepth Obsidian changes only the default theme, not the theme system.

Implemented in `data/src/config/theme.rs`: `OBSIDIAN_APP_BG`, `OBSIDIAN_PANEL_SURFACE`, `OBSIDIAN_ELEVATED_SURFACE`, `OBSIDIAN_TEXT_PRIMARY`, `OBSIDIAN_ACCENT`, `OBSIDIAN_POSITIVE`, `OBSIDIAN_NEGATIVE`, and `OBSIDIAN_HIGHLIGHT` define the exact hex tokens. `default_theme()` returns `FlowDepth Obsidian` and `legacy_flowsurface_theme()` keeps `Flowsurface Classic` selectable. Legacy saved-state theme `"flowsurface"` deserializes to `FlowDepth Obsidian`, while `"flowsurface_classic"` resolves to `Flowsurface Classic`.

## 2. Semantic Token Architecture

`UiTokens::from_theme(theme: &iced::Theme) -> UiTokens` derives all UI colors from any Iced theme. Widgets and charts consume semantic tokens; hard-coded colors outside the token module are not permitted.

| Group | Tokens | Purpose |
| --- | --- | --- |
| Surfaces | `app_background`, `panel_surface`, `elevated_surface`, `overlay_surface`, `input_background` | Layered backgrounds |
| Borders | `border_subtle`, `border_default`, `border_strong`, `focus_border` | Pane, panel, input, and divider outlines |
| Text hierarchy | `text_primary`, `text_secondary`, `text_muted`, `text_disabled`, `text_inverse`, `text_on_accent` | Labels, metadata, disabled text |
| Interactive / focus | `accent`, `accent_hover`, `accent_pressed`, `accent_subtle`, `focus_ring`, `selection`, `disabled_surface`, `disabled_text` | Actions, selection, keyboard focus |
| Semantic data | `positive`, `negative`, `analytical_highlight`, `warning`, `neutral`, derived subtle variants, zero line, exposure ramps | Order flow, prices, GEX, news, health |

Derivation rules:

- FlowDepth Obsidian resolves the palette tokens above to their exact hex values.
- For every other built-in or custom Iced theme, tokens derive deterministically from the theme palette: surfaces and borders from background shades, text from foreground shades, accent and focus states from the primary color, and semantic data colors from success/danger/warning. Derived colors must remain readable on their paired surfaces.
- Focus and selection states must be visible without hue alone: combine color with border width, underline, fill, or an icon marker.
- Never rely on red/green alone to distinguish states. Positive/negative, bid/ask, buy/sell, and signed exposure must also use a sign (`+`/`-`), arrow, text label, legend marker, position/side, or pattern.

Implemented in `src/style/tokens.rs` and re-exported from `src/style.rs`: `UiTokens::from_theme` exposes `app_bg`, `panel_bg`, `header_bg`, `elevated_bg`, `overlay_bg`, `input_bg`, `border_subtle`, `border_default`, `border_strong`, `border_focus`, `text_primary`, `text_secondary`, `text_muted`, `text_disabled`, `text_on_accent`, `accent`, `accent_hover`, `accent_pressed`, `accent_subtle`, `selection_bg`, `positive`, `positive_subtle`, `negative`, `negative_subtle`, `highlight`, `highlight_subtle`, `warning`, `danger`, `stale`, `neutral`, and `is_dark`. Spacing (`XXS`–`LG`), radius (`XS`–`LG`), and sizing (`HEADER_HEIGHT`, `STATUS_BAR_HEIGHT`, `NAV_RAIL_WIDTH`, `PANE_HEADER_HEIGHT`, `ICON_SM`, `ICON_MD`) are compile-time asserted. The shared contrast helper `readable_text_on(background: Color, preferred: Color, min_contrast: f32) -> Color` is defined in `src/style/tokens.rs` and re-exported by `src/style.rs`; it replaced local contrast helpers in ticks/axes, heatmap overlays, Time & Sales, Comparison, and GEX widgets (M14I-2).

## 3. Typography

| Role | Font | Size |
| --- | --- | --- |
| Compact metadata / rail labels | Default UI sans-serif | 11 px |
| UI body / pane labels | Default UI sans-serif | 12 px |
| Section / panel headings | Default UI sans-serif | 14 px |
| Titles / modal headings | Default UI sans-serif | 16 px |
| Financial figures | `Azeret Mono` | 11 / 12 / 14 px compact scale |

Rules:

- The UI uses the clean default sans-serif at the compact scale `11/12/14/16 px`.
- All financial figures, prices, timestamps, sizes, quantities, and delta values use `Azeret Mono` (`AZERET_MONO`, already embedded in `src/style.rs`). No new font dependency is added.
- Numeric columns align consistently so values scan vertically.
- State changes never depend on red/green alone; colors are always paired with signs, arrows, labels, or layout position.

Implemented with `AZERET_MONO` from `src/style.rs` for prices, timestamps, sizes, quantities, and delta values across charts, panels, and legends.

## 4. Verified Pane Inventory

`ContentKind::ADDABLE` in `data/src/layout/pane.rs` has exactly eight entries:

| # | Pane | `ContentKind` | Display label |
| ---: | --- | --- | --- |
| 1 | Candlestick Chart | `CandlestickChart` | Candlestick Chart |
| 2 | Footprint Chart | `FootprintChart` | Footprint Chart |
| 3 | Liquidity Heatmap | `ShaderHeatmap` | Heatmap Chart |
| 4 | DOM/Ladder | `Ladder` | DOM/Ladder |
| 5 | Time & Sales | `TimeAndSales` | Time&Sales |
| 6 | GEX Options Chart | `GexChart` | GEX Options Chart |
| 7 | Comparison Chart | `ComparisonChart` | Comparison Chart |
| 8 | News Tracker | `NewsTracker` | News Tracker |

`ContentKind::HeatmapChart` (display label `Heatmap Chart (Legacy)`) remains loadable and supported for backward compatibility. It is not addable. `ContentKind::Starter` is internal and is not addable.

### 4.1 Liquidity Heatmap palettes (implemented)

`HeatmapColorScheme` in `data/src/chart/heatmap.rs` defines `ThemeSemantic` (`#[default]`), `AmberThermal`, and `OceanContrast` (`ALL`). It is stored on the heatmap config (`color_scheme`) and editor/overlay. `ThemeSemantic` preserves the existing theme-derived Viridis-style ramp. `AmberThermal` and `OceanContrast` are wired as scheme codes `0.0` / `1.0` / `2.0` into `ParamsUniform.depth[3]` in `src/widget/chart/heatmap/scene/uniform.rs` and evaluated in `src/widget/chart/heatmap/shaders/heatmap_tex.wgsl` for GPU texture rendering, matching the CPU palette in `HeatmapPalette::from_theme_and_scheme` (`src/widget/chart/heatmap/scene/depth_grid.rs`). Legacy heatmap configs without `color_scheme` deserialize to `ThemeSemantic`.

## 5. Application Shell

```
+--------------------------------------------------------------------------+
| Global Header: Flowdepth | Workspace selector | Market/exchange | Ctrl+K  |
|                | Command Palette entry | Health pill                        |
+------+-------------------------------------------------------------------+
| Icon | Pane Grid (split, focus/maximize, native popouts and redocking)   |
| Rail |                                                                   |
+------+-------------------------------------------------------------------+
| Data-Health Status Bar: real connection, backfill, cache, and GEX state  |
+--------------------------------------------------------------------------+
```

- **Global Header (44px):** Flowdepth brand, workspace selector, linked market/exchange display, Command Palette entry (`Ctrl+K`), and a health pill derived from real feed/cache state.
- **Icon Navigation Rail (44px wide):** narrow icon-only navigation for primary views, workspaces, and tools. Selected and focused states use accent plus shape/border cues; every icon has a tooltip and keyboard access.
- **Pane Grid and native windows:** `pane_grid` area with split, drag, focus, and maximize behavior; native popout windows and redocking remain supported. Pane headers are compact and responsive: secondary controls collapse first, while market, timeframe, source, and health indicators stay visible.
- **Data-Health Status Bar (26px):** compact, non-intrusive bottom bar. It shows only real runtime metrics such as connection state, reconnect/backfill status, cache worker state, dropped/resync counters, last update time, and GEX freshness/watermark state. It must show zero fabricated latency or throughput; unmeasured values are omitted or shown as `—`.

Implemented in `src/screen/shell.rs` (`HeaderContext` + `header_view`, `StatusBarContext` + `status_bar_view`, and pure formatting helpers such as `format_price_change`, `format_connectivity_label`, `format_feed_status_label`, and `format_warning_label`). The Obsidian navigation rail is implemented in `src/screen/dashboard/sidebar.rs`. The Command Palette is implemented in `src/modal/command_palette.rs` (`CommandPalette`, `PaletteContext`, `CommandAction`, `CommandEntry`, `matching_entries`) and opens or dismisses with `Ctrl+K`; the keyboard subscription is keyed through `keyboard::listen().with(palette_open)` in `src/main.rs` and guarded by `dock_receiver_active` while Windows native docking is active. The global header is 44px tall, the navigation rail is 44px wide, and the status bar is 26px tall (M14.1). Pane headers show recognizable component titles on all eight panes, and modifier controls use neutral dark outlined styling.

## 6. Editable Workspace Presets

Four built-in workspaces are editable copies. Applying a preset creates or edits a user workspace; it never overwrites an existing user layout.

| Preset (`WorkspacePreset`) | Composition |
| --- | --- |
| Scalping / Order Flow (`ScalpingOrderFlow`) | Candlestick Chart, Footprint Chart, Liquidity Heatmap (`ShaderHeatmap`), DOM/Ladder, Time & Sales on the linked market |
| Market Structure (`MarketStructure`) | Candlestick Chart, Liquidity Heatmap, Comparison Chart, News Tracker |
| Options Intelligence (`OptionsIntelligence`) | Candlestick Chart with the GEX Exposure Heatmap overlay (`GexVisualizationMode::ExposureHeatmap`), DOM/Ladder, GEX Options Chart, News Tracker |
| Full Workspace (`FullWorkspace`) | 4-column workspace at 27% / 28% / 17% / 28% width: all eight addable views — Candlestick Chart, Footprint Chart, Liquidity Heatmap, DOM/Ladder, Time & Sales, GEX Options Chart, Comparison Chart, News Tracker — with recognizable component titles on all 8 panes and neutral dark outlined modifier controls |

Implemented in `src/layout/presets.rs` as `WorkspacePreset::{ScalpingOrderFlow, MarketStructure, OptionsIntelligence, FullWorkspace}` (`WorkspacePreset::ALL`, `name`, `short_name`, `summary`, `build_dashboard`); preset panes use `LinkGroup::A` for linked markets. Preset persistence uses backward-compatible layout/template defaults. Missing preset fields load defaults; saved-state v1 and template v1 remain valid. Applying a preset creates an editable copy and never overwrites an existing user layout; presets round-trip and retarget to another market. The Full Workspace preset uses a 4-column layout with column widths 27% / 28% / 17% / 28%; the global header is 44px, the navigation rail is 44px wide, and the status bar is 26px tall (M14.1). All eight panes show recognizable component titles, and modifier controls use neutral dark outlined styling.

## 7. Priority Feature — GEX Exposure Heatmap Overlay (Candlestick Chart)

### 7.1 Modes

| Mode | Behavior |
| --- | --- |
| `Classic` | Existing GEX overlay levels, zones, projection, and proxy visuals, unchanged. This is the default. |
| `Zones` | Strike-weighted GEX zone view with tokenized styling. |
| `ExposureHeatmap` | Historical exposure bands aligned to strikes and time, rendered with strike-interval vertical height. |

Implemented as `GexVisualizationMode::{Classic, Zones, ExposureHeatmap}` in `data/src/chart/gex/config.rs` (`#[default] Classic`, `ALL`, labels `Classic` / `Zones` / `Exposure Heatmap`), stored on `GexLevelsConfig::visualization_mode`. Legacy configurations without a mode field deserialize to `Classic` (`#[serde(default)]`), and existing GEX persistence (`gex_option_chain_v1.json` schema 1) is unchanged.

### 7.2 Palettes

| Palette | Encoding |
| --- | --- |
| `Signed` | Diverging exposure: negative uses `negative`, positive uses `positive`, zero is neutral. Sign is repeated in the legend, tooltip, and labels. |
| `ThermalIntensity` | 5-stop warm thermal ramp for absolute exposure magnitude: `#3D1A09` -> `#8F3B12` -> `#D97824` -> `#F5BC42` -> `#FFE89E`; opacity/luminance encode magnitude. Sign is never communicated by color alone. |

Implemented as `GexHeatmapPalette::{Signed, ThermalIntensity}` in `data/src/chart/gex/config.rs` (`#[default] Signed`, `ALL`, labels `Signed (Positive / Negative)` / `Thermal Intensity`), stored on `GexLevelsConfig::heatmap_palette`. Heatmap display controls on `GexLevelsConfig` are `heatmap_opacity`, `heatmap_intensity`, and `show_heatmap_legend`. The `ThermalIntensity` Exposure Heatmap areas render the 5-stop warm thermal ramp above; hover tooltips use dynamic width, legend swatch spacing is aligned, and the OHLC toolbar has clear vertical clearance (M14.1).

### 7.3 Geometry, Time, and Data Semantics

- **Strike-interval vertical height:** each strike band spans exactly one strike interval on the price axis. Adjacent strike bands tile without overlap and clip to the visible price range.
- **Exact temporal validity:** a cell exists only where a real observation covers both that strike and that time. No cell is drawn outside an observation's valid window.
- **Deribit bucket vs QuantWheel exact-time watermark semantics:** Deribit history is bucketed and valid only inside its persisted bucket interval; it must not extend past the bucket boundary. QuantWheel history points are valid at their exact provider timestamp watermark and must not be stretched into Deribit buckets. Values from the two providers are never blended into one observed cell, and provenance is shown in tooltips.
- **Zero future leakage:** never render an observation before its effective timestamp. Earlier candles and columns are never backfilled with later snapshots; at any time `t`, only observations with effective timestamp `<= t` are visible, including hover and tooltip values.
- **Zero gap interpolation:** missing observations stay as gaps. Do not interpolate, carry forward, carry backward, or bridge across gaps; runs end at the last real observation and resume at the next real observation.
- **Viewport-invariant normalization:** normalization (for example, a full-run or fixed reference maximum) is independent of the visible viewport. Panning, zooming, resizing, or adding panes must not change the color of the same cell.
- **Distinct active projection and synthetic proxy visuals:** the active GEX projection and synthetic proxy zones (GEX Monitor synthetic zones) are visually distinct from observed historical exposure and from each other. Use distinct strokes, fills, opacity, and explicit labels such as `Projection` or `Synthetic proxy`; never present them as observed history.
- **Cached merged runs:** merge contiguous observed exposure runs and cache them together with rendered run geometry. Cache keys include the relevant history revision, interval, asset, expiry/scope, and overlay mode. Invalidate the cache when inputs change. Caching must preserve temporal validity and gap semantics.

Implemented by `GexHeatmapCellRun` (`data/src/chart/gex/types.rs`) and `build_gex_heatmap_runs(frames, tolerance_percent)` (`data/src/chart/gex/zones.rs`). Each run records `start`, `end` (`Option<UnixMs>`), `observed_at`, `strike`, `lower_price`/`upper_price`, `net_gex_1pct`, `normalized_strength`, `persistence_score`, `sign`, `state`, `missing_buckets`, `is_peak`, `dominant_expiry`, `gamma_provenance`, and `source_strike`. `GexZoneFrame::interval_end` stores the exact QuantWheel observation watermark (`None` for the open final observation) and the Deribit bucket end; runs merge only when the previous run ends exactly at the next frame's `bucket_start` and band attributes stay equivalent; open intervals never merge; strike bounds are symmetric and non-overlapping; temporal gaps are never interpolated. `GexRenderCache` in `src/chart/kline/overlay/gex.rs` caches zone frames, proxy frames, and merged heatmap runs through `cached_gex_zone_frames`, `cached_gex_proxy_zone_frames`, and `cached_gex_heatmap_runs`, invalidating when history, bucket, mode, or config inputs change.

### 7.4 Renderer, Tooltips, Editor, and Tests

- **Layered renderer:** draw order is (1) exposure/zone background fills, (2) GEX levels and zones, (3) active projection and synthetic proxy styling, (4) candles and existing chart content, (5) crosshair, selection, and tooltips. All layers use the existing chart mapping and clipping; layer 1 consumes cached merged runs. Implemented in `src/chart/kline/overlay/gex.rs`: `draw_gex_zone_background_heatmap` (layer 1), `draw_gex_zone_background_zones`, `draw_gex_zone_cores` (strictly gated to `GexVisualizationMode::Classic` so it does not clash with `Zones` / `ExposureHeatmap`), `draw_gex_projection_marker`, and the existing classic/foreground passes. Heatmap normalization uses each run's `normalized_strength` adjusted by config intensity (`gex_heatmap_effective_intensity`), independent of the visible viewport (`heatmap_color_intensity_is_monotonic_and_viewport_invariant_for_both_palettes`).
- **Tooltips:** show strike, price band, effective time/watermark, provider provenance (Deribit bucket or QuantWheel exact time), exposure value and sign, normalized intensity, and mode/palette. Never show future or interpolated values; label synthetic and projection data explicitly. Implemented by `draw_gex_hover_tooltip`, `draw_gex_proxy_tooltip`, `draw_gex_zone_tooltip`, `GexHeatmapTooltipData`, and `gex_heatmap_run_hit_test`; hover tooltips use dynamic width, synthetic proxy visuals carry an explicit `Proxy` badge and `GEX Monitor synthetic zone` provenance, projection visuals use the explicit projection marker, and stale data is suppressed (M14.1).
- **Settings editor:** expose mode (`Classic` / `Zones` / `ExposureHeatmap`), palette (`Signed` / `ThermalIntensity`), and display controls alongside existing GEX settings. Legacy settings load as `Classic`. Implemented in `src/indicators/editors/gex.rs` with `GexVisualizationMode::ALL`, `GexHeatmapPalette::ALL`, `heatmap_opacity`, `heatmap_intensity`, and `show_heatmap_legend`.
- **Tests:** cover legacy `Classic` defaults, strike-interval band geometry, Deribit bucket and QuantWheel exact-time watermark validity, zero future leakage, zero gap interpolation, viewport-invariant normalization across pan and zoom, distinct projection/proxy labels, merged-run cache reuse and invalidation, tooltip/settings serialization, and existing GEX overlay regressions. Implemented tests include `heatmap_runs_merge_contiguous_equivalent_deribit_frames`, `heatmap_runs_stop_at_temporal_gaps_without_interpolation`, `heatmap_runs_split_on_strength_change_sign_flip_or_fading`, `heatmap_runs_preserve_open_quantwheel_interval_without_future_end`, `heatmap_runs_have_non_overlapping_strike_bounds`, `cached_gex_heatmap_runs_reuses_and_invalidates_on_input_changes`, `heatmap_cell_hit_test_enforces_half_open_time_watermark_gaps_and_price_bounds`, `quantwheel_open_interval_ends_at_exact_data_watermark_on_every_timeframe`, `quantwheel_historical_endpoint_is_viewport_invariant`, and `heatmap_color_intensity_is_monotonic_and_viewport_invariant_for_both_palettes`. The opt-in GPU headless snapshot test `render_m14_1_visual_qualification_snapshots` in `src/ui_verification.rs` (`#[ignore = "requires GPU rendering; set FLOWSURFACE_VISUAL_OUT"]`, run via `cargo test --bin flowsurface --locked render_m14_1_visual_qualification_snapshots -- --ignored`) renders 13 real wgpu snapshots covering all 3 GEX overlay modes, both palettes, a 16-hour continuous multi-regime series (VWAP, Volume Bubbles, fading strike, honest 2-hour temporal gap, dashed active projection, dynamic-width hover tooltip, synthetic `Proxy` badge, `Stale` suppression), and Full Workspace at `2560×1440`, `3840×2160`, `1920×1080` at `125%` (`2400×1350`) and `150%` (`2880×1620`) DPI, `Classic`, and `Custom` themes (verified on Windows 11 Pro x64 / NVIDIA GeForce RTX 5070).

## 8. Preserved Architectural and Format Invariants

| Invariant | Requirement |
| --- | --- |
| Stack | Rust + Iced + wgpu; no new UI framework or renderer |
| Workspace boundaries | Six workspace crates enforced by `tests/workspace_architecture.rs` (3/3 passed at `1ef9d40`); `flowsurface-cache` and `flowsurface-gex` keep no direct GUI/rendering dependencies and do not depend on `flowsurface` |
| Dependencies | Zero new external dependencies in M14/M14.1; `git diff 69c9064..HEAD -- Cargo.lock indicator-engine/ data/indicators/sources indicators/sources` is empty (vs `origin/develop` still only the two M13 local packages) |
| Persistence | Saved-state v1 (backward-compatible `GexVisualizationMode::Classic`, `HeatmapColorScheme::ThemeSemantic`, `"flowsurface"` -> `FlowDepth Obsidian` with `"Flowsurface Classic"` preset, `VisualConfig::Kline(Box<kline::Config>)` JSON-identical); `market.redb` schema 3 / `FSCACHE1`; `gex_option_chain_v1.json` schema 1; template v1; indicator catalog v1 |
| Compatibility | Built-in and custom Iced themes remain supported; legacy saved layouts, legacy `HeatmapChart` panes, and `Classic` GEX defaults load and work; internal `flowsurface` identifiers, `.flowsurface-template.json`, and `FLOWSURFACE_DATA_PATH` are retained while user-facing branding is `Flowdepth` |

Verification at `1ef9d40` (Windows x64, `rustc 1.95.0`, `RUSTFLAGS="-D warnings"`, `--locked`): complete 14-command workspace quality gate passed (fmt/check/clippy default and `--all-features`; **771 passed, 0 failed, 14 ignored** default; **750 passed, 0 failed, 13 ignored** `--all-features`; **6 doctests passed, 0 failed** each; **9/9 core + 27/27 catalog**; standalone `flowsurface-cache` **32/32**, `flowsurface-gex` **47/47**, `workspace_architecture` **3/3**), with zero new `#[allow(...)]`. Invariants: `git diff 69c9064..HEAD -- Cargo.lock indicator-engine/ data/indicators/sources indicators/sources` is empty; saved-state v1, `market.redb` schema 3, and `gex_option_chain_v1.json` schema 1 are preserved. Real GPU visual qualification on Windows 11 Pro x64 / NVIDIA GeForce RTX 5070 with isolated `FLOWSURFACE_DATA_PATH` audited the release desktop executable across all 4 presets, all 8 view types, modals, maximize/restore, native popout, and themes; 13 real wgpu headless renders verified all 3 GEX overlay modes, both palettes, the 16-hour multi-regime series, and Full Workspace `2560×1440`, `3840×2160`, `1920×1080` at `125%`/`150%` DPI, `Classic`, and `Custom` themes. Live captures used 1920×1080 displays (`1920×1032` work area, `1280×720` resized); high-resolution/DPI variants were verified via real wgpu headless GPU rendering. Cross-platform `Refactor CI` for M14.1 is not yet pushed; the branch remains local pending explicit push authorization. Status: **Done & Verified** (local quality gate and real GPU visual qualification complete; remote CI pending push).

## 9. Milestone Map

All M14 tasks are complete and approved at `a16675f`; all M14.1 visual qualification and UI/UX refinement tasks are complete and approved at `1ef9d40` (8 atomic commits `cd34cc8`..`1ef9d40` on top of M14 documentation HEAD `69c9064`). The AGY independent review log is in [RELEASE_CHECKLIST.md](RELEASE_CHECKLIST.md) section 3.

- **M14A-1 `c3bbcd7`:** baseline discovery, M13F reconciliation, and this specification.
- **M14B-1 `77b74d8`:** FlowDepth Obsidian default theme and `UiTokens`/`readable_text_on` design system.
- **M14C-1 `5a2edf6`:** four editable `WorkspacePreset` workspaces.
- **M14C-2 `c4dd24a`:** global header, data-health status bar, and Obsidian navigation rail.
- **M14D-1 `3094ee2`:** keyboard-first `Ctrl+K` `CommandPalette`.
- **M14D-2 `bc35585`:** modernized pane headers, focus badges, linking pills, and status indicators.
- **M14E-1 `cc83fb6`:** candlestick, footprint, axes, and drawing toolbar redesign.
- **M14E-2 `3ebadda`:** `HeatmapColorScheme` liquidity palettes, `ParamsUniform.depth[3]`/`heatmap_tex.wgsl` shader scheme support, and Obsidian overlays.
- **M14F-1 `80632c4`:** `GexVisualizationMode`, `GexHeatmapPalette`, `GexHeatmapCellRun`, and contiguous temporal runs.
- **M14F-2 `fdfec55`:** GEX Exposure Heatmap layered renderer, cached runs, tooltips, and editor.
- **M14G-1 `264748f`:** DOM ladder and Time & Sales redesign.
- **M14G-2 `b2e26ac`:** Comparison chart redesign with contrast-checked legends.
- **M14H-1 `8e77277`:** standalone GEX options chart redesign with KPI hierarchy.
- **M14H-2 `8990731`:** News Tracker and Indicator Manager redesign.
- **M14I-1 `83ce6ee`:** cross-resolution, legacy saved-state, and linked-pane `ui_verification.rs` suite.
- **M14I-2 `a16675f`:** shared `readable_text_on` contrast helper consolidation, workspace Clippy cleanup, and `Flowdepth` branding alignment.
- **M14J (`a16675f`):** 14-command local quality gate, 5 release benchmark suites, cross-platform `Refactor CI` run `52429886641`, compatibility invariants, and documentation synchronization.
- **M14.1-1 `cd34cc8`:** workspace bounds clipping, lower pane minimum size, and height-responsive GEX pane (compact strike table at 1280×720).
- **M14.1-2 `7f4d889`:** 4-column Full Workspace preset (27%/28%/17%/28%), 44px header / 44px rail / 26px status bar aligned to Obsidian target.
- **M14.1-3 `79d53ae`:** component titles on all 8 panes, neutral dark outlined modifier controls, and centered starter view.
- **M14.1-4 `a5de2a9`:** modal/settings/palette active-state contrast, preset discoverability, and hierarchy.
- **M14.1-5 `1e27ffa`:** Time & Sales, DOM ladder, GEX, Comparison, News, and X-axis Obsidian alignment.
- **M14.1-6 `0850375`:** GEX Exposure Heatmap thermal areas, dynamic-width tooltips, legend swatch spacing, and OHLC toolbar clearance.
- **M14.1-7 `658e065`:** opt-in GPU headless visual qualification snapshots for GEX modes and HiDPI/themes matrix (13 real wgpu renders).
- **M14.1-8 `1ef9d40`:** ticker lookup simplification in `src/ui_verification.rs` (fixed `clippy::unnecessary_find_map`).

M14 final status: **Done & Verified (automated cross-platform qualification; manual GUI smoke test pending human execution)**.
M14.1 final status: **Done & Verified (local quality gate and real GPU visual qualification complete; remote CI pending push)**.
