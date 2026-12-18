use super::*;
use ed25519_dalek::{Signer, SigningKey};
use serde_json::json;
use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, Mutex};

#[derive(Clone)]
struct Feed {
    files: Arc<Mutex<HashMap<String, Vec<u8>>>>,
    releases: Arc<Mutex<Vec<serde_json::Value>>>,
    key: Arc<SigningKey>,
}

impl Fetch for Feed {
    fn get(&self, url: &str, _limit: u64) -> Result<Vec<u8>, String> {
        if url.contains("/releases?") {
            return Ok(serde_json::to_vec(&*self.releases.lock().unwrap()).unwrap());
        }
        self.files
            .lock()
            .unwrap()
            .get(url)
            .cloned()
            .ok_or_else(|| "GitHub answered 404 Not Found".to_string())
    }
}

impl Feed {
    /// Publishes a signed release; `tweak` changes the file names the signed list holds.
    fn release(&self, version: &str, prerelease: bool, names: Option<Vec<String>>) {
        let label = Platform::current().label();
        let names =
            names.unwrap_or_else(|| vec![format!("wittymediaplayer-{version}-{label}.zip")]);
        let list: String = names
            .iter()
            .map(|n| format!("{}  {n}\n", sum(n.as_bytes())))
            .collect();
        let sums = list.into_bytes();
        let sig = format!(
            "{}\n",
            base64::engine::general_purpose::STANDARD.encode(self.key.sign(&sums).to_bytes())
        )
        .into_bytes();
        let name = sums_name(version);
        let mut assets = Vec::new();
        for (n, b) in [(name.clone(), sums), (format!("{name}.sig"), sig)] {
            let url = format!("https://feed.test/dl/{version}/{n}");
            assets.push(json!({"name": n, "browser_download_url": url, "size": b.len()}));
            self.files.lock().unwrap().insert(url, b);
        }
        self.releases.lock().unwrap().push(json!({"tag_name": format!("v{version}"), "prerelease": prerelease, "html_url": format!("https://github.com/x/y/releases/tag/v{version}"), "assets": assets}));
    }
}

fn setup() -> (Checker<Feed>, Feed) {
    let key = SigningKey::from_bytes(&[7u8; 32]);
    let feed = Feed {
        files: Default::default(),
        releases: Default::default(),
        key: Arc::new(key.clone()),
    };
    let mut c = Checker::new(feed.clone());
    c.keys = vec![key.verifying_key()];
    c.api = "https://feed.test".into();
    c.any_host = true;
    (c, feed)
}

// Was: engine/internal/modupdate/modupdate_test.go:TestOnlyGitHubOverHTTPS
#[test]
fn only_git_hub_over_https() {
    for (raw, want) in [
        ("https://api.github.com/repos/x", true),
        ("https://github.com/x", true),
        ("https://objects.githubusercontent.com/x", true),
        ("http://github.com/x", false),
        ("https://example.com/x", false),
        ("https://github.com.evil.example/x", false),
        ("https://github.com@evil.example/x", false),
        ("https://evil.example/github.com", false),
        ("file:///c:/x", false),
    ] {
        assert_eq!(allowed(raw), want, "{raw}");
    }
    assert_eq!(
        version_of("wittydvdplayer-v1.2.3"),
        None,
        "another program's tags aren't the player's"
    );
    assert_eq!(version_of("v1.2.3"), Some("1.2.3"));
    // A checker that isn't in test mode refuses anywhere else.
    let (mut c, _) = setup();
    c.any_host = false;
    assert!(
        c.check("0.1.0")
            .note
            .contains("isn't one releases come from")
    );
}

// Was: engine/internal/modupdate/modupdate_test.go:TestOnlyWhatIsSignedRuns (the part that is about signatures)
#[test]
fn only_what_is_signed_is_offered() {
    let (c, feed) = setup();
    feed.release("0.2.0", false, None);
    let found = c.check("0.1.0");
    assert!(
        found.newer && found.latest == "0.2.0" && found.url.ends_with("/v0.2.0"),
        "{found:?}"
    );
    // Signed by someone else.
    let mut bad = Checker::new(feed.clone());
    bad.keys = vec![SigningKey::from_bytes(&[9u8; 32]).verifying_key()];
    bad.api = c.api.clone();
    bad.any_host = true;
    let o = bad.check("0.1.0");
    assert!(
        !o.newer && o.note.contains("signature"),
        "a stranger's release: {o:?}"
    );
    // A list changed after it was signed.
    let name = sums_name("0.2.0");
    feed.files
        .lock()
        .unwrap()
        .get_mut(&format!("https://feed.test/dl/0.2.0/{name}"))
        .unwrap()
        .push(b' ');
    let o = c.check("0.1.0");
    assert!(!o.newer && o.note.contains("signature"), "{o:?}");
}

