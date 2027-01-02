# Flowdepth UI Design System: M14 / M14.1 / M14.2 / M14.2L–N / M14.3 / M14.4 Implemented Specification

> Historical record. Results refer to the revisions named below. Use the [current documentation](../../README.md) for active architecture and procedures.

Status: Implemented & Verified at `84383de` (M15 brand, Neri mascot, and motion design system complete; local 14-command quality gate, 18-render real-GPU wgpu headless visual qualification, live isolated Windows 11 desktop A/B/C/D benchmarks, and release replay benchmarks passed; remote CI was not run for this snapshot). Previous M14.4 status: Implemented & Verified at `03cbd8c` (M14.4 workspace domain model, coordinated market switching, workspace management, and visual suite complete; local 14-command quality gate, AGY 20-render real-GPU wgpu headless visual verification, and isolated release desktop capture passed; remote CI was not run for this snapshot). Previous M14.3 verified code commit: `e3a5e85`.
Branch: `refactor/enterprise-reengineering` at `03cbd8c` (local; recorded before publication; remote CI was not run for this snapshot). M14.4: 10 atomic commits `cef23df`..`03cbd8c` on top of M14.3 documentation HEAD `b7286ff`; previous M14.3 verified code `e3a5e85` (11 atomic commits `4bcfecb`..`e3a5e85` on top of M14.2L–N documentation HEAD `689c232`); previous M14.2L–N verified code `86f77ae` (3 atomic commits `d8fa09d`..`86f77ae` on top of M14.2 documentation HEAD `2b99716`); previous M14.2 verified code `34edd05`; previous M14.1 verified code `1ef9d40`; baseline `c7fa474` / M13 code commit `6ca3a05`.
Scope: synchronized design system record for M14B–M14J, M14.1, M14.2, M14.2L–N, M14.3, and M14.4; implementation and verification evidence are recorded here and in [RELEASE_CHECKLIST.md](RELEASE_CHECKLIST.md).
M14.4 status: workspace domain model, coordinated market switching, native workspace previews, redesigned workspace switcher and global market switcher, dedicated template gallery and workspace manager, pane frame/fullscreen outline fix, drawing category disclosure chevrons, legacy market-context migration, and the opt-in `render_m14_4_visual_snapshots` suite are complete and verified at `03cbd8c` (10 commits `cef23df`..`03cbd8c`; complete 14-command local quality gate passed with 915 default / 894 all-features tests, 0 failed; 6 doctests; 9/9 core + 27/27 catalog indicators; standalone cache 32/32, gex 47/47, `workspace_architecture` 3/3; AGY inspected 20 real-GPU wgpu headless renders and the blocking `column_drag` zero-width defect was fixed in `03cbd8c`; isolated release desktop capture passed at default and `1280x720`; remote CI was not run for this snapshot; live interactive exchange WebSocket/REST session pending).

Related documents: [ARCHITECTURE.md](ARCHITECTURE.md), [ROADMAP.md](ROADMAP.md), [ADR.md](ADR.md), [RELEASE_CHECKLIST.md](RELEASE_CHECKLIST.md).

## 1. FlowDepth Obsidian: Default Dark Palette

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

All 24 predefined themes (`data::config::theme::predefined_themes()`: `FlowDepth Obsidian`, `Flowsurface Classic`, and all 22 built-in Iced themes) are selectable from the responsive Appearance palette gallery (Section 8.1). Custom application theme editing is removed; legacy custom-theme payloads fall back to `FlowDepth Obsidian` while preserving unrelated settings and saved layouts.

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
| Compact metadata / rail labels | Inter (`UI_FONT_MEDIUM`) | 11 px |
| UI body / pane labels | Inter (`UI_FONT`) | 12 px |
| Section / panel headings | Inter (`UI_FONT_SEMIBOLD`) | 14 px |
| Titles / modal headings | Inter (`UI_FONT_SEMIBOLD` / `UI_FONT_BOLD`) | 16 px |
| Financial figures | `Azeret Mono` (`AZERET_MONO`) | 11 / 12 / 14 px compact scale |

Rules:

- The UI uses bundled Inter v4.1 at the compact scale `11/12/14/16 px`, loaded through `UI_FONT`, `UI_FONT_MEDIUM`, `UI_FONT_SEMIBOLD`, and `UI_FONT_BOLD` (`src/style.rs`).
- All financial figures, prices, timestamps, sizes, quantities, and delta values use `Azeret Mono` (`AZERET_MONO`, already embedded in `src/style.rs`). No new font dependency is added.
- Numeric columns align consistently so values scan vertically.
- State changes never depend on red/green alone; colors are always paired with signs, arrows, labels, or layout position.

Implemented with bundled Inter v4.1 (`assets/fonts/Inter-{Regular,Medium,SemiBold}.ttf`, SIL OFL 1.1 attribution in `assets/fonts/LICENSE.txt`, zero Cargo changes) for UI chrome and labels, and `AZERET_MONO` for prices, timestamps, sizes, quantities, and delta values across charts, panels, and legends (M14.2C-1). `src/style/icons.rs` provides 46 uniform 20×20 outline SVG `UiIcon`s with cached handles, and `src/style/controls.rs` provides standard/primary/ghost/icon/danger/chip/segmented/nav buttons, inputs, pick_list + menu, checkbox, toggler, cards, badges, and status dots; `widget::pick_list` uses Obsidian outlined dropdowns globally (M14.2C-2). Extended `UiTokens`, `text_size`, and `sizing` live in `src/style/tokens.rs`.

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

- **Global Header (44px, M14.2D-1):** Flowdepth brand, workspace selector, separator, market selector, real venue selector, price, signed % change, `Live` dot, layout/save/add actions, responsive Search `(Ctrl+K)`, and a health pill derived from real feed/cache state.
- **Icon Navigation Rail (44px wide, M14.2D-1):** narrow outline SVG icon-only navigation for primary views, workspaces, and tools. Selected and focused states use accent plus shape/border cues; every icon has a tooltip and keyboard access.
- **Pane Grid and native windows:** `pane_grid` area with split, drag, focus, and maximize behavior; native popout windows and redocking remain supported. Pane headers are 32px tall (M14.2D-2) and responsive (M14.3A, Section 8.2): single-row clipped left title + right outline action controls + 1px bottom divider; the header measures its actual rendered width and collapses all secondary controls into a single `...` overflow menu when the expanded row does not fit, with zero duplicate actions.
- **Data-Health Status Bar (30px, M14.2D-1; 26px in M14.1):** compact, non-intrusive bottom bar. It shows only real runtime metrics such as venue/connection, backfill status, warnings, Logs toggle, Local + UTC clocks, cache worker state, dropped/resync counters, last update time, and GEX freshness/watermark state. It must show zero fabricated latency or throughput; unmeasured values are omitted or shown as `--`.
- **Update notification banner (M14.3I):** discreet, dismissible banner below the header for an undismissed newer release; it distinguishes downloadable binaries from `Source tag only · no binary release` (Section 8.2).

