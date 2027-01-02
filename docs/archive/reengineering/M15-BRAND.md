# FlowDepth Brand Identity, Neri Mascot, and Motion Design

> Historical record. Results refer to the revisions named below. Use the [current documentation](../../README.md) for active architecture and procedures.

Status: implementation-synchronized guide for the public FlowDepth identity,
Neri mascot system, and motion design system. It reflects the verified M15 code
commit `84383de` (8 atomic commits on top of M14.5 baseline `5fc5163`),
including the M15.5 public branding and distribution changes and the M15.6
motion performance and redraw fixes. FlowDepth remains experimental beta
software; this document does not announce a stable release.

## 1. Brand strategy

- **Name:** `FlowDepth` in user-facing text, documentation, and public assets.
- **Tagline:** `See beyond the surface.`
- **Rust package and executable:** `flowsurface`, retained for compatibility
  with the original Flowsurface codebase and the saved-state format.
- **Product scope:** an independent open-source native desktop terminal for
  crypto order flow and options analytics, built with Rust, Iced, and wgpu.
- **Palette foundation:** `FlowDepth Obsidian` is the default dark theme. Its
  tokens in [`data/src/config/theme.rs`](../../../data/src/config/theme.rs) are the
  single color source of truth:

  | Token | Hex | Role |
  | --- | --- | --- |
  | `OBSIDIAN_APP_BG` | `#0B1118` | Application background |
  | `OBSIDIAN_PANEL_SURFACE` | `#111922` | Panel surfaces |
  | `OBSIDIAN_ELEVATED_SURFACE` | `#1B2935` | Elevated surfaces and borders |
  | `OBSIDIAN_TEXT_PRIMARY` | `#E4EDF5` | Primary text |
  | `OBSIDIAN_ACCENT` | `#51D8D2` | Interactive accent |
  | `OBSIDIAN_POSITIVE` | `#38C99A` | Positive / bid / buy |
  | `OBSIDIAN_NEGATIVE` | `#E16B79` | Negative / ask / sell |
  | `OBSIDIAN_HIGHLIGHT` | `#E1BD65` | Analytical highlight |

- **Typography:** `Inter` for interface text (`UI_FONT`, `UI_FONT_MEDIUM`,
  `UI_FONT_SEMIBOLD`) and `Azeret Mono` for financial figures
  (`AZERET_MONO`). Both fonts are bundled in [`assets/fonts/`](../../../assets/fonts)
  with their license text in [`assets/fonts/LICENSE.txt`](../../../assets/fonts/LICENSE.txt).
  Icon glyphs use the bundled icon font.
- **Zero parallel token system:** runtime brand and UI colors derive from
  `UiTokens::from_theme` in [`src/style/tokens.rs`](../../../src/style/tokens.rs),
  re-exported by [`src/style.rs`](../../../src/style.rs). The concept kit's
  `brand-tokens.reference.json` is a design reference only and is not a second
  runtime token source. Brand constants live in
  [`src/style/brand.rs`](../../../src/style/brand.rs): `BRAND_NAME`,
  `BRAND_WORDMARK_UPPER`, `BRAND_TAGLINE`, `LOGO_MIN_SIZE_PX`, and
  `MARK_ASPECT_RATIO`.
- **Theme-aware brand mark:** `mark_variant_for_theme` selects the primary
  symbol for `FlowDepth Obsidian`, the monochrome light symbol on other dark
  themes, and the monochrome dark symbol on light themes.

## 2. Asset architecture

The repository separates three asset layers.

### Design references (local only, not committed)

`docs/design/` holds local design material such as
`docs/design/branding/FlowDepth_Brand_Concept_Kit_v0.2.zip` and other review
references. This directory stays untracked. Do not commit `docs/design/`, the
ZIP archive, concept GIF prototypes, the brand book PDF, or redundant preview
PNGs. `.gitignore` also ignores `*.zip`.

### Runtime production assets (bundled with the application)

These files are compiled or packaged with the application and live under
`assets/`:

