#![cfg_attr(windows, windows_subsystem = "windows")]
//! WittyMediaPlayer: plays files, DVDs, Blu-rays and audio CDs, with no server.

mod app;
mod bdj;
mod cd;
mod choices;
mod chrome;
mod cli;
mod credits;
mod desktop;
mod dialogs;
mod disc;
mod drops;
mod iconpic;
mod keys;
mod letters;
mod look;
mod moving;
mod music;
mod pages;
mod playback;
mod remote;
mod selftest;
mod sheets;
mod startcheck;
mod thumbs;
mod troubles;
mod updates;
mod visuals;
mod watching;
mod work;

#[cfg(test)]
mod cd_tests;
#[cfg(test)]
mod disc_tests;
#[cfg(test)]
mod tests;

fn main() {
    let args: Vec<String> = std::env::args_os()
        .skip(1)
        .map(|arg| arg.to_string_lossy().into_owned())
        .collect();
    if let Some(code) = cli::run(&args) {
        std::process::exit(code);
    }
    let files = witty_shell::arguments();
    if handed_over(&files) {
        return;
    }
    // What was named and isn't there. The shell gives the window what is.
    let missing = args
        .into_iter()
        .find(|arg| files.is_empty() && !arg.starts_with('-'));
    let options = app::window_options(&wmp_core::settings::Settings::load_default());
    let ran = witty_shell::run("WittyMediaPlayer", options, move |waker| {
        let mut player = app::Player::new(waker);
        if let Some(name) = missing {
            player.not_there(&name);
        }
        Box::new(player)
    });
    // The drive helper goes with the player.
    wmp_engine::drives::shutdown();
    if let Err(why) = ran {
        eprintln!("WittyMediaPlayer couldn't open its window: {why}");
        std::process::exit(1);
    }
}

/// Whether the player runs already and opens these in its window. macOS sees to that itself.
#[cfg(any(windows, target_os = "linux"))]
fn handed_over(files: &[std::path::PathBuf]) -> bool {
    let folder = wmp_core::theme::settings_dir();
    if let Err(why) = std::fs::create_dir_all(&folder) {
        log::warn!("the settings folder can't be made: {why}");
        return false;
    }
    let files: Vec<String> = files.iter().map(|f| witty_shell::address(f)).collect();
    #[cfg(windows)]
    let_the_other_come_forward();
    witty_shell::handed_over(&folder, &files, witty_shell::opened)
}

/// Windows lets only the program a person just started come to the front; this passes that on to the player
/// that runs already, so its window can. It does nothing when this start wasn't the person's.
#[cfg(windows)]
fn let_the_other_come_forward() {
    #[link(name = "user32")]
    unsafe extern "system" {
        fn AllowSetForegroundWindow(process: u32) -> i32;
    }
    const ASFW_ANY: u32 = u32::MAX;
    // SAFETY: the call takes a number and has no pointers.
    unsafe {
        AllowSetForegroundWindow(ASFW_ANY);
    }
}

#[cfg(not(any(windows, target_os = "linux")))]
fn handed_over(_files: &[std::path::PathBuf]) -> bool {
    false
}
