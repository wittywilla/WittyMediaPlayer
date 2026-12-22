//! What an audio CD holds, and the CD screen's own logic: names from a lookup, which tracks are ticked,
//! the copy job and its report, and what the screen says. The copying itself is the helper's and the
//! encoder's.

use crate::later;
use crate::say;
use crate::words::tr;
use serde_json::Value;

use crate::rip::{RipNames, RipOptions};

#[derive(Clone, Debug, PartialEq, Default)]
pub struct CdTrack {
    pub number: i32,
    /// In sectors, 75 to the second.
    pub start: i32,
    pub end: i32,
    pub title: String,
    pub performer: String,
    pub isrc: String,
    pub pre_emphasis: bool,
}

impl CdTrack {
    pub fn seconds(&self) -> f64 {
        f64::from(self.end - self.start) / 75.0
    }
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct CdInfo {
    pub path: String,
    pub drive: bool,
    pub title: String,
    pub performer: String,
    pub date: String,
    pub disc_id: String,
    pub toc: String,
    /// The tracks with sound. Sound hidden before track 1 is the first of them, number 0.
    pub tracks: Vec<CdTrack>,
    pub warnings: Vec<String>,
}

fn s(o: &Value, k: &str) -> String {
    o.get(k).and_then(Value::as_str).unwrap_or("").to_string()
}

fn int(o: &Value, k: &str) -> i32 {
    crate::theme::json_int(o.get(k), 0)
}

impl CdInfo {
    pub fn from_json(o: &Value) -> CdInfo {
        let flag = |v: &Value, k: &str| v.get(k).and_then(Value::as_bool).unwrap_or(false);
        let audio = o.get("tracks").and_then(Value::as_array);
        let audio = audio.and_then(|a| a.iter().find(|t| flag(t, "audio")));
        let hidden = audio.filter(|_| flag(o, "hidden")).map(|t| CdTrack {
            number: 0,
            start: int(t, "pregap"),
            end: int(t, "start"),
            title: tr(say::HIDDEN_TRACK).into(),
            pre_emphasis: flag(t, "preEmphasis"),
            ..CdTrack::default()
        });
        CdInfo {
            path: s(o, "path"),
            drive: flag(o, "drive"),
            title: s(o, "title"),
            performer: s(o, "performer"),
            date: s(o, "date"),
            disc_id: s(o, "discId"),
            toc: s(o, "toc"),
            warnings: o
                .get("warnings")
                .and_then(Value::as_array)
                .map(|a| {
                    a.iter()
                        .map(|v| v.as_str().unwrap_or("").to_string())
                        .collect()
                })
                .unwrap_or_default(),
            tracks: o
                .get("tracks")
                .and_then(Value::as_array)
                .map(|a| {
                    let tracks = a.iter().filter(|t| flag(t, "audio"));
                    hidden
                        .into_iter()
                        .chain(tracks.map(|t| CdTrack {
                            number: int(t, "number"),
                            start: int(t, "start"),
                            end: int(t, "end"),
                            title: s(t, "title"),
                            performer: s(t, "performer"),
                            isrc: s(t, "isrc"),
                            pre_emphasis: flag(t, "preEmphasis"),
                        }))
                        .collect()
                })
                .unwrap_or_default(),
        }
    }

    /// The track a disc starts on: the first the disc itself lists, not one hidden before it.
    pub fn first_track(&self) -> usize {
        self.tracks.iter().position(|t| t.number > 0).unwrap_or(0)
    }

    /// How many tracks the disc lists.
    pub fn listed(&self) -> usize {
        self.tracks.iter().filter(|t| t.number > 0).count()
    }