// Was: engine/internal/modupdate/modupdate_test.go:TestReleasesThatDontFit
#[test]
fn releases_that_dont_fit() {
    let (c, feed) = setup();
    assert!(!c.check("0.1.0").newer, "nothing published");
    // Not built for this computer.
    feed.release(
        "0.5.0",
        false,
        Some(vec!["wittymediaplayer-0.5.0-plan9-mips.zip".into()]),
    );
    let o = c.check("0.1.0");
    assert!(
        !o.newer && o.note.contains("no build for this computer"),
        "{o:?}"
    );
    // An older one that fits is still offered.
    feed.release("0.2.0", false, None);
    assert_eq!(c.check("0.1.0").latest, "0.2.0");
    // A pre-release doesn't reach a stable player, but does reach one that is.
    feed.release("0.6.0-beta", true, None);
    assert_eq!(c.check("0.1.0").latest, "0.2.0");
    assert_eq!(c.check("0.1.0-alpha").latest, "0.6.0-beta");
    assert_eq!(c.check("0.2.0-beta").latest, "0.6.0-beta");
    // Nothing newer than what is running.
    let o = c.check("0.2.0");
    assert!(!o.newer && o.latest == "0.2.0" && o.url.is_empty(), "{o:?}");
    // Files missing.
    feed.releases
        .lock()
        .unwrap()
        .push(json!({"tag_name": "v0.9.0", "assets": []}));
    assert!(c.check("0.2.0").note.contains("incomplete"));
}

#[test]
fn engine_has_no_network_code() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let toml = std::fs::read_to_string(root.join("Cargo.toml")).unwrap();
    for name in [
        "ureq",
        "reqwest",
        "hyper",
        "rustls",
        "native-tls",
        "openssl",
        "curl",
        "isahc",
        "attohttpc",
        "surf",
        "socket2",
        "mio",
        "tokio",
        "h2",
        "tungstenite",
        "webpki",
        "http-client",
        "minreq",
    ] {
        let used = toml
            .lines()
            .map(str::trim)
            .filter(|l| !l.starts_with('#'))
            .any(|l| {
                l.starts_with(&format!("{name} "))
                    || l.starts_with(&format!("{name}="))
                    || l.starts_with(&format!("{name}."))
            });
        assert!(!used, "wmp-engine depends on {name}");
    }
    // Spelled in two pieces so this file doesn't trip itself.
    let banned = ["std", "::net"].concat();
    let banned_use = ["use std::", "{net"].concat();
    let mut stack = vec![root.join("src")];
    while let Some(d) = stack.pop() {
        for e in std::fs::read_dir(d).unwrap().flatten() {
            let p = e.path();
            if p.is_dir() {
                stack.push(p);
            } else if p.extension().is_some_and(|x| x == "rs") {
                let s = std::fs::read_to_string(&p).unwrap();
                assert!(
                    !s.contains(&banned) && !s.contains(&banned_use),
                    "{} has network code",
                    p.display()
                );
            }
        }
    }
}

#[test]
fn sums_are_read_strictly() {
    let h = "a".repeat(64);
    let l =
        parse_sums(format!("{h}  one\n{} *two words\r\n\n", "B".repeat(64)).as_bytes()).unwrap();
    assert_eq!(l["one"], h);
    assert_eq!(l["two words"], "b".repeat(64));
    assert!(parse_sums(b"").is_err() && parse_sums(b"xyz  file").is_err());
    assert_eq!(
        sum(b"abc"),
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );
    assert_eq!(default_keys().len(), 1);
    assert!(verify_sums(b"x", b"!!", &default_keys()).is_err());
}

// New: RELEASE-CHANNELS.md. A player is offered its own channel's releases and steadier ones, never less steady.
#[test]
fn releases_follow_the_players_channel() {
    assert_eq!(Channel::of("0.1.4-alpha"), Channel::Alpha);
    assert_eq!(Channel::of("v0.1.4-alpha.2"), Channel::Alpha);
    assert_eq!(Channel::of("0.2.0-beta"), Channel::Beta);
    assert_eq!(Channel::of("0.2.0-rc.1"), Channel::Beta);
    assert_eq!(Channel::of("1.0.0"), Channel::Stable);
    assert_eq!(Channel::parse("master"), Some(Channel::Stable));
    assert_eq!(Channel::parse("sideways"), None);
    assert!(Channel::Alpha.takes(Channel::Stable) && Channel::Alpha.takes(Channel::Alpha));
    assert!(!Channel::Stable.takes(Channel::Beta) && !Channel::Beta.takes(Channel::Alpha));

    let (mut c, feed) = setup();
    feed.release("0.1.5-alpha", true, None);
    feed.release("0.1.6-beta", true, None);
    feed.release("0.1.4", false, None);
    // An alpha player takes the newest of every channel.
    assert_eq!(c.check("0.1.4-alpha").latest, "0.1.6-beta");
    // A beta player skips the alpha.
    c.channel = Some(Channel::Beta);
    assert_eq!(c.check("0.1.3-beta").latest, "0.1.6-beta");
    // A stable player never sees a pre-release, even one named like a release but marked as a pre-release.
    c.channel = Some(Channel::Stable);
    assert_eq!(c.check("0.1.3").latest, "0.1.4");
    feed.release("0.1.7", true, None);
    assert_eq!(c.check("0.1.3").latest, "0.1.4");
    // The channel from the version, when none is given.
    c.channel = None;
    assert_eq!(c.check("0.1.3").latest, "0.1.4");
    assert_eq!(c.check("0.1.3-alpha").latest, "0.1.7");
}