Implemented in `src/screen/shell.rs` (`HeaderContext` + `header_view`, `StatusBarContext` + `status_bar_view`, and pure formatting helpers such as `format_price_change`, `format_connectivity_label`, `format_feed_status_label`, and `format_warning_label`). The Obsidian navigation rail is implemented in `src/screen/dashboard/sidebar.rs`. The Command Palette is implemented in `src/modal/command_palette.rs` (`CommandPalette`, `PaletteContext`, `CommandAction`, `CommandEntry`, `matching_entries`) and opens or dismisses with `Ctrl+K`; the keyboard subscription is keyed through `keyboard::listen().with(palette_open)` in `src/main.rs` and guarded by `dock_receiver_active` while Windows native docking is active. The global header is 44px tall, the navigation rail is 44px wide, and the status bar is 30px tall (M14.2; 26px in M14.1). Pane headers are 32px tall with single-row clipped left titles, right-aligned outline action controls, and a 1px bottom divider (M14.2D-2). Pane headers show recognizable component titles on all eight panes, and modifier controls use neutral dark outlined styling.

## 6. Editable Workspace Presets

Four built-in workspaces are editable copies. Applying a preset creates or edits a user workspace; it never overwrites an existing user layout.

| Preset (`WorkspacePreset`) | Composition |
| --- | --- |
| Scalping / Order Flow (`ScalpingOrderFlow`) | Candlestick Chart, Footprint Chart, Liquidity Heatmap (`ShaderHeatmap`), DOM/Ladder, Time & Sales with independent panes (`link_group: None`) |
| Market Structure (`MarketStructure`) | Candlestick Chart, Liquidity Heatmap, Comparison Chart, News Tracker |
| Options Intelligence (`OptionsIntelligence`) | Candlestick Chart with the GEX Exposure Heatmap overlay (`GexVisualizationMode::ExposureHeatmap`), DOM/Ladder, GEX Options Chart, News Tracker |
| Full Workspace (`FullWorkspace`) | 4-column workspace at 27% / 28% / 17% / 28% width: all eight addable views (Candlestick Chart, Footprint Chart, Liquidity Heatmap, DOM/Ladder, Time & Sales, GEX Options Chart, Comparison Chart, News Tracker) with recognizable component titles on all 8 panes and neutral dark outlined modifier controls |

Implemented in `src/layout/presets.rs` as `WorkspacePreset::{ScalpingOrderFlow, MarketStructure, OptionsIntelligence, FullWorkspace}` (`WorkspacePreset::ALL`, `name`, `short_name`, `summary`, `build_dashboard`); preset panes use independent market selection and persist `link_group: None` (legacy link-group metadata is sanitized to `None` on load; runtime linked-pane switching is removed in M14.3E). Preset persistence uses backward-compatible layout/template defaults. Missing preset fields load defaults; saved-state v1 and template v1 remain valid. Applying a preset creates an editable copy and never overwrites an existing user layout; presets round-trip and retarget to another market. The Full Workspace preset uses a 4-column layout with column widths 27% / 28% / 17% / 28%; the global header is 44px, the navigation rail is 44px wide, and the status bar is 30px tall (M14.2; 26px in M14.1); pane headers are 32px tall. All eight panes show recognizable component titles, and modifier controls use neutral dark outlined styling.

## 7. Priority Feature: GEX Exposure Heatmap Overlay (Candlestick Chart)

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
- **Tooltips:** show strike, price band, effective time/watermark, provider provenance (Deribit bucket or QuantWheel exact time), exposure value and sign, normalized intensity, and mode/palette. Never show future or interpolated values; label synthetic and projection data explicitly. Implemented by `draw_gex_hover_tooltip`, `draw_gex_proxy_tooltip`, `draw_gex_zone_tooltip`, `GexHeatmapTooltipData`, and `gex_heatmap_run_hit_test`; hover tooltips use dynamic width, synthetic proxy visuals carry an explicit `Proxy` badge and `GEX Monitor synthetic zone` provenance, projection visuals use the explicit projection marker, and stale data is suppressed (M14.1). M14.2I: hover tooltips use `overlay_bg`, 1px `border_strong`, `radius::MD` (4px), Inter title (`UI_FONT_SEMIBOLD`) + Azeret Mono figures, and clamp/flip inside bounds with zero edge clipping; the heatmap legend chip uses `UI_FONT_MEDIUM`/`AZERET_MONO`, 1px `border_default`, and `radius::SM` (3px); the `VWAP` label uses a subtle dark pill backdrop (`tokens.panel_bg.scale_alpha(0.85)`), right-aligned above the VWAP line and clear of the live projection/marker rail so it does not collide with rightmost Volume Bubbles or `CW`/`PW`/`GF` badges. Tests `vwap_label_pill_sits_left_of_anchor_and_above_the_line`, `gex_tooltip_stays_inside_bounds_near_every_edge`, and `gex_tooltip_width_never_exceeds_bounds` cover this polish.
- **Settings editor:** expose mode (`Classic` / `Zones` / `ExposureHeatmap`), palette (`Signed` / `ThermalIntensity`), and display controls alongside existing GEX settings. Legacy settings load as `Classic`. Implemented in `src/indicators/editors/gex.rs` with `GexVisualizationMode::ALL`, `GexHeatmapPalette::ALL`, `heatmap_opacity`, `heatmap_intensity`, and `show_heatmap_legend`.
- **Tests:** cover legacy `Classic` defaults, strike-interval band geometry, Deribit bucket and QuantWheel exact-time watermark validity, zero future leakage, zero gap interpolation, viewport-invariant normalization across pan and zoom, distinct projection/proxy labels, merged-run cache reuse and invalidation, tooltip/settings serialization, and existing GEX overlay regressions. Implemented tests include `heatmap_runs_merge_contiguous_equivalent_deribit_frames`, `heatmap_runs_stop_at_temporal_gaps_without_interpolation`, `heatmap_runs_split_on_strength_change_sign_flip_or_fading`, `heatmap_runs_preserve_open_quantwheel_interval_without_future_end`, `heatmap_runs_have_non_overlapping_strike_bounds`, `cached_gex_heatmap_runs_reuses_and_invalidates_on_input_changes`, `heatmap_cell_hit_test_enforces_half_open_time_watermark_gaps_and_price_bounds`, `quantwheel_open_interval_ends_at_exact_data_watermark_on_every_timeframe`, `quantwheel_historical_endpoint_is_viewport_invariant`, and `heatmap_color_intensity_is_monotonic_and_viewport_invariant_for_both_palettes`. The opt-in GPU headless snapshot test `render_m14_1_visual_qualification_snapshots` in `src/ui_verification.rs` (`#[ignore = "requires GPU rendering; set FLOWSURFACE_VISUAL_OUT"]`, run via `cargo test --bin flowsurface --locked render_m14_1_visual_qualification_snapshots -- --ignored`) renders 13 real wgpu snapshots covering all 3 GEX overlay modes, both palettes, a 16-hour continuous multi-regime series (VWAP, Volume Bubbles, fading strike, honest 2-hour temporal gap, dashed active projection, dynamic-width hover tooltip, synthetic `Proxy` badge, `Stale` suppression), and Full Workspace at `2560×1440`, `3840×2160`, `1920×1080` at `125%` (`2400×1350`) and `150%` (`2880×1620`) DPI, `Classic`, and `Custom` themes (verified on Windows 11 Pro x64 / NVIDIA GeForce RTX 5070).

