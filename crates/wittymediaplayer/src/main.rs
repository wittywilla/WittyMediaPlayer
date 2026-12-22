#![cfg_attr(windows, windows_subsystem = "windows")]
//! WittyMediaPlayer: plays files, DVDs, Blu-rays and audio CDs, with no server.

mod app;
mod bdj;
mod cd;
mod chrome;
mod cli;
mod dialogs;
mod disc;
mod iconpic;
mod keys;
mod look;
mod pages;
mod playback;
mod remote;
mod selftest;
mod sheets;
mod thumbs;
mod updates;
mod work;

#[cfg(test)]
mod cd_tests;
#[cfg(test)]
mod disc_tests;
#[cfg(test)]
mod tests;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if let Some(code) = cli::run(&args) {
        std::process::exit(code);
    }
    let path = args.into_iter().next();
    let options = app::window_options(&wmp_core::settings::Settings::load_default());
    let ran = witty_shell::run("WittyMediaPlayer", options, move |waker| {
        Box::new(app::Player::new(waker, path))
    });
    // The drive helper goes with the player.
    wmp_engine::drives::shutdown();
    if let Err(why) = ran {
        eprintln!("WittyMediaPlayer couldn't open its window: {why}");
        std::process::exit(1);
    }
}
