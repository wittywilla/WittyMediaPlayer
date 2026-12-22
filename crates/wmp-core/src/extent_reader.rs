//! A disc's byte ranges as one file for the demuxer. It copes with what real drives do: a sector that
//! won't read is skipped and counted instead of ending playback, and a disc pulled from the drive is
//! reported as gone.

use crate::words::tr;
use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

/// A damaged block is skipped by this much: a DVD error-correction block is 32 KiB, and a Blu-ray's
/// 64 KiB is two of them. Skipping less only means slower recovery.
pub const SKIP_BYTES: u64 = 32 * 1024;
/// This many skips in a row with the file gone means the disc has been taken out.
pub const GIVE_UP_AFTER: u32 = 4;

/// The offset of a stretch the disc records as zeros (the engines say -1): nothing is read for it.
pub const ZEROS: u64 = u64::MAX;

/// A stretch of one of the files.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Extent {
    pub file: usize,
    /// Where it starts in the file, or [`ZEROS`].
    pub offset: u64,
    pub length: u64,
}

/// The read was stopped.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Stopped;

/// A seek past the end.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BadSeek;

/// Something the demuxer reads bytes from.
pub trait ByteSource: Send {
    fn size(&self) -> u64;
    /// Bytes read, `Ok(0)` at the end, `Err(Stopped)` when stopped.
    fn read(&mut self, buf: &mut [u8]) -> Result<usize, Stopped>;
    fn seek(&mut self, pos: u64) -> Result<u64, BadSeek>;
    /// Stops any read in progress and refuses further ones. Safe from another thread.
    fn stop(&self);
    /// Skipped because they wouldn't read.
    fn bad_blocks(&self) -> u64 {
        0
    }
    fn disc_lost(&self) -> bool {
        false
    }
    /// Called on the reading thread once it won't read any more.
    fn finished_reading(&mut self) {}
}

/// Lets another thread stop a reader that a demuxer owns.
#[derive(Clone, Debug, Default)]
pub struct StopHandle(Arc<AtomicBool>);

impl StopHandle {
    pub fn stop(&self) {
        self.0.store(true, Ordering::SeqCst);
    }
    pub fn stopped(&self) -> bool {
        self.0.load(Ordering::SeqCst)
    }
}

pub struct ExtentReader {
    names: Vec<PathBuf>,
    extents: Vec<Extent>,
    starts: Vec<u64>,
    files: Vec<Option<File>>,
    total: u64,
    pos: u64,
    stopped: StopHandle,
    bad: Arc<AtomicU64>,
    lost: Arc<AtomicBool>,
    failed_in_a_row: u32,
}

impl ExtentReader {
    pub fn new(files: Vec<PathBuf>, extents: Vec<Extent>) -> ExtentReader {
        let mut starts = Vec::with_capacity(extents.len());
        let mut total = 0;
        for e in &extents {
            starts.push(total);
            total += e.length;
        }
        let n = files.len();
        ExtentReader {
            names: files,
            extents,
            starts,
            files: (0..n).map(|_| None).collect(),
            total,
            pos: 0,
            stopped: StopHandle::default(),
            bad: Arc::new(AtomicU64::new(0)),
            lost: Arc::new(AtomicBool::new(false)),
            failed_in_a_row: 0,
        }
    }

    /// Says from another thread that the disc was taken out ([`ByteSource::disc_lost`]), once the reader is the
    /// player's.
    pub fn lost_handle(&self) -> Arc<AtomicBool> {
        self.lost.clone()
    }

    /// How many blocks that wouldn't read were skipped, from another thread.
    pub fn bad_handle(&self) -> Arc<AtomicU64> {
        self.bad.clone()
    }

    /// A handle that stops this reader from another thread.
    pub fn stop_handle(&self) -> StopHandle {
        self.stopped.clone()
    }

    /// Where a read lands, for tests: the extent index and the offset within it.
    pub fn locate(&self, pos: u64) -> Option<(usize, u64)> {
        if pos >= self.total || self.starts.is_empty() {
            return None;
        }
        let k = self.starts.partition_point(|&s| s <= pos) - 1;
        Some((k, pos - self.starts[k]))
    }

    fn file_gone(&self, index: usize) -> bool {
        self.names.get(index).is_none_or(|p| !p.exists())
    }

