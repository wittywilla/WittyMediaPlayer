//! Sound output: a ring of decoded samples that a device (or, in tests, a timer) pulls from. It is also the clock the
//! picture follows. (Was: src/media/audiooutput.cpp)
//!
//! Decoders hand it 16-bit interleaved sound at [`AudioOutput::sample_rate`], with [`AudioOutput::channels`] channels
//! (the device's own, 2 to 8; the music beside a picture is always stereo and plays on the first two).
//! [`NullSink`] consumes the ring in real
//! time without opening any audio device: every test uses it, so nothing ever makes a sound there.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU32, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use crate::clock::{self, SharedClock};
use crate::eq::{Chain, Equalizer};

/// The most channels an output has.
pub const MAX_CHANNELS: usize = 8;
/// The channels the music beside a picture has.
const MUSIC_CHANNELS: usize = 2;
const NULL_RATE: u32 = 48_000;
/// How much sound may wait in the ring.
const RING_SECONDS: f64 = 1.0;
/// The null sink's step.
const NULL_TICK: Duration = Duration::from_millis(10);
const TAP_FRAMES: usize = 16_384;

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// A copy of the sound on its way to the speakers, for anything that wants to follow it (the visualizer). It costs
/// one atomic read until something turns it on.
pub struct SampleTap {
    enabled: AtomicBool,
    inner: Mutex<TapRing>,
}

struct TapRing {
    buf: Vec<i16>,
    /// Frames ever written.
    total: u64,
    last_push: Option<Instant>,
}

impl SampleTap {
    fn new() -> SampleTap {
        SampleTap {
            enabled: AtomicBool::new(false),
            inner: Mutex::new(TapRing {
                buf: vec![0; TAP_FRAMES * 2],
                total: 0,
                last_push: None,
            }),
        }
    }

    pub fn set_enabled(&self, on: bool) {
        self.enabled.store(on, Ordering::Relaxed);
    }

    pub fn enabled(&self) -> bool {
        self.enabled.load(Ordering::Relaxed)
    }

    /// `frames` of `channels` interleaved samples: the first two channels are what the tap keeps.
    fn push(&self, frames: &[i16], channels: usize) {
        if !self.enabled() || frames.is_empty() {
            return;
        }
        // A device callback never waits for a reader.
        let Ok(mut r) = self.inner.try_lock() else {
            return;
        };
        for f in frames.chunks_exact(channels) {
            let at = (r.total % TAP_FRAMES as u64) as usize * 2;
            r.buf[at] = f[0];
            r.buf[at + 1] = f[1];
            r.total += 1;
        }
        r.last_push = Some(Instant::now());
    }

    /// The most recent `frames` stereo frames, about as they're being heard, oldest first, into `out` (which holds at
    /// least `frames * 2` samples). Silence while nothing is playing, so a reader needs no idea of the player's state.
    pub fn read(&self, out: &mut [i16], frames: usize) {
        let frames = frames.min(TAP_FRAMES).min(out.len() / 2);
        let out = &mut out[..frames * 2];
        let r = lock(&self.inner);
        let live = r
            .last_push
            .is_some_and(|t| t.elapsed() < Duration::from_millis(150));
        if !live {
            out.fill(0);
            return;
        }
        for i in 0..frames {
            let n = r.total as i64 - frames as i64 + i as i64;
            if n < 0 {
                out[i * 2] = 0;
                out[i * 2 + 1] = 0;
            } else {
                let at = (n as u64 % TAP_FRAMES as u64) as usize * 2;
                out[i * 2] = r.buf[at];
                out[i * 2 + 1] = r.buf[at + 1];
            }
        }
    }
}

/// A device with nothing to play is paused after this long, so an app that sits still doesn't keep the sound card and a
/// processor awake. Long enough that a pause, a seek or the gap between two songs doesn't stop it.
const REST_AFTER: Duration = Duration::from_secs(2);

struct Mark {
    /// Frames through the ring when this time begins.
    at: u64,
    pts: f64,
    /// Seconds of the media each second of this sound carries: 1 at normal speed, 2 when it was sped up to twice.
    scale: f64,
}

