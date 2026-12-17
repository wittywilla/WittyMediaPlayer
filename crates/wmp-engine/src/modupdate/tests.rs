use super::*;
use crate::modhost::{self, CallError, Manager, Manifest, Module, ModuleCalls, Platform, Remote};
use base64::Engine as _;
use ed25519_dalek::{Signer, SigningKey};
use serde_json::json;
use std::collections::{BTreeMap, HashMap};
use std::io::Write;
use std::sync::{Arc, Mutex};

const TEST_ID: &str = "wittydvdplayer";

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
    // The engine's own tags aren't a player module's.
    assert_eq!(version_of("wittydvdplayer", "v1.2.3"), None);
    assert_eq!(version_of("wittydvdplayer", "wittydvdplayer-v1.2.3"), Some("1.2.3"));
}

#[test]
fn unsafe_names_are_refused() {
    use super::archive::safe_name;
    assert_eq!(safe_name("top/a/b.bin", "top").unwrap(), "a/b.bin");
    assert_eq!(safe_name("top\\a.bin", "top").unwrap(), "a.bin");
    for bad in ["other/a", "top/", "top/../a", "top/./a", "top//a", "top/C:evil", "top"] {
        assert!(safe_name(bad, "top").is_err(), "{bad}");
    }
}

// Was: engine/internal/modupdate/modupdate_test.go:TestHelperIsLimited (the Windows job is tested in modhost's sandbox)
#[cfg(unix)]
#[test]
fn helper_is_limited() {
    let (c, m, mod_, f) = setup();
    f.release("0.1.1", None);
    c.install(&mod_, "0.1.1").unwrap();
    let ch = m.choose(&mod_);
    let mut r = Remote::start(ch.entry.as_ref().unwrap(), &mod_.id, &ch.version).unwrap();
    // It starts with an environment of its own, not the viewer's.
    let res = r.call("env", json!({})).unwrap();
    assert_eq!(res["home"], "", "{res}");
    r.stop();
}

#[test]
fn engine_has_no_network_code() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let toml = std::fs::read_to_string(root.join("Cargo.toml")).unwrap();
    for name in [
        "ureq", "reqwest", "hyper", "rustls", "native-tls", "openssl", "curl", "isahc", "attohttpc", "surf", "socket2", "mio", "tokio", "h2", "tungstenite",
        "webpki", "http-client", "minreq",
    ] {
        let used = toml.lines().map(str::trim).filter(|l| !l.starts_with('#')).any(|l| l.starts_with(&format!("{name} ")) || l.starts_with(&format!("{name}=")) || l.starts_with(&format!("{name}.")));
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
                assert!(!s.contains(&banned) && !s.contains(&banned_use), "{} has network code", p.display());
            }
        }
    }
}

/// What a helper is in these tests: a shell script that speaks the protocol.
#[cfg(unix)]
const HELPER: &[u8] = br##"#!/bin/sh
d=$(dirname "$0")
id=$(sed -n 's/.*"id":"\([^"]*\)".*/\1/p' "$d/module.json")
ver=$(sed -n 's/.*"version":"\([^"]*\)".*/\1/p' "$d/module.json")
printf '{"module":"%s","version":"%s","api":6}\n' "$id" "$ver"
while IFS= read -r line; do
  n=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9]*\).*/\1/p')
  m=$(printf '%s' "$line" | sed -n 's/.*"method":"\([^"]*\)".*/\1/p')
  case "$m" in
    crash) exit 3 ;;
    refuse) printf '{"id":%s,"error":"no","code":"protected"}\n' "$n" ;;
    env) printf '{"id":%s,"result":{"home":"%s"}}\n' "$n" "$HOME" ;;
    *) printf '{"id":%s,"result":{"said":"%s"},"blob":4}\nblob' "$n" "$m" ;;
  esac
done
"##;

#[derive(Default)]
struct Feed {
    files: HashMap<String, Vec<u8>>,
    releases: Vec<serde_json::Value>,
}

#[derive(Clone)]
struct FeedHandle {
    feed: Arc<Mutex<Feed>>,
    key: SigningKey,
}

impl Fetch for FeedHandle {
    fn get(&self, url: &str, _limit: u64) -> Result<Vec<u8>, String> {
        let f = self.feed.lock().unwrap();
        if url.contains("/releases?") {
            return Ok(serde_json::to_vec(&f.releases).unwrap());
        }
        f.files.get(url).cloned().ok_or_else(|| "GitHub answered 404 Not Found".to_string())
    }
}

