# Notes for Claude

- Work on the one branch `testing`. No feature branches, no other pull requests.
- Compile on the laptop: inside the clone, `export FFMPEG_DIR=~/.wittymediaplayer-toolchain-unix/ffmpeg-min;` first, then `/Volumes/WittyDev2/shared/lap 'cargo check --workspace --all-targets'`.
- One Cargo workspace in Rust (`crates/`). No Qt, C++, CMake or Go in it; CI's "rust-only" job fails if one comes back.
- No sound in tests: use the null sink. Never open a real audio device.
- No network code outside `wittymediaplayer-updater`; tests check it. Nothing decrypts or unlocks a disc, and scrambled discs are refused.
- No copyrighted media, brand or competitor names in code, comments, tests or docs.
- Low-end machines matter: no busy loops, idle near zero, small memory.
- Themes are copied from WittyMediaServer by `scripts/sync-themes.sh`; never edit `crates/wmp-core/themes` by hand.
- Keep repositories and build folders on STUFF, never on the Mac's own disk.
