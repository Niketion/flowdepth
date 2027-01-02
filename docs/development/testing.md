# Testing

Run targeted checks while developing. Before publishing a PR or a code update to it, run the full [CI quality gate](../../.github/workflows/develop-ci.yml) from the repository root with the pinned Rust toolchain. Set `RUSTFLAGS=-D warnings` in the active shell.

```sh
cargo fmt --all -- --check
cargo check --workspace --all-targets --locked
cargo check --workspace --all-targets --all-features --locked
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo clippy --workspace --all-targets --all-features --locked -- -D warnings
cargo test --workspace --all-targets --locked
cargo test --workspace --all-targets --all-features --locked
cargo test --workspace --doc --locked
cargo test --workspace --doc --all-features --locked
cargo run --locked -p flowsurface-indicator-engine --bin flowsurface-indicator -- test data/indicators/sources --namespace core
cargo run --locked -p flowsurface-indicator-engine --bin flowsurface-indicator -- test indicators/sources --namespace catalog
```

[Workspace architecture tests](../../tests/workspace_architecture.rs) exercise dependency and facade boundaries. Locate subsystem tests through the [codebase map](codebase-map.md). Add coverage when a change can regress an existing behavior, including legacy state or an asynchronous failure path.

For changes to release build metadata, exercise the standalone build-script tests with `rustc --edition 2024 --test build.rs -o target/flowdepth-build-metadata-tests.exe` and run the resulting test executable.

Record the tested commit, platform and command results. Keep automated validation, visual evidence, manual desktop testing and live API checks identifiable. An authorized GUI run uses an isolated data path. [Benchmarking](benchmarking.md) covers replay and soak checks.
