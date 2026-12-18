# Licences

WittyMediaPlayer is GNU GPL v3.0 or later ([LICENSE](../LICENSE), [NOTICE](../NOTICE)). This page says what each part is
under and how the third-party licences are gathered.

## The workspace's crates

Every crate takes its licence from the workspace (`license.workspace = true` in its `Cargo.toml`), so one line in the root
`Cargo.toml` is the whole list for our own code.

| Crate | Licence |
|---|---|
| `wittymediaplayer` | GPL-3.0-or-later |
| `wmp-core` | GPL-3.0-or-later |
| `wmp-engine` | GPL-3.0-or-later |
| `wmp-media` | GPL-3.0-or-later |
| `wmp-visual` | GPL-3.0-or-later, with WittyVisualizer's effects under AGPL-3.0-or-later (below) |
| `wmp-updater` | GPL-3.0-or-later |
| `wmp-uninstall` | GPL-3.0-or-later |

## WittyVisualizer's effects: AGPL notice

The effect files and shaders in `crates/wmp-visual/effects` and `crates/wmp-visual/shaders` come from
[WittyVisualizer](https://github.com/wittywilla/WittyVisualizer), "developed by WittyWilla" as part of the WittyMediaServer
project, and are licensed under the GNU Affero General Public License v3.0 or later. Its notice is kept in
[`crates/wmp-visual/NOTICE-WittyVisualizer`](../crates/wmp-visual/NOTICE-WittyVisualizer): if you redistribute the player or
build on it, keep that attribution in a NOTICE file, in documentation, or in an About display. The disc libraries the
player links (WittyDVD, WittyBluray, WittyCD, WittyDisc, WittyModule) are AGPL-3.0-or-later too, as WittyMediaServer is.
The combined program is distributed under GPL-3.0-or-later with those parts' AGPL terms honoured; the source of every
release is public.

## Third-party licences

- **Rust crates.** `bash scripts/licenses.sh` prints every crate in `Cargo.lock` with its version, licence and where it
  comes from, as a Markdown table, using `cargo metadata --locked` only (nothing beyond crates.io, which `cargo fetch`
  already needs). `bash scripts/licenses.sh --check` fails if a crate has no licence or one outside the list the script
  names (open-source licences compatible with GPL-3.0-or-later). It is not a CI step: the workspace depends on git repositories (WittyMediaClient, WittyModule), so it needs GitHub as well as crates.io. A crate's own licence text travels in its
  source, which `cargo` keeps in the registry.
- **FFmpeg** (LGPL build, no GPL or non-free parts), and the codecs inside it (LAME, Opus, Vorbis, Ogg), zlib, and the
  GCC and mingw-w64 runtimes: [`licenses/THIRD-PARTY.txt`](../licenses/THIRD-PARTY.txt) gives each one's licence and source,
  and `licenses/` carries the full GPL, LGPL and AGPL texts. A copy of FFmpeg's source goes with each release.
- **VLC and libVLC** are never shipped; the player only loads them from the viewer's own installation (LGPL 2.1 or later).
