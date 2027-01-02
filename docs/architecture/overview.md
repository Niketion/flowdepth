# Application lifecycle and state

The `flowsurface` binary reads the saved application state and starts the Iced desktop application in [`src/main.rs`](../../src/main.rs). `Flowsurface::new` translates persisted layouts and settings into runtime state and schedules startup tasks. `Flowsurface::update` handles messages from UI, windows, timers, WebSocket producers and background tasks. `Flowsurface::subscription` describes active subscriptions. `Flowsurface::view` renders the requested window.

| State owner | Responsibility |
| --- | --- |
| [`WindowState` and `DockingState`](../../src/app/state.rs) | Main window, window bookkeeping and pending dock transfers |
| [`WorkspaceState`](../../src/app/state.rs) | Layout manager, sidebar, effective appearance and workspace preferences |
| [`LayoutManager`](../../src/modal/layout_manager.rs) | Ordered layouts and selection |
| [`Dashboard`](../../src/screen/dashboard.rs) | Pane grid, popouts, subscriptions, routing and market series for the dashboard |
| [`MarketServices` and `GexServices`](../../src/app/state.rs) | Clients, connection state, detector registry and options coordination |
| [`SettingsState` and `ModalState`](../../src/app/state.rs) | Desired and running network configuration, update state and transient UI surfaces |

App modules translate events into state changes and Iced tasks. Shared data crates handle transport, analysis, persistence and computation without owning windows. Pane views hold presentation state such as range, zoom and visible overlays. A pane must keep its stream requirements synchronized with the market, basis and content it renders.

[`src/app/workspace_ops.rs`](../../src/app/workspace_ops.rs) coordinates workspace operations. Window placement and popout routing start in [`src/app/layout_window.rs`](../../src/app/layout_window.rs) and [dashboard docking](../../src/screen/dashboard/docking.rs). [`src/docking.rs`](../../src/docking.rs) contains geometry and drag hit testing. [`src/window/docking.rs`](../../src/window/docking.rs) and [`peer.rs`](../../src/window/docking/peer.rs) handle native Windows gesture and peer transfer details. Export, import and receipt handling protect the source pane while a transfer is pending.

Check startup and routing tests in [`src/main.rs`](../../src/main.rs), layout and ingestion tests in [`src/screen/dashboard.rs`](../../src/screen/dashboard.rs), and [docking tests](../../src/docking/tests.rs). See [workspace persistence](persistence.md) for what survives restart.
