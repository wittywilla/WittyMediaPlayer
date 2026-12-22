//! WittyMediaPlayer's engine: discs, drives, copying and the pages about them.
//!
//! Disc engines run in a program of their own ([`remote`]), held down by the system and with a time limit on every
//! call ([`guard`]), so a hostile disc can't take the window down. Nothing here has network code: `wmp-updater` is the only crate that does.

pub mod cd;
pub mod disc;
pub mod drives;
pub mod guard;
pub mod helper;
pub mod imaging;
pub mod modupdate;
pub mod pages;
pub mod remote;
