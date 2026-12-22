//! CD images (`.cue`, `.toc`, `.ccd`, `.mds`, `.nrg`, `.chd`, `.iso`, `.img`, `.bin`): a thin adapter over `witty_disc_image::Disc`,
//! which knows every form they come in.

use std::path::Path;
use std::sync::Arc;

use witty_disc_image::Disc;
use witty_disc_image::fs::StdFs;

use super::{CdError, CdSource, Info, ReadResult, SECTOR_BYTES, Track, info_of_toc, ripsum};

struct ImageSource {
    disc: Disc,
    info: Info,
}

pub(super) fn open_image(path: &Path) -> Result<Box<dyn CdSource>, CdError> {
    let disc = Disc::open_audio(Arc::new(StdFs), path).map_err(|e| match e {
        witty_disc_image::Error::NoAudio => CdError::NoAudio,
        e => CdError::Other(e.to_string()),
    })?;
    let mut info = Info::new();
    info.path = path.to_string_lossy().into_owned();
    info.title = disc.text.title.clone();
    info.performer = disc.text.performer.clone();
    info.date = disc.date.clone();
    info.tracks = disc
        .tracks
        .iter()
        .map(|t| Track {
            number: t.number as i32,
            audio: t.audio,
            pregap: t.pregap,
            start: t.start,
            end: t.end,
            title: t.text.title.clone(),
            performer: t.text.performer.clone(),
            isrc: t.isrc.clone(),
            pre_emphasis: t.pre_emphasis,
        })
        .collect();
    // A disc's own table of contents has no pregaps: a track goes on to the next one's start, and so does a copy of it,
    // or what lies between them would be lost.
    for i in 1..info.tracks.len() {
        let next = info.tracks[i].clone();
        let t = &mut info.tracks[i - 1];
        if t.audio && next.audio && t.end == next.pregap {
            t.end = next.start;
        }
    }
    info.hidden = disc.hidden_track;
    info.warnings = disc
        .warnings
        .iter()
        .map(|w| wmp_core::trouble::warned(&w.code, &w.message))
        .collect();
    info_of_toc(&mut info, &disc.toc());
    Ok(Box::new(ImageSource { disc, info }))
}

impl CdSource for ImageSource {
    fn info(&self) -> &Info {
        &self.info
    }

    fn exact(&self) -> bool {
        true
    }

    fn rip_toc(&self) -> Option<ripsum::RipToc> {
        self.disc.rip_toc()
    }

    /// What isn't audio, or lies off the disc, is silence.
    fn read_sectors(&mut self, lba: i64, p: &mut [u8]) -> ReadResult {
        let whole = p.len() / SECTOR_BYTES * SECTOR_BYTES;
        let (body, rest) = p.split_at_mut(whole);
        rest.fill(0);
        let mut done = rest.len();
        for (i, s) in body.chunks_mut(SECTOR_BYTES).enumerate() {
            let at = lba + i as i64;
            // The engine refuses sectors off the disc; offset correction can reach for them.
            if !(0..witty_disc_image::MAX_SECTORS).contains(&at) {
                s.fill(0);
            } else if let Err(e) = self.disc.read_sectors(at, s) {
                return ReadResult::failed(done - rest.len() + i * SECTOR_BYTES, e.into());
            }
            done += SECTOR_BYTES;
        }
        ReadResult::ok(done)
    }
}