    /// Where a track starts, in seconds from the first one.
    pub fn start_of(&self, index: usize) -> f64 {
        match (self.tracks.first(), self.tracks.get(index)) {
            (Some(first), Some(t)) => f64::from(t.start - first.start) / 75.0,
            _ => 0.0,
        }
    }
}

/// The CD screen's rows and the names it copies under.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct CdSheet {
    pub info: CdInfo,
    pub album: String,
    pub artist: String,
    pub year: String,
    /// One per track: ticked, and its name.
    pub rows: Vec<CdRow>,
    pub cover_release: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct CdRow {
    pub checked: bool,
    pub title: String,
}

impl CdSheet {
    pub fn new(info: CdInfo) -> CdSheet {
        let rows = info
            .tracks
            .iter()
            .map(|t| CdRow {
                checked: true,
                title: if t.title.is_empty() {
                    say!("Track {number}", number = t.number)
                } else {
                    t.title.clone()
                },
            })
            .collect();
        CdSheet {
            album: info.title.clone(),
            artist: info.performer.clone(),
            year: info.date.chars().take(4).collect(),
            info,
            rows,
            cover_release: None,
        }
    }

    /// Names from the lookup, as the updater gives them. A position that isn't a track is ignored.
    pub fn apply_match(&mut self, m: &Value) {
        self.album = s(m, "title");
        self.artist = s(m, "artist");
        self.year = s(m, "date").chars().take(4).collect();
        for t in m
            .get("tracks")
            .and_then(Value::as_array)
            .map(|a| a.as_slice())
            .unwrap_or(&[])
        {
            let Ok(position) = usize::try_from(int(t, "number") - 1) else {
                continue;
            };
            let i = self.info.first_track() + position;
            if i >= self.info.tracks.len() {
                continue;
            }
            self.rows[i].title = s(t, "title");
            self.info.tracks[i].performer = s(t, "artist");
        }
        self.cover_release = m
            .get("hasCover")
            .and_then(Value::as_bool)
            .filter(|&h| h)
            .map(|_| s(m, "releaseId"));
    }

    pub fn set_checked(&mut self, numbers: &[i32]) {
        for (i, r) in self.rows.iter_mut().enumerate() {
            r.checked = self
                .info
                .tracks
                .get(i)
                .is_some_and(|t| numbers.contains(&t.number));
        }
    }

    pub fn checked_tracks(&self) -> Vec<i32> {
        self.rows
            .iter()
            .zip(&self.info.tracks)
            .filter(|(r, _)| r.checked)
            .map(|(_, t)| t.number)
            .collect()
    }

    pub fn toggle(&mut self, row: usize) {
        if let Some(r) = self.rows.get_mut(row) {
            r.checked = !r.checked;
        }
    }

    pub fn all(&mut self, on: bool) {
        self.rows.iter_mut().for_each(|r| r.checked = on);
    }

