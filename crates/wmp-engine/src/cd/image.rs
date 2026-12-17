//! A small reader for CD images made of one `.bin` and the `.cue` that describes it: what this program writes, and
//! the commonest form others write. It is the stand-in behind [`open_image`] until the `witty-cd` crate, which knows
//! every form images come in, takes over: it has to return the same [`CdSource`].

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

use super::discid::Toc;
use super::{CdError, CdSource, Info, LEAD_IN, ReadResult, SECTOR_BYTES, Track, info_of_toc};
use super::toc::SESSION_GAP;

pub(super) struct ImageSource {
    info: Info,
    file: File,
    file_sectors: i64,
}

/// Splits a cue line into words, keeping quoted text together.
fn words(line: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let (mut quoted, mut any) = (false, false);
    for c in line.chars() {
        match c {
            '"' => {
                quoted = !quoted;
                any = true;
            }
            c if c.is_whitespace() && !quoted => {
                if any || !cur.is_empty() {
                    out.push(std::mem::take(&mut cur));
                    any = false;
                }
            }
            c => cur.push(c),
        }
    }
    if any || !cur.is_empty() {
        out.push(cur);
    }
    out
}

fn parse_msf(s: &str) -> Option<i64> {
    let p: Vec<&str> = s.split(':').collect();
    if p.len() != 3 {
        return None;
    }
    let n: Vec<i64> = p.iter().map(|x| x.parse().ok()).collect::<Option<_>>()?;
    Some(n[0] * 60 * 75 + n[1] * 75 + n[2])
}

struct Parsed {
    track: Track,
    index0: Option<i64>,
    index1: Option<i64>,
}

pub(super) fn open_image(path: &Path) -> Result<Box<dyn CdSource>, CdError> {
    let name = path.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
    if name != "cue" {
        return Err(CdError::Other("this kind of CD image can't be read yet".into()));
    }
    let text = std::fs::read(path).map_err(|e| CdError::Other(format!("can't read this CD image: {e}")))?;
    let text = String::from_utf8_lossy(&text);
    let mut info = Info::new();
    info.path = path.to_string_lossy().into_owned();
    let mut files: Vec<String> = Vec::new();
    let mut tracks: Vec<Parsed> = Vec::new();
    for line in text.lines() {
        let w = words(line.trim_start_matches('\u{feff}'));
        let Some(cmd) = w.first().map(|c| c.to_uppercase()) else { continue };
        let arg = |i: usize| w.get(i).cloned().unwrap_or_default();
        match cmd.as_str() {
            "FILE" => files.push(arg(1)),
            "TRACK" => {
                let mode = arg(2).to_uppercase();
                tracks.push(Parsed {
                    track: Track { number: arg(1).parse().unwrap_or(tracks.len() as i32 + 1), audio: mode == "AUDIO", ..Track::default() },
                    index0: None,
                    index1: None,
                });
            }
            "TITLE" | "PERFORMER" => match tracks.last_mut() {
                Some(t) if cmd == "TITLE" => t.track.title = arg(1),
                Some(t) => t.track.performer = arg(1),
                None if cmd == "TITLE" => info.title = arg(1),
                None => info.performer = arg(1),
            },
            "ISRC" => {
                if let Some(t) = tracks.last_mut() {
                    t.track.isrc = arg(1);
                }
            }
            "FLAGS" => {
                if let Some(t) = tracks.last_mut() {
                    t.track.pre_emphasis = w[1..].iter().any(|f| f.eq_ignore_ascii_case("PRE"));
                }
            }
            "INDEX" => {
                let (Some(t), Some(at)) = (tracks.last_mut(), parse_msf(&arg(2))) else { continue };
                match arg(1).as_str() {
                    "0" | "00" => t.index0 = Some(at),
                    "1" | "01" => t.index1 = Some(at),
                    _ => {}
                }
            }
            "REM" if arg(1).eq_ignore_ascii_case("DATE") => info.date = arg(2),
            _ => {}
        }
    }
    if files.is_empty() || tracks.is_empty() {
        return Err(CdError::Other("this isn't a CD image the player can read".into()));
    }
    if files.len() > 1 {
        return Err(CdError::Other("this image is made of several files, which can't be read yet".into()));
    }
    let bin = path.parent().unwrap_or(Path::new("")).join(&files[0]);
    let file = File::open(&bin).map_err(|e| CdError::Other(format!("can't read this CD image: {e}")))?;
    let file_sectors = (file.metadata()?.len() / SECTOR_BYTES as u64) as i64;
    let n = tracks.len();
    for i in 0..n {
        let start = tracks[i].index1.ok_or_else(|| CdError::Other(format!("track {} has no start", tracks[i].track.number)))?;
        let pregap = tracks[i].index0.filter(|&p| p <= start).unwrap_or(start);
        tracks[i].track.start = start;
        tracks[i].track.pregap = pregap;
    }
    for i in 0..n {
        tracks[i].track.end = if i + 1 < n { tracks[i + 1].track.pregap } else { file_sectors };
        if tracks[i].track.end <= tracks[i].track.start {
            return Err(CdError::Other(format!("track {} has no sectors in the image", tracks[i].track.number)));
        }
    }
    info.tracks = tracks.into_iter().map(|t| t.track).collect();
    let audio = info.audio_tracks();
    let (Some(f), Some(l)) = (audio.first(), audio.last()) else {
        return Err(CdError::Other("this image has no audio tracks".into()));
    };
    // On a CD-Extra the lead-out is where the audio session ended, 11400 sectors before the data session if the
    // image kept that gap.
    let mut end = l.end;
    if let Some(d) = info.tracks.iter().find(|t| !t.audio && t.start >= end)
        && d.start - SESSION_GAP >= end
    {
        end = d.start - SESSION_GAP;
    }
    let toc = Toc { first: f.number, last: l.number, lead_out: end + LEAD_IN, offsets: audio.iter().map(|a| a.start + LEAD_IN).collect() };
    info_of_toc(&mut info, &toc);
    Ok(Box::new(ImageSource { info, file, file_sectors }))
}

impl CdSource for ImageSource {
    fn info(&self) -> &Info {
        &self.info
    }

    fn exact(&self) -> bool {
        true
    }

    /// What isn't audio, or lies outside the image, is silence.
    fn read_sectors(&mut self, lba: i64, p: &mut [u8]) -> ReadResult {
        let mut done = 0;
        for (i, s) in p.chunks_mut(SECTOR_BYTES).enumerate() {
            let at = lba + i as i64;
            let audio = self.info.tracks.iter().any(|t| t.audio && at >= t.pregap && at < t.end);
            if !audio || at < 0 || at >= self.file_sectors || s.len() < SECTOR_BYTES {
                s.fill(0);
                done += s.len();
                continue;
            }
            let r = self.file.seek(SeekFrom::Start(at as u64 * SECTOR_BYTES as u64)).and_then(|_| self.file.read_exact(s));
            if let Err(e) = r {
                return ReadResult::failed(done, e.into());
            }
            done += s.len();
        }
        ReadResult::ok(done)
    }
}
