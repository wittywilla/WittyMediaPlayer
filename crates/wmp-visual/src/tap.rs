// SPDX-License-Identifier: GPL-3.0-or-later
//! Where the sound comes from. The audio thread copies what it hands to the device into a ring,
//! and the picture reads the newest of it whenever it draws. There is no lock and the audio
//! thread never waits, so it cannot add latency or a glitch: a slow picture only means older
//! samples get overwritten. While off, it costs one atomic read.

use crate::analysis::FFT_SIZE;
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU32, AtomicU64, AtomicUsize, Ordering::*};
use std::time::{Duration, Instant};

/// Frames the ring holds: over half a second at any common rate.
pub const CAPACITY: usize = 1 << 15;

/// Anything that hands over the newest stereo frames: the player's own tap, a closure, a test.
/// The window adapts the audio output's tap to this, so this crate needs nothing from it.
pub trait SampleSource: Send + Sync {
    /// Turned on while the visualizer is on screen, so the audio thread copies only then.
    fn set_enabled(&self, on: bool);
    /// Fills `out` (interleaved stereo, `frames` frames) with the newest samples, oldest first;
    /// silence when idle.
    fn read(&self, out: &mut [i16], frames: usize);
    /// The sample rate, if it can say.
    fn rate(&self) -> u32 {
        48000
    }
}

impl SampleSource for SampleTap {
    fn set_enabled(&self, on: bool) {
        SampleTap::set_enabled(self, on);
    }
    fn read(&self, out: &mut [i16], frames: usize) {
        self.read_interleaved(&mut out[..frames * 2], 0);
    }
    fn rate(&self) -> u32 {
        SampleTap::rate(self)
    }
}

/// A source made from a closure and an on/off switch.
pub struct FnSource<R: Fn(&mut [i16], usize) + Send + Sync, E: Fn(bool) + Send + Sync> {
    pub read: R,
    pub enable: E,
    pub rate: u32,
}

impl<R: Fn(&mut [i16], usize) + Send + Sync, E: Fn(bool) + Send + Sync> SampleSource
    for FnSource<R, E>
{
    fn set_enabled(&self, on: bool) {
        (self.enable)(on);
    }
    fn read(&self, out: &mut [i16], frames: usize) {
        (self.read)(out, frames);
    }
    fn rate(&self) -> u32 {
        self.rate
    }
}

/// The visualizer's bit among the tap's users.
pub const USER_VISUALIZER: u32 = 1;

/// A stereo ring written by the audio thread and read by the picture.
#[derive(Debug)]
pub struct SampleTap {
    // One frame per slot: left in the low half, right in the high half.
    ring: Box<[AtomicU32]>,
    head: AtomicU64,
    users: AtomicU32,
    rate: AtomicI32,
    delay: AtomicUsize,
    gone: AtomicBool,
}

/// The reader's own state, so reading needs no lock either.
#[derive(Debug)]
pub struct TapReader {
    last_head: u64,
    last_moved: Instant,
}

impl Default for TapReader {
    fn default() -> Self {
        TapReader {
            last_head: 0,
            last_moved: Instant::now(),
        }
    }
}

impl Default for SampleTap {
    fn default() -> Self {
        Self::new()
    }
}

fn pack(l: i16, r: i16) -> u32 {
    (l as u16 as u32) | ((r as u16 as u32) << 16)
}

fn unpack(v: u32) -> (i16, i16) {
    (v as u16 as i16, (v >> 16) as u16 as i16)
}

impl SampleTap {
    pub fn new() -> Self {
        SampleTap {
            ring: (0..CAPACITY).map(|_| AtomicU32::new(0)).collect(),
            head: AtomicU64::new(0),
            users: AtomicU32::new(0),
            rate: AtomicI32::new(48000),
            delay: AtomicUsize::new(0),
            gone: AtomicBool::new(false),
        }
    }

    /// Audio thread: interleaved 16-bit stereo, as it goes to the device. Nothing when off.
    pub fn write(&self, interleaved: &[i16]) {
        if !self.enabled() {
            return;
        }
        let mut head = self.head.load(Relaxed);
        for frame in interleaved.chunks_exact(2) {
            self.ring[(head % CAPACITY as u64) as usize].store(pack(frame[0], frame[1]), Relaxed);
            head += 1;
        }
        self.head.store(head, Release);
    }

    /// On while anyone wants it: the visualizer is user 1.
    pub fn set_user(&self, bit: u32, on: bool) {
        if on {
            self.users.fetch_or(bit, Relaxed);
        } else {
            self.users.fetch_and(!bit, Relaxed);
        }
    }

    pub fn set_enabled(&self, on: bool) {
        self.set_user(USER_VISUALIZER, on);
    }

    pub fn enabled(&self) -> bool {
        self.users.load(Relaxed) != 0
    }

    /// Frames written so far while on.
    pub fn written(&self) -> u64 {
        self.head.load(Acquire)
    }

    pub fn set_rate(&self, rate: u32) {
        self.rate.store(rate as i32, Relaxed);
    }

    pub fn rate(&self) -> u32 {
        self.rate.load(Relaxed) as u32
    }

    /// The sound is handed over this far ahead of being heard, so the picture waits for it.
    pub fn set_delay_frames(&self, frames: usize) {
        self.delay.store(frames, Relaxed);
    }

