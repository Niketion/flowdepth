# Market-data architecture

```mermaid
flowchart LR
    W[Venue WebSocket] --> A[Exchange adapter and WsSession]
    A --> E[app market event handler]
    E --> D[Dashboard ingestion and StreamIndex]
    D --> S[TickerStore]
    S --> P[Subscribed panes]
    R[Historical fetcher and cache] --> D
```

[`exchange::adapter`](../../exchange/src/adapter.rs) defines `Exchange`, `StreamKind`, `UniqueStreams` and `Event`. Venue adapters in [the hub](../../exchange/src/adapter/hub.rs) translate venue messages to those shared types. [`WsAdapter` and `WsSession`](../../exchange/src/adapter/ws/session.rs) separate venue parsing from connection lifecycle and queue handling. Venue-specific sequencing stays with its adapter. Inspect the event types and venue tests before changing what a missing, coalesced or resynchronized depth update means.

[`handle_ws_event`](../../src/app/market_events.rs) connects transport events to the active dashboard and connection state. [`StreamIndex`](../../src/screen/dashboard/stream_index.rs) maps required streams to pane identities across the main window and popouts. [Dashboard ingestion](../../src/screen/dashboard/ingestion.rs) updates [`TickerStore`](../../data/src/store.rs) and fans out to interested panes. Rebuild routes on pane and market changes. Preserve ticker identity and units through parsing, storage, aggregation and rendering.

Historical requests enter through [`connector::fetcher`](../../src/connector/fetcher.rs). [`BackfillTracker`](../../src/screen/dashboard/backfill.rs) and ingestion coordinate disconnect ranges, requests and completion. Live subscriptions continue while available historical data is merged. Historical results carry stream and request context. Check that results still match the active pane before applying them. Cache coverage means data known for a range, with its dataset-specific completeness rules. A failed or partial fetch should not certify unseen data as complete.

Use [queue and session tests](../../exchange/src/adapter/ws/tests.rs), [store tests](../../data/src/store/tests.rs), [dashboard tests](../../src/screen/dashboard.rs) and [cache tests](../../cache/src/tests.rs) for backpressure, deduplication, reconnect and coverage changes. User-facing availability is described in [market data](../user/market-data.md).