struct Ring {
    samples: VecDeque<i16>,
    /// Frames written and read, real sound only.
    written: u64,
    read: u64,
    marks: VecDeque<Mark>,
    generation: u64,
    paused: bool,
    /// The position, kept fresh by the device side: (media seconds, when, media seconds per second heard).
    anchor: Option<(f64, Duration, f64)>,
    moving: bool,
    idle: bool,
    /// A second stream mixed in beside the main one: music under a still. It has no clock, and never moves the
    /// picture's.
    music: VecDeque<i16>,
    music_generation: u64,
    /// A short sound over everything, such as a disc's button makes. Stereo, as the music is.
    chime: VecDeque<i16>,
    /// Frames of silence given to the device since it last had something to play.
    quiet: u64,
    /// The device is, or is about to be, paused: there has been nothing to play for [`REST_AFTER`].
    resting: bool,
    /// Wakes the device's thread when `resting` changes. The null sink rests by itself.
    device_thread: Option<std::sync::mpsc::Sender<()>>,
    /// The equaliser on the main stream.
    eq: Option<Box<Chain>>,
}

impl Ring {
    /// There is sound beside the main stream.
    fn beside(&self) -> bool {
        !(self.music.is_empty() && self.chime.is_empty())
    }

    fn has_something(&self) -> bool {
        !self.paused && (self.beside() || !self.samples.is_empty())
    }

    fn rest(&mut self, resting: bool) {
        self.quiet = 0;
        if self.resting != resting
            && let Some(thread) = &self.device_thread
        {
            self.resting = resting;
            let _ = thread.send(());
        }
    }

    /// Something may have come to play: a device that rests goes on.
    fn stir(&mut self) {
        if self.resting && self.has_something() {
            self.rest(false);
        }
    }
}

struct Shared {
    rate: u32,
    channels: usize,
    ring: Mutex<Ring>,
    /// Writers wait here for room, and wait_drained for the end.
    room: Condvar,
    /// The null sink waits here for something to play.
    data: Condvar,
    stopped: AtomicBool,
    frames_written: AtomicI64,
    underruns: AtomicI64,
    volume: AtomicU32,
    latency_us: AtomicU32,
    device: AtomicBool,
    tap: SampleTap,
    /// The time everything here is measured by: the system's, or a test's own.
    clock: SharedClock,
    /// The null sink's clock: when it started playing, and how many frames it has played since.
    null_clock: Mutex<Option<(Duration, u64)>>,
}

impl Shared {
    /// The null sink plays what real time owes it since it started, all of it: a thread that was not scheduled
    /// for a while (a busy machine) catches up instead of losing time, as a sound card keeps taking sound whether
    /// or not anyone looks. Asked again when the position is read, so the clock never waits on the thread.
    fn null_catch_up(&self) {
        let mut clock = lock(&self.null_clock);
        let Some((since, played)) = clock.as_mut() else {
            return;
        };
        let due = (self.clock.now().saturating_sub(*since).as_secs_f64() * self.rate as f64) as u64;
        let ch = self.channels;
        let mut left = due.saturating_sub(*played) as usize * ch;
        *played = due;
        let mut buf = [0i16; 1024 * MAX_CHANNELS];
        while left > 0 {
            let n = left.min(1024 * ch);
            self.pull(&mut buf[..n]);
            left -= n;
        }
    }

    /// The null sink's time starts at the first sound it is given (not whenever its thread gets to look), unless
    /// it is already running.
    fn null_begin(&self) {
        if self.device.load(Ordering::Relaxed) {
            return;
        }
        {
            let r = lock(&self.ring);
            if !r.has_something() {
                return;
            }
        }
        let mut clock = lock(&self.null_clock);
        if clock.is_none() {
            *clock = Some((self.clock.now(), 0));
        }
    }

    /// The media time of a frame in the ring, and how fast the media runs there (-1 when unknown).
    fn pts_of(r: &Ring, frame: u64, rate: u32) -> (f64, f64) {
        let mark = r.marks.iter().rev().find(|m| m.at <= frame);
        match mark {
            Some(m) => (
                m.pts + (frame - m.at) as f64 / rate as f64 * m.scale,
                m.scale,
            ),
            None => (-1.0, 1.0),
        }
    }

