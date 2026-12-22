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

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use serde_json::{Value, json};
use std::io::Write;
use std::process::ExitCode;
use std::time::Duration;
use wittycd_lookup::{Client, HOSTS, Proxy, Query};
use wmp_engine::modupdate::{self, Checker, Fetch};

/// The player's version.
const CURRENT: &str = match option_env!("WMP_HOST_VERSION") {
    Some(v) => v,
    None => env!("CARGO_PKG_VERSION"),
};

const MAX_REDIRECTS: usize = 5;

/// What the services that know CDs are told of who asks.
fn cd_client() -> Client {
    let agent =
        format!("WittyMediaPlayer/{CURRENT} ( https://github.com/wittywilla/WittyMediaPlayer )");
    Client::new(agent, Proxy::Environment, HOSTS)
}

/// Fetches modules: HTTPS only, from GitHub only, and every redirect checked against the same list.
struct Net {
    agent: ureq::Agent,
}

impl Net {
    fn new(timeout: Duration) -> Net {
        let agent: ureq::Agent = ureq::Agent::config_builder()
            .https_only(true)
            .max_redirects(0)
            .http_status_as_error(false)
            .timeout_global(Some(timeout))
            .tls_config(
                ureq::tls::TlsConfig::builder()
                    .provider(ureq::tls::TlsProvider::Rustls)
                    .unversioned_rustls_crypto_provider(std::sync::Arc::new(
                        rustls::crypto::aws_lc_rs::default_provider(),
                    ))
                    .build(),
            )
            .build()
            .into();
        Net { agent }
    }

    fn fetch(&self, url: &str, limit: u64) -> Result<(u16, Vec<u8>), String> {
        let mut url = url.to_string();
        for _ in 0..=MAX_REDIRECTS {
            if !modupdate::allowed(&url) {
                return Err("that download goes somewhere it shouldn't".into());
            }
            let mut res = self
                .agent
                .get(&url)
                .header("User-Agent", "WittyMediaPlayer")
                .call()
                .map_err(|e| e.to_string())?;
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
        let (status, body) = self.fetch(url, limit)?;
        if status != 200 {
            return Err(format!("GitHub answered {status}"));
        }
        Ok(body)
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
    let mut c = Checker::new(Net::new(Duration::from_secs(60)));
    c.channel = channel;
    say(&serde_json::to_value(c.check(CURRENT)).unwrap_or(Value::Null));
    ExitCode::SUCCESS
}

fn answer(found: Result<Value, wittycd_lookup::Error>) -> ExitCode {
    match found {
        Ok(v) => {
            say(&v);
            ExitCode::SUCCESS
        }
        Err(e) => fail(e),
    }
}

/// The releases a disc could be.
fn names(
    client: &Client,
    disc: &str,
    toc: &str,
    tracks: usize,
) -> Result<Value, wittycd_lookup::Error> {
    let found = client.find(&Query::new(disc, toc, tracks)?, Duration::from_secs(10))?;
    Ok(json!({"matches": found}))
}

/// A release's front cover.
fn cover(client: &Client, release: &str) -> Result<Value, wittycd_lookup::Error> {
    let picture = client.cover(release, 500)?;
    Ok(json!({"cover": BASE64.encode(picture)}))
}

/// What the two databases of other people's copies answer. The window compares the checksums: none are sent.
fn copies(client: &Client, accurate_rip: &str, ctdb: &str) -> Result<Value, wittycd_lookup::Error> {
    let answers = client.copies_raw(accurate_rip, ctdb)?.map(|a| match a {
        Ok(Some(b)) => json!({"body": BASE64.encode(b)}),
        Ok(None) => json!({}),
        Err(e) => json!({"error": e}),
    });
    Ok(json!({"answers": answers}))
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
            answer(names(&cd_client(), disc, toc, tracks.parse().unwrap_or(0)))
        }
        ["--cd-cover", release] => answer(cover(&cd_client(), release)),
        ["--cd-copies", accurate_rip, ctdb] => answer(copies(&cd_client(), accurate_rip, ctdb)),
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
    use wittycd_lookup::stand_in::{REL, Stub, releases};

    const DISC: &str = "/accuraterip/1/2/3/dBAR-002-00000321-00000fff-1000a002.bin";
    const TOC: &str = "/lookup2.php?version=3&ctdb=1&fuzzy=0&metadata=none&toc=0:7500:-30000:45000";

    /// The player's client, asking a stand-in on this computer.
    fn at(stub: &Stub) -> Client {
        let mut client = cd_client();
        client.base = Some(stub.base.clone());
        client.cover_base = Some(stub.base.clone());
        client.copies_base = Some(stub.base.clone());
        client.unpaced = true;
        client
    }

    #[test]
    fn modules_come_from_github_only() {
        assert!(modupdate::allowed(
            "https://objects.githubusercontent.com/x"
        ));
        assert!(!modupdate::allowed("https://example.com/x"));
        assert!(!modupdate::allowed("http://github.com/x"));
    }

    // The words of the answer are what the window reads (`cd_apply_match`).
    #[test]
    fn a_disc_is_named_as_the_window_reads_it() {
        let stub = Stub::start(|_| (200, "application/json", releases("abc_-.")));
        let found = names(&at(&stub), "abc_-.", "1+2+1000+150+500", 2).unwrap();
        let first = &found["matches"][0];
        assert_eq!(first["releaseId"], REL);
        assert_eq!(first["title"], "Album");
        assert_eq!(first["artist"], "Band");
        assert_eq!(first["exact"], true);
        assert_eq!(first["hasCover"], true);
        assert_eq!(first["discs"], 2);
        assert_eq!(first["tracks"][1]["title"], "Two");
        assert_eq!(first["tracks"][1]["artist"], "Guest");
        let asked = stub.asked.lock().unwrap()[0].clone();
        assert!(asked.user_agent.starts_with("WittyMediaPlayer/"));
        assert!(asked.target.ends_with("&toc=1+2+1000+150+500"));
    }

    #[test]
    fn only_a_discs_numbers_go_out() {
        let stub = Stub::start(|_| (200, "text/plain", b"sums".to_vec()));
        let client = at(&stub);
        assert!(names(&client, "../secret", "1+2+1000+150+500", 2).is_err());
        assert!(names(&client, "abc", "C:/music", 2).is_err());
        assert!(cover(&client, "../../etc").is_err());
        assert!(copies(&client, "/etc/passwd", TOC).is_err());
        assert!(copies(&client, DISC, &format!("{TOC}&name=x")).is_err());
        assert_eq!(stub.count(), 0, "nothing was asked");
    }

    #[test]
    fn a_disc_nobody_copied_and_a_database_that_is_down_are_told_apart() {
        let stub = Stub::start(|path| {
            let status = if path.starts_with("/accuraterip/") {
                404
            } else {
                503
            };
            (status, "text/plain", Vec::new())
        });
        let got = copies(&at(&stub), DISC, TOC).unwrap();
        assert_eq!(got["answers"][0], json!({}));
        assert!(got["answers"][1]["error"].is_string());
    }
}
