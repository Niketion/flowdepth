# Upstream Merge Simulation and Compatibility Report

Status: M11.1 upstream compatibility report (evaluated 2026-12-27). Evaluated code
revision: `refactor/enterprise-reengineering` at `3d63d7c` (M11.1 re-verification;
initial M11 evaluation was at `49fd1e3` on 2026-12-26). Latest verified code commit
is `36b4a35`; final post-M11.1 `Refactor CI` run `52123977769` passed on Linux,
macOS, and Windows.

## References and method

| Ref | Commit | Role / merge base with `upstream/main` |
| --- | --- | --- |
| `origin/develop` | `af06eb9` | Sync base; merge base with `upstream/main`: `bc545fc` |
| `refactor/enterprise-reengineering` | `3d63d7c` | Refactored branch (M11.1 re-verification); merge base with `upstream/main`: `bc545fc` |
| `upstream/main` | `1db6b67` (tag `v0.9.1`) | Sync target |

The comparison was isolated and read-only. Commands ran without a checkout,
merge commit or index change:

```sh
git merge-tree --write-tree --name-only origin/develop upstream/main
git merge-tree --write-tree --name-only 3d63d7c upstream/main
```

`git merge-tree --write-tree` writes only tree objects to the Git object store.

## Conflict comparison

| Left side | Left commit | Merge tree OID | Exit | Conflicting paths | Conflict notices | Content | Add/add | Modify/delete | Other |
| --- | --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| `origin/develop` | `af06eb9` | `b437ba219f3ffa1faa35deca3371c788577107f2` | 1 | 113 | 115 | 56 | 5 | 52 | 2 |
| `refactor/enterprise-reengineering` | `3d63d7c` | — | 1 | 116 | 118 | 59 | 5 | 52 | 2 |

The initial M11 evaluation at `49fd1e3` recorded merge tree OID
`12b37480cccfac59159060c8aff8ca2a00cb64a5`. M11.1 re-verification at `3d63d7c`
keeps 116 conflicting paths / 118 conflict notices vs `origin/develop`
(`af06eb9`) 113 / 115: +3 conflicting paths and +3 conflict notices, zero new
conflicts introduced by M11.1. Both runs exit 1 because they conflict with
`upstream/main`.

### Newly introduced conflicts

Three conflicts are newly introduced. All three are `CONFLICT (content)`:

| Path | Conflict | Flowdepth change |
| --- | --- | --- |
| `exchange/Cargo.toml` | `CONFLICT (content)` | Self-contained `reqwest` `cookies` feature, `[[bench]] market_data`, updated `unbounded-channel` comment |
| `exchange/src/adapter/hub/bybit/stream.rs` | `CONFLICT (content)` | M2 shared `timeframe_parse` |
| `exchange/src/adapter/hub/mexc/stream.rs` | `CONFLICT (content)` | M2 shared `DepthSyncMachine` + `timeframe_parse` |

Removed conflicts: 0. M11.1 adds zero new conflicts.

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

Resolution rule: keep the Flowdepth changes above and the upstream changes
around them, and keep the added Flowdepth modules in place.

## Compatibility and invariants

| Check | Command | Result |
| --- | --- | --- |
| Lockfile | `git diff origin/develop..3d63d7c -- Cargo.lock` | Empty (zero churn) |
| Indicator engine | `git diff origin/develop..3d63d7c -- indicator-engine/` | Empty (zero drift) |

The branch has the same `Cargo.lock` and `indicator-engine/` as `origin/develop`.
`indicator-engine` remains upstream-shared and unchanged.

### Preserved public surfaces and formats

| Surface / artifact | Contract preserved |
| --- | --- |
| Public crate APIs | `exchange` exports, `data` root re-exports (`State`, `Layouts`, `Dashboard`, `Layout`, `Pane`, persistence helpers), `data::chart::gex` public items and existing binary module paths stay compatible |
| `saved-state.json` | Saved-state v1 (`CURRENT_SAVED_STATE_VERSION = 1`), atomic temp+rename writes, rolling and timestamped backups, migration and sanitization on load |
| `market_data/cache/market.redb` | Schema 3, magic `FSCACHE1`, existing tables (`klines_v1`, `trades_v1`, `open_interest_v1`, `bubble_summaries_v2`, GEX history/proxy tables, Derive maker trades), semantic validation and corrupt-database quarantine |
| `gex_option_chain_v1.json` | Schema 1 snapshot cache, atomic replacement that preserves the prior valid file, corrupt-file handling |
| `*.flowsurface-template.json` | Template format v1 |
| Indicator catalog and sources | Indicator catalog schema 1 and bundled `.ind` sources unchanged; validated by both `flowsurface-indicator test` commands |
| `FLOWSURFACE_DATA_PATH` | `data::data_path` checks this variable first and joins the requested file name; otherwise uses the platform data directory under `flowsurface/` |

## Remaining platform-specific risks and limits

- Task 1 cross-platform CI fix (`b75b742`) verified green on Linux `ubuntu-latest`,
  macOS `macos-15-intel`, and Windows `windows-latest` in `Refactor CI` run
  `52102695781`. The final post-M11.1 `Refactor CI` run `52123977769` on `36b4a35`
  passed on all three platforms: `ubuntu-latest` (job `161175096478`, 5m51s),
  `macos-15-intel` (job `161175096281`, 15m22s), and `windows-latest` (job
  `161175096590`, 16m38s).
- Windows-only native popout docking guards were verified by the final Linux/macOS
  `Refactor CI` run `52123977769`.
- Manual GUI smoke tests still require human execution (GUI not launched per
  `AGENTS.md`). Automated checks do not replace manual GUI testing or live API
  checks.

## Remaining merge considerations

1. Resolve the three newly introduced `CONFLICT (content)` paths in `exchange/`:
   `exchange/Cargo.toml`, `exchange/src/adapter/hub/bybit/stream.rs` and
   `exchange/src/adapter/hub/mexc/stream.rs`.
2. Resolve the 113 pre-existing conflicts from `origin/develop` as the baseline;
   this refactoring removes zero conflicts and adds three (M11.1 adds zero new
   conflicts; `Event::DepthReceived` stays unchanged in the upstream `bybit`,
   `hyperliquid` and `okex` adapters).
3. Keep added Flowdepth modules in place (`src/app/`, `src/connector/gex/`,
   `src/connector/fetcher/{format,policy}.rs`, `src/chart/kline/overlay/`,
   `src/screen/dashboard/{stream_index,streams,backfill}.rs`,
   `data/src/chart/gex/`, `data/src/persistence/`,
   `data/benches/e2e_replay.rs`, `.github/workflows/refactor-ci.yml`); upstream
   does not conflict with these paths today.
4. Re-run the quality gate after any upstream merge, including default-features
   and all-features checks, workspace tests, doctests and both indicator source
   validations.
