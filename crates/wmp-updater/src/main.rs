//! wittymediaplayer-updater looks for and installs newer versions of WittyMediaPlayer's disc modules. It's the
//! only part of the player with network code, and it runs only when the viewer asks. Everything it fetches has
//! to carry the project's signature (checked by `wmp_engine::modupdate`, which has no network code itself).
//!
//! ```text
//! wittymediaplayer-updater --check [--channel nightly|alpha|beta|stable]
//! wittymediaplayer-updater --cd-lookup <disc id> <toc> <tracks>
//! wittymediaplayer-updater --cd-cover <release id>
//! wittymediaplayer-updater --cd-copies <AccurateRip's path> <the CUETools database's path>
//! ```
//!
//! It looks CDs up in MusicBrainz only when asked, and in the databases of other people's copies only when the viewer
//! has turned that on, sending only the disc's table of contents.

mod cdlookup;

use base64::Engine as _;
use serde_json::{Value, json};
use std::io::Write;
use std::process::ExitCode;
use std::time::Duration;
use wmp_engine::cd::ripsum;
use wmp_engine::modupdate::{self, Checker, Fetch};

/// The player's version.
const CURRENT: &str = match option_env!("WMP_HOST_VERSION") {
    Some(v) => v,
    None => env!("CARGO_PKG_VERSION"),
};

const MAX_REDIRECTS: usize = 5;

/// Which addresses a request may go to, and follow redirects to.
#[derive(Clone, Copy)]
enum Where {
    /// Modules come from GitHub only.
    Modules,
    /// Lookups go to MusicBrainz and the Cover Art Archive, which hands covers on to the Internet Archive.
    Lookups,
    /// Checksums of other people's copies come from AccurateRip and the CUETools database.
    Copies,
}

impl Where {
    fn ok(self, url: &str) -> bool {
        match self {
            Where::Modules => modupdate::allowed(url),
            Where::Copies => ripsum::VERIFY_HOSTS.iter().any(|h| {
                url.strip_prefix("https://")
                    .and_then(|u| u.strip_prefix(h))
                    .is_some_and(|rest| rest.starts_with('/'))
            }),
            Where::Lookups => {
                let Some(rest) = url.strip_prefix("https://") else {
                    return false;
                };
                let host = rest.split(['/', '?', '#']).next().unwrap_or("");
                !host.contains(['@', '\\', ' ']) && {
                    let host = host.split(':').next().unwrap_or("").to_ascii_lowercase();
                    ["musicbrainz.org", "coverartarchive.org", "archive.org"]
                        .iter()
                        .any(|d| host == *d || host.ends_with(&format!(".{d}")))
                }
            }
        }
    }
}

/// The one place bytes come off the network: HTTPS only, and every redirect checked against the same list.
struct Net {
    agent: ureq::Agent,
    allowed: Where,
}

impl Net {
    fn new(allowed: Where, timeout: Duration) -> Net {
        let agent: ureq::Agent = ureq::Agent::config_builder()
            .https_only(true)
            .max_redirects(0)
            .http_status_as_error(false)
            .timeout_global(Some(timeout))
            .build()
            .into();
        Net { agent, allowed }
    }

    fn fetch(
        &self,
        url: &str,
        accept: Option<&str>,
        agent: &str,
        limit: u64,
    ) -> Result<(u16, Vec<u8>), String> {
        let mut url = url.to_string();
        for _ in 0..=MAX_REDIRECTS {
            if !self.allowed.ok(&url) {
                return Err("that download goes somewhere it shouldn't".into());
            }
            let mut req = self.agent.get(&url).header("User-Agent", agent);
            if let Some(a) = accept {
                req = req.header("Accept", a);
            }
            let mut res = req.call().map_err(|e| e.to_string())?;
            let status = res.status().as_u16();
            if matches!(status, 301 | 302 | 303 | 307 | 308) {
                let Some(next) = res.headers().get("Location").and_then(|v| v.to_str().ok()) else {
                    return Err("that download goes somewhere it shouldn't".into());
                };
                url = next.to_string();
                continue;
            }
            let body = res
                .body_mut()
                .with_config()
                .limit(limit)
                .read_to_vec()
                .map_err(|e| e.to_string())?;
            return Ok((status, body));
        }
        Err("that download goes somewhere it shouldn't".into())
    }
}

