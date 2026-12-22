//! Looking for a newer player. The updater program does the looking (it is the only part of the player with network
//! code); the window runs it only when the viewer asks, or at start when they turned that on, and shows what it found.

use std::time::Duration;
use wmp_core::later;
use wmp_core::say;
use wmp_core::words::tr;

use serde_json::Value;
use wmp_engine::modupdate::Channel;
use wmp_engine::pages::PlayerUpdate;

use crate::app::Player;
use crate::work::{Done, run_updater};

/// What is said when the updater isn't there to ask.
pub const MISSING_FOR_UPDATES: &str =
    later!("The updater program wasn't found, so this player can't look for updates.");
pub const MISSING_FOR_NAMES: &str = later!(
    "The updater program wasn't found, so this disc can't be looked up. You can still type the names in."
);

/// How long a look for updates may take.
const CHECK_LIMIT: Duration = Duration::from_secs(90);

/// The release channel of this build.
pub fn channel() -> Channel {
    Channel::of(env!("CARGO_PKG_VERSION"))
}

/// What the updater is asked: `--check --channel <this build's channel>`.
pub fn check_args() -> Vec<String> {
    vec![
        "--check".into(),
        "--channel".into(),
        channel().name().into(),
    ]
}

impl Player {
    /// Looks for a newer player in the background. `asked`: the viewer pressed the button, so the answer is shown
    /// whatever it is; at start, only a newer player is said.
    pub fn check_for_updates(&mut self, asked: bool) {
        let Some(updater) = self.updater.clone() else {
            if asked {
                self.pages.module_note = tr(MISSING_FOR_UPDATES).into();
                self.status(tr(MISSING_FOR_UPDATES));
            }
            return;
        };
        if self.checking {
            return;
        }
        self.checking = true;
        if asked {
            self.pages.module_note = tr("Looking for updates…").into();
        }
        let work = self.work.clone();
        std::thread::spawn(move || {
            work.post(Done::Update {
                asked,
                answer: run_updater(&updater, &check_args(), CHECK_LIMIT),
            })
        });
    }

    /// The updater's answer to a look for updates.
    pub(crate) fn updates_answer(&mut self, asked: bool, answer: Result<Value, String>) {
        self.checking = false;
        let version = env!("CARGO_PKG_VERSION");
        match answer {
            Ok(found) if found["newer"].as_bool().unwrap_or(false) => {
                let latest = found["latest"].as_str().unwrap_or_default().to_string();
                let url = found["url"].as_str().unwrap_or_default().to_string();
                self.pages.module_note =
                    say!("WittyMediaPlayer {latest} is ready: {url}", latest, url);
                self.pages.player_update = Some(PlayerUpdate {
                    version: latest.clone(),
                    url,
                });
                let words = say!(
                    "WittyMediaPlayer {latest} is ready. Settings, Updates opens its page.",
                    latest
                );
                if asked {
                    self.status(&words);
                } else {
                    self.show_notice(&words);
                }
            }
            Ok(found) => {
                self.pages.player_update = None;
                let note = found["note"].as_str().unwrap_or_default();
                if asked {
                    self.pages.module_note = if note.is_empty() {
                        say!("WittyMediaPlayer {version} is the newest version.", version)
                    } else {
                        note.to_string()
                    };
                    let words = self.pages.module_note.clone();
                    self.status(&words);
                }
            }
            Err(why) => {
                if asked {
                    self.pages.module_note = say!("Couldn't look for updates. {why}", why);
                    let words = self.pages.module_note.clone();
                    self.status(&words);
                }
            }
        }
        self.pages.changed();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_check_names_this_builds_channel() {
        let args = check_args();
        assert_eq!(args[..2], ["--check", "--channel"]);
        assert_eq!(
            Channel::parse(&args[2]),
            Some(channel()),
            "the updater can read the channel it is given"
        );
    }
}
