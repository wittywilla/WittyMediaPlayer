#![cfg_attr(windows, windows_subsystem = "windows")]
//! WittyMediaPlayer: plays files, DVDs, Blu-rays and audio CDs, with no server.

mod cli;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if let Some(code) = cli::run(&args) {
        std::process::exit(code);
    }
    eprintln!("The window is not built yet in this branch.\n{}", cli::USAGE);
    std::process::exit(2);
}
