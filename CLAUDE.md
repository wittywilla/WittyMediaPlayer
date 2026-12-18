# Notes for Claude

@RELEASE-CHANNELS.md
@MODULARITY.md

## What this is

WittyMediaPlayer is one Rust workspace (`crates/`), edition 2024, toolchain in `rust-toolchain.toml`. There is no Qt, C++,
CMake or Go in it, and CI's "rust-only" job fails if one comes back. [DESIGN.md](DESIGN.md) says how the parts fit and
[docs/RUST-PORT.md](docs/RUST-PORT.md) records the decisions.

## Crates

`wittymediaplayer` (window, command line), `wmp-core` (settings, themes, keys, menus, subtitles, shaders), `wmp-engine`
(discs, imaging, CD, SDUI pages), `wmp-media` (FFmpeg, audio, libVLC, encoders), `wmp-visual` (visualizer),
`wmp-updater` (the only crate with network code), `wmp-uninstall`.

## Build and test

```bash
export FFMPEG_DIR=/opt/homebrew/opt/ffmpeg     # the folder with include/ and lib/ of FFmpeg 8's dev libraries
export CARGO_TARGET_DIR=<a folder on the dev volume>
cargo test -p wmp-core                          # one crate; or: bash scripts/test.sh for the workspace
cargo clippy --workspace --all-targets -- -D warnings
```

Packages come from CI (`.github/workflows/release.yml`) using `scripts/build-{windows,linux,macos}.sh`.

## Rules

- No sound in tests: use the null sink. Never open a real audio device.
- No network code outside `wmp-updater`; tests check it. Nothing decrypts or unlocks a disc, and scrambled discs are refused.
- No copyrighted media, brand or competitor names in code, comments, tests or docs.
- Low-end machines matter: no busy loops, idle near zero, small memory.
- Keep old-code comments as `// Was: <file>:<name>` above a test that replaces an old one.
- Themes are copied from WittyMediaServer by `scripts/sync-themes.sh`; never edit `crates/wmp-core/themes` by hand.
