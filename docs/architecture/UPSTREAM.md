# Upstream Merge Simulation and Compatibility Report

Status: Milestone 7B read-only simulation. Evaluated code revision: `7b2ce01`
(the following documentation commit adds only files under `docs/architecture/`).

## References and method

| Ref | Commit | Date | Role |
| --- | --- | --- | --- |
| Baseline | `931e6bd` | 2026-11-03 | Branch point before M1 |
| Upstream | `upstream/main` = `50c06ca` | 2026-10-27 | Sync target |
| Merge base | `c1388d4` | — | Common ancestor |
| Refactored code | `7b2ce01` | 2026-12-23 | Last code commit before M7B docs |

Commands were run without a checkout, merge commit or index change:

```sh
git merge-tree --write-tree --name-only 931e6bd upstream/main
git merge-tree --write-tree --name-only 7b2ce01 upstream/main
```

`git merge-tree --write-tree` writes only tree objects to the Git object store.
The working tree stayed clean (checked with `git status --short`).

## Conflict comparison

| Run | Merge tree OID | Exit | Total conflicts | Content | Add/add | Modify/delete |
| --- | --- | --- | --- | --- | --- | --- |
| Before (`931e6bd`) | `3b2cd337bedbf562892c4c9571b30f66ecfc5a71` | 1 | 61 | 37 | 4 | 20 |
| After (`7b2ce01`) | `7ef1b179f868ee4da76bd9104a7511030a3bdf83` | 1 | 62 | 38 | 4 | 20 |

Delta:

- **Added:** `data/src/lib.rs` (`CONFLICT (content)`).
- **Removed:** none.
- All 61 baseline conflict paths remain in the after set; the rest of the
  conflict set is identical.

The exit code is 1 in both runs because the baseline already has 61 conflicts
with `upstream/main`. This simulation measures the conflict delta; it does not
claim a conflict-free upstream merge.

### Why `data/src/lib.rs` is the one added conflict

At the baseline, `data/src/lib.rs` was a 1,787-line file that mixed exports with
persistence code, and the upstream side auto-merged with it. M3 moved
saved-state persistence, migration/sanitization and cleanup into
`data/src/persistence/` and reduced `data/src/lib.rs` to a 29-line public facade
and re-export list. Upstream also changes `data/src/lib.rs`, so the merge now
reports a content conflict in that facade.

This is the intended seam cost. Resolution rule: take the upstream module and
feature additions, keep `mod persistence;` and the `pub use persistence::{...}`
block, then keep the existing public `data::*` re-exports intact. No persisted
format or downstream import path changes.

## Compatibility and invariants

| Check | Command | Result |
| --- | --- | --- |
| Lockfile | `git diff 931e6bd..HEAD -- Cargo.lock` | Empty (zero churn) |
| Indicator engine | `git diff 931e6bd..HEAD -- indicator-engine/` | Empty (zero drift) |

`indicator-engine` remains upstream-shared and unchanged. No dependency was
added, removed or updated.

### Preserved public surfaces and formats

| Surface / artifact | Contract preserved |
| --- | --- |
| Public crate APIs | `exchange` exports, `data` root re-exports (`State`, `Layouts`, `Dashboard`, `Layout`, `Pane`, persistence helpers), `data::chart::gex` public items, and existing binary module paths stay compatible |
| `saved-state.json` | Saved-state v1 (`CURRENT_SAVED_STATE_VERSION = 1`), `SAVED_STATE_PATH = "saved-state.json"`, atomic temp+rename writes, rolling/timestamped backups and sanitization/migration on load |
| `market_data/cache/market.redb` | Schema 3, magic `FSCACHE1`, existing table definitions (`klines_v1`, `trades_v1`, `open_interest_v1`, `bubble_summaries_v2`, GEX history/proxy tables, Derive maker trades), semantic validation and corrupt-database quarantine |
| `gex_option_chain_v1.json` | Schema 1 JSON snapshot cache, atomic temp+rename writer, corrupt-file handling; `Arc<RawOptionChainSnapshot>` serializes with the same JSON schema |
| `FLOWSURFACE_DATA_PATH` | `data::data_path` still checks this variable first and joins the requested file name; otherwise uses the platform data directory under `flowsurface/` |
| `indicators/sources` | Catalog and bundled indicator sources are unchanged and validated by the two `flowsurface-indicator test` quality-gate commands |

## Remaining merge considerations

1. Resolve the 61 pre-existing conflicts first; most are in upstream-shared
   files that this refactoring did not move or rewrite. The after-run adds only
   `data/src/lib.rs`.
2. Re-apply Flowdepth seams in shared files instead of copying whole files:
   `Event` variants, `Pane` variants, indicator catalog entries and
   saved-state v1 compatibility.
3. Keep added Flowdepth modules in place (`src/app/`, `src/connector/gex/`,
   `src/chart/kline/overlay/`, `src/screen/dashboard/{stream_index,streams}.rs`,
   `data/src/chart/gex/`, `data/src/persistence/`); upstream does not conflict
   with these paths today.
4. Re-run the quality gate after any upstream merge, including default-features
   and all-features checks, workspace tests, doctests and both indicator source
   validations.
5. Upstream `KlineChart` rewrite features (presets, catalog browser, multi-ticker
   Time and Sales, shader heatmap studies) are not ported here and remain a
   post-M7 sync item listed in [ROADMAP.md](ROADMAP.md).
