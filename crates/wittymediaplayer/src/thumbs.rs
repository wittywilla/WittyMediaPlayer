//! Small pictures for the seek bar: one frame of a disc's chapter, or of a place in a file, made on a session of its own
//! so what is playing is never disturbed. They are made when the pointer is there, one at a time, and kept.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use witty_shell::Waker;
use wmp_core::extent_reader::{Extent, ExtentReader, ZEROS};
use wmp_engine::disc::{Kind, Prefs};
use wmp_engine::guard;
use wmp_engine::helper::Peeker;
use wmp_media::{MediaSource, NullSink, OpenOptions, Player};

/// The widest a chapter's picture is made.
pub const WIDTH: u32 = 160;
/// The longest a chapter's picture may take: a drive that is slow to seek makes none rather than keep the disc busy.
const LIMIT: Duration = Duration::from_secs(12);

/// A chapter's picture.
#[derive(Clone, Debug, PartialEq)]
pub struct Thumb {
    pub width: u32,
    pub height: u32,
    /// 8-bit RGBA.
    pub rgba: Vec<u8>,
}

/// Which chapter of which title, or [`FILE`] and which part of the time line.
pub type Key = (i64, i64);
/// In the place of a title: a file has none.
pub const FILE: i64 = -1;

enum State {
    Making,
    Done(Option<Thumb>),
}

/// What the worker leaves for the window.
type Inbox = Arc<Mutex<Vec<(u64, Key, Option<Thumb>)>>>;

/// The pictures made so far, and the one being made.
pub struct Thumbs {
    states: HashMap<Key, State>,
    inbox: Inbox,
    waker: Waker,
    /// The chapter the pointer is over now: what is made next.
    pub want: Option<Key>,
    busy: bool,
    /// How many times everything was forgotten: a picture that was being made then is of something else.
    turn: u64,
}

impl Thumbs {
    pub fn new(waker: Waker) -> Thumbs {
        Thumbs {
            states: HashMap::new(),
            inbox: Arc::default(),
            waker,
            want: None,
            busy: false,
            turn: 0,
        }
    }

    /// Forgets everything (another disc, or file).
    pub fn clear(&mut self) {
        self.states.clear();
        self.want = None;
        self.turn += 1;
    }

    pub fn get(&self, key: Key) -> Option<&Thumb> {
        match self.states.get(&key) {
            Some(State::Done(t)) => t.as_ref(),
            _ => None,
        }
    }

    /// Takes what the worker made. Returns the keys that got a picture.
    pub fn collect(&mut self) -> Vec<Key> {
        let made: Vec<(u64, Key, Option<Thumb>)> = self
            .inbox
            .lock()
            .map(|mut v| std::mem::take(&mut *v))
            .unwrap_or_default();
        let mut got = Vec::new();
        for (turn, key, thumb) in made {
            self.busy = false;
            if turn != self.turn {
                continue;
            }
            if thumb.is_some() {
                got.push(key);
            }
            self.states.insert(key, State::Done(thumb));
        }
        got
    }

    /// Starts the wanted chapter's picture when none is being made and it isn't kept. Returns whether one was started.
    pub fn start_wanted(
        &mut self,
        peeker: Peeker,
        path: &str,
        kind: Kind,
        drive: bool,
        prefs: &Prefs,
    ) -> bool {
        let (path, prefs) = (path.to_string(), prefs.clone());
        self.start(move |key| make(&peeker, &path, kind, drive, &prefs, key))
    }

    /// The same for the place `at` seconds into a file.
    pub fn start_file(&mut self, path: &str, at: f64) -> bool {
        let path = std::path::PathBuf::from(path);
        self.start(move |_| {
            frame_of(
                MediaSource::File(path),
                OpenOptions {
                    hardware: false,
                    start_sec: at,
                    ..OpenOptions::default()
                },
            )
        })
    }

    fn start(&mut self, make: impl FnOnce(Key) -> Option<Thumb> + Send + 'static) -> bool {
        let Some(key) = self.want else { return false };
        if self.busy || self.states.contains_key(&key) {
            return false;
        }
        self.busy = true;
        self.states.insert(key, State::Making);
        let turn = self.turn;
        let (inbox, waker) = (self.inbox.clone(), self.waker.clone());
        let spawned = std::thread::Builder::new()
            .name("wmp-chapter-picture".into())
            .spawn(move || {
                let made = guard::call(LIMIT + Duration::from_secs(20), move || make(key))
                    .ok()
                    .flatten();
                if let Ok(mut inbox) = inbox.lock() {
                    inbox.push((turn, key, made));
                }
                waker.wake();
            });
        if spawned.is_err() {
            self.busy = false;
            self.states.insert(key, State::Done(None));
        }
        true
    }
}