    /// The newest `out.len() / 2` frames, interleaved, oldest first, leaving out the newest
    /// `behind` frames. Before anything has been written they read as silence.
    pub fn read_interleaved(&self, out: &mut [i16], behind: usize) {
        let head = self.head.load(Acquire);
        let frames = out.len() / 2;
        let want = (frames + behind) as u64;
        for i in 0..frames {
            if head + (i as u64) < want {
                out[i * 2] = 0;
                out[i * 2 + 1] = 0;
                continue;
            }
            let at = ((head + i as u64 - want) % CAPACITY as u64) as usize;
            let (l, r) = unpack(self.ring[at].load(Relaxed));
            out[i * 2] = l;
            out[i * 2 + 1] = r;
        }
    }

    /// Fills both with the `FFT_SIZE` frames being heard about now. A device that has stopped
    /// pulling (a pause) reads as silence. Returns false if nothing new has come in; if that goes
    /// on from the start, something other than this path is making the sound.
    pub fn read(&self, reader: &mut TapReader, left: &mut [f32], right: &mut [f32]) -> bool {
        let head = self.head.load(Acquire);
        let want = (FFT_SIZE + self.delay.load(Relaxed)) as u64;
        let moving = head != reader.last_head;
        let now = Instant::now();
        if moving {
            reader.last_head = head;
            reader.last_moved = now;
        }
        if head < want || now.duration_since(reader.last_moved) > Duration::from_millis(300) {
            left[..FFT_SIZE].fill(0.0);
            right[..FFT_SIZE].fill(0.0);
            return moving;
        }
        let from = head - want;
        for i in 0..FFT_SIZE {
            let (l, r) =
                unpack(self.ring[((from + i as u64) % CAPACITY as u64) as usize].load(Relaxed));
            left[i] = l as f32 / 32768.0;
            right[i] = r as f32 / 32768.0;
        }
        moving
    }

    /// Says the sound is gone for good (the player closed), so a reader stops waiting.
    pub fn close(&self) {
        self.gone.store(true, Relaxed);
        self.set_enabled(false);
    }

    pub fn is_closed(&self) -> bool {
        self.gone.load(Relaxed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frames(from: i16, n: usize) -> Vec<i16> {
        (0..n)
            .flat_map(|i| [from + i as i16, -(from + i as i16)])
            .collect()
    }

    // Was: WittyVisualizer qt/tests/tst_visualizer.cpp:tapNeverBlocksAndReadsTheNewest
    #[test]
    fn tap_never_blocks_and_reads_the_newest() {
        let tap = SampleTap::new();
        tap.set_enabled(true);
        let mut reader = TapReader::default();
        let (mut l, mut r) = (vec![0.0f32; FFT_SIZE], vec![0.0f32; FFT_SIZE]);
        assert!(!tap.read(&mut reader, &mut l, &mut r));
        // Far more than the ring holds, so the oldest is overwritten and nothing waits.
        let big = frames(0, 4096);
        for _ in 0..40 {
            tap.write(&big);
        }
        assert!(tap.read(&mut reader, &mut l, &mut r));
        assert_eq!(l[FFT_SIZE - 1], 4095.0 / 32768.0);
        assert_eq!(r[FFT_SIZE - 1], -4095.0 / 32768.0);
        // Nothing new: this path is not carrying sound.
        assert!(!tap.read(&mut reader, &mut l, &mut r));
        // The sound is handed over ahead of being heard: wait for it.
        tap.set_delay_frames(100);
        tap.write(&frames(7, 200));
        assert!(tap.read(&mut reader, &mut l, &mut r));
        let mut out = vec![0i16; 8];
        tap.read_interleaved(&mut out, 0);
        assert_eq!(&out[6..], &[7 + 199, -(7 + 199)]);
    }

    // Was: WittyVisualizer qt/tests/tst_visualizer.cpp:tapIsFreeWhenOff
    #[test]
    fn tap_is_free_when_off() {
        let tap = SampleTap::new();
        let mut reader = TapReader::default();
        tap.write(&frames(100, 5000));
        assert_eq!(tap.written(), 0, "nothing is copied while off");
        let (mut l, mut r) = (vec![1.0f32; FFT_SIZE], vec![1.0f32; FFT_SIZE]);
        assert!(!tap.read(&mut reader, &mut l, &mut r));
        assert_eq!(l[0], 0.0);
        tap.set_user(2, true);
        assert!(tap.enabled());
        tap.set_enabled(true);
        tap.set_enabled(false);
        assert!(tap.enabled(), "another user still wants it");
        tap.set_user(2, false);
        assert!(!tap.enabled());
    }

    #[test]
    fn a_pause_reads_as_silence() {
        let tap = SampleTap::new();
        tap.set_enabled(true);
        tap.write(&frames(1000, 4096));
        let mut reader = TapReader::default();
        let (mut l, mut r) = (vec![0.0f32; FFT_SIZE], vec![0.0f32; FFT_SIZE]);
        assert!(tap.read(&mut reader, &mut l, &mut r));
        assert!(l[10] != 0.0);
        std::thread::sleep(Duration::from_millis(350));
        assert!(!tap.read(&mut reader, &mut l, &mut r));
        assert!(l.iter().all(|&v| v == 0.0));
    }
}