## 8. Settings Page Architecture & Modal Disposition (M14.2)

`src/screen/settings_page.rs` implements a dedicated main-window Settings Page (M14.2F `883745e`, M14.2G `98cc651`). It uses a non-serialized `SettingsPageState`, a 240px left navigation column plus scrollable content, 10 categories, a search filter, and `← Back to Workspace`. Opening or leaving the page preserves the active workspace, panes, and subscriptions without touching `SavedState`; Settings Page state is never written to `saved-state.json`.

| Surface | Disposition | Details |
| --- | --- | --- |
| General | Integrated into main-window Settings Page | Timezone, UI scale, sidebar position, volume/size unit with restart badge. |
| Appearance | Integrated into main-window Settings Page | Responsive palette gallery for all 24 predefined themes with keyboard navigation and active-state badge; custom theme editor removed (Section 8.1). |
| Workspaces & Layouts | Integrated into main-window Settings Page | Presets, saved layouts, clone/rename/delete/template management; unified action-row and `30px` centered button geometry (M14.3D). |
| Market Data & Connections | Integrated into main-window Settings Page | Embedded Network/Proxy config, trade-fetch/backfill preferences, QuantWheel config. |
| Charts & Order Flow | Integrated into main-window Settings Page | Global chart defaults distinct from per-pane configs. |
| Indicators & Analytics | Integrated into main-window Settings Page | Catalog info, global indicator/GEX/News preferences. |
| Audio & Notifications | Integrated into main-window Settings Page | Embedded audio volume and trade sound toggles. |
| Storage & Cache | Integrated into main-window Settings Page | Cache clear with confirmation and data folder access. |
| Diagnostics | Integrated into main-window Settings Page | Debug Terminal toggle, logging, and runtime status. |
| About | Integrated into main-window Settings Page | Version, repository, license/attribution, and Updates (M14.3H/I: release channel, installed/latest known version, last check time, update status, automatic-check toggle, manual check, and availability-specific release actions). |
| Command Palette (`Ctrl+K`), Market Selector (`TickersTable`), Add View selector, Layout Manager quick modal, Confirmation dialogs, Debug Terminal window/drawer | Kept as specialized application modals/overlays | Global keyboard/quick-access surfaces and transient confirmations remain overlays; the Settings Page preserves the active workspace underneath. |
| Pane Settings modal, Indicator Manager & per-indicator editors, Candlestick fixed drawing rail, categories, favorites & drawing configuration | Kept as contextual per-pane controls | These settings are scoped to a pane or chart instance and stay next to the content they change. |

### 8.1 Appearance Settings and Theme Gallery (M14.2L–N)

- **Responsive gallery:** `src/screen/settings_page.rs` renders all 24 themes from `data::config::theme::predefined_themes()` as full-card buttons. `theme_gallery_columns` selects 3 columns at `>= 660 px`, 2 columns at `>= 420 px`, and 1 column at `< 420 px`. Cards use `90 px` height, `12 px` padding, `10 px` gap, and `6 px` radius.
- **Card content and states:** each card (`style::controls::theme_gallery_card`) shows the theme name and an 8-swatch horizontal palette preview (`26 px` height, `3 px` radius) derived from `UiTokens::from_theme` (`app_bg`, `panel_bg`, `elevated_bg`, `text_primary`, `accent`, `positive`, `negative`, `highlight`). The active theme gets a restrained accent border, subtle tint, `Active` badge, and `16 px` `UiIcon::CheckCircle`. Keyboard focus draws a `2 px` `focus_ring` border and supports `ArrowLeft/Right/Up/Down`, `Tab`/`Shift+Tab`, `Home`/`End`, `Enter`/`Space`, and `Escape`; handling is gated on `iced::event::Status::Ignored` so the search input is never hijacked.
- **Selection lifecycle:** choosing a theme updates `workspace.theme` and notifies all dashboards through `layout_manager.iter_dashboards_mut()` immediately, without recreating workspaces, charts, or market-data subscriptions. `focused_theme_index` stays in the non-serialized `SettingsPageState`.
- **Custom theme removal and backward compatibility:** custom application theme editing is removed (`src/modal/theme_editor.rs`, `ThemeEditor`, `Menu::ThemeEditor`, the embedded Custom Palette Editor, and the `Theme Editor` Command Palette command, replaced by `Appearance` opening `SettingsCategory::Appearance`). Shared `src/widget/color_picker.rs` remains for candlestick drawing tools and the comparison chart. Legacy `saved-state.json` v1 payloads with `"custom_theme"` and/or `"selected_theme"` set to `"custom"`, `{"name": "custom"}`, or `{"name": "custom", "palette": ...}` (including partial or unknown legacy palette fields) deserialize cleanly via `StateLoadOutcome::Loaded` with zero startup errors or warnings, fall back to `FlowDepth Obsidian`, and preserve unrelated settings, saved layouts, and all supported predefined themes.