    /// Adds what the music and a short sound have queued.
    fn mix_music(&self, r: &mut Ring, out: &mut [i16], vol: f32) {
        self.mix(&mut r.music, out, vol);
        self.mix(&mut r.chime, out, vol);
    }

    /// Adds queued stereo into the first two channels of `out`, clipping rather than wrapping.
    fn mix(&self, queued: &mut VecDeque<i16>, out: &mut [i16], vol: f32) {
        let ch = self.channels;
        let frames = (out.len() / ch).min(queued.len() / MUSIC_CHANNELS);
        for frame in out.chunks_exact_mut(ch).take(frames) {
            for slot in frame.iter_mut().take(MUSIC_CHANNELS) {
                let m = queued.pop_front().unwrap_or(0);
                *slot = (i32::from(*slot) + (f32::from(m) * vol) as i32)
                    .clamp(i32::from(i16::MIN), i32::from(i16::MAX)) as i16;
            }
        }
    }

    /// The device side: fills `out` (interleaved i16, `channels` to a frame) with sound, or silence when there is none.
    fn pull(&self, out: &mut [i16]) {
        let mut r = lock(&self.ring);
        let want = out.len();
        if r.has_something() {
            r.quiet = 0;
        }
        if !r.paused && r.samples.is_empty() && r.beside() {
            // Only the music: the picture's clock has nothing to follow.
            out.fill(0);
            let vol = f32::from_bits(self.volume.load(Ordering::Relaxed));
            self.mix_music(&mut r, out, vol);
            r.moving = false;
            drop(r);
            self.room.notify_all();
            return;
        }
        if r.paused || r.samples.is_empty() {
            out.fill(0);
            if !r.paused && !r.idle {
                self.underruns.fetch_add(1, Ordering::Relaxed);
            }
            r.moving = false;
            r.idle = true;
            r.quiet += (want / self.channels) as u64;
            if r.quiet >= u64::from(self.rate) * REST_AFTER.as_secs() {
                r.rest(true);
            }
            return;
        }
        r.idle = false;
        let ch = self.channels;
        let n = want.min(r.samples.len());
        let n = n - n % ch;
        let vol = f32::from_bits(self.volume.load(Ordering::Relaxed));
        let (a, b) = r.samples.as_slices();
        let first = n.min(a.len());
        let mut real = Vec::new();
        if self.tap.enabled() {
            real.extend_from_slice(&a[..first]);
            real.extend_from_slice(&b[..n - first]);
            self.tap.push(&real, ch);
        }
        out[..first].copy_from_slice(&a[..first]);
        out[first..n].copy_from_slice(&b[..n - first]);
        out[n..].fill(0);
        if n < want {
            self.underruns.fetch_add(1, Ordering::Relaxed);
        }
        match r.eq.as_mut() {
            Some(eq) => eq.run(&mut out[..n], ch, vol),
            None => {
                for o in &mut out[..n] {
                    *o = (f32::from(*o) * vol) as i16;
                }
            }
        }
        self.mix_music(&mut r, out, vol);
        r.samples.drain(..n);
        r.read += (n / ch) as u64;
        // The sound now at the speaker is a little behind what was just handed over.
        let latency = self.latency_us.load(Ordering::Relaxed) as f64 / 1e6;
        let (pos, scale) = Self::pts_of(&r, r.read, self.rate);
        if pos >= 0.0 {
            r.anchor = Some(((pos - latency * scale).max(0.0), self.clock.now(), scale));
            r.moving = true;
        }
        let read = r.read;
        while r.marks.len() > 1 && r.marks[1].at <= read {
            r.marks.pop_front();
        }
        drop(r);
        self.room.notify_all();
    }
}

/// Plays sound and keeps time. One lives for the whole run; players share it.
pub struct AudioOutput {
    shared: Arc<Shared>,
    /// Stops the device or null thread when this is dropped.
    stop_thread: Mutex<Option<std::sync::mpsc::Sender<()>>>,
    thread: Mutex<Option<std::thread::JoinHandle<()>>>,
}

/// The sink every test uses: sound goes nowhere, but in real time, so the clock and the picture behave exactly as
/// they would with a speaker. It opens no audio device.
pub struct NullSink;

