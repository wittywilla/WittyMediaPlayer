//! A physical audio CD by sector, read by the drive helper (`crate::drives`), as any CD player would.

use witty_disc_drive::{MAX_READ, Toc as DiscToc, codes, flags};
use wmp_core::say;
use wmp_core::words::tr;

use super::toc::info_of_disc;
use super::{CHUNK_SECTORS, CdError, CdSource, Info, ReadResult, SECTOR_BYTES};
use crate::drives::{DriveError, Helper, InUse};

const _: () = assert!(CHUNK_SECTORS <= MAX_READ as usize);

struct DriveSource {
    helper: Helper,
    path: String,
    disc: DiscToc,
    info: Info,
    /// Windows' own reads give silence for a sector that never read, and say so only for a verified read.
    silent_failures: bool,
    /// The helper checks its reads against each other.
    verified: bool,
    _held: InUse,
}

/// The engine's error for the helper's.
fn refused(e: DriveError) -> CdError {
    match &e {
        DriveError::Stopped => CdError::NoAnswer,
        DriveError::Refused { code, message } => match code.as_str() {
            codes::NO_READ => CdError::NoRead,
            codes::NOT_AUDIO => CdError::Other(tr("this disc has no audio tracks").into()),
            codes::NO_DISC => CdError::DiscGone,
            _ => CdError::Other(message.trim_end_matches('.').to_string()),
        },
        _ => CdError::Other(e.to_string().trim_end_matches('.').to_string()),
    }
}

/// Opens the audio CD in a drive through `helper`.
pub fn open_drive(helper: &Helper, path: &str) -> Result<Box<dyn CdSource>, CdError> {
    open(helper, path, cfg!(windows))
}

fn open(helper: &Helper, path: &str, silent_failures: bool) -> Result<Box<dyn CdSource>, CdError> {
    let path = if crate::drives::is_drive_root(path) {
        crate::drives::normalize_root(path)
    } else {
        path.to_string()
    };
    let (disc, held) = helper.open_audio(&path).map_err(|e| match e.code() {
        // Nothing was in it to be taken out.
        Some(codes::NO_DISC) => CdError::Other(tr("there's no disc in the drive").into()),
        _ => refused(e),
    })?;
    let mut info = info_of_disc(&disc)?;
    info.path.clone_from(&path);
    let mut src = DriveSource {
        helper: helper.clone(),
        path,
        disc,
        info,
        silent_failures,
        verified: false,
        _held: held,
    };
    src.info.hidden = super::sound_before(&mut src);
    Ok(Box::new(src))
}

impl DriveSource {
    /// Reads whole sectors into `p`; how many bytes came, and why no more.
    fn chunk(&self, lba: i64, p: &mut [u8]) -> ReadResult {
        let count = p.len() / SECTOR_BYTES;
        let got =
            match self
                .helper
                .read_audio(&self.path, &self.disc, lba, count as u32, self.verified)
            {
                Ok(s) => s,
                Err(e) => return ReadResult::failed(0, refused(e)),
            };
        p.copy_from_slice(&got.bytes);
        if self.verified {
            // What never read is silence there; what never read the same twice is as good as that.
            let lost = |&f: &u8| f & (flags::UNREADABLE | flags::UNSURE) != 0;
            return match got.flags.iter().position(lost) {
                Some(bad) => ReadResult::failed(
                    bad * SECTOR_BYTES,
                    CdError::Other(say!(
                        "the drive couldn't read sector {bad}",
                        bad = lba + bad as i64
                    )),
                ),
                None => ReadResult::ok(p.len()),
            };
        }
        if self.silent_failures {
            // A sector of nothing but zeros is asked for again, verified, to tell silence from a failure.
            let zero = |s: &[u8]| s.iter().all(|&b| b == 0);
            let mut i = 0;
            while i < count {
                let run = p[i * SECTOR_BYTES..]
                    .chunks(SECTOR_BYTES)
                    .take_while(|s| zero(s))
                    .count();
                if run == 0 {
                    i += 1;
                    continue;
                }
                let checked = self.helper.read_audio(
                    &self.path,
                    &self.disc,
                    lba + i as i64,
                    run as u32,
                    true,
                );
                let checked = match checked {
                    Ok(s) => s,
                    Err(e) => return ReadResult::failed(i * SECTOR_BYTES, refused(e)),
                };
                p[i * SECTOR_BYTES..(i + run) * SECTOR_BYTES].copy_from_slice(&checked.bytes);
                if let Some(bad) = checked
                    .flags
                    .iter()
                    .position(|&f| f & flags::UNREADABLE != 0)
                {
                    let at = i + bad;
                    return ReadResult::failed(
                        at * SECTOR_BYTES,
                        CdError::Other(say!(
                            "the drive couldn't read sector {at}",
                            at = lba + at as i64
                        )),
                    );
                }
                i += run;
            }
        }
        ReadResult::ok(p.len())
    }
}

impl CdSource for DriveSource {
    fn info(&self) -> &Info {
        &self.info
    }

    fn exact(&self) -> bool {
        false
    }

    fn set_verified(&mut self, on: bool) {
        self.verified = on;
    }

    /// Reads raw audio. What lies before the disc or past its end is silence, which offset correction can reach for.
    fn read_sectors(&mut self, lba: i64, p: &mut [u8]) -> ReadResult {
        let mut done = 0;
        for (i, chunk) in p.chunks_mut(CHUNK_SECTORS * SECTOR_BYTES).enumerate() {
            let whole = chunk.len() / SECTOR_BYTES * SECTOR_BYTES;
            if whole == 0 {
                break;
            }
            let r = self.chunk(lba + (i * CHUNK_SECTORS) as i64, &mut chunk[..whole]);
            done += r.bytes;
            if r.error.is_some() {
                return ReadResult { bytes: done, ..r };
            }
        }
        ReadResult::ok(done)
    }
}

#[cfg(feature = "testing")]
#[doc(hidden)]
pub fn open_drive_silently_failing(
    helper: &Helper,
    path: &str,
) -> Result<Box<dyn CdSource>, CdError> {
    open(helper, path, true)
}
