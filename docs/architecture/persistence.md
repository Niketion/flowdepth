# Persistence and compatibility

| Data | Owner and entry point |
| --- | --- |
| App settings, workspaces, update preferences and window specs | [`data::config::state::State`](../../data/src/config/state.rs), read and written in [`state_io.rs`](../../data/src/persistence/state_io.rs) |
| Translation between saved and live layouts | [`load_saved_state` and `saved_state_from_config`](../../src/layout.rs), [`SaveStateContext`](../../src/app/persistence.rs) |
| Portable workspace templates | [`export_template` and `import_template`](../../src/layout.rs) |
| Market cache | [`MarketDataCache` database code](../../cache/src/database.rs) and [codec](../../cache/src/codec.rs) |
| Options snapshots | [GEX persistence](../../gex/src/persistence.rs) over [cache GEX datasets](../../cache/src/gex.rs) |
| Proxy and other configuration secrets | [Configuration auth module](../../data/src/config/auth.rs) |

[`data_path`](../../data/src/persistence/cleanup.rs) resolves per-user storage and honors `FLOWSURFACE_DATA_PATH`. The app writes `saved-state.json` through the atomic save path, with rolling backup handling. Loading distinguishes missing, migrated, corrupt and incompatible data. Review the [migration code](../../data/src/persistence/migration.rs) before changing required fields, enum encodings, workspace market context or defaults. Reserve a version bump for a deliberate format change with explicit handling and representative legacy fixtures.

Template import validates its wrapper and pane content independently of saved-state recovery. A cache entry describes a dataset, encoded data and coverage. The redb database at `market_data/cache/market.redb` can quarantine a failed database during initialization. Cache job submission, flush and shutdown are in [`cache/src/lib.rs`](../../cache/src/lib.rs). Preserve the distinction between cache invalidation and user configuration recovery.

Test changes against the [saved-state suite](../../data/src/persistence/tests.rs), layout tests beside the template functions, and [cache tests](../../cache/src/tests.rs). Avoid real credentials and user storage in fixtures or manual validation.