impl NullSink {
    /// An output on the null sink.
    #[allow(clippy::new_ret_no_self)]
    pub fn new() -> Arc<AudioOutput> {
        NullSink::with_clock(clock::system())
    }

    /// An output on the null sink that follows this clock: a test's [`ManualClock`](crate::ManualClock) plays
    /// exactly as much sound as it has been moved on by.
    pub fn with_clock(clock: SharedClock) -> Arc<AudioOutput> {
        let out = AudioOutput::build(NULL_RATE, 2, false, clock);
        out.start_null();
        out
    }

    /// An output on the null sink with a speaker layout of `channels` (2 to 8), for tests of surround sound.
    pub fn with_channels(channels: usize) -> Arc<AudioOutput> {
        let out = AudioOutput::build(NULL_RATE, channels, false, clock::system());
        out.start_null();
        out
    }

    /// An output of `channels` (2 to 8) that nothing pulls from but the test itself, with
    /// [`AudioOutput::pull_for_test`], so it can read exactly what would reach each speaker. Opens no device.
    pub fn manual(channels: usize) -> Arc<AudioOutput> {
        // A clock nobody moves: reading the position never plays anything by itself.
        AudioOutput::build(NULL_RATE, channels, false, crate::ManualClock::new())
    }
}

impl AudioOutput {
    fn build(rate: u32, channels: usize, device: bool, clock: SharedClock) -> Arc<AudioOutput> {
        let shared = Arc::new(Shared {
            rate,
            channels: channels.clamp(2, MAX_CHANNELS),
            ring: Mutex::new(Ring {
                samples: VecDeque::new(),
                written: 0,
                read: 0,
                marks: VecDeque::new(),
                generation: 0,
                paused: false,
                anchor: None,
                moving: false,
                idle: true,
                music: VecDeque::new(),
                music_generation: 0,
                chime: VecDeque::new(),
                quiet: 0,
                resting: false,
                device_thread: None,
                eq: None,
            }),
            room: Condvar::new(),
            data: Condvar::new(),
            stopped: AtomicBool::new(false),
            frames_written: AtomicI64::new(0),
            underruns: AtomicI64::new(0),
            volume: AtomicU32::new(1.0f32.to_bits()),
            latency_us: AtomicU32::new(0),
            clock,
            null_clock: Mutex::new(None),
            device: AtomicBool::new(device),
            tap: SampleTap::new(),
        });
        Arc::new(AudioOutput {
            shared,
            stop_thread: Mutex::new(None),
            thread: Mutex::new(None),
        })
    }

    /// Output through the system's default audio device. Says why not when there is none.
    #[cfg(feature = "device")]
    pub fn device() -> Result<Arc<AudioOutput>, String> {
        crate::device::open()
    }

    #[cfg(feature = "device")]
    pub(crate) fn new_device_output(rate: u32, channels: usize) -> Arc<AudioOutput> {
        AudioOutput::build(rate, channels, true, clock::system())
    }

    #[cfg(feature = "device")]
    pub(crate) fn attach(
        &self,
        stop: std::sync::mpsc::Sender<()>,
        thread: std::thread::JoinHandle<()>,
    ) {
        lock(&self.shared.ring).device_thread = Some(stop.clone());
        *lock(&self.stop_thread) = Some(stop);
        *lock(&self.thread) = Some(thread);
    }

    #[cfg(feature = "device")]
    pub(crate) fn pull_handle(&self) -> PullHandle {
        PullHandle(self.shared.clone())
    }

    /// The clock this output and the players on it keep time by.
    pub fn clock(&self) -> SharedClock {
        self.shared.clock.clone()
    }

    /// What decoders should give it: 16-bit interleaved sound at this rate.
    pub fn sample_rate(&self) -> u32 {
        self.shared.rate
    }

    /// The channels to a frame: the speakers the output has, 2 to 8.
    pub fn channels(&self) -> usize {
        self.shared.channels
    }

