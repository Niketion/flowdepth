# Architecture Decision Records

Status: accepted decisions for branch `refactor/enterprise-reengineering`
(baseline `931e6bd`). Related documents: [ARCHITECTURE.md](ARCHITECTURE.md),
[ROADMAP.md](ROADMAP.md), [UPSTREAM.md](UPSTREAM.md).

## ADR-01 — Keep upstream paths and isolate Flowdepth seams

**Status:** Accepted (M1, M4, M5; decisions D5, D17)

**Context.** Flowdepth shares most of its core with upstream `flowsurface`.
Moving upstream-owned entry files would hide Flowdepth changes in rename history
and make upstream syncs harder.

**Decision.** Keep `src/chart/kline.rs`, `src/screen/dashboard.rs` and the other
upstream module paths in place. Add Flowdepth code in submodules beside them:
`src/chart/kline/overlay/` for kline overlays, `src/connector/gex/` for GEX
coordination, and `src/screen/dashboard/{stream_index,streams}.rs` for dashboard
routing and caching. Keep shared edits behind typed seams (`Event` variants,
`Pane` variants, indicator catalog entries, saved-state v1).

**Consequences.** Upstream files keep their history and API names. Flowdepth
features live in new files that upstream does not modify today. Conflicts in
shared files remain explicit and measurable; see [UPSTREAM.md](UPSTREAM.md).

**Evidence.** `51dc592`, `2f4e2ce`, `1afedbb`, `e998174`, `8dc7c1b`, `8dc7cd9`.

## ADR-02 — Shared depth sync machine and streaming `DeOrder` visitor

**Status:** Accepted (M2; decisions D10–D13)

**Context.** Binance and MEXC duplicated snapshot/diff buffering, gap handling
and resync logic. Depth parsing also built an intermediate `serde_json::Value`
for every order.

**Decision.** Extract `DepthSyncMachine` behind a `DepthSyncPolicy` trait in
`exchange/src/adapter/depth_sync.rs`; venue wire diff types, sequence checks and
replay order stay in policies. Deduplicate interval aliases in
`timeframe_parse.rs`. Deserialize `DeOrder` with a streaming `Visitor` that
accepts array/object and numeric/string forms directly. Keep bounded-channel
drop telemetry explicit and preserve the `unbounded-channel` path.

**Consequences.** Venue behavior stays separate from shared state transitions.
The order parser avoids per-order JSON trees and keeps error precedence and
acceptance rules. Measured depth parse throughput improves; see
[BENCHMARKS.md](BENCHMARKS.md).

**Evidence.** `ce384f3`, `6daf4ca`, `1fb7636`, `23801a2`, `4d2d684`.

## ADR-03 — Split GEX domain and precompute Black-Scholes scenario terms

**Status:** Accepted (M3; decisions D14, D16)

**Context.** `data/src/chart/gex.rs` mixed types, configuration, calculation,
metrics, flows, proxy mapping and zone tracking in one 4,458-line file. Scenario
evaluation repeated Black-Scholes validation, `sqrt`, `ln` and contract setup
for each grid price.

**Decision.** Split GEX into `types`, `config`, `calc`, `metrics`, `flows`,
`proxy`, `zones` and module tests under `data/src/chart/gex/`. Re-export every
former public item from `data::chart::gex`. Prepare per-contract Black-Scholes
terms once per snapshot, compute `ln(price)` once per grid price, and fuse
gamma/vega into one pass while preserving validation and tolerance rules.

**Consequences.** Import paths stay compatible and calculations stay numerically
compatible. The scenario hot path is about 2.2x faster on the recorded benchmark.
The `data::chart::gex` module is now a re-export facade over focused files.

**Evidence.** `09627a9`, `7116c20`, `8ec2af5`.

## ADR-04 — Maintain incremental `StreamIndex` and dirty-flag `StreamCache`

**Status:** Accepted (M5; decision D18)

**Context.** Routing each market event scanned every pane, and the 16 ms tick
rebuilt stream specifications and GEX consumer lists even when dashboards did
not change.

**Decision.** Maintain a reverse stream-to-pane `StreamIndex` in
`src/screen/dashboard/stream_index.rs` that updates only changed pane
subscriptions. Cache derived stream specs and GEX consumers in `StreamCache`
with independent dirty flags in `src/screen/dashboard/streams.rs`.

**Consequences.** Event routing visits only matching subscribers. Rebuilds happen
after explicit invalidation (pane changes, layout changes or GEX consumer
changes), not on every frame. Routing is O(subscribers) for the affected stream.

