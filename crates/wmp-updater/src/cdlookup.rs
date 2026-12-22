//! Asks MusicBrainz and the Cover Art Archive what a CD is. Only the disc's table of contents is sent: no
//! audio, no names and no file paths. The same goes for the databases of other people's copies, which are asked when the
//! viewer has turned comparing copies on. It runs only when the viewer asks. The parsing and checking here is
//! pure; the HTTP behind [`Http`] is in `main.rs`.

use serde::{Deserialize, Serialize};
use wmp_engine::cd::ripsum::{ACCURATE_RIP_HOST, CTDB_HOST, MAX_ANSWER};

pub const USER_AGENT: &str =
    "WittyMediaPlayer/0.1 ( https://github.com/wittywilla/WittyMediaPlayer )";
pub const BASE: &str = "https://musicbrainz.org/ws/2";
pub const COVER_BASE: &str = "https://coverartarchive.org";

/// Gets an address: its status and the body, at most `limit` bytes of it.
pub trait Http {
    fn get(
        &self,
        url: &str,
        accept: &str,
        user_agent: &str,
        limit: u64,
    ) -> Result<(u16, Vec<u8>), String>;
}

/// What can go wrong.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum Error {
    /// The service asking to slow down, or out of reach.
    #[error("MusicBrainz can't be reached just now: {0}")]
    Busy(String),
    #[error("{0}")]
    Invalid(&'static str),
    #[error("{0}")]
    NoCover(&'static str),
}

/// One release a disc could be.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Matched {
    #[serde(rename = "releaseId")]
    pub release_id: String,
    pub title: String,
    pub artist: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub date: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub country: String,
    pub disc: i64,
    pub discs: usize,
    /// The release lists this very disc. Otherwise its track count only fits.
    pub exact: bool,
    #[serde(rename = "hasCover")]
    pub has_cover: bool,
    pub tracks: Vec<TrackName>,
}

/// What a track is called.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct TrackName {
    pub number: i64,
    pub title: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub artist: String,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct Credit {
    name: String,
    joinphrase: String,
}

