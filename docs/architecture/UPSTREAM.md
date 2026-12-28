# Upstream Merge Simulation and Compatibility Report

Status: M13 upstream compatibility report (evaluated 2026-12-28). Evaluated code
revision: `refactor/enterprise-reengineering` at `6ca3a05` (M13 code complete:
`c3f8276`, `dfc88d4`, `fb6b6d3`, `6ca3a05`; M12 was at `8932952`; M11.1 was at
`3d63d7c` on 2026-12-27; initial M11 evaluation at `49fd1e3` on 2026-12-26).
`Refactor CI` run `52382916696` on `6ca3a05` passed Linux `ubuntu-latest` (job
`162037061709`, 8m12s), Windows `windows-latest` (job `162037060907`, 15m03s),
and macOS `macos-15-intel` (job `162037059193`, 16m18s; rerun after initial
queued job `162027771508` was cancelled in the runner queue before starting any
step). M13 is Done & Verified (automated cross-platform qualification; manual
GUI smoke test pending human execution). Final M12 `Refactor CI` run
`52361919885` passed Linux, macOS, and Windows at `8932952`.

## References and method

| Ref | Commit | Role / merge base with `upstream/main` |
| --- | --- | --- |
| `origin/develop` | `af06eb9` | Sync base; merge base with `upstream/main`: `bc545fc` |
| `refactor/enterprise-reengineering` | `6ca3a05` | Refactored branch (M13 re-verification); merge base with `upstream/main`: `bc545fc` |
| `upstream/main` | `1db6b67` (tag `v0.9.1`) | Sync target |

The comparison was isolated and read-only. Commands ran without a checkout,
merge commit or index change:

```sh
git merge-tree --write-tree --name-only origin/develop upstream/main
git merge-tree --write-tree --name-only 1db6b67 6ca3a05
```

`git merge-tree --write-tree` writes only tree objects to the Git object store.

## Conflict comparison

| Left side | Left commit | Merge tree OID | Exit | Conflicting paths | Conflict notices | Content | Add/add | Modify/delete | Other |
| --- | --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| `origin/develop` | `af06eb9` | `b437ba219f3ffa1faa35deca3371c788577107f2` | 1 | 113 | 115 | 56 | 5 | 52 | 2 |
| `refactor/enterprise-reengineering` | `8932952` | `e130e5bb8b345b8808972b3f09f822b395281af9` | 1 | 116 | 118 | 60 | 5 | 51 | 2 |
| `refactor/enterprise-reengineering` | `6ca3a05` | `043008013d57c357bb840a9ffa253e485fa601b7` | 1 | 116 | 118 | 60 | 5 | 51 | 2 |

The initial M11 evaluation at `49fd1e3` recorded merge tree OID
`12b37480cccfac59159060c8aff8ca2a00cb64a5`. M11.1 at `3d63d7c` had 116
conflicting paths / 118 conflict notices (59 content, 5 add/add, 52
modify/delete, 2 other). M12 re-verification at `8932952` records merge tree OID
`e130e5bb8b345b8808972b3f09f822b395281af9`. M13 verification at `6ca3a05`
records merge tree OID `043008013d57c357bb840a9ffa253e485fa601b7`; M13 remains
116 conflicting paths / 118 conflict notices (60 content, 5 add/add, 51
modify/delete, 2 other) vs `origin/develop` (`af06eb9`) 113 / 115: +3
conflicting paths and +3 conflict notices, with zero new conflicts introduced by
M13. `src/screen/dashboard/pane/content.rs` (already a pre-existing
`modify/delete` conflict in `origin/develop`) transitioned to
`CONFLICT (content)` in M12. This changes no totals: content 60 (+1),
modify/delete 51 (-1), add/add 5, other 2. Both runs exit 1 because they
conflict with `upstream/main`.

### Newly introduced conflicts

Three conflicts are newly introduced. All three are `CONFLICT (content)`:

