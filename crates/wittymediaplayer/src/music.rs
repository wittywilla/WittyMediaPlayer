//! Music in the window: the next song without a pause, covers, the album of the folder that plays, what plays on under
//! the pages, and the visualizer that comes on by itself.

use std::path::{Path, PathBuf};

use witty_paint::Pictures;
use wmp_core::kinds;
use wmp_core::queue::{Queue, Repeat};
use wmp_core::words::tr;
use wmp_engine::pages::{self, PAGE_ALBUM};
use wmp_media::{Level, Tags};

use crate::app::{Player, Screen};
use crate::disc::file_name;
use crate::sheets::Visuals;
use crate::work::Done;

/// The cover's name among the window's pictures.
pub const COVER: &str = "art:cover";
/// No cover is kept larger than this, in pixels.
const SIDE: u32 = 900;
/// A picture file larger than this isn't read for a cover.
const MOST_BYTES: u64 = 20 << 20;
/// An album's page reads no more songs than this.
const MOST_SONGS: usize = 500;

/// What pictures of an album are called beside its songs, the likeliest first.
const NAMES: &[&str] = &["cover", "folder", "front", "album", "albumart"];

/// A song's cover, read and decoded.
#[derive(Debug)]
pub struct Cover {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

/// The picture beside the songs of a folder.
fn beside(folder: &Path) -> Option<PathBuf> {
    let mut best: Option<(usize, PathBuf)> = None;
    for entry in std::fs::read_dir(folder).ok()?.flatten() {
        let path = entry.path();
        let of = |part: Option<&std::ffi::OsStr>| {
            part.map(|p| p.to_string_lossy().to_lowercase())
                .unwrap_or_default()
        };
        if !matches!(of(path.extension()).as_str(), "jpg" | "jpeg" | "png") {
            continue;
        }
        let stem = of(path.file_stem());
        if let Some(rank) = NAMES.iter().position(|n| *n == stem)
            && best.as_ref().is_none_or(|b| rank < b.0)
        {
            best = Some((rank, path));
        }
    }
    best.map(|b| b.1)
}

/// The picture a song carries, or the one beside it. For a thread of its own.
fn cover_of(own: Option<Vec<u8>>, path: &Path) -> Option<Cover> {
    if let Some(cover) = own.and_then(|bytes| decoded(&bytes)) {
        return Some(cover);
    }
    let file = beside(path.parent()?)?;
    let small = std::fs::metadata(&file).is_ok_and(|m| m.len() <= MOST_BYTES);
    decoded(&std::fs::read(file).ok().filter(|_| small)?)
}

fn decoded(bytes: &[u8]) -> Option<Cover> {
    let (width, height, rgba) = if bytes.starts_with(b"\x89PNG") {
        crate::disc::decode_png(bytes)?
    } else {
        wmp_media::picture::jpeg_rgba(bytes, SIDE)?
    };
    Some(smaller(width, height, rgba))
}

/// Takes a picture down to about [`SIDE`], each pixel the mean of a square of them.
fn smaller(width: u32, height: u32, rgba: Vec<u8>) -> Cover {
    let by = width.max(height).div_ceil(SIDE).max(1) as usize;
    if by == 1 {
        return Cover {
            width,
            height,
            rgba,
        };
    }
    let (w, h) = ((width as usize / by).max(1), (height as usize / by).max(1));
    let mut out = Vec::with_capacity(w * h * 4);
    for y in 0..h {
        for x in 0..w {
            let mut sum = [0u32; 4];
            let mut n = 0;
            for row in y * by..((y + 1) * by).min(height as usize) {
                for column in x * by..((x + 1) * by).min(width as usize) {
                    let at = (row * width as usize + column) * 4;
                    for (s, v) in sum.iter_mut().zip(&rgba[at..at + 4]) {
                        *s += u32::from(*v);
                    }
                    n += 1;
                }
            }
            out.extend(sum.map(|s| (s / n) as u8));
        }
    }
    Cover {
        width: w as u32,
        height: h as u32,
        rgba: out,
    }
}

/// A song and what it says of itself.
pub type Read = (PathBuf, Tags);

/// The songs of the folder that plays.
#[derive(Default)]
pub struct Album {
    pub folder: PathBuf,
    songs: Vec<Read>,
    reading: bool,
}

/// The word all of them have, when they have the same one.
fn shared<'a>(mut words: impl Iterator<Item = &'a str>) -> &'a str {
    let Some(first) = words.next() else { return "" };
    if words.all(|w| w == first) { first } else { "" }
}

