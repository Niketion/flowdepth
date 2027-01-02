> Open pull requests against `develop`. `main` is the official release baseline and receives release-ready commits. Release tags use `v` plus the Cargo version, for example `v1.0.0-rc1` (prerelease) or `v1.0.0` (stable).

## Description

Describe the change and its user-visible effect.

## Motivation

Explain the problem or need. Link related issues where applicable.

## Type of change

- [ ] Bug fix
- [ ] Feature
- [ ] Documentation
- [ ] Refactor or maintenance

## Checks performed

CI runs the full quality gate on Linux, Windows and macOS for pull requests targeting `develop` or `main`.

- [ ] `cargo fmt --all -- --check`
- [ ] Default-features and all-features `cargo check`, Clippy and workspace tests with `--locked` and `RUSTFLAGS=-D warnings`
- [ ] Doctests with default and all features
- [ ] Indicator catalog validation for the core and catalog namespaces
- [ ] Relevant manual testing described below

Manual testing notes:

## UI evidence

Add before/after screenshots for UI changes, or write `Not applicable`.

## AI assistance

AI-assisted development is welcome, but you must explicitly disclose when submitted code was developed with AI assistance. State whether AI was used and briefly describe the assisted parts, or write `None` if no AI assistance was used.

## Compatibility and data impact

Describe any effect on saved layouts, migrations, cached market data, data downloads, or recovery behavior. Write `None` when there is no effect.
