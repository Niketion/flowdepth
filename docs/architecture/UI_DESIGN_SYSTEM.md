# Flowdepth UI Design System — M14 Specification

Status: M14A baseline specification (completed and approved; AGY review) for the Flowdepth Professional UI/UX Redesign.
Branch: `refactor/enterprise-reengineering` at `c7fa474` (latest verified code commit `6ca3a05`).
Scope: M14A is documentation-only. M14B–M14J implement this specification.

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

Implementation files (M14B): `data/src/config/theme.rs`, `src/style/tokens.rs`, `src/style.rs`.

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

- **Global Header (compact):** Flowdepth brand, workspace selector, linked market/exchange display, Command Palette entry (`Ctrl+K`), and a health pill derived from real feed/cache state.
- **Icon Navigation Rail:** narrow icon-only navigation for primary views, workspaces, and tools. Selected and focused states use accent plus shape/border cues; every icon has a tooltip and keyboard access.
- **Pane Grid and native windows:** `pane_grid` area with split, drag, focus, and maximize behavior; native popout windows and redocking remain supported. Pane headers are compact and responsive: secondary controls collapse first, while market, timeframe, source, and health indicators stay visible.
- **Data-Health Status Bar:** compact, non-intrusive bottom bar. It shows only real runtime metrics such as connection state, reconnect/backfill status, cache worker state, dropped/resync counters, last update time, and GEX freshness/watermark state. It must show zero fabricated latency or throughput; unmeasured values are omitted or shown as `—`.

## 6. Editable Workspace Presets

Four built-in workspaces are editable copies. Applying a preset creates or edits a user workspace; it never overwrites an existing user layout.

| Preset | Composition |
| --- | --- |
| Scalping / Order Flow | Candlestick Chart, Footprint Chart, DOM/Ladder, Time & Sales on the linked market |
| Market Structure | Candlestick Chart, Liquidity Heatmap, Comparison Chart, News Tracker |
| Options Intelligence | GEX Options Chart, Candlestick Chart with the GEX Exposure Heatmap overlay, Comparison Chart, News Tracker |
| Full Workspace | All eight addable views: Candlestick Chart, Footprint Chart, Liquidity Heatmap, DOM/Ladder, Time & Sales, GEX Options Chart, Comparison Chart, News Tracker |

Preset persistence uses backward-compatible layout/template defaults. Missing preset fields load defaults; saved-state v1 and template v1 remain valid. User layouts are never overwritten by a preset update.

## 7. Priority Feature — GEX Exposure Heatmap Overlay (Candlestick Chart)

### 7.1 Modes

| Mode | Behavior |
| --- | --- |
| `Classic` | Existing GEX overlay levels, zones, projection, and proxy visuals, unchanged. This is the default. |
| `Zones` | Strike-weighted GEX zone view with tokenized styling. |
| `ExposureHeatmap` | Historical exposure bands aligned to strikes and time, rendered with strike-interval vertical height. |

Legacy configurations without a mode field deserialize to `Classic`, and existing GEX persistence (`gex_option_chain_v1.json` schema 1) is unchanged.

### 7.2 Palettes

| Palette | Encoding |
| --- | --- |
| `Signed` | Diverging exposure: negative uses `negative`, positive uses `positive`, zero is neutral. Sign is repeated in the legend, tooltip, and labels. |
| `ThermalIntensity` | Monotonic intensity ramp for absolute exposure magnitude, with opacity/luminance encoding magnitude. Sign is never communicated by color alone. |

### 7.3 Geometry, Time, and Data Semantics

