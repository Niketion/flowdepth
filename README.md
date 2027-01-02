<div align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/brand/wordmark-dark-bg.svg">
    <source media="(prefers-color-scheme: light)" srcset="docs/brand/wordmark-light-bg.svg">
    <img src="docs/brand/wordmark-light-bg.svg" alt="FlowDepth" width="420">
  </picture>
  <h1>See beyond the surface.</h1>
  <p>An open-source desktop terminal for crypto order flow and options analytics.</p>
</div>

[![CI](https://github.com/Niketion/flowdepth/actions/workflows/develop-ci.yml/badge.svg?branch=main)](https://github.com/Niketion/flowdepth/actions/workflows/develop-ci.yml)
[![Releases](https://img.shields.io/github/v/release/Niketion/flowdepth?include_prereleases)](https://github.com/Niketion/flowdepth/releases)
[![License](https://img.shields.io/badge/license-GPL--3.0--or--later-blue)](LICENSE)

![FlowDepth Obsidian workspace with order-flow charts, a market drawer, and options analytics](docs/brand/screenshots/full-workspace-obsidian.png)

## Download and start

1. Open [GitHub Releases](https://github.com/Niketion/flowdepth/releases) and choose an available package for Windows x64, Linux x64, or universal macOS.
2. Extract the archive and run `flowsurface.exe` on Windows or `flowsurface` on Linux and macOS.
3. Choose a market and open a footprint or heatmap pane. See [getting started](docs/user/getting-started.md) and [installation](docs/user/installation.md) for platform and workspace details.

`1.0.0-rc1` is the next planned release. GitHub marks release candidates as prereleases. Older automated builds are listed in Releases or the [legacy archive](https://github.com/Niketion/flowdepth-fork-archive/releases).

## Capabilities

- [Footprints and heatmaps](docs/features/order-flow.md) show executions by price and the evolution of displayed book liquidity. Workspaces can combine these views with DOM, Time & Sales, and comparison charts.
- [Adaptive volume bubbles](docs/features/adaptive-volume-bubbles.md) group aggressive executions. The optional [Binance replenishment detector](docs/features/iceberg-detection.md) flags possible passive absorption.
- [Options analytics](docs/features/options-analytics.md) combine Deribit GEX profiles with separately identified Derive observed maker flow.
- [Indicators](docs/features/indicators.md) include order-flow overlays and locally evaluated scripts. [News Tracker](docs/features/news-tracker.md) connects headlines to recent market response.
- Saved workspaces, local market-data caching and configurable historical backfill support multi-pane sessions and reconnect recovery.

Public market feeds come from Binance, Bybit, Hyperliquid, OKX and MEXC. Deribit and Derive supply options-specific data. Coverage varies by venue, market and instrument. See [live data and history](docs/user/market-data.md).

## Documentation and development

Start with the [documentation index](docs/README.md), [architecture](docs/architecture/README.md), or [codebase map](docs/development/codebase-map.md). The [brand guide](docs/brand/README.md) covers FlowDepth Obsidian, Neri and motion.

Use the [development setup](docs/development/setup.md) to build the pinned Rust workspace. Read [CONTRIBUTING.md](CONTRIBUTING.md), the [Code of Conduct](CODE_OF_CONDUCT.md) and the [engineering contract](AGENTS.md) before opening a change.

## Lineage and credits

FlowDepth is an independent project derived from [Flowsurface](https://github.com/flowsurface-rs/flowsurface). It preserves the shared Git history and contributor attribution. Rust packages and the executable retain the `flowsurface` name.

Thanks to the Flowsurface contributors, [Cryptowatch and Kraken Desktop](https://www.kraken.com/desktop) for the original inspiration, [Halloy](https://github.com/squidowl/halloy) as an architectural reference, and [iced](https://github.com/iced-rs/iced) for the GUI toolkit. The [Flowsurface Discord](https://discord.gg/RN2XAF7ZuR) is operated by the upstream community.

## Licenses

FlowDepth is distributed under [GPL-3.0-or-later](LICENSE). See the component notices for [exchange](exchange/LICENSE), the [indicator engine](indicator-engine/LICENSE), [engine test fixtures](indicator-engine/tests/fixtures/LICENSE), [bundled indicator sources](data/indicators/LICENSE) and the [indicator catalog](indicators/LICENSE). The [font and icon notices](assets/fonts/LICENSE.txt) and [brand usage notes](docs/brand/README.md#usage-and-notices) also apply.