type Tweak<'a> = Option<&'a dyn Fn(&mut Manifest, &mut BTreeMap<String, Vec<u8>>)>;

impl FeedHandle {
    /// Publishes a signed release, the way the release tool lays one out.
    fn release(&self, version: &str, tweak: Tweak) {
        let p = Platform::current();
        let mut man = Manifest {
            id: TEST_ID.into(),
            name: "WittyDVD for WittyMediaPlayer".into(),
            version: version.into(),
            repo: "wittywilla/WittyDVD".into(),
            delivery: modhost::DELIVERY_HELPER.into(),
            entry: "wittydvd-player".into(),
            api: modhost::API,
            min_server: "0.1.0".into(),
            max_server: "0.1.x".into(),
            status: modhost::STATUS_STABLE.into(),
            ..Default::default()
        };
        let mut files: BTreeMap<String, Vec<u8>> = BTreeMap::new();
        #[cfg(unix)]
        files.insert(man.entry_file(p.os), HELPER.to_vec());
        if let Some(t) = tweak {
            t(&mut man, &mut files);
        }
        let raw = serde_json::to_vec(&man).unwrap();
        files.entry(modhost::MANIFEST_FILE.to_string()).or_insert_with(|| raw.clone());
        let (id, v) = (man.id.clone(), version);
        let top = modhost::top_folder(&id, v, &p);
        let mut z = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        let mut list = String::new();
        for (name, b) in &files {
            z.start_file(format!("{top}/{name}"), zip::write::SimpleFileOptions::default()).unwrap();
            z.write_all(b).unwrap();
            if !name.contains("..") {
                list += &format!("{}  {top}/{name}\n", modhost::sum(b));
            }
        }
        let arc_bytes = z.finish().unwrap().into_inner();
        let arc = modhost::archive_name(&id, v, &p);
        list += &format!("{}  {arc}\n{}  {}\n", modhost::sum(&arc_bytes), modhost::sum(&raw), modhost::manifest_name(&id, v));
        let sums = list.into_bytes();
        let sig = format!("{}\n", base64::engine::general_purpose::STANDARD.encode(self.key.sign(&sums).to_bytes())).into_bytes();
        let mut f = self.feed.lock().unwrap();
        let mut assets = Vec::new();
        for (name, b) in [
            (arc, arc_bytes),
            (modhost::sums_name(&id, v), sums),
            (format!("{}.sig", modhost::sums_name(&id, v)), sig),
            (modhost::manifest_name(&id, v), raw),
        ] {
            let url = format!("https://feed.test/dl/{v}/{name}");
            assets.push(json!({"name": name, "browser_download_url": url, "size": b.len()}));
            f.files.insert(url, b);
        }
        f.releases.push(json!({"tag_name": format!("{TEST_ID}-v{v}"), "assets": assets}));
    }
}

fn manager(dir: &Path, host: &str, keys: Vec<ed25519_dalek::VerifyingKey>, module: &Module) -> Manager {
    Manager::new(dir.to_path_buf(), host, keys, vec![module.clone()])
}

/// A client over an in-memory feed. The manager is leaked: tests are short-lived and this keeps the types simple.
fn setup() -> (Updater<'static, FeedHandle>, &'static Manager, Module, FeedHandle) {
    let key = SigningKey::from_bytes(&[7u8; 32]);
    let module = Module { id: TEST_ID.into(), name: "WittyDVD for WittyMediaPlayer".into(), repo: "wittywilla/WittyDVD".into(), builtin: "0.1.0".into() };
    let dir = tempfile::tempdir().unwrap();
    let m: &'static Manager = Box::leak(Box::new(manager(&dir.keep(), "0.1.0", vec![key.verifying_key()], &module)));
    let feed = FeedHandle { feed: Arc::new(Mutex::new(Feed::default())), key };
    let mut c = Updater::new(m, feed.clone());
    c.api = "https://feed.test".into();
    c.any_host = true;
    (c, m, module, feed)
}

#[cfg(unix)]
mod with_helper {
    use super::*;