### 8.2 M14.3 Responsive Controls, Drawing Rail, and Update Surfaces

- **Responsive pane-header controls (M14.3A):** `src/screen/dashboard/pane/view.rs` and `pane/gex.rs` compute the width the header will actually render. When the expanded control row does not fit, all secondary actions collapse together into one `...` pane overflow menu (`Modal::Controls`), so the header never shows duplicate actions. Ticker and modifier pills use `Wrapping::None` to keep narrow headers on one row, and the left title clips before it can overlap the controls.
- **`SmartTooltip` and overflow-menu lifecycle (M14.3B):** `src/widget/tooltip.rs` provides `SmartTooltip` with explicit suppression, click-to-dismiss, leave/re-enter reset, and flip-before-clamp viewport bounds. The `...` overflow trigger suppresses its own tooltip while `Modal::Controls` is open (`SuppressedUntilLeave` in `compact_more_button`), and any open tooltip or popup is dismissed on click and resets after the pointer leaves and re-enters.
- **Unified Settings action-row and button geometry (M14.3D):** `src/screen/settings_page.rs` uses shared `action_button`/`standard_button` helpers with `CONTROL_HEIGHT = 30px`, centered labels and icons, and one destructive style (`tokens.destructive`, `ActionButtonTone::Danger`). The geometry is audited across Settings pages and embedded modals so action rows align and destructive actions look consistent.
- **Independent pane interaction model (M14.3E):** runtime linked-pane switching is removed. Pane headers no longer show link-group badges or chain-link controls; every pane keeps its own market, and the global market selector acts on the focused compatible pane only. `StreamIndex`, `TickerStore`, stream deduplication, `PaneKey`, subscription ownership, and workspace persistence are retained. Legacy `LinkGroup`/`link_group` saved-state metadata deserializes and sanitizes to `None`; GEX `liquidity_reference_follow_link_group` stays deserializable with `#[serde(default)] = false` and is ignored at runtime.
- **Fixed Obsidian Candlestick drawing rail (M14.3F/M14.3G):** `Chart::left_rail()` exposes a fixed `36px` rail (`DRAWING_TOOLBAR_WIDTH = 36.0`) only on Candlestick charts, integrated outside the canvas. It is non-draggable and non-collapsible, uses a dedicated `3px` scrollbar gutter that never covers icons, and does not overlap OHLC labels, candles, GEX overlays, or VWAP. Category buttons open popovers for `Lines & Levels`, `Shapes & Retracements`, `Volume & Range`, and `Annotations`; `Select (Esc)` remains permanently accessible. Starred favorites persist in `favorite_drawing_tools`, are deduplicated, exclude `Select`, and remain reachable in short `640×320` panes through the rail scroll area. Floating/collapsible toolbar state is removed; existing drawing serialization is preserved.
- **Settings → About → Updates and update banner (M14.3H/M14.3I):** the About category shows release channel, installed and latest known version, last check time in UTC, update status, an automatic-check toggle, a manual check button, and availability-specific actions. Downloadable binaries get `View release` and `Download`; source-tag-only updates show `Source tag only · no binary release` and never offer a download. A discreet dismissible update notification banner below the header uses the same distinction, can be dismissed for a specific version (`dismissed_update_version`), and only opens/downloads in the browser; it never downloads or installs in-app.

### 8.3 M14.4 Workspace Management, Market Switching, and Frame Polish

- **Workspace Switcher (`src/modal/layout_manager.rs`):** the workspace dropdown uses `DROPDOWN_WIDTH = 374.0` (inside the 320–380 px spec) so long subtitles such as `BTCUSDT PERP · Binance · 8 panels` stay on one line beside the active checkmark. Each row shows a native layout preview, workspace name, and market/pane subtitle; search matches name, symbol, exchange, and venue; drag reorder through `column_drag` stays enabled when the search field is empty. The row menu offers Rename, Duplicate, Duplicate with another market, provenance-gated Reset to template (only when `template_source` is set), Export, and Delete; the footer links to `Browse templates` and `Manage workspaces`.
- **Global Workspace Market Switcher (`src/modal/market_switcher.rs`):** the header market selector uses a `420 px` dropdown with ranked search over the catalog, `All` / `Favorites` / `Perpetuals` / `Spot` filters, a venue filter, favorite toggling, keyboard navigation, and `Clear filters`; selecting a market calls `Dashboard::switch_workspace_market` for the active workspace.
- **Workspace Template Gallery (`WorkspacesTab::Templates`):** `src/screen/settings_page.rs` renders the five-entry `WORKSPACE_TEMPLATE_CATALOG` (`Full Workspace`, `Scalping Flow`, `Market Structure`, `Options Intelligence`, `Blank Workspace`) as cards with native previews; creating from a template uses a name and market creation area and never overwrites existing saved workspaces.
- **Workspace Manager (`WorkspacesTab::Saved`):** opened from the left-rail `Workspaces` entry (`Message::OpenWorkspaceManager`). Saved workspace cards show a drag handle and preview, active badge or `Switch`, inline rename, `Duplicate`, `Duplicate with market`, provenance-gated `Reset to template`, `Export`, and confirmed `Delete`; cards use `column_drag` reorder. `Workspace Preferences` provides `Auto-save workspaces` (`auto_save_workspaces`, default `true`), `Restore last active workspace on startup` (`restore_last_workspace`, default `true`), and documents `Ctrl+1–9` switching handled by the global keyboard subscription.
- **Dynamic native previews (`src/widget/workspace_preview.rs`):** `PreviewNode::{Split, Leaf(ContentKind)}` projects persisted pane trees (`from_pane`), live pane grids (`from_pane_grid`), dashboards (`from_dashboard`), presets (`from_preset`), and blank starter trees into canvas previews. Previews never own charts, stream subscriptions, or network access.
- **Pane frame and fullscreen outline:** `should_paint_pane_selection_outline(is_focused, maximized, panes)` paints the selection outline only for the focused pane in multi-pane normal mode (never when maximized or single-pane). The outer `pane_background` is the single authoritative frame, `pane_title_bar` is transparent, and `pane_header_shell` plus the body container inset 1 px from the edges across `view.rs` and `gex.rs`.
- **Drawing toolbar disclosure chevrons:** `DrawingRailControlKind::shows_disclosure_arrow` limits the `7 px` lower-right `ChevronRight` indicator to `Category(_)` controls; the fixed `36 px` rail (`DRAWING_TOOLBAR_WIDTH = 36.0`) stays unchanged, and pinned favorites plus `Select`, drawings list, visibility, and clear controls remain chevron-free. Chevron color follows `category_chevron_color` (`accent` when open/active, `text_primary` on hover, `text_secondary` otherwise).