    /// Reads from one extent. `None` when the range won't read.
    fn read_once(&mut self, buf: &mut [u8]) -> Option<usize> {
        let Some((k, within)) = self.locate(self.pos) else {
            return Some(0);
        };
        let e = self.extents[k];
        if e.offset == ZEROS {
            let take = (buf.len() as u64).min(e.length - within) as usize;
            buf[..take].fill(0);
            return Some(take);
        }
        if e.file >= self.files.len() {
            return None;
        }
        if self.files[e.file].is_none() {
            self.files[e.file] = File::open(&self.names[e.file]).ok();
        }
        let f = self.files[e.file].as_mut()?;
        let take = (buf.len() as u64).min(e.length - within) as usize;
        f.seek(SeekFrom::Start(e.offset + within)).ok()?;
        match f.read(&mut buf[..take]) {
            Ok(0) | Err(_) => None,
            Ok(n) => Some(n),
        }
    }
}

impl ByteSource for ExtentReader {
    fn size(&self) -> u64 {
        self.total
    }

    fn read(&mut self, buf: &mut [u8]) -> Result<usize, Stopped> {
        if self.stopped.stopped() {
            return Err(Stopped);
        }
        if buf.is_empty() {
            return Ok(0);
        }
        let mut tries = 0;
        loop {
            if self.stopped.stopped() {
                return Err(Stopped);
            }
            if let Some(n) = self.read_once(buf) {
                if n > 0 {
                    self.pos += n as u64;
                    self.failed_in_a_row = 0;
                }
                return Ok(n);
            }
            if tries < 1 {
                tries += 1;
                continue;
            }
            // It won't read. Hand the demuxer zeros up to the next block and go on: both kinds of
            // stream resynchronise by themselves.
            if let Some((k, _)) = self.locate(self.pos)
                && self.file_gone(self.extents[k].file)
            {
                self.failed_in_a_row += 1;
                if self.failed_in_a_row >= GIVE_UP_AFTER {
                    self.lost.store(true, Ordering::SeqCst);
                    return Err(Stopped);
                }
            }
            let next = (self.pos / SKIP_BYTES + 1) * SKIP_BYTES;
            let fill = (next - self.pos)
                .min(buf.len() as u64)
                .min(self.total - self.pos) as usize;
            if fill == 0 {
                return Ok(0);
            }
            buf[..fill].fill(0);
            self.pos += fill as u64;
            self.bad.fetch_add(1, Ordering::SeqCst);
            return Ok(fill);
        }
    }

    fn seek(&mut self, pos: u64) -> Result<u64, BadSeek> {
        if pos > self.total {
            return Err(BadSeek);
        }
        self.pos = pos;
        Ok(pos)
    }

    fn stop(&self) {
        // A drive retrying a bad sector can hold a read for a long time. Standard files give no way to
        // cancel a read in progress, so a stop takes hold at the next read.
        self.stopped.stop();
    }

    fn bad_blocks(&self) -> u64 {
        self.bad.load(Ordering::SeqCst)
    }

    fn disc_lost(&self) -> bool {
        self.lost.load(Ordering::SeqCst)
    }
}

impl Read for ExtentReader {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        ByteSource::read(self, buf)
            .map_err(|_| io::Error::new(io::ErrorKind::Interrupted, tr("the read was stopped")))
    }
}