/// Reads the songs of a folder: in the album's own order when they are all of one, else as the folder has them.
fn read_album(folder: &Path) -> Vec<Read> {
    let mut songs: Vec<Read> = kinds::media_in(folder, &wmp_media::plays)
        .into_iter()
        .filter(|p| kinds::is_audio(p))
        .take(MOST_SONGS)
        .map(|p| {
            let tags = wmp_media::read_tags(&p).unwrap_or_default();
            (p, tags)
        })
        .collect();
    let one = !shared(songs.iter().map(|s| s.1.album.as_str())).is_empty();
    if one && songs.iter().all(|s| s.1.track > 0) {
        songs.sort_by_key(|s| (s.1.disc, s.1.track));
    }
    songs
}

impl Album {
    fn page(&self, here: Option<&str>, cover: bool) -> pages::Album {
        let tag = |of: fn(&Tags) -> &str| shared(self.songs.iter().map(|s| of(&s.1))).to_string();
        let title = tag(|t| &t.album);
        let artist = match tag(|t| &t.album_artist) {
            a if a.is_empty() => tag(|t| &t.artist),
            a => a,
        };
        pages::Album {
            title: if title.is_empty() {
                file_name(&self.folder.to_string_lossy()).to_string()
            } else {
                title
            },
            artist,
            year: tag(|t| &t.year),
            cover: if cover { COVER.into() } else { String::new() },
            songs: self
                .songs
                .iter()
                .map(|(path, t)| pages::Song {
                    title: if t.title.is_empty() {
                        path.file_stem()
                            .map(|s| s.to_string_lossy().into_owned())
                            .unwrap_or_default()
                    } else {
                        t.title.clone()
                    },
                    artist: t.artist.clone(),
                    number: t.track,
                    disc: t.disc,
                    seconds: t.seconds,
                    here: here.is_some_and(|h| Path::new(h) == path),
                })
                .collect(),
            reading: self.reading,
        }
    }

    /// Its songs are known.
    #[cfg(test)]
    pub fn is_read(&self) -> bool {
        !self.reading && !self.songs.is_empty()
    }

    fn paths(&self) -> Vec<PathBuf> {
        self.songs.iter().map(|s| s.0.clone()).collect()
    }
}

impl Player {
    /// A file of music plays, or is paused.
    pub(crate) fn music_on(&self) -> bool {
        self.file_plays() && self.pb.is_audio_only()
    }

    // ---------------------------------------------------------------- one after another

    /// Which file the sound goes on into without a pause: the queue's next, or the same one again. One that was left in
    /// the middle is opened there instead.
    fn next_song(&self) -> Option<PathBuf> {
        if !self.file_plays() {
            return None;
        }
        let queue = &self.settings.queue;
        let path = match self.repeat() {
            Repeat::One => self.pb.path.clone(),
            repeat if self.settings.choices.go_on => queue
                .after(repeat)
                .and_then(|i| queue.items.get(i).cloned()),
            _ => None,
        }?;
        self.left_at(&path).is_none().then(|| path.into())
    }

    /// Keeps the player told of it.
    pub(crate) fn follow_queue(&mut self) {
        let next = self.next_song();
        self.pb.set_next(next);
    }

