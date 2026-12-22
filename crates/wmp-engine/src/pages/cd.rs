//! The audio CD screen.

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use wmp_core::say;
use wmp_core::words::tr;

use super::screens::on_off;
use super::*;

/// The open audio CD as the window's CD screen knows it.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
#[allow(clippy::upper_case_acronyms)]
pub struct CD {
    /// The album.
    pub title: String,
    /// The artist.
    pub artist: String,
    /// The year.
    pub year: String,
    /// The tracks.
    pub tracks: Vec<CDTrack>,
    /// The format chosen.
    pub format: String,
    /// The formats there are.
    pub formats: Vec<String>,
    /// The quality chosen.
    pub quality: String,
    /// The qualities there are.
    pub qualities: Vec<String>,
    /// Where copies go.
    pub folder: String,
    /// How files are named.
    pub template: String,
    /// Read every sector twice.
    pub secure: bool,
    /// The drive's offset.
    pub offset: i64,
    /// Compare copies with other people's.
    pub compare: bool,
    /// A copy or an image is being made.
    pub busy: bool,
    /// How far along.
    pub percent: i64,
    /// What is happening.
    pub status: String,
    /// What the lookup found.
    pub lookup: String,
    /// The report of the last copy.
    pub report: String,
    /// Where images go.
    #[serde(rename = "imageDir")]
    pub image_dir: String,
    /// The disc is in a drive, where careful reading and the drive offset mean something.
    pub drive: bool,
    /// A lookup may start.
    #[serde(rename = "canLookUp")]
    pub can_look_up: bool,
}

/// One track: its tick, and how its copy is going.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
#[allow(clippy::upper_case_acronyms)]
pub struct CDTrack {
    /// Its number.
    pub number: i64,
    /// Its title.
    pub title: String,
    /// Its artist.
    pub artist: String,
    /// Its length.
    #[serde(rename = "durationSec")]
    pub duration_sec: f64,
    /// Ticked for copying.
    pub checked: bool,
    /// How far its copy is.
    pub percent: i64,
    /// How its copy went.
    pub result: String,
    /// Playing now.
    pub playing: bool,
    /// A data track, which a copy leaves out.
    pub data: bool,
}

/// The one after `cur` in a list, wrapping; the first when `cur` isn't in it.
fn next(list: &[String], cur: &str) -> String {
    match list.iter().position(|v| v == cur) {
        _ if list.is_empty() => cur.to_string(),
        Some(i) => list[(i + 1) % list.len()].clone(),
        None => list[0].clone(),
    }
}

