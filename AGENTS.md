# FlowDepth engineering contract

Use **FlowDepth** for the product, **FlowDepth Obsidian** for the theme and **Neri** for the mascot. Keep `flowsurface` package, executable and compatibility identifiers. Write code, documentation and Git metadata in English. Use concise technical language and avoid em dashes.

## Work from the implementation

- Start with the [codebase map](docs/development/codebase-map.md) and the relevant [architecture guide](docs/architecture/README.md). Verify ownership, callers, invariants and test coverage in the source before changing behavior.
- Prefer indexed Rust symbols, definitions, references and types. Use [agent tooling](docs/development/agent-tooling.md) for setup and fallbacks. Use `rg` for literals, configuration, docs and assets.
- Work on a dedicated branch and preserve unrelated edits, including work in other checkouts. Keep changes scoped. Update maintained docs when behavior or contracts change.
- Use the pinned [Rust toolchain](rust-toolchain.toml), existing types and error handling. Keep Cargo.lock changes scoped to requested dependency or version changes. Use `cargo fmt` and address Clippy findings without weakening lints.

## Respect ownership and contracts

- The desktop crate owns orchestration and Iced state. `WorkspaceState` owns the active workspace, `Dashboard` owns panes and routing, and `TickerStore` owns canonical in-memory market series in its scope. Keep transport in `exchange`, persistence in `cache` and `data`, options coordination in `gex`, and script execution in `indicator-engine`. See [workspace boundaries](docs/architecture/workspace.md).
- Preserve market identity, units, ordering, coverage, deduplication and discontinuity semantics. Validate stale-result rejection and reconnect behavior when changing ingestion or subscriptions. See [market-data architecture](docs/architecture/market-data.md).
- Preserve saved-state and template compatibility. Use existing recovery, migration and atomic-write paths. Review cache format or key changes separately and keep credentials out of fixtures and logs. See [persistence](docs/architecture/persistence.md).
- Use theme tokens, canonical brand assets and motion preferences. Keep drawing and presentation out of shared data ownership. Preserve reduced-motion and disabled-motion behavior. See [rendering](docs/architecture/rendering.md) and the [brand guide](docs/brand/README.md).

## Validate and publish

- Run relevant locked checks during development and add regression coverage when it can demonstrate a bug or compatibility change. Run the full [quality gate](docs/development/testing.md) before publishing a PR or updating its code. Report failed, skipped and unavailable checks.
- GUI tests and desktop application runs are permitted when validating UI, rendering or runtime behavior. Build the intended revision, isolate `FLOWSURFACE_DATA_PATH` and report GUI observations separately from automated and live-data checks.
- Use `type(scope): imperative message` for commits and PR titles. Use the configured Git identity and preserve authorship and attribution. Follow the [PR template](.github/PULL_REQUEST_TEMPLATE.md) and disclose AI assistance in the PR description. Keep transcripts, prompts, agent artifacts and disclosure trailers out of Git metadata and staged changes.
- Target `develop` for integration. `main` is the official branch. Commit, push or update PRs within authorized scope. Merging and creating release tags or publishing releases require explicit authorization. Follow the [release process](docs/development/release-process.md).
