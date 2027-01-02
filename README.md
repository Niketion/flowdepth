<div align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/brand/wordmark-dark-bg.svg">
    <source media="(prefers-color-scheme: light)" srcset="docs/brand/wordmark-light-bg.svg">
    <img src="docs/brand/wordmark-light-bg.svg" alt="FlowDepth" width="440">
  </picture>

  <h3>See beyond the surface.</h3>

  <p>
    An independent, open-source desktop terminal for crypto order flow, market depth, and options analytics, written in Rust with GPU-accelerated rendering.
  </p>

  <p>
    <a href="https://github.com/Niketion/flowdepth/actions/workflows/develop-ci.yml"><img src="https://github.com/Niketion/flowdepth/actions/workflows/develop-ci.yml/badge.svg?branch=main" alt="CI status"></a>
    <a href="https://github.com/Niketion/flowdepth/releases/tag/v1.0.0-rc1"><img src="https://img.shields.io/github/v/release/Niketion/flowdepth?include_prereleases&label=release&color=51D8D2" alt="Latest release"></a>
    <a href="LICENSE"><img src="https://img.shields.io/badge/license-GPL--3.0--or--later-38C99A" alt="License: GPL-3.0-or-later"></a>
    <a href="rust-toolchain.toml"><img src="https://img.shields.io/badge/rust-1.95.0-E1BD65" alt="Rust 1.95.0"></a>
    <a href="#download"><img src="https://img.shields.io/badge/platforms-Windows%20%7C%20Linux%20%7C%20macOS-1B2935" alt="Supported platforms"></a>
  </p>

  <p>
    <a href="#download">Download</a> ·
    <a href="#capabilities">Capabilities</a> ·
    <a href="#supported-venues-and-market-data">Venues &amp; Data</a> ·
    <a href="#build-from-source">Build from Source</a> ·
    <a href="#documentation">Documentation</a>
  </p>

  <br>

  <img
    src="docs/brand/screenshots/full-workspace-obsidian.png"
    alt="FlowDepth Obsidian workspace showing Liquidity Heatmap, Candlestick, Footprint, DOM/Ladder, Time and Sales, GEX Options, Market Comparison, and News Tracker"
    width="100%"
  />
  <p><sub>FlowDepth Obsidian workspace: Liquidity Heatmap, Candlestick, Footprint, DOM/Ladder, Time &amp; Sales, GEX Options, Market Comparison, and News Tracker.</sub></p>
</div>

---

## Download