## 9. Preserved Architectural and Format Invariants

| Invariant | Requirement |
| --- | --- |
| Stack | Rust + Iced + wgpu; no new UI framework or renderer |
| Workspace boundaries | Six workspace crates enforced by `tests/workspace_architecture.rs` (3/3 passed at `e3a5e85`); `flowsurface-cache` and `flowsurface-gex` keep no direct GUI/rendering dependencies and do not depend on `flowsurface` |
| Dependencies | Zero new external dependencies in M14/M14.1/M14.2/M14.2L–N/M14.3/M14.4; `git diff 689c232..e3a5e85 -- Cargo.lock indicator-engine/ data/indicators/sources indicators/sources` is empty and `git diff b7286ff..03cbd8c -- Cargo.lock indicator-engine/ data/indicators/sources indicators/sources` is empty (vs `origin/develop` still only the two M13 local packages) |
| Persistence | Saved-state v1 (backward-compatible `GexVisualizationMode::Classic`, `HeatmapColorScheme::ThemeSemantic`, `"flowsurface"` and legacy custom-theme payloads -> `FlowDepth Obsidian` with `"Flowsurface Classic"` preset, `VisualConfig::Kline(Box<kline::Config>)` JSON-identical); `market.redb` schema 3 / `FSCACHE1`; `gex_option_chain_v1.json` schema 1; template v1; indicator catalog v1; Settings Page state (`SettingsPageState`, including `focused_theme_index`) is never serialized into `saved-state.json`; M14.3 saved-state additions are backward-compatible (`favorite_drawing_tools` with `#[serde(default)]`, deduplicated and excluding `Select`; `automatic_update_checks` defaulting to `true` for new and legacy saved states; `dismissed_update_version` persisted), and legacy linked-pane/iceberg/toolbar state migrates cleanly (Section 9.1); M14.4 saved-state additions stay at v1 with backward-compatible defaults (`market`/`template_source` omitted when absent, pane `MarketSource::Workspace` default, `drawings_by_ticker` omitted when empty, `auto_save_workspaces` and `restore_last_workspace` default `true`) and `migrate_legacy_workspace_market_context` legacy migration (Section 9.2) |
| Compatibility | All 24 predefined Iced themes remain supported; custom application-theme editing is removed with legacy custom payloads falling back to `FlowDepth Obsidian` and shared `src/widget/color_picker.rs` preserved for chart tools; legacy saved layouts, legacy `HeatmapChart` panes, and `Classic` GEX defaults load and work; internal `flowsurface` identifiers, `.flowsurface-template.json`, and `FLOWSURFACE_DATA_PATH` are retained while user-facing branding is `Flowdepth` |

Verification at `e3a5e85` (Windows x64, `rustc 1.95.0`, `RUSTFLAGS="-D warnings"`, `--locked`, branch `refactor/enterprise-reengineering` local on top of M14.2L–N documentation HEAD `689c232`): complete 14-command local quality gate passed (fmt/check/clippy default and `--all-features` with zero warnings; **851 passed, 0 failed, 16 ignored** default (+44 passed vs `86f77ae`'s 807, +1 ignored for the opt-in `render_m14_3_visual_snapshots`: `391 bin + 3 workspace_architecture + 32 flowsurface-cache + 177+15 flowsurface-data + 105+11 flowsurface-exchange + 47 flowsurface-gex + 65+5 flowsurface-indicator-engine`); **830 passed, 0 failed, 15 ignored** `--all-features` (+44 passed vs `86f77ae`'s 786: `391 bin + 3 workspace_architecture + 32 flowsurface-cache + 177+15 flowsurface-data + 84+11 flowsurface-exchange + 47 flowsurface-gex + 65+5 flowsurface-indicator-engine`); **6 doctests passed, 0 failed** (`3 flowsurface-data + 3 flowsurface-exchange`); **9/9 core + 27/27 catalog** indicator sources; standalone `flowsurface-cache` **32/32**, `flowsurface-gex` **47/47**, `workspace_architecture` **3/3**). Invariants: `git diff 689c232..e3a5e85 -- Cargo.lock indicator-engine/ data/indicators/sources indicators/sources` is empty (0 lines; zero new external dependencies); saved-state v1, `market.redb` schema 3 / `FSCACHE1`, `gex_option_chain_v1.json` schema 1, template v1, and indicator catalog v1 are preserved. AGY automated real-GPU wgpu headless visual verification on Windows 11 Pro x64 / NVIDIA GeForce RTX 5070 passed **11 renders** in `render_m14_3_visual_snapshots` using deterministic fixtures: wide/narrow pane headers across `1920×1080`, `1280×720`, and `125%` DPI; open pane overflow menu; Heatmap Indicator Manager with Iceberg Detection; Settings → Workspaces & Layouts action rows; Candlestick fixed `36px` drawing rail with category popover and pinned favorites; short `640×320` pane with all 8 favorites and dedicated `3px` scrollbar gutter; Settings → About → Updates; downloadable update banner; and source-tag-only update banner. This is automated real-GPU wgpu headless rendering, distinct from interactive manual GUI smoke testing and live GitHub/exchange API runtime verification, which remain pending explicit human execution (desktop GUI was not launched per `AGENTS.md`). remote CI was not run for this snapshot. Status: **Done & Verified** (local quality gate and real GPU visual verification complete; remote CI was not run for this snapshot).