    /// Starts the null sink's timer thread (a no-op for a device output, which has its own).
    pub fn start_null(self: &Arc<Self>) {
        if self.shared.device.load(Ordering::Relaxed) || lock(&self.thread).is_some() {
            return;
        }
        let shared = self.shared.clone();
        let (tx, rx) = std::sync::mpsc::channel::<()>();
        *lock(&self.stop_thread) = Some(tx);
        let h = std::thread::Builder::new()
            .name("wmp-null-sink".into())
            .spawn(move || {
                // Plays at the speed of real time, measured (Shared::null_catch_up), not counted in ticks.
                loop {
                    // Idle costs nothing: wait until there is something to play.
                    loop {
                        // The count's lock before the ring's, as in `null_catch_up`: the other way round, a
                        // position read as the sound ran out would leave both waiting for each other.
                        let mut clock = lock(&shared.null_clock);
                        let mut r = lock(&shared.ring);
                        if r.has_something() || shared.stopped.load(Ordering::Acquire) {
                            if clock.is_none() {
                                *clock = Some((shared.clock.now(), 0));
                            }
                            break;
                        }
                        r.moving = false;
                        // Time spent idle or paused isn't owed.
                        *clock = None;
                        drop(clock);
                        drop(shared.data.wait(r).unwrap_or_else(|e| e.into_inner()));
                    }
                    if shared.stopped.load(Ordering::Acquire) {
                        return;
                    }
                    match rx.recv_timeout(NULL_TICK) {
                        Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
                        _ => return,
                    }
                    shared.null_catch_up();
                }
            });
        *lock(&self.thread) = h.ok();
    }

    pub fn has_device(&self) -> bool {
        self.shared.device.load(Ordering::Relaxed)
    }

    /// Waits for room, unless [`stop`](Self::stop), [`clear`](Self::clear) or the caller's own `abort` flag comes first,
    /// and returns false then. `pts` is the time of the first frame in `samples`, which holds whole frames of [`channels`](Self::channels). [`wake`](Self::wake) makes a waiting
    /// write look at the flag.
    pub fn write(&self, samples: &[i16], pts: f64, generation: u64, abort: &AtomicBool) -> bool {
        self.write_at_speed(samples, pts, 1.0, generation, abort)
    }

    /// Like [`write`](Self::write) for sound that was sped up or slowed down: each second of it carries `scale`
    /// seconds of the media, which the clock follows.
    pub fn write_at_speed(
        &self,
        samples: &[i16],
        pts: f64,
        scale: f64,
        generation: u64,
        abort: &AtomicBool,
    ) -> bool {
        let ch = self.shared.channels;
        let cap = (self.shared.rate as f64 * RING_SECONDS) as usize * ch;
        let mut r = lock(&self.shared.ring);
        let mut at = 0;
        while at < samples.len() {
            if self.shared.stopped.load(Ordering::Acquire)
                || abort.load(Ordering::Acquire)
                || r.generation != generation
            {
                return false;
            }
            let room = cap.saturating_sub(r.samples.len());
            let room = room - room % ch;
            if room == 0 {
                r = self
                    .shared
                    .room
                    .wait_timeout(r, Duration::from_millis(50))
                    .unwrap_or_else(|e| e.into_inner())
                    .0;
                continue;
            }
            let n = room.min(samples.len() - at);
            let frame_at = r.written;
            r.marks.push_back(Mark {
                at: frame_at,
                pts: pts + (at / ch) as f64 / self.shared.rate as f64 * scale,
                scale,
            });
            r.samples.extend(&samples[at..at + n]);
            r.written += (n / ch) as u64;
            at += n;
            self.shared
                .frames_written
                .fetch_add((n / ch) as i64, Ordering::Relaxed);
            r.stir();
            self.shared.data.notify_all();
        }
        drop(r);
        self.shared.null_begin();
        true
    }

    /// Queues sound for the music beside the main stream: it is mixed into the same output and has no clock of its own
    /// to the picture. Waits for room like [`write`](Self::write); false when it was stopped, cleared or aborted.
    pub fn write_music(&self, stereo: &[i16], generation: u64, abort: &AtomicBool) -> bool {
        let cap = (self.shared.rate as f64 * RING_SECONDS) as usize * MUSIC_CHANNELS;
        let mut r = lock(&self.shared.ring);
        let mut at = 0;
        while at < stereo.len() {
            if self.shared.stopped.load(Ordering::Acquire)
                || abort.load(Ordering::Acquire)
                || r.music_generation != generation
            {
                return false;
            }
            let room = cap.saturating_sub(r.music.len()) & !1;
            if room == 0 {
                r = self
                    .shared
                    .room
                    .wait_timeout(r, Duration::from_millis(50))
                    .unwrap_or_else(|e| e.into_inner())
                    .0;
                continue;
            }
            let n = room.min(stereo.len() - at);
            r.music.extend(&stereo[at..at + n]);
            at += n;
            r.stir();
            self.shared.data.notify_all();
        }
        drop(r);
        self.shared.null_begin();
        true
    }