| Path | Conflict | Flowdepth change |
| --- | --- | --- |
| `exchange/Cargo.toml` | `CONFLICT (content)` | Self-contained `reqwest` `cookies` feature, `[[bench]] market_data`, updated `unbounded-channel` comment |
| `exchange/src/adapter/hub/bybit/stream.rs` | `CONFLICT (content)` | M2 shared `timeframe_parse` |
| `exchange/src/adapter/hub/mexc/stream.rs` | `CONFLICT (content)` | M2 shared `DepthSyncMachine` + `timeframe_parse` |

Removed conflicts: 0. M11.1, M12 and M13 add zero new conflicts. The three
conflicts above remain the only branch-introduced conflicts.

Upstream adapters `bybit`, `hyperliquid` and `okex` keep `Event::DepthReceived`
unchanged to minimize the merge surface; `Event::DepthDiscontinuous` is a
typed seam used by the Flowdepth depth-continuity path.

The M4–M11.1 modularizations add zero conflicts. These paths do not conflict today:

- `src/chart/kline/overlay/*`
- `src/screen/dashboard/{stream_index,streams,backfill}.rs`
- `src/connector/fetcher/{format,policy}.rs`
- `src/connector/gex/*`
- `src/app/*`
- `data/src/chart/gex/*`
- `data/src/persistence/*`
- `data/benches/e2e_replay.rs`
- `.github/workflows/refactor-ci.yml`

The M12 modularizations also added zero conflicts at `8932952`. These paths did not conflict then (the cache and GEX implementation moved into the `cache/` and `gex/` workspace crates in M13):

- `exchange/src/adapter/ws/*`
- `src/connector/persistent_cache/*`
- `src/screen/dashboard/{gex,ingestion,docking,layout}.rs`
- `src/screen/dashboard/pane/{gex,view,setup,update,tests}.rs`
- `src/connector/gex/coordinator/*`
- `src/connector/fetcher/{types,handler,request,oi,kline,trades}.rs`
- `src/chart/kline/{state,fetch,render}.rs`
- `src/chart/heatmap/{state,render}.rs`
- `src/app/state.rs`

The M13 workspace extraction adds zero conflicts. These paths do not conflict
with `upstream/main`:

- `cache/**` (`flowsurface-cache` workspace crate)
- `gex/**` (`flowsurface-gex` workspace crate)
- `tests/workspace_architecture.rs`

Resolution rule: keep the Flowdepth changes above and the upstream changes
around them, and keep the added Flowdepth modules in place.

## Compatibility and invariants

| Check | Command | Result |
| --- | --- | --- |
| Lockfile | `git diff origin/develop..6ca3a05 -- Cargo.lock` | Adds only the two new local workspace packages (`flowsurface-cache`, `flowsurface-gex`) and updates the `flowsurface` dependency list; zero external dependencies added, upgraded, or removed |
| Indicator engine | `git diff origin/develop..6ca3a05 -- indicator-engine/` | Empty (zero drift) |
| Core indicator sources | `git diff origin/develop..6ca3a05 -- data/indicators/sources` | Empty (zero churn) |
| Catalog indicator sources | `git diff origin/develop..6ca3a05 -- indicators/sources` | Empty (zero churn) |
| Workspace architecture invariants | `cargo test --test workspace_architecture --locked` | 3/3 passed; enforces package boundaries, acyclic internal normal dependencies, no direct GUI/rendering dependencies in cache/GEX, pure facades, and private crate modules/singletons |

The branch has the same `indicator-engine/`, `data/indicators/sources` and
`indicators/sources` as `origin/develop` (`af06eb9`). `indicator-engine` remains
upstream-shared and unchanged. `Cargo.lock` differs only by the two new local
workspace packages (`flowsurface-cache`, `flowsurface-gex`) and the updated
`flowsurface` dependency list; no external dependency was added, upgraded, or
removed.

### Preserved public surfaces and formats