Previous M14.2L–N verification at `86f77ae` (Windows x64, `rustc 1.95.0`, `RUSTFLAGS="-D warnings"`, `--locked`): complete 14-command local quality gate passed (fmt/check/clippy default and `--all-features`; **807 passed, 0 failed, 15 ignored** default (+12 vs `34edd05`'s 795: `352 bin + 3 workspace_architecture + 32 flowsurface-cache + 172+15 flowsurface-data + 105+11 flowsurface-exchange + 47 flowsurface-gex + 65+5 flowsurface-indicator-engine`); **786 passed, 0 failed, 14 ignored** `--all-features` (+12 vs `34edd05`'s 774: `352 bin + 3 workspace_architecture + 32 flowsurface-cache + 172+15 flowsurface-data + 84+11 flowsurface-exchange + 47 flowsurface-gex + 65+5 flowsurface-indicator-engine`); **6 doctests passed, 0 failed** each (`3 data + 3 exchange`); **9/9 core + 27/27 catalog**; standalone `flowsurface-cache` **32/32**, `flowsurface-gex` **47/47**, `workspace_architecture` **3/3**), with zero new `#[allow(...)]`. Invariants: `git diff 2b99716..86f77ae -- Cargo.lock indicator-engine/ data/indicators/sources indicators/sources` is empty; saved-state v1, `market.redb` schema 3, and `gex_option_chain_v1.json` schema 1 are preserved; Settings Page state (including `focused_theme_index`) is never serialized into `saved-state.json`. AGY automated real-GPU wgpu headless visual verification on Windows 11 Pro x64 / NVIDIA GeForce RTX 5070 passed **31 renders** across `render_m14_2_visual_snapshots` (18 renders, including 7 Appearance gallery renders: Obsidian + keyboard focus ring, Light, and Tokyo Night at `1920×1080`, `1280×720`, `960×720` 2-column, `760×720` 1-column, and `1920×1080` at `125%` DPI; plus the updated Command Palette showing `Appearance`) and `render_m14_1_visual_qualification_snapshots` (13 renders, including `full_light_1920x1080` and all 7 GEX overlay modes/palettes/states) using deterministic fixtures. This is automated real-GPU wgpu headless rendering, not interactive manual GUI smoke testing or live exchange API runtime verification, which remain pending explicit human execution (desktop GUI was not launched per `AGENTS.md`). remote CI was not run for this snapshot. Status: **Done & Verified** (local quality gate and real GPU visual verification complete; remote CI was not run for this snapshot).

Verification at `03cbd8c` (M14.4, Windows x64, `rustc 1.95.0`, `RUSTFLAGS="-D warnings"`, `--locked`, branch `refactor/enterprise-reengineering` on top of M14.3 documentation HEAD `b7286ff`): complete 14-command local quality gate passed (fmt/check/clippy default and `--all-features` with zero warnings; **915 passed, 0 failed, 17 ignored** default (`448 bin + 3 workspace_architecture + 32 flowsurface-cache + 184+15 flowsurface-data + 105+11 flowsurface-exchange + 47 flowsurface-gex + 65+5 flowsurface-indicator-engine`); **894 passed, 0 failed, 16 ignored** `--all-features` (`448 bin + 3 workspace_architecture + 32 flowsurface-cache + 184+15 flowsurface-data + 84+11 flowsurface-exchange + 47 flowsurface-gex + 65+5 flowsurface-indicator-engine`); **6 doctests passed, 0 failed, 0 ignored**; **9/9 core + 27/27 catalog** indicator sources; standalone `flowsurface-cache` **32/32**, `flowsurface-gex` **47/47**, `workspace_architecture` **3/3**). Invariants: `git diff b7286ff..HEAD -- Cargo.lock indicator-engine/ data/indicators/sources/ indicators/sources/` is empty (unchanged); saved-state v1 preserved with no schema bump, `market.redb` schema 3 / `FSCACHE1`, `gex_option_chain_v1.json` schema 1, template v1, and indicator catalog v1 preserved. AGY inspected **20 real-GPU wgpu headless renders** in `render_m14_4_visual_snapshots` (`1280x720`, `1920x1080`, `2560x1440`; 100%, 125%, 150% scaling; Obsidian, Light, TokyoNight themes) and caught the blocking `column_drag` zero-width defect, resolved in `03cbd8c` along with `DROPDOWN_WIDTH = 374.0`; the release desktop executable (`cargo build --release --locked`) launched with isolated `FLOWSURFACE_DATA_PATH` and was captured cleanly at default and `1280x720` window dimensions. remote CI was not run for this snapshot; a live interactive mouse/keyboard session against live exchange WebSocket/REST endpoints remains pending.

### 9.1 M14.3 Compatibility Decisions (`e3a5e85`)

1. **Legacy linked-pane metadata:** `LinkGroup`/`link_group` deserializes cleanly and sanitizes to `None`; GEX `liquidity_reference_follow_link_group` is retained with `#[serde(default)] = false` and ignored at runtime.
2. **Iceberg configuration migration:** legacy `iceberg_detector.enabled: true` migrates to `HeatmapIndicator::IcebergDetection` retaining its parameters; `HeatmapIndicator::IcebergDetection` is the single source of truth.
3. **Drawing-toolbar state migration:** floating/collapsible toolbar state is removed cleanly; existing drawings serialization is 100% preserved.
4. **Persistent drawing favorites:** `favorite_drawing_tools` uses `#[serde(default)]`, is deduplicated, and excludes `Select`.
5. **Default-enabled update checking:** `automatic_update_checks` defaults to `true` for new and legacy saved states; `dismissed_update_version` is persisted; updates are never automatically downloaded or installed.
6. **Release and tag version-comparison rules:** SemVer 2.0 plus `develop-<7-char-sha>` channel rules, draft filtering, `SourceTagOnly` fallback that never claims a binary download, and `CannotCompare` for untagged/feature builds.

### 9.2 M14.4 Compatibility Decisions (`03cbd8c`)

1. **Legacy workspace market context:** `migrate_legacy_workspace_market_context` fills a missing `layout.market` from the most common pane stream ticker across main and popout panes, then marks panes whose ticker matches (or have none) as `MarketSource::Workspace` and panes with a different ticker as `MarketSource::Independent`.
2. **Backward-compatible defaults:** `Layout.market` and `Layout.template_source` serialize only when present; pane `Settings.market_source` defaults to `Workspace`; `KlineChart.drawings_by_ticker` is omitted when empty; saved-state `auto_save_workspaces` and `restore_last_workspace` default to `true`.
3. **No linked-pane resurrection:** the M14.3 independent pane model stays in force; `MarketSource::Independent` panes are never retargeted by workspace market switching.
4. **No schema version bump:** `CURRENT_SAVED_STATE_VERSION` stays `1`; `market.redb` schema 3 / `FSCACHE1`, `gex_option_chain_v1.json` schema 1, template v1, and indicator catalog v1 are preserved.

