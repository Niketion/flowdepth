# Codebase map

Start at the owner and follow its callers. Use the symbol names here as search targets. The [workspace graph](../architecture/workspace.md) explains which crate can own a change.

| Concern | Owner and entry point | Verification |
| --- | --- | --- |
| Lifecycle and event loop | [`Flowsurface::{new, update, subscription, view}`](../../src/main.rs) composes Iced tasks, subscriptions and windows. | Startup tests in the same file |
| App state | [`WorkspaceState`, `WindowState`, `MarketServices`, `GexServices`, `SettingsState`](../../src/app/state.rs). | Startup, layout and market service tests |
| Exchange adapter | [`Exchange`, `StreamKind`, `Event`](../../exchange/src/adapter.rs), then [the venue module](../../exchange/src/adapter/hub.rs). | Venue and adapter tests |
| WebSocket transport | [`WsSession` and `WsAdapter`](../../exchange/src/adapter/ws/session.rs), [`WsTransport`](../../exchange/src/adapter/ws/transport.rs) and queues. | [Bounded and unbounded transport tests](../../exchange/src/adapter/ws/tests.rs) |
| Market ingestion | [`handle_ws_event`](../../src/app/market_events.rs) applies connection events, then [ingestion](../../src/screen/dashboard/ingestion.rs) consumes trades, depth and klines. | Reconnect and ingestion tests in [Dashboard](../../src/screen/dashboard.rs) |
| Subscription management | [`StreamIndex`](../../src/screen/dashboard/stream_index.rs), [`UniqueStreams`](../../exchange/src/adapter.rs) and [`set_content_and_streams`](../../src/screen/dashboard/pane/setup.rs). | Stream index and dashboard routing tests |
| Shared market series | [`TickerStore`](../../data/src/store.rs) owns per-ticker trades, klines and depth for the dashboard. | [Store and cursor tests](../../data/src/store/tests.rs) |
| Historical backfill | [`BackfillTracker`](../../src/screen/dashboard/backfill.rs), [`connector::fetcher`](../../src/connector/fetcher.rs) and [`ServerClient`](../../src/connector/client.rs). | Dashboard reconnect, fetcher and Arrow parsing tests |
| Persistent cache | [`MarketDataCache`](../../cache/src/database.rs) and [`run_market_cache_write`](../../cache/src/lib.rs). | [Coverage, worker and database tests](../../cache/src/tests.rs) |
| Footprint and candles | [`KlineChart`](../../src/chart/kline.rs), [footprint renderer](../../src/chart/kline/render/footprint.rs) and [data configuration](../../data/src/chart/kline.rs). | Kline, aggregation and [UI verification](../../src/ui_verification.rs) |
| Heatmap | [`HeatmapChart`](../../src/chart/heatmap.rs) and GPU [`Scene`](../../src/widget/chart/heatmap/scene.rs). | Heatmap model, ingestion and UI verification tests |
| Icebergs | [`IcebergDetectorRegistry`](../../src/connector/iceberg.rs), with [detector calculations](../../data/src/orderflow/iceberg.rs). | Registry and detector tests |
| GEX and options | [`GexDataCoordinator`](../../gex/src/coordinator.rs), [data models and calculations](../../data/src/chart/gex/mod.rs), [options client modules](../../exchange/src/options/mod.rs). | [GEX coordinator tests](../../gex/src/tests.rs) and [domain tests](../../data/src/chart/gex/tests.rs) |
| Indicator engine | [`compile` and `CompiledIndicator`](../../indicator-engine/src/lib.rs). Desktop uses [`KlineIndicatorImpl`](../../src/chart/indicator/kline.rs) and the [indicator catalog](../../data/src/chart/indicator/catalog.rs). | Engine tests, [indicator UI tests](../../src/indicators/tests.rs), core and catalog source validation |
| News | [`NewsTracker`](../../src/chart/news.rs) owns pane feed state, filters and response subscriptions. | News data and pane tests |
| Workspace management | [`LayoutManager`](../../src/modal/layout_manager.rs), [workspace operations](../../src/app/workspace_ops.rs) and [`Dashboard`](../../src/screen/dashboard.rs). | Layout manager, layout and dashboard tests |
| Native docking | [Gesture geometry](../../src/docking.rs), [native window module](../../src/window/docking.rs), [peer protocol](../../src/window/docking/peer.rs), [dashboard docking](../../src/screen/dashboard/docking.rs). | [Geometry tests](../../src/docking/tests.rs) and [manual matrix](../user/native-popout-redocking.md) |
| UI tokens | [`UiTokens::from_theme`](../../src/style/tokens.rs) provides semantic colors to common controls. | Token and theme tests |
| Brand and Neri | [`mark_variant_for_theme`](../../src/style/brand.rs), [`NeriState` and `handle`](../../src/widget/mascot.rs). | Brand, mascot and visual verification tests |
| Motion | [`MotionPreference`](../../data/src/config/motion.rs), [`MotionContext` and `UiTransition`](../../src/style/motion.rs), [app tick](../../src/app/tick.rs). | Policy, view and motion regressions |
| Version and updates | [`APP_VERSION`](../../src/version.rs), [`InstalledBuild` and `evaluate_update`](../../src/update.rs), [build metadata](../../build.rs). | Update parser, channel and platform asset tests |
| Saved state | [`State`](../../data/src/config/state.rs), [`StateLoadOutcome`](../../data/src/persistence/state_io.rs), [migrations](../../data/src/persistence/migration.rs). | [Legacy fixture and atomic-write tests](../../data/src/persistence/tests.rs) |
