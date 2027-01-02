# Development setup

Install Git and [rustup](https://rustup.rs/). The repository's [toolchain file](../../rust-toolchain.toml) selects Rust, rustfmt and Clippy.

| Platform | Build prerequisites |
| --- | --- |
| Debian or Ubuntu | `build-essential pkg-config libasound2-dev` |
| Arch Linux | `base-devel alsa-lib` |
| Fedora | `gcc make alsa-lib-devel` |
| macOS | Xcode Command Line Tools |
| Windows | Rust MSVC toolchain and Visual Studio C++ Build Tools, including a Windows SDK |

```sh
git clone https://github.com/Niketion/flowdepth.git
cd flowdepth
rustup show
cargo build --locked
```

The executable is `target/debug/flowsurface` or `target/debug/flowsurface.exe`. Run the [quality gate](testing.md) before publishing a change. For an explicitly authorized desktop run, set `FLOWSURFACE_DATA_PATH` to an isolated directory and launch the executable built from the intended revision. For optional semantic navigation, follow [agent tooling](agent-tooling.md).