- [`assets/brand/mark-primary.svg`](../../../assets/brand/mark-primary.svg),
  [`mark-light.svg`](../../../assets/brand/mark-light.svg), and
  [`mark-dark.svg`](../../../assets/brand/mark-dark.svg): canonical brand symbols,
  loaded with `include_bytes!` in `src/style/brand.rs`.
- [`assets/brand/app-icon.svg`](../../../assets/brand/app-icon.svg) and
  [`assets/brand/app-icon-256.png`](../../../assets/brand/app-icon-256.png): square
  application icon in vector and 256×256 raster forms. The SVG is embedded for
  the in-app application icon; both files feed desktop packaging. The startup
  splash uses the standalone transparent brand symbol (`mark-primary.svg` /
  `mark_variant_for_theme`) rather than the square OS icon.
- [`assets/brand/neri/`](../../../assets/brand/neri): eight canonical Neri SVG
  states, embedded by `src/widget/mascot.rs`.
- [`assets/icon.ico`](../../../assets/icon.ico): Windows executable icon embedded by
  `build.rs`.
- [`assets/fonts/`](../../../assets/fonts): bundled Inter and Azeret Mono fonts,
  the icon font, and `LICENSE.txt`.
- `assets/ui/`, `assets/gex/`, and `assets/sounds/`: interface icons, GEX
  assets, and notification sounds.

Do not add marketing banners, social previews, or documentation screenshots to
`assets/`. They stay in `docs/brand/` and are not bundled in the runtime
binary.

### Public and marketing assets (`docs/brand/`)

- [`docs/brand/social-banner.svg`](../../brand/social-banner.svg): editable
  1200×630 social banner composition.
- [`docs/brand/social-banner.png`](../../brand/social-banner.png): 1200×630 raster
  export for the GitHub social preview.
- [`docs/brand/wordmark-dark-bg.svg`](../../brand/wordmark-dark-bg.svg): horizontal
  wordmark for dark backgrounds (used by the README in dark mode).
- [`docs/brand/wordmark-light-bg.svg`](../../brand/wordmark-light-bg.svg):
  horizontal wordmark for light backgrounds (used by the README in light mode).
- [`docs/brand/screenshots/full-workspace-obsidian.png`](../../brand/screenshots/full-workspace-obsidian.png):
  FlowDepth Obsidian full workspace at 1920×1080.
- [`docs/brand/screenshots/appearance-motion.png`](../../brand/screenshots/appearance-motion.png):
  Settings → Appearance with the Motion & Animations section at 1920×1080.
- [`docs/brand/screenshots/starter-welcome.png`](../../brand/screenshots/starter-welcome.png):
  starter workspace with Neri Welcome at 1920×1080.

The three screenshots are real M15 GPU verification snapshots produced by the
opt-in `render_m15_visual_snapshots` test in `src/ui_verification.rs` from
`target/m15_visual_snapshots/`. They are copied here under descriptive names
and are not committed from `target/`.

## 3. Neri mascot system

Neri is the FlowDepth mascot. The implementation is in
[`src/widget/mascot.rs`](../../../src/widget/mascot.rs), and the eight canonical SVG
variants are in [`assets/brand/neri/`](../../../assets/brand/neri).

| State | Asset | Role and typical surface |
| --- | --- | --- |
| `Welcome` | `welcome.svg` | Starter workspace and first-run onboarding |
| `Searching` | `search.svg` | Empty command palette, layout search, market search, and news empty states |
| `Connecting` | `connect.svg` | Waiting for metadata, view initialization, market loading, and reconnecting overlays |
| `Sleeping` | `sleep.svg` | Quiet or idle empty news/information states |
| `Offline` | `offline.svg` | Connection lost with zero connected streams |
| `Updating` | `update.svg` | Settings → About update check and update surfaces |
| `Repairing` | `repair.svg` | Blocked or unresolved stream/recovery states |
| `Celebrate` | `celebrate.svg` | Workspace save confirmation and completion feedback |

Key implementation rules:

- `NeriState::ALL` defines the canonical order of all eight states, matching
  `NERI_SVGS` and `LIGHT_ACCESSORY_RECOLOR`. The canonical master aspect ratio
  is `420:265`.
