# Flowdepth Re-engineering Roadmap

Living tracker for the enterprise refactoring of Flowdepth. Started from `931e6bd` on branch
`refactor/enterprise-reengineering`.

Status values: `Planned`, `In progress`, `Done`, `Blocked`.
Related documents: [ARCHITECTURE.md](ARCHITECTURE.md), [BENCHMARKS.md](BENCHMARKS.md).

## Milestones

| ID | Milestone | Main deliverables | Exit criteria | Status |
| --- | --- | --- | --- | --- |
| M1 | Branch setup, architecture documentation, characterization tests and release performance baseline | Docs, integration tests, doctests, zero-dependency release benchmarks | Full quality gate passes, benchmarks recorded, branch history clean | Done |
| M2 | Domain boundary and venue generalization | Venue capability traits, shared depth/trade stream helpers, split `data` persistence and GEX modules, remove UI types from `data` | Unit tests + characterization tests pass; no behavior change; clippy/fmt clean | Planned |
| M3 | Chart and overlay decomposition | Split `src/chart/kline.rs`; overlay trait for GEX/VWAP/profile; separate indicator runtime/editor modules | Chart behavior unchanged; benchmark deltas recorded; docs updated | Planned |
| M4 | Application loop and routing decomposition | Message-family handlers in `src/app/`, dashboard ingest/streams/backfill/tick modules, stream-to-pane routing index, event-driven ticks | Tick and event benchmarks improve; integration tests pass; no UI regressions | Planned |
| M5 | Data pipeline, cache and persistence hardening | Off-UI-thread redb/GEX persistence, explicit channel backpressure policy, debounced GEX writes, cache invalidation tests | Persistence tests pass; UI-thread blocking removed; throughput benchmarks recorded | Planned |
| M6 | Upstream compatibility and merge automation | Upstream seam inventory, conflict playbook, port of outstanding upstream features, compatibility fixture tests | Documented merge procedure; upstream sync dry-run succeeds; compatible saved state and cache | Planned |
| M7 | Hardening, observability and release qualification | Performance regression gates, expanded CI (Windows/macOS quality jobs), fuzz/property tests, final docs cleanup | CI green on all platforms; benchmark thresholds enforced; release checklist complete | Planned |

## Milestone 1 — detailed checklist

- [x] Create branch `refactor/enterprise-reengineering` from `931e6bd`.
- [x] Add `docs/architecture/ARCHITECTURE.md` (AS-IS, TO-BE, boundaries, data flows, directory plan).
- [x] Add `docs/architecture/ROADMAP.md` (this tracker).
- [x] Add `exchange/tests/depth_and_market_data.rs` (depth snapshot/diff invariants, rounding,
      normalization, ordering/duplicates, market data contracts, seeded stress sequences).
- [x] Add `data/tests/persistence_and_domain.rs` (saved-state v1 lifecycle, GEX invariants,
      time/tick aggregation and footprint invariants).
- [x] Add doctests for public `exchange` and `data` contracts.
- [x] Add `exchange/benches/market_data.rs` and `data/benches/domain_hotpaths.rs` with
      `harness = false`, deterministic workloads, warmup, median/p95/p99 and throughput.
- [x] Run release benchmarks and record baseline in `docs/architecture/BENCHMARKS.md`.
- [x] Run the full quality gate and record results in the milestone report.

## Decisions

| ID | Date | Decision | Rationale |
| --- | --- | --- | --- |
| D1 | 2026-12-22 | Work only on `refactor/enterprise-reengineering`; `develop` and `build/develop-931e6bd` stay untouched | Isolates the refactoring from active development |
| D2 | 2026-12-22 | No new external dependencies in M1; keep `Cargo.lock` unchanged | Reproducible builds and minimal supply-chain change |
| D3 | 2026-12-22 | Benchmarks use `harness = false` with a small in-file timing harness (std `Instant`, `std::hint::black_box`, fixed-seed xorshift RNG) | Zero dependencies, deterministic workloads, clear baseline |
| D4 | 2026-12-22 | Characterization tests use only public APIs and temp directories under `std::env::temp_dir()` with unique names | No production behavior change and no user data access |
| D5 | 2026-12-22 | Shared upstream code stays close to upstream; Flowdepth features live behind typed seams (`Event` variants, `Pane` variants, indicator catalog, saved-state v1) | Reduces merge cost and keeps the upstream boundary explicit |
| D6 | 2026-12-22 | Architecture documents live in `docs/architecture/` and use Mermaid diagrams | Diagrams stay reviewable in the repository |
| D7 | 2026-12-22 | Doctests document real public contracts for `exchange` and `data` | `cargo test --doc` exercises executable examples |
| D8 | 2026-12-22 | Benchmark output columns: units per call, median, p95, p99, throughput; environment recorded in `BENCHMARKS.md` | Comparable regression baseline |
| D9 | 2026-12-22 | Bench targets exit early when run by `cargo test` (`--test` argument) | Keeps the quality gate fast while `cargo bench` runs measured workloads |

## Open questions and follow-ups

- Confirm the exact split of M2–M7 scope when each milestone starts.
- Define regression thresholds for M7 after two consecutive benchmark baselines exist.
- Track upstream `KlineChart` rewrite features that M6 must port (presets, catalog browser,
  multi-ticker Time and Sales, shader heatmap studies).

## Change log

- 2026-12-22 — M1 started: branch created, architecture and roadmap documents added.
- 2026-12-22 — M1 done: characterization tests and doctests (`130cd69`, `0302187`, `a365795`),
  zero-dependency release benchmarks (`e92bd50`), baseline recorded in [BENCHMARKS.md](BENCHMARKS.md).
