//! A source that is still coming isn't read through just to open it: an MP4 in fragments that can't say how long it is
//! (as the server's HLS can't) would otherwise be walked to its last fragment before the first picture.
//! `data/fragments.mp4` is a minute of colour bars, silent, in one-second fragments.

mod common;

use std::io::{self, Cursor, Read, Seek, SeekFrom};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use common::{init, wait_until};
use wmp_media::{MediaSource, NullSink, OpenOptions, Player};

const FILM: &[u8] = include_bytes!("data/fragments.mp4");

/// Gives the first half of the film; the rest only once it is let go.
struct Half {
    film: Cursor<&'static [u8]>,
    let_go: Arc<AtomicBool>,
}

impl Read for Half {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        while self.film.position() > FILM.len() as u64 / 2 && !self.let_go.load(Ordering::Acquire) {
            std::thread::sleep(Duration::from_millis(10));
        }
        self.film.read(out)
    }
}

impl Seek for Half {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        // As a stream that is still coming: how long it is isn't known.
        if matches!(to, SeekFrom::End(_)) {
            return Err(io::ErrorKind::Unsupported.into());
        }
        self.film.seek(to)
    }
}

#[test]
fn a_film_still_coming_in_fragments_plays_before_it_has_all_come() {
    init();
    let player = Player::new(NullSink::new());
    player.set_volume(0.0);
    let let_go = Arc::new(AtomicBool::new(false));
    let source = Half {
        film: Cursor::new(FILM),
        let_go: let_go.clone(),
    };
    player.open_with(
        MediaSource::Stream {
            io: Box::new(source),
            name: "film.mp4".into(),
        },
        OpenOptions {
            hardware: false,
            ..OpenOptions::default()
        },
    );
    let played = wait_until(|| player.position() > 0.5);
    let_go.store(true, Ordering::Release);
    assert!(played, "plays from what has come: {:?}", player.status());
    player.stop();
}