    // Was: engine/internal/modupdate/modupdate_test.go:TestCheckInstallAndRun
    #[test]
    fn check_install_and_run() {
        let (c, m, mod_, f) = setup();
        assert_eq!(c.check(&mod_).version, "", "nothing published, but offered");
        f.release("0.1.1", None);
        f.release("0.1.2", None);
        let o = c.check(&mod_);
        assert_eq!(o.version, "0.1.2", "{o:?}");
        // Until installed, nothing changes.
        let ch = m.choose(&mod_);
        assert!(ch.entry.is_none() && ch.version == "0.1.0");
        c.install(&mod_, "0.1.1").unwrap();
        let ch = m.choose(&mod_);
        assert!(ch.entry.is_some() && ch.version == "0.1.1", "{ch:?}");
        // It runs, in its own process, and its answers come through.
        let mut r = Remote::start(ch.entry.as_ref().unwrap(), &mod_.id, &ch.version).unwrap();
        let res = r.call_blob("art", json!({})).unwrap();
        assert_eq!(res.blob, b"blob");
        assert!(res.json.to_string().contains("art"));
        match r.call("refuse", serde_json::Value::Null) {
            Err(CallError::Refused { .. }) => {}
            other => panic!("a refusal isn't a failure: {other:?}"),
        }
        r.stop();
        // A newer one replaces it, with the old one kept to go back to.
        c.install(&mod_, "0.1.2").unwrap();
        let got = m.load_state(&mod_.id);
        assert!(got.active == "0.1.2" && got.previous == "0.1.1", "{got:?}");
        assert_eq!(m.rollback(&mod_).unwrap(), "0.1.1");
        let o = c.check(&mod_);
        assert!(o.version.is_empty() && o.note.contains("went back"), "a version gone back from isn't offered again: {o:?}");
        assert_eq!(m.rollback(&mod_).unwrap(), "0.1.0");
        assert!(m.rollback(&mod_).is_err(), "nothing left to go back from");
        assert!(m.choose(&mod_).entry.is_none());
    }

    // Was: engine/internal/modupdate/modupdate_test.go:TestOnlyWhatIsSignedRuns
    #[test]
    fn only_what_is_signed_runs() {
        let (c, m, mod_, f) = setup();
        f.release("0.2.0", Some(&|man, _| man.max_server = "0.2.x".into()));
        // Signed by someone else.
        let other = SigningKey::from_bytes(&[9u8; 32]).verifying_key();
        let om: &'static Manager = Box::leak(Box::new(manager(&m.dir, "0.1.0", vec![other], &mod_)));
        let mut bad = Updater::new(om, f.clone());
        bad.api = c.api.clone();
        bad.any_host = true;
        let o = bad.check(&mod_);
        assert!(o.version.is_empty() && o.note.contains("signature"), "a stranger's release: {o:?}");
        let e = bad.install(&mod_, "0.2.0").unwrap_err();
        assert!(e.to_string().contains("signature"), "{e}");
        assert!(!m.version_dir(&mod_.id, "0.2.0").exists(), "a refused version was kept");
        // After installing, a changed file stops it running.
        c.install(&mod_, "0.2.0").unwrap();
        let dir = m.version_dir(&mod_.id, "0.2.0");
        assert!(m.choose(&mod_).entry.is_some());
        std::fs::write(dir.join("extra.dll"), "x").unwrap();
        let ch = m.choose(&mod_);
        assert!(ch.entry.is_none() && ch.note.contains("isn't in its signed list"), "an added file: {ch:?}");
        std::fs::remove_file(dir.join("extra.dll")).unwrap();
        let mf = dir.join(modhost::MANIFEST_FILE);
        let mut raw = std::fs::read(&mf).unwrap();
        raw.push(b' ');
        std::fs::write(&mf, raw).unwrap();
        let ch = m.choose(&mod_);
        assert!(ch.entry.is_none() && ch.note.contains("signed checksum"), "a changed file: {ch:?}");
    }

    // Was: engine/internal/modupdate/modupdate_test.go:TestReleasesThatDontFit
    #[test]
    fn releases_that_dont_fit() {
        let (c, m, mod_, f) = setup();
        // For a later player.
        f.release("0.5.0", Some(&|man, _| {
            man.min_server = "0.5.0".into();
            man.max_server = "0.5.x".into();
        }));
        let o = c.check(&mod_);
        assert!(o.version.is_empty() && o.note.contains("WittyMediaPlayer 0.5.0 or newer"), "{o:?}");
        assert!(c.install(&mod_, "0.5.0").is_err(), "a release for a later player installed");
        // But an older one that fits is still offered.
        f.release("0.2.0", Some(&|_, _| {}));
        assert_eq!(c.check(&mod_).version, "0.2.0");
        // A pre-release doesn't reach a stable player.
        f.release("0.6.0-beta", None);
        assert_eq!(c.check(&mod_).version, "0.2.0");
        // Another version's manifest under this release.
        f.release("0.7.0", Some(&|man, _| man.version = "0.1.5".into()));
        assert_eq!(c.check(&mod_).version, "0.2.0");
        // One that doesn't say how finished it is, which module API 6 requires.
        f.release("0.8.0", Some(&|man, _| man.status.clear()));
        assert_eq!(c.check(&mod_).version, "0.2.0");
        let e = c.install(&mod_, "0.8.0").unwrap_err();
        assert!(e.to_string().contains("how finished"), "a release with no status: {e}");
        // A player that outgrows an installed version falls back by itself.
        c.install(&mod_, "0.2.0").unwrap();
        let mut later = m.clone();
        later.host = "0.2.0".into();
        let ch = later.choose(&mod_);
        assert!(ch.entry.is_none() && ch.note.contains("this player is 0.2.0"), "{ch:?}");
    }