## 10. Milestone Map

All M14 tasks are complete and approved at `a16675f`; all M14.1 visual qualification and UI/UX refinement tasks are complete and approved at `1ef9d40` (8 atomic commits `cd34cc8`..`1ef9d40` on top of M14 documentation HEAD `69c9064`); all M14.2 UI/UX polish and functional alignment tasks are complete and approved at `34edd05` (13 atomic commits `bafffdf`..`34edd05` on top of M14.1 documentation HEAD `f8783a0`; `REQUEST_CHANGES` fixed first on M14.2D-2, M14.2E-3, and M14.2H). The M14.2L–N Appearance redesign and theme system simplification tasks are complete and approved at `86f77ae` (3 atomic commits `d8fa09d`..`86f77ae` on top of M14.2 documentation HEAD `2b99716`; M14.2L had `REQUEST_CHANGES` on `clippy::clone_on_copy`, card optical density, and focus-state handling, then `APPROVED`; M14.2M and M14.2N were `APPROVED` on the first pass). The M14.3 tasks are complete and verified at `e3a5e85` (11 atomic commits `4bcfecb`..`e3a5e85` on top of M14.2L–N documentation HEAD `689c232`; local 14-command quality gate and 11-render real-GPU wgpu headless visual verification passed). The AGY independent review log is in [RELEASE_CHECKLIST.md](RELEASE_CHECKLIST.md) section 3. M14.4 workspace domain model, market switching, workspace management, and visual suite work is complete and verified at `03cbd8c` (10 commits `cef23df`..`03cbd8c`; complete 14-command local quality gate 915 default / 894 all-features, 0 failed; 6 doctests; 9/9 core + 27/27 catalog indicators; standalone cache 32/32, gex 47/47, `workspace_architecture` 3/3; 20 real-GPU wgpu headless renders in `render_m14_4_visual_snapshots` inspected by AGY; isolated release desktop capture passed; remote CI was not run for this snapshot and live interactive exchange WebSocket/REST session pending).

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
- **M14.2A `bafffdf`:** `Ladder(_)` depth routing and uninitialized consumers (`ingestion.rs`), `DynamicBucket` UTC rollover and HTTP 429/418 `Retry-After` cooldowns, and Binance spot cooldown gate.
- **M14.2B `b8064f8`:** deterministic fixtures for all eight workspace views and secondary snapshots plus opt-in `render_m14_2_visual_snapshots`.
- **M14.2C-1 `d4fe3ab`:** bundled Inter v4.1 fonts (`UI_FONT*`) and extended `UiTokens`/`text_size`/`sizing`.
- **M14.2C-2 `e357969`:** 46 outline SVG `UiIcon`s and Obsidian control primitives; global outlined `widget::pick_list`.
- **M14.2D-1 `055f6f5`:** 44px Global Header, 44px outline SVG Navigation Rail, and 30px Bottom Status Bar.
- **M14.2D-2 `605f93b`:** 32px pane headers with single-row clipped left title, right outline action controls, and 1px bottom divider.
- **M14.2E-1 `4cffa8d`:** DOM/Ladder depth bar fix and Obsidian 3-column ladder; polished Time & Sales table.
- **M14.2E-2 `f08d397`:** Footprint table default, ladder spread, single-line Comparison legend + non-overlapping current-value pills, compact Candlestick toolbar.
- **M14.2E-3 `a975882`:** News Tracker compact table and GEX Options 4-KPI histogram.
- **M14.2F `883745e`:** dedicated main-window Settings Page preserving the active workspace.
- **M14.2G `98cc651`:** integrated Appearance, Workspaces & Layouts, Market Data & Connections, and Audio into the Settings Page.
- **M14.2H `95a0ede`:** unified secondary modals, Debug Terminal, Command Palette, and Add View with Obsidian controls; removed 5 dead legacy helpers.
- **M14.2I `34edd05`:** GEX overlay VWAP pill clearance, legend chip typography/border, and Obsidian hover tooltips with zero edge clipping.
- **M14.2L (Task B) `d8fa09d`:** responsive theme palette gallery in the Settings Page Appearance category (all 24 predefined themes, 3/2/1 responsive columns, 8-swatch `UiTokens` previews, active badge, keyboard navigation; review fixes: `clippy::clone_on_copy` on `Seed`, card height `98 -> 90` / gap `12 -> 10`, `Message::Open` and `Message::ThemeSelected` focus-state hygiene).
- **M14.2M (Task C) `5a964fd`:** removed the custom theme editor (`src/modal/theme_editor.rs`, `ThemeEditor`, `Menu::ThemeEditor`, embedded Custom Palette Editor, and `Theme Editor` Command Palette command replaced by `Appearance` opening `SettingsCategory::Appearance`); legacy custom themes fall back to `FlowDepth Obsidian`; shared `src/widget/color_picker.rs` kept for chart drawing tools and comparison chart.
- **M14.2N (Task D-1) `86f77ae`:** simplified `SerTheme` to `{ name: String }`, removed unused `from_hsv_degrees`, and added 24-theme contrast and palette gallery regression tests.
- **M14.3A `4bcfecb`:** responsive pane-header controls measured from actual rendered width with all-or-nothing collapse to `...`.
- **M14.3B `027b21e`:** trigger tooltip suppression and hardened pane overflow-menu interaction (`SmartTooltip`).
- **M14.3C `c3cd3c4`:** iceberg detection moved into the Heatmap Indicator Manager (`HeatmapIndicator::IcebergDetection`).
- **M14.3D `7a72ded`:** aligned Settings action buttons and unified button-row geometry (`30px` centered buttons).
- **M14.3E `f69ebd2`:** removed runtime linked-pane switching and enforced independent pane switching.
- **M14.3F `f3e3230`:** replaced floating drawing toolbar with fixed `36px` Obsidian left drawing rail.
- **M14.3G `64f02bf`:** drawing tool categories and persistent favorite shortcuts.
- **M14.3H `664d3c2`:** GitHub release discovery, SemVer 2.0 + `develop-<7-char-sha>` comparison, and mocked-HTTP tests.
- **M14.3I `e61df2a`:** background update checks, Settings → About → Updates UI, and dismissible notification banner.
- **M14.3J-1 `3230b5f`:** M14.3 GPU visual verification suite and header/editor polish.
- **M14.3J-1 follow-up `e3a5e85`:** aligned legacy link-group config default after pane-linking removal.

