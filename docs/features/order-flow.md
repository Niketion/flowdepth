# Footprints and heatmaps

## Footprint

A footprint groups executed volume by price within each bar. Time, tick and range bases can produce different bars from the same trade sequence. The tick multiplier controls price grouping. Use auto-grouping when you want the renderer to determine grouping, or select a specific multiplier for fixed levels. Trade size units and any enabled footprint indicators affect how profiles and totals read.

See [historical trades](../user/market-data.md#historical-trades) for the available history sources and [adaptive volume bubbles](adaptive-volume-bubbles.md) for execution clustering. [Footprint rendering](../../src/chart/kline/render/footprint.rs) consumes the chart aggregation and visible range.

## Heatmap

The heatmap plots displayed depth over time. Depth marks represent available book snapshots and updates. Trade markers represent executions. Heatmap continuity follows the incoming feed and the application's gap handling. Use the pane settings to adjust the visual ranges and indicators. For Binance USDⓈ-M, see the optional [replenishment detector](iceberg-detection.md).

[`HeatmapChart`](../../src/chart/heatmap.rs) owns chart state and [rendering architecture](../architecture/rendering.md) traces the derived scene to the GPU widget.