/// One frame of a chapter, on a session of its own.
fn make(
    peeker: &Peeker,
    path: &str,
    kind: Kind,
    drive: bool,
    prefs: &Prefs,
    key: Key,
) -> Option<Thumb> {
    let media = peeker.media(path, kind, drive, prefs, key)?;
    if media.kind != "clip" || media.extents.is_empty() {
        return None;
    }
    let reader = reader_for(&media)?;
    let name = if media.container == "mpegts" {
        "chapter.m2ts"
    } else {
        "chapter.vob"
    };
    frame_of(
        MediaSource::Stream {
            io: Box::new(reader),
            name: name.into(),
        },
        OpenOptions {
            hardware: false,
            start_sec: media.start_sec,
            timeline: wmp_media::Timeline::new(
                media
                    .segments
                    .iter()
                    .map(|g| wmp_media::TimeSegment {
                        start_sec: g.start_sec,
                        duration_sec: g.duration,
                        base_pts: g.base_pts,
                    })
                    .collect(),
            ),
            ..OpenOptions::default()
        },
    )
}

/// The first picture something shows, without its sound.
fn frame_of(source: MediaSource, options: OpenOptions) -> Option<Thumb> {
    let player = Player::new(NullSink::new());
    player.open_with(source, options);
    player.set_paused(true);
    let end = Instant::now() + LIMIT;
    let mut shown = None;
    while Instant::now() < end {
        if let Some(frame) = player.latest_frame() {
            shown = Some(frame);
            break;
        }
        if player.state().error.is_some() || player.is_audio_only() {
            break;
        }
        std::thread::sleep(Duration::from_millis(15));
    }
    player.stop();
    let frame = shown?;
    // The planes become colour the way the screen would show them, so the picture matches.
    let rgba = crate::playback::as_video(&frame).to_rgba()?;
    Some(shrink(frame.width, frame.height, &rgba))
}

/// The extents of a presentation's media as a reader of the bytes.
pub fn reader_for(media: &wmp_engine::disc::session::Media) -> Option<ExtentReader> {
    let files = media.files.iter().map(std::path::PathBuf::from).collect();
    let mut extents = Vec::with_capacity(media.extents.len());
    for e in &media.extents {
        let (file, offset, length) = (usize::try_from(e[0]).ok()?, e[1], u64::try_from(e[2]).ok()?);
        extents.push(Extent {
            file,
            offset: if offset < 0 { ZEROS } else { offset as u64 },
            length,
        });
    }
    Some(ExtentReader::new(files, extents))
}

/// A picture made smaller, by taking every n-th pixel.
fn shrink(width: u32, height: u32, rgba: &[u8]) -> Thumb {
    let step = width.div_ceil(WIDTH).max(1);
    let (w, h) = (width / step, height / step);
    let mut out = Vec::with_capacity((w * h * 4) as usize);
    for y in 0..h {
        for x in 0..w {
            let at = (((y * step) * width + x * step) * 4) as usize;
            out.extend_from_slice(rgba.get(at..at + 4).unwrap_or(&[0, 0, 0, 255]));
        }
    }
    Thumb {
        width: w,
        height: h,
        rgba: out,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_picture_is_made_smaller_whole() {
        let big = vec![200u8; 640 * 360 * 4];
        let t = shrink(640, 360, &big);
        assert_eq!((t.width, t.height), (160, 90));
        assert_eq!(t.rgba.len(), 160 * 90 * 4);
    }

    #[test]
    fn extents_that_are_zeros_read_as_zeros() {
        let media = wmp_engine::disc::session::Media {
            files: vec!["/nowhere".into()],
            extents: vec![[0, -1, 8]],
            ..Default::default()
        };
        let mut reader = reader_for(&media).unwrap();
        let mut buf = [9u8; 8];
        let n = std::io::Read::read(&mut reader, &mut buf).unwrap();
        assert_eq!((n, buf), (8, [0u8; 8]));
    }
}