impl Seek for ExtentReader {
    fn seek(&mut self, from: SeekFrom) -> io::Result<u64> {
        let target = match from {
            SeekFrom::Start(p) => Some(p),
            SeekFrom::End(d) => self.total.checked_add_signed(d),
            SeekFrom::Current(d) => self.pos.checked_add_signed(d),
        };
        let bad = || io::Error::new(io::ErrorKind::InvalidInput, tr("outside the disc's data"));
        ByteSource::seek(self, target.ok_or_else(bad)?).map_err(|_| bad())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ex(file: usize, offset: u64, length: u64) -> Extent {
        Extent {
            file,
            offset,
            length,
        }
    }

    // Was: tests/tst_core.cpp:extentReaderJoinsRanges
    #[test]
    fn extent_reader_joins_ranges() {
        let d = tempfile::tempdir().unwrap();
        let (a, b) = (d.path().join("a"), d.path().join("b"));
        std::fs::write(&a, "0123456789").unwrap();
        std::fs::write(&b, "abcdefghij").unwrap();
        let mut r = ExtentReader::new(vec![a, b], vec![ex(0, 2, 3), ex(1, 5, 4), ex(0, 8, 2)]);
        assert_eq!(r.size(), 9);
        let mut got = [0u8; 9];
        let mut at = 0;
        while at < 9 {
            let n = ByteSource::read(&mut r, &mut got[at..]).unwrap();
            assert!(n > 0);
            at += n;
        }
        assert_eq!(&got, b"234fghi89");
        let mut c = [0u8; 1];
        assert_eq!(ByteSource::read(&mut r, &mut c), Ok(0));
        ByteSource::seek(&mut r, 4).unwrap();
        assert_eq!(ByteSource::read(&mut r, &mut c), Ok(1));
        assert_eq!(c[0], b'g');
        assert!(ByteSource::seek(&mut r, 100).is_err());
        assert_eq!(r.locate(7), Some((2, 0)));
        assert_eq!(r.locate(9), None);
    }

    // Was: tests/tst_core.cpp:extentReaderSkipsWhatWontRead
    // A range that can't be read is skipped as zeros and counted, as a scratch would be.
    #[test]
    fn extent_reader_skips_what_wont_read() {
        let d = tempfile::tempdir().unwrap();
        let a = d.path().join("a");
        std::fs::write(&a, vec![b'x'; 100]).unwrap();
        // The second range points past the end of the file.
        let mut r = ExtentReader::new(vec![a], vec![ex(0, 0, 100), ex(0, 1000, 70000)]);
        let mut all = Vec::new();
        let mut buf = vec![0u8; 4096];
        loop {
            let n = ByteSource::read(&mut r, &mut buf).unwrap();
            if n == 0 {
                break;
            }
            all.extend_from_slice(&buf[..n]);
        }
        assert_eq!(all.len(), 70100);
        assert!(all[..100].iter().all(|&b| b == b'x'));
        assert!(all[100..].iter().all(|&b| b == 0));
        assert!(r.bad_blocks() > 0);
        assert!(!r.disc_lost());
    }

    // Was: tests/tst_core.cpp:extentReaderStops
    #[test]
    fn extent_reader_stops() {
        let d = tempfile::tempdir().unwrap();
        let a = d.path().join("a");
        std::fs::write(&a, vec![b'x'; 100]).unwrap();
        let mut r = ExtentReader::new(vec![a], vec![ex(0, 0, 100)]);
        let h = r.stop_handle();
        r.stop();
        assert!(h.stopped());
        let mut c = [0u8; 1];
        assert_eq!(ByteSource::read(&mut r, &mut c), Err(Stopped));
    }

    #[test]
    fn a_disc_taken_out_is_lost() {
        let d = tempfile::tempdir().unwrap();
        let a = d.path().join("a");
        std::fs::write(&a, vec![b'x'; 10]).unwrap();
        let mut r = ExtentReader::new(vec![a.clone()], vec![ex(0, 0, 10), ex(0, 0, 1 << 20)]);
        let mut buf = vec![0u8; 16];
        assert_eq!(ByteSource::read(&mut r, &mut buf), Ok(10));
        std::fs::remove_file(&a).unwrap();
        let mut result = Ok(1);
        for _ in 0..8 {
            result = ByteSource::read(&mut r, &mut buf);
            if result.is_err() {
                break;
            }
        }
        assert_eq!(result, Err(Stopped));
        assert!(r.disc_lost());
    }

    #[test]
    fn std_read_and_seek_work() {
        let d = tempfile::tempdir().unwrap();
        let a = d.path().join("a");
        std::fs::write(&a, "0123456789").unwrap();
        let mut r = ExtentReader::new(vec![a], vec![ex(0, 2, 6)]);
        let mut s = String::new();
        io::Seek::seek(&mut r, SeekFrom::End(-3)).unwrap();
        io::Read::read_to_string(&mut r, &mut s).unwrap();
        assert_eq!(s, "567");
        assert!(io::Seek::seek(&mut r, SeekFrom::Start(7)).is_err());
    }
}
