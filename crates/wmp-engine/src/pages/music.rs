//! Music: the row that says what plays on under the pages, and the page of an album.

use serde::{Deserialize, Serialize};
use serde_json::json;
use wmp_core::say;
use wmp_core::words::tr;

use super::*;

/// The music that plays on while a page is open.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Now {
    /// The song.
    pub title: String,
    /// Who plays it.
    pub artist: String,
    /// It isn't paused.
    pub playing: bool,
    /// There is something before and after it.
    pub steps: bool,
}

/// The songs of a folder.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Album {
    /// What it is called: the songs' own word for it, or the folder's name.
    pub title: String,
    /// Whose it is. Empty when it isn't said, or there are several.
    pub artist: String,
    /// The year.
    pub year: String,
    /// The window's name for its picture. Empty when it has none.
    pub cover: String,
    /// The songs, in order.
    pub songs: Vec<Song>,
    /// They are still being read.
    pub reading: bool,
}

/// One of an album's.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Song {
    /// What it is called.
    pub title: String,
    /// Who plays it.
    pub artist: String,
    /// Its number on its disc. 0 is unsaid.
    pub number: u32,
    /// The disc it is on. 0 is unsaid.
    pub disc: u32,
    /// How long it is, in seconds.
    pub seconds: f64,
    /// It is the one that plays.
    pub here: bool,
}

impl Builder {
    /// What plays on under the page.
    pub(super) fn now_row(&mut self) {
        let Some(now) = self.st().now.clone() else {
            return;
        };
        let label = if now.playing { tr("Pause") } else { tr("Play") };
        let mut play = button(
            "now-play",
            label,
            "primary",
            Some(command("app.now.play", "", None)),
        );
        set(&mut play, "icon", json!("music"));
        let mut kids = vec![play];
        if now.steps {
            for (id, label, op) in [
                ("now-previous", tr("Previous"), "app.now.previous"),
                ("now-next", tr("Next"), "app.now.next"),
            ] {
                kids.push(button(id, label, "ghost", Some(command(op, "", None))));
            }
        }
        kids.push(button(
            "now-show",
            tr("Show it"),
            "ghost",
            Some(command("app.now.show", "", None)),
        ));
        kids.push(button(
            "now-album",
            tr("Album"),
            "ghost",
            Some(navigate(&format!("/page/{PAGE_ALBUM}"))),
        ));
        let words = if now.artist.is_empty() {
            now.title
        } else {
            say!("{title}, {artist}", title = now.title, artist = now.artist)
        };
        self.add(caption("now-what", &words));
        self.add(row("now", kids));
    }

    /// The songs of the folder that plays.
    pub(super) fn album(&mut self) {
        self.page(tr("Album"), "album");
        self.nav(PAGE_ALBUM);
        self.page_notice();
        let a = self.st().album.clone();
        if a.songs.is_empty() {
            let words = if a.reading {
                tr("Reading the songs…")
            } else {
                tr("Play a song, and the songs beside it are here.")
            };
            self.add(para("album-none", words));
            self.add(dock("dock", &["select", "back"], vec![]));
            return;
        }
        let length: f64 = a.songs.iter().map(|s| s.seconds).sum();
        let count = match a.songs.len() {
            1 => tr("1 song").to_string(),
            n => say!("{n} songs", n),
        };
        let length = if length >= 1.0 {
            format_time(length)
        } else {
            String::new()
        };
        let facts: Vec<Value> = [
            ("year", a.year.clone()),
            ("songs", count),
            ("runtime", length),
        ]
        .into_iter()
        .filter(|f| !f.1.is_empty())
        .map(|(id, value)| json!({ "id": id, "value": value }))
        .collect();
        let mut p = props(json!({
            "layout": "poster",
            "title": a.title,
            "tagline": a.artist,
            "facts": facts,
            "itemId": "album",
            "kind": "album",
        }));
        if !a.cover.is_empty() {
            let picture = json!({ "url": a.cover, "width": 600, "height": 600, "aspect": "1/1", "kind": "poster" });
            p.insert("images".into(), json!({ "poster": picture }));
        }
        self.add(node("DetailHeader", "album", p, vec![]));
        let mut play = button(
            "album-play",
            tr("Play it all"),
            "primary",
            Some(command("app.album.play", "0", None)),
        );
        set(&mut play, "icon", json!("play"));
        let mut tools = vec![play];
        if a.songs.len() > 1 {
            tools.push(button(
                "album-mix",
                tr("Mix it"),
                "secondary",
                Some(command("app.album.mix", "", None)),
            ));
        }
        tools.push(button(
            "album-add",
            tr("Put it in the queue"),
            "ghost",
            Some(command("app.album.add", "", None)),
        ));
        self.add(row("album-tools", tools));
        // Every song says who plays it only where that isn't the album's.
        let several = a.songs.iter().any(|s| s.artist != a.artist);
        let discs = a.songs.iter().map(|s| s.disc).max().unwrap_or(0);
        let songs = a
            .songs
            .iter()
            .enumerate()
            .map(|(i, s)| {
                let mut p = props(json!({
                    "title": s.title,
                    "itemId": i.to_string(),
                }));
                if s.number > 0 {
                    p.insert("number".into(), json!(s.number));
                }
                if discs > 1 && s.disc > 0 {
                    p.insert("disc".into(), json!(s.disc));
                }
                if s.seconds >= 1.0 {
                    p.insert("durationSec".into(), json!(s.seconds as i64));
                }
                if several && !s.artist.is_empty() {
                    p.insert("artist".into(), json!(s.artist));
                }
                if s.here {
                    p.insert("playing".into(), json!(true));
                }
                let mut n = node("Track", &format!("song-{i}"), p, vec![]);
                n.action = Some(Box::new(command("app.album.play", &i.to_string(), None)));
                n
            })
            .collect();
        let mut p =
            props(json!({ "showNumbers": true, "showArtist": several, "showDuration": true }));
        if discs > 1 {
            p.insert("discs".into(), json!(discs));
        }
        self.add(node("TrackList", "songs", p, songs));
        if a.reading {
            self.add(caption("album-reading", tr("Reading the songs…")));
        }
        self.add(dock("dock", &["select", "back"], vec![]));
    }
}