impl Fetch for Net {
    fn get(&self, url: &str, limit: u64) -> Result<Vec<u8>, String> {
        let (status, body) = self.fetch(url, None, "WittyMediaPlayer", limit)?;
        if status != 200 {
            return Err(format!("GitHub answered {status}"));
        }
        Ok(body)
    }
}

impl cdlookup::Http for Net {
    fn get(
        &self,
        url: &str,
        accept: &str,
        user_agent: &str,
        limit: u64,
    ) -> Result<(u16, Vec<u8>), String> {
        self.fetch(url, Some(accept), user_agent, limit)
    }
}

fn say(v: &Value) {
    let mut out = std::io::stdout().lock();
    let _ = writeln!(out, "{v}");
}

fn fail(msg: impl std::fmt::Display) -> ExitCode {
    say(&json!({"error": msg.to_string()}));
    ExitCode::FAILURE
}

/// Looks for a newer player on its channel or a steadier one. The window passes its channel; without one, the
/// running version's own channel is used, so a stable player never sees a pre-release.
fn check(channel: Option<modupdate::Channel>) -> ExitCode {
    let mut c = Checker::new(Net::new(Where::Modules, Duration::from_secs(60)));
    c.channel = channel;
    say(&serde_json::to_value(c.check(CURRENT)).unwrap_or(Value::Null));
    ExitCode::SUCCESS
}

fn run(args: &[String]) -> ExitCode {
    match args.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        ["--check"] => check(None),
        ["--check", "--channel", name] => match modupdate::Channel::parse(name) {
            Some(channel) => check(Some(channel)),
            None => fail(format!(
                "{name} isn't a release channel: nightly, alpha, beta or stable"
            )),
        },
        ["--cd-lookup", disc, toc, tracks] => {
            let net = Net::new(Where::Lookups, Duration::from_secs(30));
            match cdlookup::lookup(&net, cdlookup::BASE, disc, toc, tracks.parse().unwrap_or(0)) {
                Ok(found) => {
                    say(&json!({"matches": found}));
                    ExitCode::SUCCESS
                }
                Err(e) => fail(e),
            }
        }
        ["--cd-cover", release] => {
            let net = Net::new(Where::Lookups, Duration::from_secs(30));
            match cdlookup::cover(&net, cdlookup::COVER_BASE, release) {
                Ok(b) => {
                    say(&json!({"cover": base64::engine::general_purpose::STANDARD.encode(b)}));
                    ExitCode::SUCCESS
                }
                Err(e) => fail(e),
            }
        }
        ["--cd-copies", accurate_rip, ctdb] => {
            let net = Net::new(Where::Copies, Duration::from_secs(30));
            match cdlookup::copies(&net, accurate_rip, ctdb) {
                Ok(answers) => {
                    let answers = answers.map(|a| match a {
                        Ok(Some(b)) => {
                            json!({"body": base64::engine::general_purpose::STANDARD.encode(b)})
                        }
                        Ok(None) => json!({}),
                        Err(e) => json!({"error": e}),
                    });
                    say(&json!({"answers": answers}));
                    ExitCode::SUCCESS
                }
                Err(e) => fail(e),
            }
        }
        _ => {
            eprintln!(
                "wittymediaplayer-updater --check [--channel <name>] | --cd-lookup <disc id> <toc> <tracks> | --cd-cover <release id> | --cd-copies <path> <path>"
            );
            ExitCode::from(2)
        }
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    run(&args)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn redirects_stay_on_the_list() {
        assert!(Where::Modules.ok("https://objects.githubusercontent.com/x"));
        assert!(
            !Where::Modules.ok("https://example.com/x")
                && !Where::Modules.ok("http://github.com/x")
        );
        assert!(
            Where::Lookups.ok("https://musicbrainz.org/ws/2/x")
                && Where::Lookups.ok("https://ia800000.us.archive.org/x.jpg")
        );
        assert!(
            Where::Copies.ok("https://www.accuraterip.com/x")
                && Where::Copies.ok("https://db.cue.tools/x")
                && !Where::Copies.ok("http://db.cue.tools/x")
                && !Where::Copies.ok("https://db.cue.tools.evil.example/x")
                && !Where::Copies.ok("https://musicbrainz.org/x")
        );
        assert!(
            !Where::Lookups.ok("https://archive.org.evil.example/x")
                && !Where::Lookups.ok("https://musicbrainz.org@evil.example/")
                && !Where::Lookups.ok("http://musicbrainz.org/")
        );
    }
}