- **Theme-safe light/dark accessory adaptation:** `tone_for_theme` uses
  `UiTokens::from_theme(theme).is_dark` to pick `MascotTone::DarkSurface` or
  `MascotTone::LightSurface`. Dark surfaces use the canonical SVGs directly.
  Light surfaces use `light_surface_svg`, which recolors only the outer
  floating accessory group (the last `<g>` group in each SVG); Neri's body,
  silhouette, proportions, eyes, and character palette never change. This
  applies to all 24 predefined themes (`FlowDepth Obsidian`,
  `Flowsurface Classic`, and the 22 built-in Iced themes), covered by the
  `tone_for_theme_matches_tokens_for_all_predefined_themes` test.
- **Cached handles:** SVG handles are built once per tone in `OnceLock`
  storage (`DARK_HANDLES`, `LIGHT_HANDLES`), so rendering does not re-parse
  assets.
- **Strict non-overlay rule on active trading surfaces:** Neri must never
  overlay Candlestick, Footprint, Heatmap, DOM/Ladder, Time & Sales, GEX data,
  or Comparison views. Neri appears only in onboarding, empty states, true
  connection/recovery states, About, and update surfaces. In
  `src/screen/dashboard/pane.rs`, `has_decorative_mascot_surface` returns
  `false` for every initialized data pane, and the decorative motion clock in
  `src/app/tick.rs` runs only when such a surface is active.
- **Static and animated rendering:** `neri(state, width)` draws the cached SVG
  widget at a fixed `420:265` size. `neri_animated(state, width, phase)` adds
  lightweight vector canvas accents on a transparent surface without changing
  layout; a `None` phase delegates directly to the static widget.

## 4. Motion design system

### Preference model

[`data/src/config/motion.rs`](../../../data/src/config/motion.rs) defines
`MotionPreference` with three values, serialized in `snake_case`:

| Option | Behavior |
| --- | --- |
| `Standard` (default) | Essential and decorative interface microtransitions plus mascot motion |
| `Reduced motion` | Essential interface feedback only, capped to a short duration; decorative transitions and mascot motion are off |
| `Disabled` | No decorative animation or microtransitions; live market data updates stay unaffected |

`MotionPreference` exposes `label()`, `description()`,
`allows_microtransitions()`, `allows_mascot_motion()`, and `is_disabled()`.
The preference is saved as an optional `motion_preference` field in saved
state. Older saved state without the field loads as `None` and follows the
operating system reduced-motion setting.

Settings → Appearance → Motion & Animations in
[`src/screen/settings_page/appearance.rs`](../../../src/screen/settings_page/appearance.rs)
presents the three options as cards with a note that explains the current
operating-system detection state.

### Context, transitions, and lifecycle

[`src/style/motion.rs`](../../../src/style/motion.rs) implements:

- `os_prefers_reduced_motion()`: on Windows, reads
  `SPI_GETCLIENTAREAANIMATION` through `SystemParametersInfoW` from the
  already-linked Windows API and reports reduced motion when animations are
  disabled. On non-Windows platforms it currently returns `false` because this
  build does not query their motion accessibility APIs yet; non-Windows users
  can select `Reduced motion` or `Disabled` manually.
- `effective_preference(saved, os_reduced_motion)`: an explicit saved choice
  always wins; otherwise OS reduced motion selects `Reduced`, and the default
  is `Standard`.
- `MotionContext`: carries the effective preference, `window_visible`, and the
  current motion clock time. `should_animate_mascot` requires `Standard`
  preference, a visible window, a visible surface, an active state, and one of
  the animatable states (`Welcome`, `Connecting`, `Updating`, `Celebrate`).
  `should_animate_ui` also requires a visible window and surface.
- `mascot_phase`: looping states (`Welcome`, `Connecting`) wrap over
  `NERI_CYCLE_SECS` (2.5 s); one-shot states (`Updating`, `Celebrate`) run for
  `NERI_ONE_SHOT_SECS` (0.9 s) and then return `None` so animation work stops.
  `Searching`, `Sleeping`, `Offline`, and `Repairing` are static.
