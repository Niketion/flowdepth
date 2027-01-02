# Rust navigation for coding agents

The optional [zeenix/rust-analyzer-mcp server](https://github.com/zeenix/rust-analyzer-mcp) exposes rust-analyzer over MCP stdio. It runs outside FlowDepth and does not change application dependencies or the workspace lockfile.

From the repository root, install the component for the workspace toolchain and install the server on a toolchain compatible with its published crate.

```sh
rustup component add rust-analyzer
rust-analyzer --version
cargo install --locked rust-analyzer-mcp
rust-analyzer-mcp --help
```

Open the repository root in an MCP client that trusts the checkout. The server takes an optional project directory and otherwise relies on its working directory. Launch it from the workspace root or pass the absolute workspace path in the client configuration. The client must be able to find both binaries on `PATH`.

For Claude Code, the repository provides [`.mcp.json`](../../.mcp.json) with `mcpServers`. For Codex, it provides [`.codex/config.toml`](../../.codex/config.toml) with `mcp_servers`, loaded in a trusted project. If your client skips project configuration, register `rust-analyzer-mcp` as a stdio server with the workspace as its working directory. See the [Codex MCP configuration guide](https://developers.openai.com/codex/mcp/).

Verify the initial handshake and tool listing in the client. Check indexing by requesting `rust_analyzer_symbols` on `src/main.rs`, then following a definition from the desktop crate into a workspace member. Initialization can complete before indexing and diagnostics are ready. If the definition call returns no locations while indexing, wait for the workspace to settle. On Codex, `codex mcp get rust-analyzer` confirms whether the project entry loaded.

| Need | Use |
| --- | --- |
| Discover symbols in a file | `rust_analyzer_symbols` |
| Jump to a definition or find references | `rust_analyzer_definition`, `rust_analyzer_references` |
| Inspect type or documentation | `rust_analyzer_hover` |
| Inspect Rust diagnostics | `rust_analyzer_diagnostics` or `rust_analyzer_workspace_diagnostics` when advertised |
| Rename or inspect available edits | `rust_analyzer_rename` and `rust_analyzer_code_actions` when advertised. Review the resulting edits. |

Use the [codebase map](codebase-map.md) before indexing a broad subsystem. Check the advertised tool list for any implementation search capability. If unavailable, find candidate `impl` blocks with `rg` and verify their types and usages semantically. Use text search directly for configuration, Markdown, non-Rust assets and literal strings. Use targeted source reads when the index is unavailable.

If definitions remain unresolved, check the project root. With server 0.4.0, `rust_analyzer_set_workspace` accepts a `workspace_path`. Use the root containing the workspace Cargo manifest. Run `cargo metadata --locked --no-deps --format-version 1`, confirm the selected toolchain has rust-analyzer, and let Cargo restore missing dependencies. Restart the client after configuration changes. The server accepts `--all-features` or `--features` if you need feature-gated code. Check installed-version options with `--help`.