Current release candidate: **[FlowDepth 1.0.0-rc1 (`v1.0.0-rc1`)](https://github.com/Niketion/flowdepth/releases/tag/v1.0.0-rc1)** (pre-release).

| Platform | Package | Launch |
| --- | --- | --- |
| **Windows (x64)** | [flowsurface-x86_64-windows.zip](https://github.com/Niketion/flowdepth/releases/download/v1.0.0-rc1/flowsurface-x86_64-windows.zip) | Extract and run `flowsurface.exe` |
| **Linux (x64)** | [flowsurface-x86_64-linux.tar.gz](https://github.com/Niketion/flowdepth/releases/download/v1.0.0-rc1/flowsurface-x86_64-linux.tar.gz) | Extract and run `bin/flowsurface` |
| **macOS (Universal: Apple Silicon & Intel)** | [flowsurface-universal-macos.tar.gz](https://github.com/Niketion/flowdepth/releases/download/v1.0.0-rc1/flowsurface-universal-macos.tar.gz) | Extract and run `flowsurface` |
| **Checksums** | [SHA256SUMS.txt](https://github.com/Niketion/flowdepth/releases/download/v1.0.0-rc1/SHA256SUMS.txt) | Verify archive SHA-256 digests before running |

> [!NOTE]
> `v1.0.0-rc1` is a pre-release candidate published for public testing. Back up your active [data directory](docs/architecture/persistence.md) (including `saved-state.json`) before upgrading.
>
> Windows and macOS binaries are currently unsigned. On Windows, SmartScreen may require **More info > Run anyway**. On macOS, control-click the binary and choose **Open**, or allow it under **System Settings > Privacy & Security**.
>
> The application binary and Rust packages retain the `flowsurface` name for source and build compatibility.

All releases are listed on [GitHub Releases](https://github.com/Niketion/flowdepth/releases). Pre-standalone beta archives remain available in the read-only [legacy release archive](https://github.com/Niketion/flowdepth-fork-archive/releases).

## Capabilities

### Order flow and market depth

- **[Footprint charts](docs/features/order-flow.md):** time, tick, and range bases; automatic tick grouping by default with manual multiplier overrides; bid/ask volume clusters, imbalances, profiles, and summary metrics.
- **[Liquidity heatmaps](docs/features/order-flow.md):** historical L2 book evolution rendered via canvas or GPU shader, selectable liquidity palettes, trade overlays, and a bounded pause buffer with explicit gap discontinuities.
- **DOM / Ladder and Time & Sales:** live depth ladder with relative depth bars, spread readouts, and an execution tape.
- **[Adaptive volume bubbles](docs/features/adaptive-volume-bubbles.md):** time-and-price clustering of aggressive executions with Fixed, AdaptivePercentile, and Hybrid thresholds and optional post-event price response classification.
- **[Possible Binance iceberg/replenishment detection](docs/features/iceberg-detection.md):** optional heuristic indicator for Binance USDⓈ-M linear perpetuals, disabled by default and managed through the Heatmap Indicator Manager. Signals describe passive replenishment patterns in public L2 data and do not confirm exchange-native iceberg orders.

### Options analytics

- **[Deribit GEX profiles](docs/features/options-analytics.md):** structural gamma exposure for BTC, ETH, and SOL (linear USDC option chain for SOL), including Net GEX, Gamma Flip, Call/Put Walls, persistent zones, and chart GEX Exposure Heatmap overlays.
- **[Derive observed maker flow](docs/features/options-analytics.md):** settled BTC and ETH option maker trades from Derive REST JSON-RPC v3 matched strictly by exact contract key (underlying, UTC expiry day, strike, right) and displayed separately without altering Deribit structural GEX.

### Charting, indicators, and news

- **Candlesticks and Market Comparison:** candlestick panes with a fixed Obsidian drawing rail, categorized drawing tools, persistent favorites, and market-scoped drawings, alongside multi-market comparison views.
- **[Indicators](docs/features/indicators.md):** window-level Indicator Browser backed by the local `flowsurface-indicator-engine`, shipping 9 bundled core scripts (`anchored-vwap`, `bar-analysis`, `bollinger-bands`, `cumulative-volume-delta`, `moving-averages`, `open-interest`, `rsi`, `volume`, `vwap`) and 27 catalog indicators (`adx-dmi`, `atr`, `ichimoku-cloud`, `macd`, `stoch-rsi`, `supertrend`, and more).
- **[News Tracker](docs/features/news-tracker.md):** aggregates CoinDesk, Cointelegraph, and Decrypt RSS feeds (with optional CryptoPanic integration), offering asset/topic filtering, relevance scoring with explanations, and source health status.

### Workspaces, interface, and data resilience

- **Workspaces and navigation:** multi-workspace management with four starter presets (`Full Workspace`, `Scalping / Order Flow`, `Market Structure`, `Options Intelligence`), coordinated workspace market switching with per-pane independent overrides, portable layout templates, `Ctrl+K` Command Palette, and native popout windows (with [Windows redocking support](docs/user/native-popout-redocking.md)).
- **[FlowDepth Obsidian, themes, and Neri](docs/brand/README.md):** Obsidian dark default theme, 24 built-in theme presets, the Neri 8-state vector mascot, and configurable Motion & Animations (`Standard`, `Reduced motion`, `Disabled`, with OS reduced-motion support).
- **Local storage and recovery:** persistent `redb` market-data cache with worker-thread I/O, bounded WebSocket backpressure and resync, reconnect gap backfill, atomic saved-state persistence, and built-in GitHub release update checks.

<div align="center">
  <table>
    <tr>
      <td align="center" width="50%">
        <img src="docs/brand/screenshots/starter-welcome.png" alt="FlowDepth starter workspace featuring Neri and eight view launchers" width="100%">
        <br>
        <sub>Starter workspace with Neri and direct launchers for all eight view types.</sub>
      </td>
      <td align="center" width="50%">
        <img src="docs/brand/screenshots/appearance-motion.png" alt="FlowDepth Appearance settings with 24 theme palettes and Motion and Animations controls" width="100%">
        <br>
        <sub>Appearance settings: 24-theme palette gallery and Motion &amp; Animations preferences.</sub>
      </td>
    </tr>
  </table>
</div>

## Supported venues and market data

FlowDepth connects directly to public market endpoints. Current features do not require exchange trading credentials.

| Venue | Markets | Data notes |
| --- | --- | --- |
| **Binance** | Spot, Linear Perps, Inverse Perps | Live WebSocket + REST; optional historical trade backfill via public REST and `data.binance.vision`; optional USDⓈ-M replenishment detector |
| **Bybit** | Spot, Linear Perps, Inverse Perps | Live WebSocket + REST |
| **Hyperliquid** | Spot, Linear Perps | Live WebSocket + REST |
| **OKX** | Spot, Linear Perps, Inverse Perps | Live WebSocket + REST |
| **MEXC** | Spot, Linear Perps, Inverse Perps | Live WebSocket + REST; perpetuals seed from recent deals |
| **Deribit** | BTC, ETH, SOL Options | Structural GEX profiles and exposure overlays |
| **Derive** | BTC, ETH Options | Observed settled maker flow via REST JSON-RPC v3 |

Historical trades on footprint charts are configurable under **Settings > Market Data & Connections** (`Off`, `Exchange`, or `Server`). Server mode fetches Arrow IPC streams from any compatible `GET /trades.arrow` endpoint, such as [flowsurface-server](https://github.com/flowsurface-rs/server), enabling full historical backfill across all supported venues. See [Market data](docs/user/market-data.md) for schema and endpoint details.

## Build from source

Requires Git and [rustup](https://rustup.rs/). The pinned Rust toolchain (`1.95.0`, `rustfmt`, `clippy`) is selected automatically via [`rust-toolchain.toml`](rust-toolchain.toml).

| Platform | Prerequisites |
| --- | --- |
| Debian / Ubuntu | `sudo apt install build-essential pkg-config libasound2-dev` |
| Arch Linux | `sudo pacman -S base-devel alsa-lib` |
| Fedora | `sudo dnf install gcc make alsa-lib-devel` |
| macOS | Xcode Command Line Tools (`xcode-select --install`) |
| Windows | Rust MSVC toolchain and Visual Studio C++ Build Tools (with Windows SDK) |

```sh
git clone https://github.com/Niketion/flowdepth.git
cd flowdepth
cargo build --release --locked
cargo run --release --locked
```

See [Development setup](docs/development/setup.md) and [Testing](docs/development/testing.md) for full build and quality-gate commands.

## Documentation

| Category | Guides |
| --- | --- |
| **User guides** | [Getting started](docs/user/getting-started.md) · [Installation](docs/user/installation.md) · [Workspaces](docs/user/workspaces.md) · [Market data](docs/user/market-data.md) · [Settings](docs/user/settings.md) · [Native popout redocking](docs/user/native-popout-redocking.md) · [Troubleshooting](docs/user/troubleshooting.md) |
| **Features** | [Footprints & heatmaps](docs/features/order-flow.md) · [Adaptive volume bubbles](docs/features/adaptive-volume-bubbles.md) · [Binance iceberg detector](docs/features/iceberg-detection.md) · [Options analytics](docs/features/options-analytics.md) · [Indicators](docs/features/indicators.md) · [News Tracker](docs/features/news-tracker.md) |
| **Architecture & dev** | [Documentation index](docs/README.md) · [Architecture](docs/architecture/README.md) · [Codebase map](docs/development/codebase-map.md) · [Setup](docs/development/setup.md) · [Testing](docs/development/testing.md) · [Benchmarking](docs/development/benchmarking.md) · [Release process](docs/development/release-process.md) · [Upstream integration](docs/development/upstream-integration.md) · [Brand guide](docs/brand/README.md) |
| **Governance** | [Contributing](CONTRIBUTING.md) · [Code of Conduct](CODE_OF_CONDUCT.md) · [Security policy](SECURITY.md) · [Engineering contract](AGENTS.md) |

## Project lineage and credits

<div align="center">
  <img src="docs/brand/social-banner.png" alt="FlowDepth banner with FlowDepth Obsidian branding and Neri mascot" width="640">
</div>

<br>

FlowDepth is an independent project originally derived from [Flowsurface](https://github.com/flowsurface-rs/flowsurface). It preserves the complete shared Git history, license, and contributor attribution while maintaining its own architecture, roadmap, branding (FlowDepth Obsidian and Neri), and release lifecycle. FlowDepth is not part of the Flowsurface GitHub fork network and is not an official Flowsurface release.

- **[Flowsurface](https://github.com/flowsurface-rs/flowsurface)** and its contributors, whose work forms the historical foundation of this codebase.
- **[Kraken Desktop](https://www.kraken.com/desktop)** (formerly Cryptowatch), which inspired the original terminal design.
- **[Halloy](https://github.com/squidowl/halloy)**, an open-source architectural and theming reference.
- **[iced](https://github.com/iced-rs/iced)**, the Rust GUI library powering the interface.

The [Flowsurface Discord](https://discord.gg/RN2XAF7ZuR) is operated by the upstream community and is not an official FlowDepth support channel. Please use GitHub Issues in this repository for FlowDepth bug reports and feature requests.

## License

FlowDepth is distributed under the [GNU General Public License v3.0 or later](LICENSE).

Additional component and asset notices apply:

- [`exchange/LICENSE`](exchange/LICENSE) (MIT)
- [`indicator-engine/LICENSE`](indicator-engine/LICENSE) (Apache-2.0) and [`indicator-engine/tests/fixtures/LICENSE`](indicator-engine/tests/fixtures/LICENSE)
- [`data/indicators/LICENSE`](data/indicators/LICENSE) and [`indicators/LICENSE`](indicators/LICENSE)
- [`assets/fonts/LICENSE.txt`](assets/fonts/LICENSE.txt) (Inter, Azeret Mono, and icon font notices)
- [Brand usage and notices](docs/brand/README.md#usage-and-notices) (FlowDepth name, wordmark, Obsidian identity, and Neri assets)