    pub fn build_job(&self, opts: &RipOptions) -> RipJob {
        let album = self.album.trim().to_string();
        let album_artist = self.artist.trim().to_string();
        let year = self.year.trim().to_string();
        let wanted = self.checked_tracks();
        let total = self.info.listed() as u32;
        let tracks = self
            .info
            .tracks
            .iter()
            .enumerate()
            .filter(|(_, t)| wanted.contains(&t.number))
            .map(|(i, t)| {
                let title = self
                    .rows
                    .get(i)
                    .map(|r| r.title.clone())
                    .unwrap_or_default();
                let artist = if t.performer.is_empty() {
                    album_artist.clone()
                } else {
                    t.performer.clone()
                };
                RipTrackJob {
                    number: t.number,
                    names: RipNames {
                        artist: artist.clone(),
                        album_artist: album_artist.clone(),
                        album: album.clone(),
                        title: title.clone(),
                        year: year.clone(),
                        track: t.number.max(0) as u32,
                        tracks: total,
                        disc: 0,
                    },
                    tags: TrackTags {
                        title,
                        artist,
                        album: album.clone(),
                        album_artist: album_artist.clone(),
                        date: year.clone(),
                        isrc: t.isrc.clone(),
                        track: t.number,
                        track_total: total as i32,
                    },
                }
            })
            .collect();
        RipJob {
            source: self.info.path.clone(),
            tracks,
            format: opts.format.clone(),
            quality: opts.quality.clone(),
            folder: opts.folder.trim().to_string(),
            name_template: opts.template.trim().to_string(),
            secure: opts.secure && self.info.drive,
            offset: if self.info.drive { opts.offset } else { 0 },
            compare: opts.compare,
            album,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct TrackTags {
    pub title: String,
    pub artist: String,
    pub album: String,
    pub album_artist: String,
    pub date: String,
    pub isrc: String,
    pub track: i32,
    pub track_total: i32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct RipTrackJob {
    pub number: i32,
    pub names: RipNames,
    pub tags: TrackTags,
}

#[derive(Clone, Debug, PartialEq)]
pub struct RipJob {
    pub source: String,
    pub tracks: Vec<RipTrackJob>,
    pub format: String,
    pub quality: String,
    pub folder: String,
    pub name_template: String,
    pub secure: bool,
    pub offset: i32,
    /// Compare the copies with other people's.
    pub compare: bool,
    /// For the report.
    pub album: String,
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct RipResult {
    pub number: i32,
    pub ok: bool,
    pub path: String,
    pub crc: String,
    pub quality: String,
    pub error: String,
    pub verified: bool,
    pub retries: i32,
    pub unreadable: i32,
    /// What comparing it with other people's copies said, when it was compared.
    pub copies: String,
}

/// The copy report's file name: `Album - copy report.txt`.
pub fn report_file_name(album: &str) -> String {
    say!(
        "{safe_part} - copy report.txt",
        safe_part = crate::rip::safe_part(if album.is_empty() { "CD" } else { album })
    )
}

/// The copy report's text. `when` is a ready-written time (ISO 8601).
pub fn report_text(job: &RipJob, results: &[RipResult], version: &str, when: &str) -> String {
    let format_name = crate::rip::rip_format(&job.format).map_or(job.format.as_str(), |f| f.name);
    let mut l = vec![
        say!("WittyMediaPlayer {version}, copied {when}", version, when),
        say!("Format: {format_name}", format_name),
        say!(
            "Reading: {once}, drive offset {offset} samples",
            once = if job.secure {
                tr("checked twice")
            } else {
                tr("once")
            },
            offset = job.offset
        ),
        String::new(),
    ];
    for r in results {
        if r.ok {
            let name = std::path::Path::new(&r.path)
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            l.push(say!("Track {number}: {quality}. CRC {crc}, {retries} retries, {unreadable} unreadable sectors. {name}", number = format_args!("{:02}", r.number), quality = r.quality, crc = r.crc, retries = r.retries, unreadable = r.unreadable, name));
            if !r.copies.is_empty() {
                l.push(say!(
                    "    Other people's copies: {copies}",
                    copies = r.copies
                ));
            }
        } else {
            l.push(say!(
                "Track {number}: not copied. {error}",
                number = format_args!("{:02}", r.number),
                error = r.error
            ));
        }
    }
    l.join("\n") + "\n"
}

/// The theme the CD screen's classic look starts from, and the colours it changes: the early-desktop glass blues, a
/// teal gel and amber (the old CD page's).
pub const CLASSIC_THEME: &str = "midnight";
pub const CLASSIC_COLOURS: &[(&str, &str)] = &[
    ("bg", "#0c132c"),
    ("bg2", "#16234a"),
    ("bg3", "#1c2d5c"),
    ("bg4", "#243a6e"),
    ("accent", "#2fd6c0"),
    ("accentHover", "#26bca8"),
    ("accentFg", "#05101c"),
    ("accentText", "#2fd6c0"),
    ("accentSoft", "#2fd6c024"),
    ("accentLine", "#2fd6c073"),
    ("brandAccent", "#ffb43c"),
    ("controlLine", "#2fd6c0"),
    ("focus", "#ffb43c"),
];

/// What the Look choice says.
pub fn look_name(classic: bool) -> &'static str {
    if classic {
        tr("Classic")
    } else {
        tr("App theme")
    }
}

/// What the CD screen's now-playing strip says about the track it is on.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct NowPlaying {
    /// The track's name.
    pub title: String,
    /// "Artist, Album", or whichever of them there is.
    pub artist: String,
    /// The readout: "03 01:25", or "03 -02:40" counting down.
    pub lcd: String,
}

/// How far into the track at `index` a position of the whole disc is, in seconds, never below 0.
pub fn within_track(info: &CdInfo, index: usize, position: f64) -> f64 {
    let len = info.tracks.get(index).map_or(0.0, CdTrack::seconds);
    (position - info.start_of(index)).clamp(0.0, len.max(0.0))
}

/// The now-playing strip for the track at `index`, `within` seconds into it (0 while stopped). `left` counts down.
pub fn now_playing(sheet: &CdSheet, index: usize, within: f64, left: bool) -> NowPlaying {
    let (Some(track), Some(row)) = (sheet.info.tracks.get(index), sheet.rows.get(index)) else {
        return NowPlaying {
            title: tr("No disc").into(),
            artist: String::new(),
            lcd: "-- --:--".into(),
        };
    };
    let who = if track.performer.is_empty() {
        sheet.artist.as_str()
    } else {
        track.performer.as_str()
    };
    let artist = match (who.is_empty(), sheet.album.is_empty()) {
        (true, _) => sheet.album.clone(),
        (false, true) => who.to_string(),
        (false, false) => format!("{who}, {}", sheet.album),
    };
    let len = track.seconds();
    let shown = (if left {
        (len - within).max(0.0)
    } else {
        within.max(0.0)
    }) as i64;
    let lcd = format!(
        "{:02} {}{:02}:{:02}",
        track.number,
        if left { "-" } else { "" },
        shown / 60,
        shown % 60
    );
    NowPlaying {
        title: row.title.clone(),
        artist,
        lcd,
    }
}

/// What the CD screen says.
pub mod say {
    use super::{later, say, tr};

    /// "1 track", "2 tracks".
    pub fn count(n: usize) -> String {
        if n == 1 {
            tr("1 track").into()
        } else {
            say!("{n} tracks", n)
        }
    }
    pub fn tracks(n: usize) -> String {
        format!("{}.", count(n))
    }
    /// The name of the sound before track 1.
    pub const HIDDEN_TRACK: &str = later!("Hidden track");
    pub const END_OF_DISC: &str = later!("The end of the disc.");
    pub const TICK_FIRST: &str = later!("Tick the tracks to copy first.");
    pub const CHOOSE_FOLDER: &str = later!("Choose a folder that exists to copy to.");
    pub const DRIVE_BUSY: &str = later!(
        "The drive can't copy and play at once. Stop copying first, or wait until it's done."
    );
    pub const STOPPING: &str = later!("Stopping…");
    pub const MAKING_IMAGE: &str = later!("Making an image of the disc…");
    pub const LOOKING_UP: &str = later!("Asking MusicBrainz about this disc…");
    pub const LOOKUP_UNREACHABLE: &str =
        later!("MusicBrainz couldn't be reached. You can still type the names in.");
    pub const LOOKUP_UNKNOWN: &str =
        later!("MusicBrainz doesn't know this disc yet. You can type the names in.");
    /// The readout's name, for a screen reader.
    pub const LCD: &str =
        later!("Track and time. Click to switch between time gone and time left.");
    pub const COVER: &str = later!("The album's cover");
    pub const NO_COVER: &str = later!("No cover");
    pub const SEEK: &str = later!("Position in this track");
    pub const LOOK: &str = later!("How this screen looks");
    pub const NAMES_APPLIED: &str =
        later!("Names from MusicBrainz. You can change any of them: choose a track and press F2.");

    pub fn copying(n: usize) -> String {
        say!("Copying {count}…", count = count(n))
    }
    pub fn stopped(good: usize, total: usize) -> String {
        let count = count(total);
        if good == 1 {
            say!(
                "Stopped. 1 of {count} was finished, and the unfinished file was removed.",
                count
            )
        } else {
            say!(
                "Stopped. {good} of {count} were finished, and the unfinished file was removed.",
                good,
                count
            )
        }
    }
    pub fn copied(good: usize, total: usize, folder: &str) -> String {
        say!(
            "Copied {good} of {count} to {folder}.",
            good,
            count = count(total),
            folder
        )
    }
    /// A ripped track's note on the panel.
    pub fn busy_opening() -> &'static str {
        tr("A CD is being copied. Stop that or let it finish first.")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::CdSettings;
    use serde_json::json;

    fn disc() -> CdInfo {
        CdInfo::from_json(
            &json!({"path":"/d/disc.cue","drive":false,"title":"Made Here","performer":"The Testers","date":"1999-02-03","discId":"x","toc":"y",
            "tracks":[{"number":1,"audio":true,"start":0,"end":150,"title":"Song 1"},{"number":2,"audio":true,"start":150,"end":300,"title":"Song 2"},{"number":3,"audio":false,"start":300,"end":400}]}),
        )
    }

    // Was: tests/tst_core.cpp:cdScreenCopies (the job and its report; the helper and encoders are other crates')
    #[test]
    fn cd_job_names_and_report() {
        let info = disc();
        assert_eq!(info.tracks.len(), 2);
        assert_eq!(info.start_of(1), 2.0);
        assert_eq!(info.tracks[0].seconds(), 2.0);
        let mut sheet = CdSheet::new(info);
        assert_eq!(
            (
                sheet.album.as_str(),
                sheet.artist.as_str(),
                sheet.year.as_str()
            ),
            ("Made Here", "The Testers", "1999")
        );
        assert_eq!(sheet.checked_tracks(), [1, 2]);
        sheet.set_checked(&[2]);
        assert_eq!(sheet.checked_tracks(), [2]);
        let mut opts = RipOptions::from_settings(&CdSettings::default(), "/music");
        opts.set("alac", "", "/out", "{track} {title}", true, 7);
        let job = sheet.build_job(&opts);
        assert_eq!(job.tracks.len(), 1);
        // An image isn't a drive: no checked reading, no offset.
        assert!(!job.secure);
        assert_eq!(job.offset, 0);
        let t = &job.tracks[0];
        assert_eq!(
            crate::rip::rip_relative_path(&job.name_template, &t.names, "m4a"),
            "02 Song 2.m4a"
        );
        assert_eq!(
            (t.tags.track, t.tags.track_total, t.tags.artist.as_str()),
            (2, 2, "The Testers")
        );
        let results = vec![
            RipResult {
                number: 2,
                ok: true,
                path: "/out/02 Song 2.m4a".into(),
                crc: "ab12".into(),
                quality: "Lossless".into(),
                copies: "The same as 3 other copies.".into(),
                ..RipResult::default()
            },
            RipResult {
                number: 3,
                ok: false,
                error: "Unreadable.".into(),
                ..RipResult::default()
            },
        ];
        let report = report_text(&job, &results, "0.10.0", "2026-01-02T03:04:05");
        assert!(report.contains("Format: ALAC (lossless, in .m4a)"));
        assert!(report.contains("Reading: once, drive offset 0 samples"));
        assert!(report.contains(
            "Track 02: Lossless. CRC ab12, 0 retries, 0 unreadable sectors. 02 Song 2.m4a"
        ));
        assert!(report.contains("Other people's copies: The same as 3 other copies."));
        assert!(report.contains("Track 03: not copied. Unreadable."));
        assert_eq!(report_file_name("A/B"), "A_B - copy report.txt");
        assert_eq!(say::copied(1, 1, "/out"), "Copied 1 of 1 track to /out.");
    }

    #[test]
    fn sound_before_track_one_is_track_zero() {
        let info = CdInfo::from_json(&json!({"title":"Made Here","hidden":true,"tracks":[
            {"number":1,"audio":true,"pregap":0,"start":7500,"end":9000,"title":"Song 1"},{"number":2,"audio":true,"pregap":9000,"start":9000,"end":12000}]}));
        let shown: Vec<_> = info
            .tracks
            .iter()
            .map(|t| (t.number, t.start, t.end))
            .collect();
        assert_eq!(shown, [(0, 0, 7500), (1, 7500, 9000), (2, 9000, 12000)]);
        assert_eq!((info.first_track(), info.listed()), (1, 2));
        assert_eq!(info.start_of(1), 100.0, "the stream starts with it");
        let mut sheet = CdSheet::new(info);
        // Names from a lookup know nothing of it.
        sheet.apply_match(&json!({"title":"A","tracks":[{"number":1,"title":"One"},{"number":2,"title":"Two"},{"number":3,"title":"None"}]}));
        let names: Vec<_> = sheet.rows.iter().map(|r| r.title.as_str()).collect();
        assert_eq!(names, ["Hidden track", "One", "Two"]);
        let job = sheet.build_job(&RipOptions::from_settings(&CdSettings::default(), "/m"));
        assert_eq!(
            (job.tracks[0].number, job.tracks[0].tags.track_total),
            (0, 2)
        );
        assert!(
            !job.compare,
            "nobody is asked anything unless that is turned on"
        );
        assert_eq!(
            crate::rip::rip_relative_path("{track} {title}", &job.tracks[0].names, "flac"),
            "00 Hidden track.flac"
        );
    }

    // 0.9 said "1 tracks." and "Copying 1 tracks…".
    #[test]
    fn one_track_is_a_track() {
        assert_eq!(
            (say::tracks(1), say::tracks(2), say::tracks(0)),
            ("1 track.".into(), "2 tracks.".into(), "0 tracks.".into())
        );
        assert_eq!(
            (say::copying(1), say::copying(3)),
            ("Copying 1 track…".into(), "Copying 3 tracks…".into())
        );
        assert_eq!(say::copied(2, 3, "/out"), "Copied 2 of 3 tracks to /out.");
        assert_eq!(
            say::stopped(1, 4),
            "Stopped. 1 of 4 tracks was finished, and the unfinished file was removed."
        );
        assert_eq!(
            say::stopped(0, 1),
            "Stopped. 0 of 1 track were finished, and the unfinished file was removed."
        );
    }

    // A lookup names the release's tracks by their place on it, which is the order of the disc's audio tracks: on a
    // disc whose first track is data, the music starts at track 2 and is the release's track 1.
    #[test]
    fn lookup_names_go_by_place_among_the_audio_tracks() {
        let info = CdInfo::from_json(
            &json!({"path":"/d/disc.cue","drive":false,"discId":"x","toc":"y",
            "tracks":[{"number":1,"audio":false,"start":0,"end":150},{"number":2,"audio":true,"start":150,"end":300},{"number":3,"audio":true,"start":300,"end":450}]}),
        );
        let mut sheet = CdSheet::new(info);
        sheet.apply_match(&json!({"title":"An Album","tracks":[{"number":1,"title":"First"},{"number":2,"title":"Second"}]}));
        assert_eq!(
            sheet
                .info
                .tracks
                .iter()
                .map(|t| t.number)
                .collect::<Vec<_>>(),
            [2, 3]
        );
        assert_eq!(
            (sheet.rows[0].title.as_str(), sheet.rows[1].title.as_str()),
            ("First", "Second")
        );
    }

    // Was: tests/tst_core.cpp:cdScreenKeysAndNames (the names; keys are in the keys module)
    #[test]
    fn cd_names_from_a_lookup() {
        let mut sheet = CdSheet::new(disc());
        sheet.apply_match(&json!({"title":"An Album","artist":"A Band","date":"1999-02-03","releaseId":"x",
            "tracks":[{"number":1,"title":"First"},{"number":2,"title":"Second","artist":"A Guest"},{"number":99,"title":"Nope"},{"number":-1,"title":"Nope"}]}));
        assert_eq!(sheet.info.tracks[1].performer, "A Guest");
        assert_eq!(
            (sheet.rows[0].title.as_str(), sheet.rows[1].title.as_str()),
            ("First", "Second")
        );
        assert_eq!(
            (
                sheet.album.as_str(),
                sheet.artist.as_str(),
                sheet.year.as_str()
            ),
            ("An Album", "A Band", "1999")
        );
        assert_eq!(sheet.cover_release, None);
        sheet.apply_match(&json!({"title":"T","hasCover":true,"releaseId":"rel-1"}));
        assert_eq!(sheet.cover_release.as_deref(), Some("rel-1"));
        sheet.toggle(0);
        assert_eq!(sheet.checked_tracks(), [2]);
        sheet.all(true);
        assert_eq!(sheet.checked_tracks(), [1, 2]);
    }

    // Was: src/cdpage.cpp:showTrack, tick (the now-playing labels and the LCD)
    #[test]
    fn now_playing_says_the_track_the_artist_and_the_time() {
        let mut sheet = CdSheet::new(disc());
        // A first track of five minutes.
        sheet.info.tracks[0].end = 300 * 75;
        sheet.album = "Made Here".into();
        sheet.artist = "The Testers".into();
        let np = now_playing(&sheet, 0, 85.4, false);
        assert_eq!(np.title, sheet.rows[0].title);
        assert_eq!(np.artist, "The Testers, Made Here");
        assert_eq!(np.lcd, format!("{:02} 01:25", sheet.info.tracks[0].number));
        // Counting down: what is left of the track, with a minus.
        let len = sheet.info.tracks[0].seconds();
        let left = (len - 85.4) as i64;
        assert_eq!(
            now_playing(&sheet, 0, 85.4, true).lcd,
            format!(
                "{:02} -{:02}:{:02}",
                sheet.info.tracks[0].number,
                left / 60,
                left % 60
            )
        );
        // Stopped: the track's time is still shown, from its start.
        assert!(now_playing(&sheet, 0, 0.0, false).lcd.ends_with(" 00:00"));
        // A track's own performer goes first; with no names, the album alone or nothing.
        sheet.info.tracks[0].performer = "A Guest".into();
        assert_eq!(
            now_playing(&sheet, 0, 0.0, false).artist,
            "A Guest, Made Here"
        );
        sheet.info.tracks[0].performer.clear();
        sheet.artist.clear();
        assert_eq!(now_playing(&sheet, 0, 0.0, false).artist, "Made Here");
        sheet.album.clear();
        assert_eq!(now_playing(&sheet, 0, 0.0, false).artist, "");
        assert_eq!(
            now_playing(&sheet, 99, 0.0, false),
            NowPlaying {
                title: "No disc".into(),
                artist: String::new(),
                lcd: "-- --:--".into()
            }
        );
    }

    #[test]
    fn within_track_is_the_time_into_the_track() {
        let info = disc();
        let start = info.start_of(1);
        assert_eq!(within_track(&info, 1, start + 1.5), 1.5);
        assert_eq!(within_track(&info, 1, start - 4.0), 0.0);
        assert_eq!(
            within_track(&info, 1, start + 1.0e6),
            info.tracks[1].seconds()
        );
    }

    #[test]
    fn the_classic_look_is_whole_colours() {
        for (token, colour) in CLASSIC_COLOURS {
            let hex = colour.trim_start_matches('#');
            assert!(
                colour.starts_with('#') && (hex.len() == 6 || hex.len() == 8),
                "{token}"
            );
            assert!(hex.chars().all(|c| c.is_ascii_hexdigit()), "{token}");
        }
        assert_eq!(
            (look_name(true), look_name(false)),
            ("Classic", "App theme")
        );
    }
}
