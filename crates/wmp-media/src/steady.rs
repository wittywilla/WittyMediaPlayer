//! A file as FFmpeg reads it, for files that are not finished or not steady: one still being written is waited for
//! at its end, and one on a drive or network share that stops answering is opened again for a while. All of this
//! happens on the reading thread, so no window waits for it.

use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom};
use std::path::PathBuf;
use std::time::{Duration, Instant};

/// What is waited for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Wait {
    /// The file is still being written.
    More,
    /// The drive or share doesn't answer.
    Back,
}

/// What the reader is told and tells.
pub(crate) trait Around: Send + 'static {
    /// Playback is over: give up at once.
    fn stopped(&self) -> bool;
    /// The viewer has asked for something else (a seek): stop waiting at the end of the file, and serve it.
    fn asked(&self) -> bool;
    /// The file is open and playing: only then is its end waited at.
    fn playing(&self) -> bool;
    /// The end was given although more may come.
    fn left_early(&self);
    fn waiting(&self, what: Option<Wait>);
}

#[derive(Clone, Copy)]
pub(crate) struct Patience {
    /// A file that has not grown for this long is finished.
    pub quiet: Duration,
    /// A drive that has not answered for this long is given up on.
    pub gone: Duration,
    pub look: Duration,
}

pub(crate) const PATIENCE: Patience = Patience {
    quiet: Duration::from_secs(10),
    gone: Duration::from_secs(60),
    look: Duration::from_millis(250),
};

pub(crate) struct SteadyFile<A> {
    path: PathBuf,
    file: Option<File>,
    at: u64,
    len_at_open: u64,
    /// It had just been written to when it was opened.
    fresh: bool,
    /// The length it was last found finished at.
    finished: u64,
    around: A,
    patience: Patience,
}

impl<A: Around> SteadyFile<A> {
    pub fn open(path: PathBuf, around: A, patience: Patience) -> io::Result<SteadyFile<A>> {
        let file = File::open(&path)?;
        let data = file.metadata()?;
        let fresh = data
            .modified()
            .ok()
            .and_then(|t| t.elapsed().ok())
            .is_some_and(|since| since < patience.quiet);
        Ok(SteadyFile {
            path,
            file: Some(file),
            at: 0,
            len_at_open: data.len(),
            fresh,
            finished: u64::MAX,
            around,
            patience,
        })
    }

    fn len(&self) -> io::Result<u64> {
        std::fs::metadata(&self.path).map(|m| m.len())
    }

    /// At the end: waits for more of a file that is being written. False when there is none to come now.
    fn more(&mut self) -> bool {
        if !self.around.playing() {
            return false;
        }
        let Ok(mut len) = self.len() else {
            return false;
        };
        if len > self.at {
            return true;
        }
        if len == self.finished || !(self.fresh || len > self.len_at_open) {
            return false;
        }
        self.around.waiting(Some(Wait::More));
        let mut grew = Instant::now();
        while grew.elapsed() < self.patience.quiet {
            if self.around.stopped() {
                return false;
            }
            if self.around.asked() {
                self.around.left_early();
                return false;
            }
            std::thread::sleep(self.patience.look);
            let now = self.len().unwrap_or(len);
            if now > self.at {
                self.around.waiting(None);
                return true;
            }
            if now != len {
                (len, grew) = (now, Instant::now());
            }
        }
        self.finished = len;
        self.around.waiting(None);
        false
    }

    /// Opens the file again where reading stopped, until it answers or patience ends.
    fn again(&mut self, buf: &mut [u8], mut why: io::Error) -> io::Result<usize> {
        log::warn!("reading stopped, trying again: {why}");
        self.file = None;
        self.around.waiting(Some(Wait::Back));
        let since = Instant::now();
        while since.elapsed() < self.patience.gone && !self.around.stopped() {
            std::thread::sleep(self.patience.look);
            let tried = File::open(&self.path).and_then(|mut file| {
                file.seek(SeekFrom::Start(self.at))?;
                let read = file.read(buf)?;
                Ok((file, read))
            });
            match tried {
                Ok((file, read)) => {
                    self.file = Some(file);
                    self.at += read as u64;
                    self.around.waiting(None);
                    return Ok(read);
                }
                Err(e) => why = e,
            }
        }
        self.around.waiting(None);
        Err(why)
    }
}

impl<A: Around> Read for SteadyFile<A> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        loop {
            let read = match self.file.as_mut() {
                Some(file) => file.read(buf),
                None => Err(io::ErrorKind::NotConnected.into()),
            };
            match read {
                Ok(0) if !buf.is_empty() && self.more() => {}
                Ok(n) => {
                    self.at += n as u64;
                    return Ok(n);
                }
                Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                Err(e) => return self.again(buf, e),
            }
        }
    }
}

impl<A: Around> Seek for SteadyFile<A> {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        let at = match to {
            SeekFrom::Start(n) => Some(n),
            SeekFrom::Current(by) => self.at.checked_add_signed(by),
            SeekFrom::End(by) => self.len()?.checked_add_signed(by),
        }
        .ok_or(io::ErrorKind::InvalidInput)?;
        if let Some(file) = self.file.as_mut() {
            file.seek(SeekFrom::Start(at))?;
        }
        self.at = at;
        Ok(at)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use std::sync::{Arc, Mutex};

    #[derive(Clone, Default)]
    struct Told(Arc<Mutex<Vec<Option<Wait>>>>);

    impl Around for Told {
        fn stopped(&self) -> bool {
            false
        }
        fn asked(&self) -> bool {
            false
        }
        fn playing(&self) -> bool {
            true
        }
        fn left_early(&self) {}
        fn waiting(&self, what: Option<Wait>) {
            self.0.lock().unwrap().push(what);
        }
    }

    const SHORT: Patience = Patience {
        quiet: Duration::from_millis(600),
        gone: Duration::from_millis(600),
        look: Duration::from_millis(20),
    };

    #[test]
    fn a_file_being_written_is_waited_for_and_then_ends() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("recording");
        std::fs::write(&path, b"abc").unwrap();
        let told = Told::default();
        let mut file = SteadyFile::open(path.clone(), told.clone(), SHORT).unwrap();
        let mut buf = [0u8; 8];
        assert_eq!(file.read(&mut buf).unwrap(), 3);
        let writer = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(150));
            let mut f = std::fs::OpenOptions::new().append(true).open(path).unwrap();
            f.write_all(b"def").unwrap();
        });
        assert_eq!(file.read(&mut buf).unwrap(), 3);
        assert_eq!(&buf[..3], b"def");
        writer.join().unwrap();
        assert_eq!(file.read(&mut buf).unwrap(), 0);
        // Finished once, it isn't waited for again.
        let asked = Instant::now();
        assert_eq!(file.read(&mut buf).unwrap(), 0);
        assert!(asked.elapsed() < SHORT.quiet);
        assert_eq!(
            told.0.lock().unwrap().first(),
            Some(&Some(Wait::More)),
            "the window is told"
        );
    }

    #[test]
    fn an_old_file_ends_at_once() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("film");
        std::fs::write(&path, b"abc").unwrap();
        let old = std::time::SystemTime::now() - Duration::from_secs(3600);
        File::options()
            .write(true)
            .open(&path)
            .unwrap()
            .set_modified(old)
            .unwrap();
        let told = Told::default();
        let mut file = SteadyFile::open(path, told.clone(), SHORT).unwrap();
        assert_eq!(file.seek(SeekFrom::End(0)).unwrap(), 3);
        assert_eq!(file.read(&mut [0; 8]).unwrap(), 0);
        assert!(told.0.lock().unwrap().is_empty());
    }
}
