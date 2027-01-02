# Contributing to FlowDepth

Start with the [development setup](docs/development/setup.md), [codebase map](docs/development/codebase-map.md) and [repository engineering contract](AGENTS.md). Follow the [Code of Conduct](CODE_OF_CONDUCT.md).

## Changes and pull requests

Use a dedicated branch and target `develop` unless a maintainer requests a different base. `main` is the official branch. Use `type(scope): imperative message` for commits and PR titles. Follow the [PR template](.github/PULL_REQUEST_TEMPLATE.md) and describe the problem, resulting behavior, validation and compatibility impact.

Run the [quality gate](docs/development/testing.md) before publishing a PR or a code update to it. For changes to layouts, cache or market data, include relevant migration, coverage or reconnect validation. Report failed and unavailable checks. Launch the desktop application only with explicit authorization when working as an agent. Record the tested build, OS and isolated data path for any manual run.

Disclose any AI-assisted development in the PR description and describe which parts used it. Contributors remain responsible for reviewing and validating the submitted work.

## Data and licenses

Keep proprietary market data, licensed datasets, private configuration, credentials, API keys and signing material out of commits. Use small synthetic or redistributable fixtures. Record source and licenses where applicable.

By contributing, you agree to distribute your contribution under the repository's [GPL-3.0-or-later license](LICENSE). Keep applicable component and third-party notices. See [brand usage and notices](docs/brand/README.md#usage-and-notices).

Use the [upstream integration guide](docs/development/upstream-integration.md) for sync work and the [release process](docs/development/release-process.md) for authorized release operations.