    /// The sound went on into the next song.
    pub(crate) fn went_on(&mut self, path: &Path) {
        let path = path.display().to_string();
        let repeat = self.repeat();
        let queue = &mut self.settings.queue;
        if repeat != Repeat::One
            && let Some(i) = queue
                .after(repeat)
                .filter(|i| queue.items.get(*i) == Some(&path))
                .or_else(|| queue.items.iter().position(|p| *p == path))
        {
            queue.go_to(i);
        }
        self.pb.went_on(&path);
        self.time_forget();
        self.settings.remember_recent(&path);
        self.save();
        self.title = wmp_core::menus::say::window_title(&self.pb.name);
        let words = wmp_core::menus::say::playing_file(&self.song().0);
        self.status(&words);
        self.music_opened();
        self.start_tick();
        self.pages.changed();
    }

    // ---------------------------------------------------------------- what the song says

    /// The song, who plays it, and its album. The first is never empty.
    pub(crate) fn song(&self) -> (String, String, String) {
        let tags = self.pb.tags();
        let title = match self.pb.title() {
            t if t.is_empty() => Path::new(&self.pb.name)
                .file_stem()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_default(),
            t => t,
        };
        (title, tags.artist, tags.album)
    }

    /// Music was opened, or went on into another file: its cover, its album, and the visualizer.
    pub(crate) fn music_opened(&mut self) {
        if !self.music_on() {
            self.cover_forget();
            return;
        }
        let Some(path) = self.pb.path.clone().map(PathBuf::from) else {
            return;
        };
        let own = self.pb.cover_art();
        let of = path.clone();
        self.work.spawn("cover", move || {
            let cover = cover_of(own, &of);
            Done::Art(of, cover)
        });
        if self.pages.current == PAGE_ALBUM && self.screen == Screen::Pages {
            self.album_read();
        }
        self.visuals_by_themselves();
    }

    pub(crate) fn cover_read(&mut self, of: &Path, cover: Option<Cover>) {
        if self.pb.path.as_deref().is_none_or(|p| Path::new(p) != of) {
            return;
        }
        self.cover_forget();
        if let Some(cover) = cover
            && let Some(picture) = Pictures::from_rgba(cover.width, cover.height, &cover.rgba)
        {
            self.pictures.insert(COVER, picture);
            self.cover = Some(cover.width as f32 / cover.height.max(1) as f32);
        }
        self.pages.changed();
    }

    pub(crate) fn cover_forget(&mut self) {
        if self.cover.take().is_some() {
            self.pictures.retain(|u: &str| u != COVER);
        }
    }

    // ---------------------------------------------------------------- the album

    /// Reads the folder of the song that plays, on a thread of its own, unless that is what the page has.
    pub(crate) fn album_read(&mut self) {
        let Some(folder) = self
            .pb
            .path
            .as_deref()
            .filter(|_| self.music_on())
            .and_then(|p| Path::new(p).parent())
        else {
            return;
        };
        if self.album.folder == folder {
            return;
        }
        let folder = folder.to_path_buf();
        self.album = Album {
            folder: folder.clone(),
            songs: Vec::new(),
            reading: true,
        };
        self.work.spawn("album", move || {
            let songs = read_album(&folder);
            Done::Album(folder, songs)
        });
    }

    pub(crate) fn album_is(&mut self, folder: &Path, songs: Vec<Read>) {
        if self.album.folder == folder {
            self.album.songs = songs;
            self.album.reading = false;
            self.pages.changed();
        }
    }

    /// The Album page's buttons: a song, all of them in another order, or on to the queue.
    pub(crate) fn album_command(&mut self, what: &str, item: &str) {
        let songs = self.album.paths();
        if songs.is_empty() {
            return;
        }
        if what == "add" {
            self.queue_add(&songs);
            return self.page_note(tr("The album is at the end of the queue."));
        }
        let mut album = Queue::default();
        album.add(songs.iter().map(|p| p.display().to_string()));
        if what == "mix" {
            album.mix(crate::watching::seed());
        }
        // A song of the album is followed by the next. When the queue has the album already, it is played there.
        let queue = &mut self.settings.queue;
        let there = queue
            .items
            .windows(album.items.len())
            .position(|w| w == album.items);
        let first = there.unwrap_or_else(|| queue.add(album.items));
        self.save();
        self.going_on = Some(0);
        self.queue_play(first + item.parse::<usize>().unwrap_or(0));
    }