    /// Plays a short sound (stereo, at this output's rate) over what plays. It takes the place of one still sounding.
    pub fn chime(&self, stereo: &[i16]) {
        let mut r = lock(&self.shared.ring);
        r.chime.clear();
        r.chime.extend(stereo);
        r.stir();
        drop(r);
        self.shared.data.notify_all();
        self.shared.null_begin();
    }

    /// Drops the music queued and refuses what older music still writes.
    pub fn clear_music(&self, generation: u64) {
        let mut r = lock(&self.shared.ring);
        r.music.clear();
        r.music_generation = generation;
        drop(r);
        self.shared.room.notify_all();
    }

    /// Seconds of music waiting to be heard.
    pub fn music_queued_sec(&self) -> f64 {
        lock(&self.shared.ring).music.len() as f64
            / (MUSIC_CHANNELS as f64 * self.shared.rate as f64)
    }

    /// Makes a waiting [`write`](Self::write) look at its abort flag.
    pub fn wake(&self) {
        let _g = lock(&self.shared.ring);
        self.shared.room.notify_all();
        self.shared.data.notify_all();
    }

    /// Drops everything queued, for a seek or a new file. Writes from older generations are refused.
    pub fn clear(&self, generation: u64) {
        let mut r = lock(&self.shared.ring);
        r.samples.clear();
        r.marks.clear();
        r.written = 0;
        r.read = 0;
        r.generation = generation;
        r.anchor = None;
        r.moving = false;
        drop(r);
        self.shared.room.notify_all();
    }

    pub fn set_paused(&self, paused: bool) {
        if paused && !self.shared.device.load(Ordering::Relaxed) {
            // The null sink plays what it owes up to here and stops counting: time spent paused is never owed,
            // however soon it goes on again.
            self.shared.null_catch_up();
            *lock(&self.shared.null_clock) = None;
        }
        let mut r = lock(&self.shared.ring);
        r.paused = paused;
        if paused {
            r.moving = false;
        }
        r.stir();
        drop(r);
        if !paused {
            self.shared.null_begin();
        }
        self.shared.data.notify_all();
        self.shared.room.notify_all();
    }

    /// 0.0 to 1.0 (more is allowed, and clips).
    pub fn set_volume(&self, v: f64) {
        self.shared
            .volume
            .store((v.max(0.0) as f32).to_bits(), Ordering::Relaxed);
    }

    /// The equaliser on the main stream (not on the music beside it, nor a short sound).
    pub(crate) fn set_equalizer(&self, eq: Option<Equalizer>) {
        let chain = eq.map(|eq| Box::new(Chain::new(eq.sane(), self.shared.rate)));
        lock(&self.shared.ring).eq = chain;
    }

    pub(crate) fn equalizer(&self) -> Option<Equalizer> {
        lock(&self.shared.ring).eq.as_ref().map(|eq| eq.set)
    }

    /// Ends the output; every waiting write returns false.
    pub fn stop(&self) {
        self.shared.stopped.store(true, Ordering::Release);
        if let Some(tx) = lock(&self.stop_thread).take() {
            let _ = tx.send(());
        }
        self.wake();
        if let Some(t) = lock(&self.thread).take() {
            let _ = t.join();
        }
    }

    /// The time of the sound being heard now. Negative when none is playing.
    pub fn position_sec(&self) -> f64 {
        if !self.shared.device.load(Ordering::Relaxed) {
            self.shared.null_catch_up();
        }
        let r = lock(&self.shared.ring);
        match r.anchor {
            None => -1.0,
            Some((pos, at, scale)) => {
                if r.moving && !r.paused {
                    pos + self
                        .shared
                        .clock
                        .now()
                        .saturating_sub(at)
                        .as_secs_f64()
                        .min(0.1)
                        * scale
                } else {
                    pos
                }
            }
        }
    }