    // Was: engine/internal/modupdate/modupdate_test.go:TestBadArchivesAreRefused
    #[test]
    fn bad_archives_are_refused() {
        let (c, m, mod_, f) = setup();
        f.release("0.1.1", Some(&|_, files| {
            files.insert("../../evil.exe".into(), b"x".to_vec());
        }));
        let e = c.install(&mod_, "0.1.1").unwrap_err();
        assert!(e.to_string().contains("unsafe"), "climbing out: {e}");
        // A helper that says it's something else.
        f.release("0.1.2", Some(&|_, files| {
            let other = Manifest {
                id: TEST_ID.into(),
                name: "x".into(),
                version: "0.0.9".into(),
                repo: "wittywilla/WittyDVD".into(),
                delivery: modhost::DELIVERY_HELPER.into(),
                entry: "wittydvd-player".into(),
                api: modhost::API,
                min_server: "0.1.0".into(),
                max_server: "0.1.x".into(),
                status: modhost::STATUS_STABLE.into(),
                ..Default::default()
            };
            files.insert(modhost::MANIFEST_FILE.into(), serde_json::to_vec(&other).unwrap());
        }));
        assert!(c.install(&mod_, "0.1.2").is_err(), "a helper with the wrong version installed");
        assert!(m.choose(&mod_).entry.is_none());
        let left: Vec<_> = std::fs::read_dir(m.version_dir(&mod_.id, "x").parent().unwrap()).map(|d| d.flatten().collect()).unwrap_or_default();
        assert!(left.is_empty(), "left behind: {left:?}");
    }

    // Was: engine/internal/modupdate/modupdate_test.go:TestKeepsFailingRollsBack
    // Three failures in a row take a version back out, and a success resets the count.
    #[test]
    fn keeps_failing_rolls_back() {
        let (c, m, mod_, f) = setup();
        f.release("0.1.1", None);
        f.release("0.1.2", None);
        for v in ["0.1.1", "0.1.2"] {
            c.install(&mod_, v).unwrap();
        }
        assert!(!m.call_failed(&mod_, "0.1.2", "crashed") && !m.call_failed(&mod_, "0.1.2", "crashed"), "too soon");
        m.call_ok(&mod_);
        assert!(!m.call_failed(&mod_, "0.1.2", "crashed") && !m.call_failed(&mod_, "0.1.2", "crashed"), "a success should reset the count");
        assert!(m.call_failed(&mod_, "0.1.2", "crashed"), "three in a row");
        assert_eq!(m.choose(&mod_).version, "0.1.1");
        let st = &m.statuses()[0];
        assert!(st.in_use == "0.1.1" && st.note.contains("kept failing"), "{st:?}");
        // And a crash really is seen as one.
        let ch = m.choose(&mod_);
        let mut r = Remote::start(ch.entry.as_ref().unwrap(), &mod_.id, &ch.version).unwrap();
        let e = r.call("crash", serde_json::Value::Null).unwrap_err();
        assert!(!e.is_refusal(), "a crash: {e}");
        r.stop();
    }

    #[test]
    fn a_helper_that_says_it_is_another_version_is_refused() {
        let (c, m, mod_, f) = setup();
        f.release("0.1.1", None);
        c.install(&mod_, "0.1.1").unwrap();
        let ch = m.choose(&mod_);
        assert!(Remote::start(ch.entry.as_ref().unwrap(), &mod_.id, "9.9.9").is_err());
        assert!(Remote::start(ch.entry.as_ref().unwrap(), "someotherid", "0.1.1").is_err());
        assert!(Remote::start(Path::new("/definitely/not/here"), &mod_.id, "0.1.1").is_err());
    }
}