    /// What the pages say of music, brought up to date before one is drawn.
    pub(crate) fn music_pages(&mut self) {
        let on = self.music_on();
        self.pages.now = on.then(|| {
            let (title, artist, _) = self.song();
            pages::Now {
                title,
                artist,
                playing: self.pb.playing(),
                steps: self.queued(),
            }
        });
        if self.pages.current == PAGE_ALBUM {
            self.album_read();
            self.pages.album = self
                .album
                .page(self.pb.path.as_deref(), self.cover.is_some());
        }
    }

    /// The row on the pages that says what plays.
    pub(crate) fn now_command(&mut self, what: &str) {
        match what {
            "play" => self.toggle_play(),
            "next" => self.step_next(),
            "previous" => self.step_previous(),
            _ => self.leave_pages_for_film(),
        }
    }

    // ---------------------------------------------------------------- the visualizer

    /// Music began: the visualizer comes on, when that is wanted. Turned off with V, it stays off until V turns it on.
    fn visuals_by_themselves(&mut self) {
        if self.settings.choices.visuals
            && !self.visuals_off
            && self.screen == Screen::Playing
            && !self.small
            && !self.comfort().reduce_motion
            && !self.covered()
        {
            self.by_itself = !self.settings.flashing_notice_seen();
            self.ask_flashing(Visuals::Window);
        }
    }

    pub(crate) fn apply_level(&mut self) {
        self.pb
            .set_level(match self.settings.choices.level.as_str() {
                "album" => Level::Album,
                "track" => Level::Track,
                _ => Level::Off,
            });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_picture_beside_the_songs_is_the_likeliest() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(beside(dir.path()), None);
        for name in ["other.jpg", "Folder.JPG", "cover.txt"] {
            std::fs::write(dir.path().join(name), "x").unwrap();
        }
        assert_eq!(beside(dir.path()), Some(dir.path().join("Folder.JPG")));
        std::fs::write(dir.path().join("cover.png"), "x").unwrap();
        assert_eq!(beside(dir.path()), Some(dir.path().join("cover.png")));
    }

    #[test]
    fn a_large_cover_is_taken_down_and_a_small_one_is_not() {
        let whole = |side: u32| vec![90; (side * side * 4) as usize];
        let small = smaller(300, 300, whole(300));
        assert_eq!((small.width, small.height), (300, 300));
        let large = smaller(2000, 2000, whole(2000));
        assert_eq!((large.width, large.height), (666, 666));
        assert_eq!(large.rgba.len(), 666 * 666 * 4);
        assert!(large.rgba.iter().all(|v| *v == 90));
        assert_eq!(smaller(4000, 2, whole(4000)).height, 1);
    }

    #[test]
    fn an_album_has_what_its_songs_share() {
        let song = |name: &str, tags: Tags| (PathBuf::from("/music/One").join(name), tags);
        let by = |title: &str, artist: &str| Tags {
            title: title.into(),
            artist: artist.into(),
            album: "First".into(),
            year: "2001".into(),
            ..Tags::default()
        };
        let mut album = Album {
            folder: "/music/One".into(),
            songs: vec![
                song("1.flac", by("A", "Ann")),
                song("2.flac", by("", "Ann")),
            ],
            reading: false,
        };
        let page = album.page(Some("/music/One/2.flac"), true);
        assert_eq!((&*page.title, &*page.artist), ("First", "Ann"));
        assert_eq!((&*page.year, &*page.cover), ("2001", COVER));
        assert_eq!(
            page.songs[1].title, "2",
            "a song without a title has its file's"
        );
        assert!(page.songs[1].here && !page.songs[0].here);
        album.songs[1].1 = Tags::default();
        let page = album.page(None, false);
        assert_eq!((&*page.title, &*page.artist), ("One", ""));
    }
}