- `UiTransition`: wraps `iced_core::Animation` with accessibility gating and an
  immediate-snap path. Durations are `DURATION_TOGGLE_MS` (140 ms),
  `DURATION_DROPDOWN_MS` (150 ms), `DURATION_CATEGORY_MS` (100 ms),
  `DURATION_MODAL_TOAST_MS` (190 ms), and `DURATION_STARTUP_MS` (750 ms).
  Essential transitions under reduced motion are capped to 80 ms
  (`REDUCED_ESSENTIAL_MAX_MS`); decorative motion snaps immediately in reduced
  or disabled modes, and hidden windows always snap.

Lifecycle handling is explicit:

- A minimized or hidden main window is tracked from zero-size resize events
  and focus events in `src/app/layout_window.rs` (`main_window_minimized`).
  `window_visible` is false while the main window is minimized, which snaps
  transitions and stops mascot phases.
- `update_motion_clock` in `src/app/tick.rs` advances the motion clock only
  when motion is not disabled, the main window is visible, and a decorative
  surface is active (startup, settings, command palette, market switcher,
  sidebar menu, toasts, reconnecting overlay, or a starter/uninitialized mascot
  pane). Live trading panes do not advance decorative motion.
- [`src/widget/motion_reveal.rs`](../../../src/widget/motion_reveal.rs) provides
  `reveal(content, key, duration, essential, ctx)`, a 6 px entry translation
  wrapper that keeps layout and hitboxes unchanged, requests redraws only while
  a transition is animating, and snaps when motion is reduced, disabled, or
  hidden.
- `src/widget/toast.rs` uses the same gated `UiTransition`; the pane loading
  spinner in `src/widget.rs` accepts `animated: bool` and draws frame 0 without
  reading the clock when motion is disabled.

### Native startup and mascot motion

The legacy 512×512 `startup-loading.gif` was removed in commit `897b1e7`.
The redesigned startup splash (`src/widget/startup_splash.rs` and
`style::brand::startup_brand_mark`) renders a single continuous `640×400`
opaque `tokens.app_bg` surface (FlowDepth Obsidian `#0B1118` by default, with
zero inner cards, panels, or icon tile borders):

- **`Standard` motion (visible window):** draws the standalone transparent
  `104:84` FlowDepth dual-wave brand symbol with a left-to-right reveal over
  `DURATION_STARTUP_MS` (750 ms) followed by a subtle breathing shimmer, framed
  by whisper-subtle expanding underwater sonar rings, three layered horizontal
  liquidity wave ribbons with radial central mark clearance and smooth edge
  fade, restrained drifting motes, a non-blocking `FLOWDEPTH` wordmark and
  `"See beyond the surface."` tagline fade-in, and a refined `4.5 px` pill
  progress bar paired with truthful five-stage status text and an `N / 5`
  `AZERET_MONO` counter.
- **`Reduced` motion:** renders the static standalone transparent brand mark
  with calm static sonar rings and wave framing, immediate typography, snapped
  progress, and no continuous motion clock ticking.
- **`Disabled` motion (or hidden window):** renders the static standalone
  transparent brand mark on plain `tokens.app_bg` with immediate typography,
  snapped progress, and zero animation layers or clock updates.
- **Immediate transition and resource release:** artificial startup holds
  (`STARTUP_MIN_VISIBLE` and `STARTUP_READY_SETTLE`) have been removed so the
  workspace opens immediately once truthful startup dependencies are ready.
  Upon completion, startup visual progress state is reset, the splash window is
  closed, `closing_startup_window` is cleared on `window::Event::Closed`, and
  startup contributes zero post-launch ticks or GPU surfaces.