| Surface / artifact | Contract preserved |
| --- | --- |
| Public crate APIs | `exchange` exports, `data` root re-exports (`State`, `Layouts`, `Dashboard`, `Layout`, `Pane`, persistence helpers), `data::chart::gex` public items, workspace crates `flowsurface-cache` and `flowsurface-gex`, and existing binary module paths stay compatible through pure re-export facades (`src/connector/persistent_cache.rs`, `src/connector/gex.rs`) |
| `saved-state.json` | Saved-state v1 (`CURRENT_SAVED_STATE_VERSION = 1`), atomic temp+rename writes, rolling and timestamped backups, migration and sanitization on load |
| `market_data/cache/market.redb` | Schema 3, magic `FSCACHE1`, existing tables (`klines_v1`, `trades_v1`, `open_interest_v1`, `bubble_summaries_v2`, GEX history/proxy tables, Derive maker trades), semantic validation and corrupt-database quarantine; single authoritative owner is `flowsurface-cache` |
| `gex_option_chain_v1.json` | Schema 1 snapshot cache, atomic replacement that preserves the prior valid file, corrupt-file handling; single authoritative owner is `flowsurface-gex` |
| `*.flowsurface-template.json` | Template format v1 |
| Indicator catalog and sources | Indicator catalog schema 1 and bundled `.ind` sources unchanged; validated by both `flowsurface-indicator test` commands |
| `FLOWSURFACE_DATA_PATH` | `data::data_path` checks this variable first and joins the requested file name; otherwise uses the platform data directory under `flowsurface/` |

## Remaining platform-specific risks and limits

- Task 1 cross-platform CI fix (`b75b742`) and M11.1 qualification were verified
  green on Linux `ubuntu-latest`, macOS `macos-15-intel`, and Windows
  `windows-latest` (`52102695781`, `52123977769`). Final M12 `Refactor CI` run
  `52361919885` passed Linux, macOS, and Windows at `8932952`. M13 `Refactor CI`
  run `52382916696` on `6ca3a05` passed Linux `ubuntu-latest` (job
  `162037061709`, 8m12s), Windows `windows-latest` (job `162037060907`,
  15m03s), and macOS `macos-15-intel` (job `162037059193`, 16m18s; rerun after
  initial queued job `162027771508` was cancelled in the runner queue before
  starting any step). M13 is Done & Verified (automated cross-platform
  qualification; manual GUI smoke test pending human execution).
- Windows-only native popout docking guards were verified by Linux/macOS
  `Refactor CI` runs for M11.1 and M12, and by the Linux `ubuntu-latest` and
  macOS `macos-15-intel` jobs on `6ca3a05`.
- Manual GUI smoke tests still require human execution (GUI not launched per
  `AGENTS.md`). Automated checks do not replace manual GUI testing or live API
  checks.

## Remaining merge considerations

1. Resolve the three newly introduced `CONFLICT (content)` paths in `exchange/`:
   `exchange/Cargo.toml`, `exchange/src/adapter/hub/bybit/stream.rs` and
   `exchange/src/adapter/hub/mexc/stream.rs`.
2. Resolve the 113 pre-existing conflicts from `origin/develop` as the baseline;
   this refactoring removes zero conflicts and adds three (M11.1, M12 and M13 add
   zero new conflicts; `Event::DepthReceived` stays unchanged in the upstream
   `bybit`, `hyperliquid` and `okex` adapters). In M12,
   `src/screen/dashboard/pane/content.rs` moved from `modify/delete` to
   `CONFLICT (content)` without changing the totals.
3. Keep added Flowdepth modules and workspace crates in place (the M4–M11.1 paths
   listed above plus `exchange/src/adapter/ws/*`,
   `src/screen/dashboard/{gex,ingestion,docking,layout}.rs`,
   `src/screen/dashboard/pane/{gex,view,setup,update,tests}.rs`,
   `src/connector/fetcher/{types,handler,request,oi,kline,trades}.rs`,
   `src/chart/kline/{state,fetch,render}.rs`, `src/chart/heatmap/{state,render}.rs`,
   `src/app/state.rs`, `cache/**`, `gex/**`, and `tests/workspace_architecture.rs`);
   upstream does not conflict with these paths today.
4. Re-run the quality gate after any upstream merge, including default-features
   and all-features checks, workspace tests, `cargo test --test workspace_architecture --locked`,
   doctests and both indicator source validations.
