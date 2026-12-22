//! How much this computer has to work with: what is read ahead and kept is sized by its memory. The numbers are
//! reckoned from the sizes involved (an HD disc is about 5 MB a second), not measured on small computers.

use std::sync::OnceLock;

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Room {
    /// Bytes of picture and sound packets read ahead, and how many times over that may grow for a slow drive.
    pub video_queue: usize,
    pub audio_queue: usize,
    pub read_ahead: usize,
    /// Bytes of packets kept since the last whole picture.
    pub kept_packets: usize,
    /// The most threads that decode a picture (each holds pictures of its own).
    pub threads: usize,
}

const MB: usize = 1 << 20;

/// For a computer with `memory` bytes (0: not known). The steps are under 3 GB and under 6 GB, as a machine sold with
/// 2 or 4 GB says a little less than that.
fn of(memory: u64) -> Room {
    let gb = memory >> 30;
    let (video, audio, read_ahead, kept, threads) = match gb {
        _ if memory == 0 => (32, 6, 4, 48, 16),
        0..3 => (8, 2, 2, 12, 4),
        3..6 => (16, 4, 3, 24, 8),
        _ => (32, 6, 4, 48, 16),
    };
    Room {
        video_queue: video * MB,
        audio_queue: audio * MB,
        read_ahead,
        kept_packets: kept * MB,
        threads,
    }
}

pub(crate) fn here() -> &'static Room {
    static ROOM: OnceLock<Room> = OnceLock::new();
    ROOM.get_or_init(|| {
        of(sysinfo::System::new().map_or(0, |mut system| {
            system.refresh_memory();
            system.total_memory()
        }))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_small_computer_reads_less_ahead() {
        let (small, middle, big) = (of(2 << 30), of(4 << 30), of(16 << 30));
        assert!(small.video_queue < middle.video_queue && middle.video_queue < big.video_queue);
        assert!(small.video_queue * small.read_ahead <= 16 * MB);
        assert_eq!(of((4 << 30) - (300 << 20)), middle);
        assert_eq!(of(0), big);
    }
}