- **Strike-interval vertical height:** each strike band spans exactly one strike interval on the price axis. Adjacent strike bands tile without overlap and clip to the visible price range.
- **Exact temporal validity:** a cell exists only where a real observation covers both that strike and that time. No cell is drawn outside an observation's valid window.
- **Deribit bucket vs QuantWheel exact-time watermark semantics:** Deribit history is bucketed and valid only inside its persisted bucket interval; it must not extend past the bucket boundary. QuantWheel history points are valid at their exact provider timestamp watermark and must not be stretched into Deribit buckets. Values from the two providers are never blended into one observed cell, and provenance is shown in tooltips.
- **Zero future leakage:** never render an observation before its effective timestamp. Earlier candles and columns are never backfilled with later snapshots; at any time `t`, only observations with effective timestamp `<= t` are visible, including hover and tooltip values.
- **Zero gap interpolation:** missing observations stay as gaps. Do not interpolate, carry forward, carry backward, or bridge across gaps; runs end at the last real observation and resume at the next real observation.
- **Viewport-invariant normalization:** normalization (for example, a full-run or fixed reference maximum) is independent of the visible viewport. Panning, zooming, resizing, or adding panes must not change the color of the same cell.
- **Distinct active projection and synthetic proxy visuals:** the active GEX projection and synthetic proxy zones (GEX Monitor synthetic zones) are visually distinct from observed historical exposure and from each other. Use distinct strokes, fills, opacity, and explicit labels such as `Projection` or `Synthetic proxy`; never present them as observed history.
- **Cached merged runs:** merge contiguous observed exposure runs and cache them together with rendered run geometry. Cache keys include the relevant history revision, interval, asset, expiry/scope, and overlay mode. Invalidate the cache when inputs change. Caching must preserve temporal validity and gap semantics.

### 7.4 Renderer, Tooltips, Editor, and Tests

- **Layered renderer:** draw order is (1) exposure/zone background fills, (2) GEX levels and zones, (3) active projection and synthetic proxy styling, (4) candles and existing chart content, (5) crosshair, selection, and tooltips. All layers use the existing chart mapping and clipping; layer 1 consumes cached merged runs.
- **Tooltips:** show strike, price band, effective time/watermark, provider provenance (Deribit bucket or QuantWheel exact time), exposure value and sign, normalized intensity, and mode/palette. Never show future or interpolated values; label synthetic and projection data explicitly.
- **Settings editor:** expose mode (`Classic` / `Zones` / `ExposureHeatmap`), palette (`Signed` / `ThermalIntensity`), and display controls alongside existing GEX settings. Legacy settings load as `Classic`.
- **Tests:** cover legacy `Classic` defaults, strike-interval band geometry, Deribit bucket and QuantWheel exact-time watermark validity, zero future leakage, zero gap interpolation, viewport-invariant normalization across pan and zoom, distinct projection/proxy labels, merged-run cache reuse and invalidation, tooltip/settings serialization, and existing GEX overlay regressions.

## 8. Preserved Architectural and Format Invariants

| Invariant | Requirement |
| --- | --- |
| Stack | Rust + Iced + wgpu; no new UI framework or renderer |
| Workspace boundaries | Six workspace crates enforced by `tests/workspace_architecture.rs`; `flowsurface-cache` and `flowsurface-gex` keep no direct GUI/rendering dependencies and do not depend on `flowsurface` |
| Dependencies | Zero new external dependencies; `Cargo.lock` and `indicator-engine/` unchanged |
| Persistence | Saved-state v1; `market.redb` schema 3 / `FSCACHE1`; `gex_option_chain_v1.json` schema 1; template v1; indicator catalog v1 |
| Compatibility | Built-in and custom Iced themes remain supported; legacy saved layouts, legacy `HeatmapChart` panes, and `Classic` GEX defaults load and work |

## 9. Milestone Map

M14A: baseline discovery, M13F reconciliation, and this specification. M14B: design system and tokens. M14C: application shell and workspace presets. M14D: pane framework, linking, and Command Palette. M14E: core chart redesign. M14F: GEX Exposure Heatmap overlay. M14G: market panels. M14H: analytics and info panels. M14I: integration, cross-resolution headless verification, legacy compatibility, and humanization. M14J: benchmarks, 11-command quality gate, cross-platform `Refactor CI`, and documentation sync.