    /// Seconds of sound waiting to be heard.
    pub fn queued_sec(&self) -> f64 {
        lock(&self.shared.ring).samples.len() as f64
            / (self.shared.channels as f64 * self.shared.rate as f64)
    }

    /// Waits until what is queued has been heard, or `abort` is set, or the generation changes. No polling: the
    /// device side wakes it.
    pub fn wait_drained(&self, generation: u64, abort: &AtomicBool) {
        let mut r = lock(&self.shared.ring);
        while !r.samples.is_empty() {
            if self.shared.stopped.load(Ordering::Acquire)
                || abort.load(Ordering::Acquire)
                || r.generation != generation
            {
                return;
            }
            r = self
                .shared
                .room
                .wait_timeout(r, Duration::from_millis(100))
                .unwrap_or_else(|e| e.into_inner())
                .0;
        }
    }

    pub fn frames_written(&self) -> i64 {
        self.shared.frames_written.load(Ordering::Relaxed)
    }

    pub fn underruns(&self) -> i64 {
        self.shared.underruns.load(Ordering::Relaxed)
    }

    /// The tap: a copy of the sound on its way to the speakers. Turn it on with `tap().set_enabled(true)`.
    pub fn tap(&self) -> &SampleTap {
        &self.shared.tap
    }

    /// The same tap, to hand to another thread (the visualizer reads it directly).
    pub fn tap_shared(&self) -> Arc<SampleTapHandle> {
        Arc::new(SampleTapHandle(self.shared.clone()))
    }
}

/// A tap reader that keeps the output alive: [`SampleTapHandle::read`].
pub struct SampleTapHandle(Arc<Shared>);

impl SampleTapHandle {
    pub fn set_enabled(&self, on: bool) {
        self.0.tap.set_enabled(on);
    }
    /// See [`SampleTap::read`].
    pub fn read(&self, out: &mut [i16], frames: usize) {
        self.0.tap.read(out, frames);
    }
}

impl Drop for AudioOutput {
    fn drop(&mut self) {
        self.stop();
    }
}

/// What a device callback calls to be given sound.
#[derive(Clone)]
pub struct PullHandle(Arc<Shared>);

impl PullHandle {
    /// Fills `out` with interleaved frames of [`AudioOutput::channels`]; `latency` is how far ahead of the speaker this buffer is.
    pub fn pull(&self, out: &mut [i16], latency: Duration) {
        self.0.latency_us.store(
            latency.as_micros().min(u32::MAX as u128) as u32,
            Ordering::Relaxed,
        );
        self.0.pull(out);
    }

    /// Whether there is nothing to play, and the device is to be paused.
    #[cfg(feature = "device")]
    pub(crate) fn resting(&self) -> bool {
        lock(&self.0.ring).resting
    }

    /// Whether the output has ended.
    #[cfg(feature = "device")]
    pub(crate) fn stopped(&self) -> bool {
        self.0.stopped.load(Ordering::Acquire)
    }
}

impl AudioOutput {
    /// Pulls sound as a device would, for tests of the clock itself.
    #[doc(hidden)]
    pub fn pull_for_test(&self, out: &mut [i16]) {
        self.shared.pull(out);
    }
}

#[cfg(test)]
mod music_tests {
    use super::*;

    fn pulled(out: &AudioOutput, n: usize) -> Vec<i16> {
        let mut buf = vec![0i16; n];
        out.pull_for_test(&mut buf);
        buf
    }