Neri ambient motion is drawn by `NeriWidget` in `src/widget/mascot.rs` with
vector accents through `renderer.fill_quad` and no MSAA canvas target
(`dfe128a`), avoiding the `+32.07 MiB` GPU VRAM cost of the earlier animated
canvas. Ambient Neri cadence is throttled to 80 ms (12.5 FPS) on decorative
surfaces (`dfe128a`), and mascot SVG drawing bounds are integer-snapped to
prevent `vector::Cache` thrashing (`84383de`). `RedrawRequested(now)` checks
in `src/widget/toast.rs` and `src/widget/motion_reveal.rs` use the frame
timestamp to prevent intermittent CPU spins (`84383de`). No GIF frames are
decoded at runtime for startup or mascot motion.

## 5. Documented design deviations from concept v0.2

The implementation intentionally deviates from the concept kit in three
places:

1. **Native vector/Canvas motion instead of opaque `#111821` GIF buffers.**
   The concept kit supplied two 336×212, 30-frame, 2.5 s GIF prototypes with a
   fixed opaque dark background. The implementation uses native Iced vector
   and canvas motion instead. This saves ~28 MiB compared with the old startup
   GIF and ~16.3 MiB compared with the decoded concept GIFs, provides true
   transparency across all 24 themes, and keeps 4K and HiDPI rendering crisp.
2. **Light-surface accessory contrast adaptation.** The canonical dark-surface
   accessory colors are not readable enough on light themes, so
   `light_surface_svg` recolor only the outer accessory group for light
   surfaces: `#51D8D2` → `#147C83`, `#E4EDF5` → `#1B3B48`, `#A6B6C5` →
   `#3B5566`, and amber `#E1BD65` → `#946D14`. The concept proposal `#9E7316`
   measures 4.27:1 on `#FFFFFF` (`Theme::Light` panel background), below the
   4.5:1 readability floor; `#946D14` measures 4.71:1 on `#FFFFFF`.
3. **Native bundled Inter text paired with the canonical vector symbol
   in-app instead of SVG `<text>` wordmarks.** The `wordmark-*.svg` files in
   `docs/brand/` are public lockups for the README and marketing use. Inside
   the application, `brand_lockup` pairs `brand_mark` with native text drawn
   in the bundled Inter font, so the lockup does not depend on SVG font
   fallback and stays consistent with UI typography and theme tokens.

## 6. Brand asset usage and licensing

- **Software code:** FlowDepth source code is licensed under
  `GPL-3.0-or-later`; see [`LICENSE`](../../../LICENSE). Flowsurface lineage,
  history, and contributor attribution are preserved.
- **Fonts:** Inter and Azeret Mono are licensed under the SIL Open Font
  License 1.1. Their notices, together with the icon font notices, are kept in
  [`assets/fonts/LICENSE.txt`](../../../assets/fonts/LICENSE.txt).
- **Brand and mascot assets:** the FlowDepth name, logo, wordmark, application
  icon, social banner, Neri mascot, and documentation screenshots are separate
  project identity assets. They are not automatically covered by the source
  code license as trademarks. Forks and redistributions that use them should
  not imply official FlowDepth endorsement and should make modifications
  clear.
- **Trademark status:** no formal trademark clearance, registration, or
  legal review has been completed for the FlowDepth name or Neri mascot. Treat
  these assets as project identity assets, not registered marks.
- **Compatibility names:** internal Rust package names, the `flowsurface`
  executable, `FLOWSURFACE_DATA_PATH`, and other historical identifiers remain
  unchanged.

## 7. Maintenance guidelines

- **Keep asset layers separate:** runtime assets belong in `assets/brand/` or
  the existing `assets/` subdirectories; public and marketing assets belong in
  `docs/brand/`; concept references stay in the untracked `docs/design/`
  directory. Never bundle marketing screenshots or banners in the runtime
  binary.
- **Synchronize brand changes:** update the runtime SVG masters, the public
  wordmarks and banner, and the README header together. Export raster previews
  from the canonical SVG, keep `docs/brand/social-banner.png` at 1200×630, and
  keep the theme-aware README `<picture>` sources paired with
  `wordmark-dark-bg.svg` (dark mode) and `wordmark-light-bg.svg` (light mode).