fn credit_text(c: &[Credit]) -> String {
    c.iter()
        .map(|c| format!("{}{}", c.name, c.joinphrase))
        .collect()
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct DiscRef {
    id: String,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct Track {
    position: i64,
    title: String,
    #[serde(rename = "artist-credit")]
    artist_credit: Vec<Credit>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct Medium {
    position: i64,
    discs: Vec<DiscRef>,
    #[serde(rename = "track-count")]
    track_count: i64,
    tracks: Vec<Track>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct Front {
    front: bool,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct Release {
    id: String,
    title: String,
    date: String,
    country: String,
    #[serde(rename = "artist-credit")]
    artist_credit: Vec<Credit>,
    #[serde(rename = "cover-art-archive")]
    cover: Front,
    media: Vec<Medium>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct Body {
    releases: Vec<Release>,
}

/// `xxxxxxxx-xxxx-xxxx-xxxx-xxxxxxxxxxxx`, lowercase hex.
fn is_release_id(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() == 36
        && b.iter().enumerate().all(|(i, &c)| {
            if matches!(i, 8 | 13 | 18 | 23) {
                c == b'-'
            } else {
                c.is_ascii_digit() || (b'a'..=b'f').contains(&c)
            }
        })
}

fn is_disc_id(s: &str) -> bool {
    (1..=64).contains(&s.len())
        && s.bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'_' | b'-'))
}

fn is_toc(s: &str) -> bool {
    !s.is_empty() && s.len() <= 1024 && s.bytes().all(|c| c.is_ascii_digit() || c == b'+')
}

impl Release {
    fn matched(&self, disc_id: &str, tracks: usize) -> Option<Matched> {
        if !is_release_id(&self.id) {
            return None;
        }
        let exact_at = self
            .media
            .iter()
            .position(|m| m.discs.iter().any(|d| d.id == disc_id));
        let pick = exact_at.or_else(|| {
            self.media
                .iter()
                .position(|m| m.track_count == tracks as i64 || m.tracks.len() == tracks)
        })?;
        let med = &self.media[pick];
        let album = credit_text(&self.artist_credit);
        let mut m = Matched {
            release_id: self.id.clone(),
            title: self.title.clone(),
            artist: album.clone(),
            date: self.date.clone(),
            country: self.country.clone(),
            disc: med.position,
            discs: self.media.len(),
            exact: exact_at.is_some(),
            has_cover: self.cover.front,
            tracks: Vec::new(),
        };
        if m.disc == 0 {
            m.disc = pick as i64 + 1;
        }
        for t in &med.tracks {
            let artist = credit_text(&t.artist_credit);
            m.tracks.push(TrackName {
                number: t.position,
                title: t.title.clone(),
                artist: if artist == album {
                    String::new()
                } else {
                    artist
                },
            });
        }
        Some(m)
    }
}

/// The address a lookup goes to, after its inputs are checked: only a disc's numbers can go out.
pub fn lookup_url(base: &str, disc_id: &str, toc: &str) -> Result<String, Error> {
    if !is_disc_id(disc_id) || !is_toc(toc) {
        return Err(Error::Invalid("that isn't a disc's table of contents"));
    }
    Ok(format!(
        "{base}/discid/{disc_id}?cdstubs=no&fmt=json&inc=artist-credits+recordings&toc={toc}"
    ))
}

/// Reads an answer to a lookup: exact matches first, with covers before none, at most 25. An empty list
/// means nobody knows the disc yet.
pub fn parse_lookup(
    status: u16,
    body: &[u8],
    disc_id: &str,
    tracks: usize,
) -> Result<Vec<Matched>, Error> {
    match status {
        200 => {}
        404 => return Ok(Vec::new()),
        s => return Err(Error::Busy(format!("it answered {s}"))),
    }
    let body: Body =
        serde_json::from_slice(body).map_err(|_| Error::Busy("its answer can't be read".into()))?;
    let mut out: Vec<Matched> = body
        .releases
        .iter()
        .filter_map(|r| r.matched(disc_id, tracks))
        .collect();
    out.sort_by_key(|m| (if m.exact { 0 } else { 2 }) + i32::from(!m.has_cover)); // stable
    out.truncate(25);
    Ok(out)
}

/// Finds the releases a disc could be.
pub fn lookup(
    http: &dyn Http,
    base: &str,
    disc_id: &str,
    toc: &str,
    tracks: usize,
) -> Result<Vec<Matched>, Error> {
    let url = lookup_url(base, disc_id, toc)?;
    let (status, body) = http
        .get(&url, "application/json", USER_AGENT, 8 << 20)
        .map_err(Error::Busy)?;
    parse_lookup(status, &body, disc_id, tracks)
}

/// The addresses the two databases of other people's copies answer for a disc at, after the paths are checked: only a
/// disc's numbers can go out.
pub fn copies_urls(accurate_rip: &str, ctdb: &str) -> Result<[String; 2], Error> {
    let bad = Error::Invalid("that isn't a disc's table of contents");
    let file = accurate_rip
        .strip_prefix("/accuraterip/")
        .and_then(|p| p.strip_suffix(".bin"))
        .and_then(|p| p.split_once("/dBAR-"));
    let hex = |s: &str| s.bytes().all(|c| c.is_ascii_hexdigit());
    let shaped = file.is_some_and(|(folders, name)| {
        let lens = |s: &str, by: char| s.split(by).map(str::len).collect::<Vec<_>>();
        lens(folders, '/') == [1, 1, 1]
            && lens(name, '-') == [3, 8, 8, 8]
            && folders.split('/').chain(name.split('-')).all(hex)
    });
    let toc = ctdb.strip_prefix("/lookup2.php?version=3&ctdb=1&fuzzy=0&metadata=none&toc=");
    let numbers = toc.is_some_and(|t| {
        !t.is_empty()
            && t.len() <= 1024
            && t.bytes()
                .all(|c| c.is_ascii_digit() || matches!(c, b':' | b'-'))
    });
    if !shaped || !numbers {
        return Err(bad);
    }
    Ok([
        format!("https://{ACCURATE_RIP_HOST}{accurate_rip}"),
        format!("https://{CTDB_HOST}{ctdb}"),
    ])
}

/// What both databases answer about a disc, in the order of [`copies_urls`]: the body, `None` when they don't know it, or why
/// there is no answer. The window compares the checksums: none are sent.
pub fn copies(
    http: &dyn Http,
    accurate_rip: &str,
    ctdb: &str,
) -> Result<[Result<Option<Vec<u8>>, String>; 2], Error> {
    let urls = copies_urls(accurate_rip, ctdb)?;
    Ok(urls.map(
        |url| match http.get(&url, "*/*", USER_AGENT, MAX_ANSWER as u64)? {
            (200, body) => Ok(Some(body)),
            (404, _) => Ok(None),
            (s, _) => Err(format!("it answered {s}")),
        },
    ))
}

/// Fetches a release's front cover, or says there is none.
pub fn cover(http: &dyn Http, base: &str, release_id: &str) -> Result<Vec<u8>, Error> {
    if !is_release_id(release_id) {
        return Err(Error::Invalid("that isn't a release"));
    }
    let (status, body) = http
        .get(
            &format!("{base}/release/{release_id}/front-500"),
            "image/*",
            USER_AGENT,
            16 << 20,
        )
        .map_err(Error::Busy)?;
    if status != 200 {
        return Err(Error::NoCover("this release has no cover to fetch"));
    }
    Ok(body)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    const ANSWER: &str = r#"{"releases":[
 {"id":"11111111-1111-1111-1111-111111111111","title":"Only Fits","date":"1999","artist-credit":[{"name":"Someone"}],
  "cover-art-archive":{"front":true},
  "media":[{"position":1,"track-count":2,"discs":[{"id":"other"}],"tracks":[{"position":1,"title":"A"},{"position":2,"title":"B"}]}]},
 {"id":"22222222-2222-2222-2222-222222222222","title":"The One","date":"2001-05-01","country":"GB",
  "artist-credit":[{"name":"First","joinphrase":" & "},{"name":"Second"}],
  "media":[{"position":1,"track-count":9,"discs":[{"id":"x"}],"tracks":[]},
           {"position":2,"track-count":2,"discs":[{"id":"abc_-."}],"tracks":[
    {"position":1,"title":"Song","artist-credit":[{"name":"First","joinphrase":" & "},{"name":"Second"}]},
    {"position":2,"title":"Guest","artist-credit":[{"name":"Guest Singer"}]}]}]},
 {"id":"not-a-release-id","title":"Bad","media":[{"track-count":2}]},
 {"id":"33333333-3333-3333-3333-333333333333","title":"Too Few","media":[{"track-count":7,"tracks":[]}]}
]}"#;

    /// Stands in for the network: answers with what it's told and remembers what it was asked.
    struct Fake {
        status: u16,
        body: Vec<u8>,
        asked: RefCell<Vec<String>>,
    }

    impl Fake {
        fn new(status: u16, body: &[u8]) -> Fake {
            Fake {
                status,
                body: body.to_vec(),
                asked: RefCell::new(Vec::new()),
            }
        }
    }

    impl Http for Fake {
        fn get(
            &self,
            url: &str,
            _accept: &str,
            user_agent: &str,
            _limit: u64,
        ) -> Result<(u16, Vec<u8>), String> {
            assert!(
                user_agent.starts_with("WittyMediaPlayer/"),
                "agent {user_agent:?}"
            );
            self.asked.borrow_mut().push(url.to_string());
            Ok((self.status, self.body.clone()))
        }
    }

    // Was: engine/internal/cdlookup/cdlookup_test.go:TestLookup
    #[test]
    fn lookup_ranks_and_reads_matches() {
        let f = Fake::new(200, ANSWER.as_bytes());
        let got = lookup(&f, "", "abc_-.", "1+2+1000+150+500", 2).unwrap();
        // What's sent is the disc's numbers and what to include, and nothing else.
        let asked = f.asked.borrow()[0].clone();
        assert!(
            asked.starts_with("/discid/abc_-.?") && asked.ends_with("&toc=1+2+1000+150+500"),
            "asked {asked}"
        );
        assert_eq!(got.len(), 2, "{got:?}");
        let m = &got[0];
        assert!(
            m.title == "The One"
                && m.exact
                && m.artist == "First & Second"
                && m.disc == 2
                && m.discs == 2
                && m.date == "2001-05-01",
            "{m:?}"
        );
        assert!(
            m.tracks.len() == 2
                && m.tracks[0].artist.is_empty()
                && m.tracks[1].artist == "Guest Singer"
                && m.tracks[1].title == "Guest",
            "{:?}",
            m.tracks
        );
        assert!(!got[1].exact && got[1].has_cover, "{:?}", got[1]);
    }

    // Was: engine/internal/cdlookup/cdlookup_test.go:TestUnknownDiscAndTrouble
    #[test]
    fn unknown_disc_and_trouble() {
        let got = lookup(&Fake::new(404, b""), "", "abc", "1", 2).unwrap();
        assert!(got.is_empty());
        assert!(matches!(
            lookup(&Fake::new(503, b""), "", "abc", "1", 2),
            Err(Error::Busy(_))
        ));
        assert!(matches!(
            lookup(&Fake::new(200, b"<html>"), "", "abc", "1", 2),
            Err(Error::Busy(_))
        ));
    }

    // Was: engine/internal/cdlookup/cdlookup_test.go:TestInputsAreChecked
    // Only a disc's numbers can go out, and only a real release's cover is asked for.
    #[test]
    fn inputs_are_checked() {
        let f = Fake::new(200, b"{}");
        for (id, toc) in [
            ("../secret", "1"),
            ("abc", "1&x=y"),
            ("abc", "C:/music"),
            ("", "1"),
            ("abc", ""),
        ] {
            assert!(
                lookup(&f, "", id, toc, 2).is_err(),
                "{id:?} {toc:?} went out"
            );
        }
        assert!(cover(&f, "", "../../etc").is_err(), "that isn't a release");
        assert!(f.asked.borrow().is_empty());
    }

    // Was: engine/internal/cdlookup/cdlookup_test.go:TestCover
    #[test]
    fn cover_is_fetched() {
        struct One;
        impl Http for One {
            fn get(&self, url: &str, _: &str, _: &str, _: u64) -> Result<(u16, Vec<u8>), String> {
                if url == "/release/11111111-1111-1111-1111-111111111111/front-500" {
                    Ok((200, b"jpeg".to_vec()))
                } else {
                    Ok((404, Vec::new()))
                }
            }
        }
        assert_eq!(
            cover(&One, "", "11111111-1111-1111-1111-111111111111").unwrap(),
            b"jpeg"
        );
        assert!(
            cover(&One, "", "22222222-2222-2222-2222-222222222222").is_err(),
            "no cover there"
        );
    }

    const DISC: &str = "/accuraterip/1/2/3/dBAR-002-00000321-00000fff-1000a002.bin";
    const TOC: &str = "/lookup2.php?version=3&ctdb=1&fuzzy=0&metadata=none&toc=0:7500:-30000:45000";

    #[test]
    fn only_a_discs_numbers_go_to_the_databases_of_copies() {
        let http = Fake::new(200, b"sums");
        let got = copies(&http, DISC, TOC).unwrap();
        assert!(
            got.iter()
                .all(|a| a.as_ref().unwrap().as_deref() == Some(b"sums"))
        );
        assert_eq!(
            *http.asked.borrow(),
            [
                format!("https://www.accuraterip.com{DISC}"),
                format!("https://db.cue.tools{TOC}")
            ]
        );
        for (a, b) in [
            ("/etc/passwd", TOC),
            (
                "/accuraterip/1/2/3/dBAR-002-00000321-00000fff-My name0.bin",
                TOC,
            ),
            (
                "/accuraterip/../2/3/dBAR-002-00000321-00000fff-1000a002.bin",
                TOC,
            ),
            (DISC, "/lookup2.php?toc=0:1"),
            (DISC, &format!("{TOC}&name=x")),
        ] {
            assert!(
                matches!(copies(&http, a, b), Err(Error::Invalid(_))),
                "{a} {b}"
            );
        }
        assert_eq!(http.asked.borrow().len(), 2, "nothing else was asked");
    }

    #[test]
    fn an_unknown_disc_and_a_database_that_is_down_are_told_apart() {
        let none = copies(&Fake::new(404, b""), DISC, TOC).unwrap();
        assert!(none.iter().all(|a| *a == Ok(None)));
        let down = copies(&Fake::new(503, b""), DISC, TOC).unwrap();
        assert!(down.iter().all(Result::is_err));
    }
}
