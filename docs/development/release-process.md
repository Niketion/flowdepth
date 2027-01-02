# Release process

Use `develop` for integration and `main` for the official release baseline. CI validates both branches. A push or pull request runs checks. A maintainer explicitly dispatches the [Release workflow](../../.github/workflows/release.yml) on `main` to publish a version.

## Prepare a candidate

1. Set the authoritative version in root `[workspace.package]`. Sync workspace path dependency requirements and `Cargo.lock`.
2. Run the [quality gate](testing.md). Review version classification, platform asset names and saved-state impact.
3. Promote the approved commit to `main` and confirm cross-platform CI. Check that the intended version tag is unused and that the release content and source commit have maintainer approval.

## Publish an approved version

1. Open **Actions > Release > Run workflow** and select `main`. Enter the exact Cargo version, such as `1.0.0-rc1`. The dispatch fails if the input differs from Cargo or the tag or release already exists.
2. Wait for the quality gate and the Windows, Linux and macOS package jobs. The workflow builds the dispatch commit, then derives and publishes the versioned tag and release after all required jobs succeed.
3. Verify that the tag points to the dispatch commit, that the release has all three platform assets, and that GitHub marks a release candidate such as `v1.0.0-rc1` as a prerelease. A final version such as `v1.0.0` is stable.

For the authorized RC release, the equivalent CLI dispatch is:

```sh
gh workflow run release.yml --repo Niketion/flowdepth --ref main -f version=1.0.0-rc1
```

The planned candidate is `1.0.0-rc1`. The branch consolidation itself does not publish it. Historical `develop-<commit>` assets remain available from the release history. The automatic integration-branch publishing job is retired.

[`APP_VERSION`](../../src/version.rs) comes from Cargo. [`InstalledBuild`](../../src/update.rs) determines the installed channel from version and build metadata. Stable builds skip prereleases. Release candidates can advance to a newer versioned GitHub prerelease or a newer stable release. A stable version ranks above its own release candidates. Historical develop builds retain commit-based checks. An unlisted local develop commit is not ordered against those old artifacts. Local builds carry source metadata when available. Source-tag-only notices and releases without a compatible asset link to GitHub.
