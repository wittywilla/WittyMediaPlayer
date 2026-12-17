//! WittyMediaPlayer's engine: what the Go helper did, now in the player's own process.
//!
//! Disc engines run on a worker thread under `catch_unwind` with a time limit ([`guard`]), so a hostile disc can't
//! take the window down. Nothing here has network code: `wmp-updater` is the only crate that does.

pub mod cd;
pub mod disc;
pub mod drives;
pub mod guard;
pub mod helper;
pub mod imaging;
pub mod modhost;
pub mod modupdate;
pub mod pages;