**Evidence.** `1afedbb`, `e998174`, `8dc7c1b`.

## ADR-05 — Box large `Pane::Content`, `Message` and visual config variants

**Status:** Accepted (M5; decision D18)

**Context.** Large inline enum variants increased the memory footprint of every
pane and message and caused stale `clippy::large_enum_variant` allowances.

**Decision.** Box large chart payloads in `Pane::Content`, large `Message`
payloads, and the large `VisualConfig` payload. Remove the remaining
`large_enum_variant` allows instead of suppressing the lint.

**Consequences.** The workspace has zero `#[allow(clippy::large_enum_variant)]`
attributes. Enum sizes are bounded while public variant names stay unchanged.

**Evidence.** `1afedbb`, `8b75807`, `dd222a3`.

## ADR-06 — Debounce GEX snapshots and offload redb work from UI/async threads

**Status:** Accepted (M5, M6; decision D19)

**Context.** GEX snapshot writes ran synchronously on the UI thread, and
historical fetch futures ran synchronous redb reads/writes on async executor
threads. Adding Tokio runtime features would change `Cargo.lock`.

**Decision.** Split `src/connector/gex.rs` into `coordinator`, `fetch`,
`persistence` and tests. Persist snapshots with a dirty revision, a 1,000 ms
debounce, one in-flight save, and a background worker that writes a temp file
and renames it atomically. Share snapshots as `Arc<RawOptionChainSnapshot>`.
Run redb cache work on `std::thread::spawn` workers with
`tokio::sync::oneshot` replies; run cache invalidation through an async task.
Flush pending GEX saves on exit and restart.

**Consequences.** UI and async worker threads do not wait on blocking disk I/O.
`gex_option_chain_v1.json` stays schema v1 compatible; `market.redb` stays
schema 3. `Cargo.lock` and Tokio features are unchanged.

**Evidence.** `8dc7cd9`, `b1e34e8`, `8fd2bb5`.

## ADR-07 — Bound the heatmap pause buffer with shared `Arc<Depth>`

**Status:** Accepted (M6; decision D19)

**Context.** When the heatmap viewport is away from the live edge, incoming
depth snapshots are buffered for replay. Storing full `Depth` values without a
limit could grow memory with paused time; cloning them on every ingest copies
the order book.

**Decision.** Store `VecDeque<(UnixMs, Arc<Depth>)>` in
`HeatmapChart::pause_buffer`, cap it at 2,048 snapshots, drop the oldest entry
when full, and replay sorted by timestamp. Pass `&Arc<Depth>` through
`Dashboard::ingest_depth` and clone the `Arc` only for the heatmap pane.

**Consequences.** Paused memory is bounded and replay preserves order. One
book copy is shared among subscribers during ingest. A unit test covers the
cap, pointer identity and replay behavior.

**Evidence.** `03403f0`.

## ADR-08 — Zero-dependency release benchmarks with an untouched lockfile

**Status:** Accepted (M1–M3; decisions D2, D3, D8, D9)

**Context.** Regression checks need repeatable numbers without adding criterion
or another benchmark crate, and dependency churn must stay zero.

**Decision.** Add `harness = false` benches in `exchange/benches/` and
`data/benches/` using only `std::time::Instant`, `std::hint::black_box` and a
fixed-seed xorshift RNG. Report median, p95, p99 and throughput. Exit early when
run with `--test` so `cargo test` stays fast. Keep `Cargo.lock` unchanged.

**Consequences.** `cargo bench` runs deterministic release workloads with no new
dependencies. Baseline and M2/M3 comparisons live in
[BENCHMARKS.md](BENCHMARKS.md). Automated threshold enforcement remains a
post-M7 follow-up.

**Evidence.** `e92bd50`, `23801a2`, `4d2d684`, `8ec2af5`.

## Supporting decisions

| Area | Decision | Evidence |
| --- | --- | --- |
| Saved-state storage | Extract persistence, migration/sanitization, backups and cleanup into `data/src/persistence/`; keep `data::*` root re-exports and saved-state v1 | `f45bdcb` |
| Application shell | Move `Flowsurface::update` message families into free `pub(crate)` handlers under `src/app/`; skip iceberg clones when no detector is active | `8b75807`, `2b2fe70` |
| Cleanup | Remove stale targeted `#[allow(...)]` attributes, dead DTO fields and restating comments; no behavioral change | `e3bbaee` |
| Quality gate | Check default features and workspace doctests in CI beside all-features checks, clippy, tests and indicator validation | `7b2ce01` |