    // Music is added to the main stream, and plays alone when there is none, without touching the picture's clock.
    #[test]
    fn music_mixes_into_the_main_stream() {
        let out = NullSink::manual(2);
        let stop = AtomicBool::new(false);
        out.clear(1);
        out.clear_music(1);
        assert!(out.write_music(&[100; 8], 1, &stop));
        let alone = pulled(&out, 4);
        assert_eq!(alone, vec![100; 4], "only the music");
        assert!(out.position_sec() < 0.0, "the picture's clock didn't start");
        assert!(out.write(&[1000; 4], 5.0, 1, &stop));
        let both = pulled(&out, 4);
        assert_eq!(both, vec![1100; 4], "main and music add up");
        assert!(out.position_sec() >= 0.0, "the main stream has the clock");
        // Loud sums clip instead of wrapping.
        assert!(out.write(&[i16::MAX; 2], 6.0, 1, &stop));
        assert!(out.write_music(&[i16::MAX; 2], 1, &stop));
        assert_eq!(pulled(&out, 2), vec![i16::MAX; 2]);
        // A cleared music is gone, and an old generation is refused.
        out.clear_music(2);
        assert!(!out.write_music(&[1; 2], 1, &stop));
        assert_eq!(out.music_queued_sec(), 0.0);
    }

    #[test]
    fn a_short_sound_is_heard_over_what_plays_and_a_new_one_takes_its_place() {
        let out = NullSink::manual(2);
        let stop = AtomicBool::new(false);
        out.clear(1);
        out.clear_music(1);
        out.chime(&[7; 4]);
        out.chime(&[50; 4]);
        assert!(out.write_music(&[100; 4], 1, &stop));
        assert_eq!(pulled(&out, 4), vec![150; 4]);
        assert!(out.write(&[1000; 4], 5.0, 1, &stop));
        assert_eq!(pulled(&out, 4), vec![1000; 4], "it sounds once");
    }

    #[test]
    fn a_device_with_nothing_to_play_rests_until_there_is_something_again() {
        let out = NullSink::manual(2);
        let (thread, told) = std::sync::mpsc::channel();
        lock(&out.shared.ring).device_thread = Some(thread);
        let resting = || lock(&out.shared.ring).resting;
        let stop = AtomicBool::new(false);
        let second = NULL_RATE as usize * 2;
        out.clear(1);
        // A gap shorter than the wait is not a rest, and sound starts the wait again.
        pulled(&out, second);
        assert!(out.write(&[1; 4], 0.0, 1, &stop));
        pulled(&out, 4);
        pulled(&out, second);
        assert!(!resting() && told.try_recv().is_err());
        pulled(&out, second);
        assert!(resting() && told.try_recv().is_ok());
        pulled(&out, second);
        assert!(told.try_recv().is_err(), "told once");
        // Sound written while paused doesn't wake it; going on does.
        out.set_paused(true);
        assert!(out.write(&[1; 4], 0.0, 1, &stop));
        assert!(resting() && told.try_recv().is_err());
        out.set_paused(false);
        assert!(!resting() && told.try_recv().is_ok());
        // Paused with sound waiting is nothing to play, too, and music alone is something.
        out.set_paused(true);
        pulled(&out, second * 2);
        assert!(resting() && told.try_recv().is_ok());
        out.clear(2);
        out.clear_music(1);
        out.set_paused(false);
        assert!(resting(), "there is still nothing to play");
        assert!(out.write_music(&[1; 4], 1, &stop));
        assert!(!resting() && told.try_recv().is_ok());
    }

    // Was: the null sink counted 10 ms per tick, and Windows wakes a 10 ms wait after 15.6 ms or more, so its clock
    // ran at a third of real time. It now plays what the clock says is owed, however late it is looked at.
    #[test]
    fn the_null_sink_plays_what_the_clock_owes_it() {
        let clock = crate::ManualClock::new();
        let out = NullSink::with_clock(clock.clone());
        let stop = AtomicBool::new(false);
        out.clear(1);
        let second = vec![0i16; NULL_RATE as usize * 2];
        assert!(out.write(&second, 0.0, 1, &stop));
        assert!(out.position_sec() <= 0.0, "no time has passed");
        clock.advance(Duration::from_millis(600));
        let pos = out.position_sec();
        assert!((pos - 0.6).abs() < 1e-4, "{pos} s played in 0.6 s");
        // A long gap in one go is played in full, too.
        clock.advance(Duration::from_millis(300));
        let pos = out.position_sec();
        assert!((pos - 0.9).abs() < 1e-4, "{pos} s played in 0.9 s");
        // And the queue holds what is left.
        assert!(
            (out.queued_sec() - 0.1).abs() < 1e-4,
            "{}",
            out.queued_sec()
        );
        out.stop();
    }
}
