# WittyMediaPlayer

WittyMediaPlayer is a desktop player for video, audio, DVDs and Blu-rays, with the disc's own menus. It works from a drive, a disc image or a folder, and needs no server and no account.

It is a standalone Rust program, not a module: it needs no [WittyMediaServer](https://github.com/wittywilla/WittyMediaServer). It shares that project's disc engines.

Its Rust version is being made. It is untested, so do not rely on it yet.

Discs protected with CSS or AACS are refused before anything is written. Nothing is decrypted.

## Licence

GNU General Public License v3.0 or later. See [LICENSE](LICENSE) and [NOTICE](NOTICE). The libraries it is built on are listed in [docs/LICENSES.md](docs/LICENSES.md).