- **Check contrast and all themes:** verify symbol legibility on all 24
  predefined themes, keep light-surface accessory colors at or above 4.5:1 on
  `#FFFFFF`, and run the brand, mascot, and motion unit tests.
- **Keep Neri registries aligned:** if a state asset changes, update
  `NERI_SVGS`, `NeriState::ALL`, and `LIGHT_ACCESSORY_RECOLOR` together. The
  outer accessory group must remain the last `<g>` group so light-surface
  recoloring stays scoped to accessories.
- **Respect the mascot rule:** never draw Neri over active trading surfaces.
  Keep `has_decorative_mascot_surface` conservative when adding new pane
  content.
- **Gate all animation:** route new transitions through `MotionContext` or
  `UiTransition`, honor `Reduced motion` and `Disabled`, stop work when the
  window is minimized or hidden, never animate live market values, and avoid
  timer or redraw work when a transition has finished.
- **Refresh public screenshots:** rerun the opt-in
  `render_m15_visual_snapshots` GPU test in `src/ui_verification.rs` (output
  defaults to `target/m15_visual_snapshots`, override with
  `FLOWSURFACE_M15_VISUAL_OUT`) and copy only the curated screenshots into
  `docs/brand/screenshots/`.
- **Linux desktop metadata:** `scripts/package-linux.sh` installs
  `share/icons/hicolor/256x256/apps/flowdepth.png`,
  `share/icons/hicolor/scalable/apps/flowdepth.svg`, and
  `share/applications/flowdepth.desktop` alongside the existing
  `bin/flowsurface` and `flowsurface-<arch>-linux.tar.gz` archive layout. Keep
  the archive name, binary path, and copied `assets/` layout compatible.

## 8. Cross-platform verification status

- **Verified (Windows x64, `84383de`, `rustc 1.95.0`, `RUSTFLAGS="-D warnings"`, `--locked`):**
  the complete 14-command local quality gate passed (981 default / 960
  all-features tests, 0 failed; 6 doctests; 9/9 core + 27/27 catalog
  indicators; standalone `flowsurface-cache` 32/32, `flowsurface-gex` 47/47,
  `workspace_architecture` 3/3) with zero dependency or lockfile drift vs
  `5fc5163`. The opt-in `render_m15_visual_snapshots` suite ran 18 real-GPU wgpu
  headless renders across `1280×720`, `1920×1080`, `2560×1440`, and
  `3840×2160`; 100%/125%/150% DPI; Obsidian, Classic, Light, and TokyoNight;
  Settings Appearance wide/narrow/light, About+Updates, Starter
  Obsidian/Light, Empty Search Palette + Market Picker, GEX Unavailable +
  Reconnecting modal, and Startup Brand Reveal. Live isolated Windows 11
  desktop before/after captures (`5fc5163` vs `84383de`) verified A/B/C/D
  performance: Standard Active Working Set `186.61 MiB` (`-96.32 MiB` /
  `-34.0%` vs pre-M15), Private `240.03 MiB` (`-30.50 MiB`), Dedicated GPU
  `85.77 MiB` (`0.00 MiB` overhead), Startup ready `8,332 ms`, Active CPU
  `234.4 ms` (4.7% while animating Neri at 12.5 FPS), Minimized CPU `125.0 ms`
  (2.5%); Disabled Active CPU `171.9 ms` (3.4%). Brand, Neri, motion
  preference, transition gating, and predefined-theme tests run in the
  workspace suite. On Windows, reduced-motion detection uses
  `SPI_GETCLIENTAREAANIMATION`; the non-Windows fallback returns `false`.
- **Not yet verified:** remote cross-platform `Refactor CI` (branch remains
  measured before branch publication); Linux and macOS runtime motion and mascot rendering;
  non-Windows OS reduced-motion API detection; an installed Linux desktop
  package using the new icons and `flowdepth.desktop` entry (packaging changes
  are checked for shell syntax only); and a live interactive exchange
  WebSocket/REST session. No trademark legal search has been completed for the
  FlowDepth name or Neri mascot. Do not claim cross-platform GUI,
  package-install, or live exchange verification beyond the checks actually
  run.