- **M14.4-1 `cef23df`:** workspace market context (`WorkspaceTemplateId`, `market`, pane `MarketSource`, `drawings_by_ticker`, `migrate_legacy_workspace_market_context`).
- **M14.4-2 `abe1ccb`:** coordinated `switch_workspace_market` / `apply_workspace_market_to_pane` (GEX unsupported state, News relevance, Comparison swap, stale-fetch rejection, shared streams).
- **M14.4-3 `ad9e92d`:** `src/widget/workspace_preview.rs` native layout previews.
- **M14.4-4 `a1ecde6`:** redesigned Workspace Switcher.
- **M14.4-5 `8450245`:** global Workspace Market Switcher (`src/modal/market_switcher.rs`).
- **M14.4-6 `5d3e983`:** `WorkspacesTab::Templates` template gallery and saved/template separation.
- **M14.4-7 `cdeb28e`:** Workspace Manager (`WorkspacesTab::Saved`), drag-reorder, duplicate with market, provenance-gated Reset to template, Workspace Preferences (`auto_save_workspaces`, `restore_last_workspace`, `Ctrl+1–9`).
- **M14.4-8 `18a1cac`:** `should_paint_pane_selection_outline` frame/fullscreen fix.
- **M14.4-9 `d5fade4`:** `DrawingRailControlKind` category disclosure chevrons.
- **M14.4-10 `03cbd8c`:** `column_drag` list width with `DROPDOWN_WIDTH = 374.0` and M14.4 visual suite (`render_m14_4_visual_snapshots`, 20 snapshots).

M14 final status: **Done & Verified (automated cross-platform qualification; manual GUI smoke test pending human execution)**.
M14.1 final status: **Done & Verified (local quality gate and real GPU visual qualification complete; remote CI was not run for this snapshot)**.
M14.2 final status: **Done & Verified at `86f77ae` (3 atomic commits `d8fa09d`..`86f77ae` after M14.2 documentation HEAD `2b99716`; local 14-command quality gate and 31-render real-GPU visual verification complete; remote CI was not run for this snapshot)**.
M14.3 final status: **Done & Verified at `e3a5e85` (11 atomic commits `4bcfecb`..`e3a5e85` after M14.2L–N documentation HEAD `689c232`; local 14-command quality gate 851 default / 830 all-features, 0 failed; 6 doctests; 9/9 core + 27/27 catalog indicators; standalone cache 32/32, gex 47/47, `workspace_architecture` 3/3; 11 real-GPU wgpu headless renders in `render_m14_3_visual_snapshots`; recorded before remote CI ran; interactive manual GUI and live GitHub/exchange API runtime verification pending human execution)**.
M14.4 final status: **Done & Verified at `03cbd8c` (10 commits `cef23df`..`03cbd8c`; complete 14-command local quality gate 915 default / 894 all-features, 0 failed; 6 doctests; 9/9 core + 27/27 catalog indicators; standalone cache 32/32, gex 47/47, `workspace_architecture` 3/3; 20 real-GPU wgpu headless renders in `render_m14_4_visual_snapshots` inspected by AGY; isolated release desktop capture passed; recorded before remote CI ran; live interactive exchange WebSocket/REST session pending)**.
M15 final status: **Done & Verified at `84383de` (8 atomic commits `5df8a22`..`84383de` on top of M14.5 baseline `5fc5163`; local 14-command quality gate 981 default / 960 all-features, 0 failed; 6 doctests; 9/9 core + 27/27 catalog indicators; standalone cache 32/32, gex 47/47, `workspace_architecture` 3/3; zero dependency/lockfile drift and saved-state v1 preserved with optional `motion_preference`; 18 real-GPU wgpu headless renders in `render_m15_visual_snapshots`; live isolated Windows 11 desktop A/B/C/D verification; recorded before remote CI ran; Linux/macOS runtime, non-Windows OS reduced-motion detection, Linux package installation, live exchange session, and trademark legal search pending)**.

## 11. M15 Brand, Mascot, and Motion (`84383de`)

- **Brand registry:** `src/style/brand.rs` owns `BRAND_NAME` (`FlowDepth`), `BRAND_WORDMARK_UPPER`, `BRAND_TAGLINE` (`See beyond the surface.`), `LOGO_MIN_SIZE_PX`, and `MARK_ASPECT_RATIO`, with embedded primary/light/dark SVG marks, `app-icon.svg`/`app-icon-256.png`, and theme-aware `mark_variant_for_theme` on top of the single `UiTokens::from_theme` color source. Full strategy, asset layers, and licensing: [BRAND_IDENTITY.md](M15-BRAND.md).
- **Neri mascot:** `src/widget/mascot.rs` registers the eight canonical states (`Welcome`, `Searching`, `Connecting`, `Sleeping`, `Offline`, `Updating`, `Repairing`, `Celebrate`) from `assets/brand/neri/` with cached handles and light-surface accessory recolor only. **Non-overlay rule:** Neri never overlays active trading surfaces (Candlestick, Footprint, Heatmap, DOM/Ladder, Time & Sales, GEX data, Comparison); it appears only in onboarding, empty, connection/recovery, About, and update states.
- **Motion & Animations settings:** Settings → Appearance → Motion & Animations offers `Standard` (default), `Reduced motion`, and `Disabled` from `data/src/config/motion.rs` (`MotionPreference`), persisted as optional `motion_preference` in saved-state v1. Explicit choices override OS detection; older saved state without the field follows `os_prefers_reduced_motion()` (Windows `SPI_GETCLIENTAREAANIMATION`; non-Windows fallback `false`).
- **Zero-MSAA native motion:** `NeriWidget` renders ambient vector accents through `renderer.fill_quad` without an MSAA canvas target, with integer-snapped SVG bounds and 80 ms (12.5 FPS) ambient cadence on decorative surfaces only. Startup uses the native `app-icon.svg` reveal; no GIF decoding is used at runtime. `MotionContext`/`UiTransition` gate transitions, reveal offsets, toasts, and redraw scheduling by preference, window visibility, and surface.
