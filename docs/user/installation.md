# Installation

Choose a package from [GitHub Releases](https://github.com/Niketion/flowdepth/releases). The release workflow is designed to build the following artifacts. Available assets depend on the release.

| Platform | Artifact | Launch |
| --- | --- | --- |
| Windows x64 | `flowsurface-x86_64-windows.zip` | Extract and run `flowsurface.exe`. |
| Linux x64 | `flowsurface-x86_64-linux.tar.gz` | Extract and run `bin/flowsurface` inside the extracted package. |
| macOS Intel and Apple Silicon | `flowsurface-universal-macos.tar.gz` | Extract and run `flowsurface`. |
| Checksums | `SHA256SUMS.txt` | Verify archive SHA-256 digests before running. |

Check the release notes for signing and platform-specific requirements. For source builds, see [development setup](../development/setup.md). Before upgrading, make a copy of the active [data directory](../architecture/persistence.md), including `saved-state.json` if you want to retain layouts and settings.