impl Builder {
    /// The CD screen's panel: tracks with their ticks, the copy choices, look up, images.
    pub(super) fn cd(&mut self) {
        self.page(tr("Audio CD"), "music");
        let Some(c) = self.st().cd.clone() else {
            self.add(notice(
                "no-cd",
                "info",
                "",
                tr("No audio CD is open. Put one in a drive and open it from the start page."),
            ));
            return;
        };
        let title = if c.title.is_empty() {
            tr("Audio CD").to_string()
        } else {
            c.title.clone()
        };
        self.page(&title, "music");
        let mut head = Vec::new();
        if !c.artist.is_empty() {
            head.push(c.artist.clone());
        }
        if !c.year.is_empty() {
            head.push(c.year.clone());
        }
        head.push(format!(
            "{} {}",
            c.tracks.len(),
            if c.tracks.len() == 1 {
                "track"
            } else {
                "tracks"
            }
        ));
        self.add(text("album", &title, "pageTitle"));
        self.add(caption("album-sub", &head.join(" · ")));
        self.add(list(
            "names",
            tr("Names"),
            vec![
                item(
                    "name-album",
                    tr("Album"),
                    &c.title,
                    tr("Change…"),
                    "edit",
                    Some(command("app.cd.album", "album", None)),
                ),
                item(
                    "name-artist",
                    tr("Artist"),
                    &c.artist,
                    tr("Change…"),
                    "edit",
                    Some(command("app.cd.album", "artist", None)),
                ),
                item(
                    "name-year",
                    tr("Year"),
                    &c.year,
                    tr("Change…"),
                    "edit",
                    Some(command("app.cd.album", "year", None)),
                ),
            ],
        ));
        if !c.status.is_empty() {
            self.add(notice("status", "info", "", &c.status));
        }
        if c.busy {
            self.add(para(
                "overall",
                &say!("Copying: {percent}%", percent = c.percent),
            ));
        }
        let mut tracks = Vec::with_capacity(c.tracks.len());
        for t in &c.tracks {
            let num = t.number.to_string();
            // The tick box says what ticking does: this track is copied.
            let tick = if t.title.is_empty() {
                say!("Copy track {number}", number = t.number)
            } else {
                say!(
                    "Copy track {number}, {title}",
                    number = t.number,
                    title = t.title
                )
            };
            let mut p = props(json!({
                "title": if t.title.is_empty() { say!("Track {number}", number = t.number) } else { t.title.clone() },
                "number": t.number,
                "durationSec": t.duration_sec as i64,
                "checked": t.checked,
                "itemId": num,
                "toggle": command("app.cd.toggle", &num, None),
                "tickLabel": tick,
                "rename": command("app.cd.rename", &num, None),
            }));
            if !t.artist.is_empty() {
                p.insert("artist".into(), json!(t.artist));
            }
            if t.playing {
                p.insert("playing".into(), json!(true));
            }
            if t.percent > 0 && t.percent < 100 {
                p.insert("progress".into(), Value::from(t.percent as f64 / 100.0));
            }
            // A short result after the length: how its copy went, or why it isn't copied.
            if t.data {
                p.insert("note".into(), json!(tr("Data track: not copied")));
            } else if !t.result.is_empty() {
                p.insert("note".into(), json!(t.result));
            }
            let mut n = node("Track", &format!("track-{}", t.number), p, vec![]);
            if !t.data {
                n.action = Some(Box::new(command("app.cd.play", &num, None)));
            }
            tracks.push(n);
        }
        self.add(node(
            "TrackList",
            "tracks",
            props(json!({ "showNumbers": true, "showArtist": c.artist.is_empty(), "showDuration": true })),
            tracks,
        ));
        let mut lookup = button(
            "lookup",
            tr("Look up names"),
            "secondary",
            Some(command("app.cd.lookup", "", None)),
        );
        if !c.can_look_up {
            lookup.action = None;
        }
        self.add(row(
            "select",
            vec![
                button(
                    "select-all",
                    tr("Tick all"),
                    "ghost",
                    Some(command("app.cd.all", "", None)),
                ),
                button(
                    "select-none",
                    tr("Tick none"),
                    "ghost",
                    Some(command("app.cd.none", "", None)),
                ),
                lookup,
            ],
        ));
        if !c.lookup.is_empty() {
            self.add(caption("lookup-note", &c.lookup));
        }
        let folder = if c.folder.is_empty() {
            tr("Not chosen")
        } else {
            &c.folder
        };
        let mut opts = vec![
            item(
                "format",
                tr("Format"),
                "",
                &c.format,
                "music",
                Some(command("app.cd.format", &next(&c.formats, &c.format), None)),
            ),
            item(
                "quality",
                tr("Quality"),
                "",
                &c.quality,
                "",
                Some(command(
                    "app.cd.quality",
                    &next(&c.qualities, &c.quality),
                    None,
                )),
            ),
            item(
                "folder",
                tr("Folder"),
                folder,
                tr("Choose…"),
                "folder",
                Some(command("app.cd.folder", "", None)),
            ),
            item(
                "template",
                tr("Names of files"),
                &c.template,
                tr("Change…"),
                "edit",
                Some(command("app.cd.template", "", None)),
            ),
        ];
        if c.drive {
            // An image reads the same every time: these only mean something for a drive.
            opts.push(item(
                "secure",
                tr("Check every read twice"),
                tr("Each track is read twice, and again wherever the two disagree. A spot that never reads becomes silence, and the report says how much."),
                on_off(c.secure),
                "shield",
                Some(command("app.cd.secure", "", Some(props(json!({ "on": !c.secure }))))),
            ));
            opts.push(item(
                "offset",
                tr("Drive offset"),
                tr("Corrects a drive that reads a few samples early or late. Leave it at 0 unless you know your drive's figure."),
                &c.offset.to_string(),
                "settings",
                Some(command("app.cd.offset", "", None)),
            ));
        }
        opts.push(item(
            "compare",
            tr("Compare with other people's copies"),
            crate::cd::ripsum::VERIFY_NOTICE,
            on_off(c.compare),
            "check",
            Some(command(
                "app.cd.compare",
                "",
                Some(props(json!({ "on": !c.compare }))),
            )),
        ));
        self.add(list("options", tr("Copy"), opts));
        let mut copy = button(
            "copy",
            tr("Copy ticked tracks"),
            "primary",
            Some(command("app.cd.copy", "", None)),
        );
        let mut img = button(
            "image",
            tr("Make image"),
            "secondary",
            Some(command("app.cd.image", "", None)),
        );
        let mut stop = button(
            "stop",
            tr("Stop copying"),
            "secondary",
            Some(command("app.cd.stop", "", None)),
        );
        if c.busy {
            copy.action = None;
            img.action = None;
        } else {
            stop.action = None;
        }
        self.add(row("do", vec![copy, img, stop]));
        if !c.report.is_empty() {
            self.add(caption("report", &c.report));
        }
        self.add(dock("dock", &["select", "back"], vec![]));
    }
}
