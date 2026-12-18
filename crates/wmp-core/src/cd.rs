//! What an audio CD holds, and the CD screen's own logic: names from a lookup, which tracks are ticked,
//! the copy job and its report, and what the screen says. The copying itself is the helper's and the
//! encoder's.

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
    /// The tracks with sound.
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
                    a.iter()
                        .filter(|t| flag(t, "audio"))
                        .map(|t| CdTrack {
                            number: int(t, "number"),
                            start: int(t, "start"),
                            end: int(t, "end"),
                            title: s(t, "title"),
                            performer: s(t, "performer"),
                            isrc: s(t, "isrc"),
                            pre_emphasis: flag(t, "preEmphasis"),
                        })
                        .collect()
                })
                .unwrap_or_default(),
        }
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
                    format!("Track {}", t.number)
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
            let position = int(t, "number") - 1;
            if position < 0 || position as usize >= self.info.tracks.len() {
                continue;
            }
            let i = position as usize;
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
        let total = self.info.tracks.len() as u32;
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
}

/// The copy report's file name: `Album - copy report.txt`.
pub fn report_file_name(album: &str) -> String {
    format!(
        "{} - copy report.txt",
        crate::rip::safe_part(if album.is_empty() { "CD" } else { album })
    )
}

/// The copy report's text. `when` is a ready-written time (ISO 8601).
pub fn report_text(job: &RipJob, results: &[RipResult], version: &str, when: &str) -> String {
    let format_name = crate::rip::rip_format(&job.format).map_or(job.format.as_str(), |f| f.name);
    let mut l = vec![
        format!("WittyMediaPlayer {version}, copied {when}"),
        format!("Format: {format_name}"),
        format!(
            "Reading: {}, drive offset {} samples",
            if job.secure { "checked twice" } else { "once" },
            job.offset
        ),
        String::new(),
    ];
    for r in results {
        if r.ok {
            let name = std::path::Path::new(&r.path)
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            l.push(format!(
                "Track {:02}: {}. CRC {}, {} retries, {} unreadable sectors. {}",
                r.number, r.quality, r.crc, r.retries, r.unreadable, name
            ));
        } else {
            l.push(format!("Track {:02}: not copied. {}", r.number, r.error));
        }
    }
    l.join("\n") + "\n"
}

/// What the CD screen says.
pub mod say {
    /// "1 track", "2 tracks".
    pub fn count(n: usize) -> String {
        format!("{n} {}", if n == 1 { "track" } else { "tracks" })
    }
    pub fn tracks(n: usize) -> String {
        format!("{}.", count(n))
    }
    pub const END_OF_DISC: &str = "The end of the disc.";
    pub const TICK_FIRST: &str = "Tick the tracks to copy first.";
    pub const CHOOSE_FOLDER: &str = "Choose a folder that exists to copy to.";
    pub const DRIVE_BUSY: &str =
        "The drive can't copy and play at once. Stop copying first, or wait until it's done.";
    pub const STOPPING: &str = "Stopping…";
    pub const MAKING_IMAGE: &str = "Making an image of the disc…";
    pub const LOOKING_UP: &str = "Asking MusicBrainz about this disc…";
    pub const LOOKUP_UNREACHABLE: &str =
        "MusicBrainz couldn't be reached. You can still type the names in.";
    pub const LOOKUP_UNKNOWN: &str =
        "MusicBrainz doesn't know this disc yet. You can type the names in.";
    pub const NAMES_APPLIED: &str =
        "Names from MusicBrainz. You can change any of them: choose a track and press F2.";

    pub fn copying(n: usize) -> String {
        format!("Copying {}…", count(n))
    }
    pub fn stopped(good: usize, total: usize) -> String {
        let were = if good == 1 { "was" } else { "were" };
        format!("Stopped. {good} of {} {were} finished, and the unfinished file was removed.", count(total))
    }
    pub fn copied(good: usize, total: usize, folder: &str) -> String {
        format!("Copied {good} of {} to {folder}.", count(total))
    }
    /// A ripped track's note on the panel.
    pub fn busy_opening() -> &'static str {
        "A CD is being copied. Stop that or let it finish first."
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
        assert!(report.contains("Track 03: not copied. Unreadable."));
        assert_eq!(report_file_name("A/B"), "A_B - copy report.txt");
        assert_eq!(say::copied(1, 1, "/out"), "Copied 1 of 1 track to /out.");
    }

    // 0.9 said "1 tracks." and "Copying 1 tracks…".
    #[test]
    fn one_track_is_a_track() {
        assert_eq!((say::tracks(1), say::tracks(2), say::tracks(0)), ("1 track.".into(), "2 tracks.".into(), "0 tracks.".into()));
        assert_eq!((say::copying(1), say::copying(3)), ("Copying 1 track…".into(), "Copying 3 tracks…".into()));
        assert_eq!(say::copied(2, 3, "/out"), "Copied 2 of 3 tracks to /out.");
        assert_eq!(say::stopped(1, 4), "Stopped. 1 of 4 tracks was finished, and the unfinished file was removed.");
        assert_eq!(say::stopped(0, 1), "Stopped. 0 of 1 track were finished, and the unfinished file was removed.");
    }

    // A lookup names the release's tracks by their place on it, which is the order of the disc's audio tracks: on a
    // disc whose first track is data, the music starts at track 2 and is the release's track 1.
    #[test]
    fn lookup_names_go_by_place_among_the_audio_tracks() {
        let info = CdInfo::from_json(&json!({"path":"/d/disc.cue","drive":false,"discId":"x","toc":"y",
            "tracks":[{"number":1,"audio":false,"start":0,"end":150},{"number":2,"audio":true,"start":150,"end":300},{"number":3,"audio":true,"start":300,"end":450}]}));
        let mut sheet = CdSheet::new(info);
        sheet.apply_match(&json!({"title":"An Album","tracks":[{"number":1,"title":"First"},{"number":2,"title":"Second"}]}));
        assert_eq!(sheet.info.tracks.iter().map(|t| t.number).collect::<Vec<_>>(), [2, 3]);
        assert_eq!((sheet.rows[0].title.as_str(), sheet.rows[1].title.as_str()), ("First", "Second"));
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
}
