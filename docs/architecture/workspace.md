# Cargo workspace

The [root manifest](../../Cargo.toml) defines the shared version, dependency versions and pinned Iced revision. The application is the composition root. The arrows show dependencies declared between workspace packages.

```mermaid
flowchart TD
    App[flowsurface] --> Data[flowsurface-data]
    App --> Exchange[flowsurface-exchange]
    App --> Cache[flowsurface-cache]
    App --> Gex[flowsurface-gex]
    App --> Engine[flowsurface-indicator-engine]
    Gex --> Cache
    Gex --> Data
    Gex --> Exchange
    Cache --> Data
    Cache --> Exchange
    Data --> Exchange
    Data --> Engine
```

| Package | Owned interfaces |
| --- | --- |
| [Desktop](../../src/main.rs) | Iced lifecycle, workspace orchestration, charts, native windows and platform integration |
| [Exchange](../../exchange/src/lib.rs) | Market identity, data units and events, venue adapters and options clients |
| [Data](../../data/src/lib.rs) | Data models, shared market series, aggregations, options calculations, saved layout and config types |
| [Cache](../../cache/src/lib.rs) | Serialized market datasets, coverage and bounded database work |
| [GEX](../../gex/src/lib.rs) | Fetch planning, revisioned options coordination and persistent snapshots |
| [Indicator engine](../../indicator-engine/src/lib.rs) | Source compilation, data requirements, execution and scene output |

The data crate uses `iced_core` for persisted theme and geometry types. Exchange, cache, GEX and the indicator engine keep GUI dependencies out. Desktop facades such as [`connector::gex`](../../src/connector/gex.rs) expose extracted crate interfaces to existing callers. Use the existing owner for a new feature before moving a dependency across layers. [Workspace architecture tests](../../tests/workspace_architecture.rs) check the package set, dependency direction and facade constraints.
