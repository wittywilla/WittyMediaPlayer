//! Gives a film's packets to what shows it by itself ([`crate::renderer`]), in place of the two threads that decode the
//! picture and the sound.

use super::*;
use crate::renderer::{
    Film, Given, Heard, Hears, Picture, Renderer, Sample, Sound, Track, adts, with_start_codes,
};

/// How often a stretch that is repeated is looked at for its end.
const REPEAT: Duration = Duration::from_millis(40);
/// The longest the thread sleeps without being woken.
const LOOK: Duration = Duration::from_secs(1);
/// A full film is offered more after this long, whether or not it said that it has room.
const FULL: Duration = Duration::from_millis(250);
/// A film that has all it can hold and still doesn't move has no decoder: not every system says so.
const STUCK: Duration = Duration::from_secs(12);

/// The film that is shown, for the window's calls and the position.
#[derive(Default)]
pub(super) struct Now {
    pub film: Option<Arc<dyn Film>>,
    /// On the way to this place, in seconds of the stream.
    pub going: Option<f64>,
}

impl Shared {
    /// Where the renderer is, or is going. `None` when nothing is shown by one.
    pub(super) fn rendered_at(&self) -> Option<f64> {
        let now = lock(&self.rendered);
        let film = now.film.as_ref()?;
        let last = self.position.load();
        let at = now.going.unwrap_or_else(|| film.position());
        drop(now);
        // Before it says, it is where it was.
        let at = if at.is_finite() && at >= 0.0 {
            at
        } else {
            last
        };
        self.position.store(at);
        Some(at)
    }

    /// Ends what is shown.
    fn end_film(&self, film: &mut Option<Arc<dyn Film>>) {
        lock(&self.rendered).film = None;
        if let Some(film) = film.take() {
            film.close();
        }
    }

    pub(super) fn film(&self) -> Option<Arc<dyn Film>> {
        lock(&self.rendered).film.clone()
    }
}

/// What the film said, with the number of the film that said it: an earlier one's last words mean nothing.
#[derive(Default)]
struct Said {
    words: Mutex<VecDeque<(u64, Heard)>>,
}

/// A sample ready to be given.
struct Ready {
    data: Vec<u8>,
    shown: f64,
    decoded: Option<f64>,
    length: f64,
    key: bool,
}

/// Turns the sound's packets into what the renderer plays.
struct Ears {
    dec: AudioDec,
    sound: Sound,
    /// Decoded here, with what makes it 16-bit PCM.
    here: bool,
    swr: Option<(resampling::Context, format::Sample, u32, u64)>,
    next: f64,
}

pub(super) struct Pump {
    pub sh: Arc<Shared>,
    pub renderer: Arc<dyn Renderer>,
    pub picture: Picture,
    pub tb: Rational,
    pub start_us: i64,
    pub sar: Option<(u32, u32)>,
    pub place: Place,
    /// How long the parts' lengths in the file's samples are, when they are to be start codes, and what goes before a
    /// key picture then; and the picture as the file has it, for a renderer that wants it so.
    pub codes: Option<(usize, Vec<u8>)>,
    pub as_stored: Option<Picture>,
}

impl Pump {
    fn seconds(&self, ts: i64, tb: Rational) -> f64 {
        ff::seconds(ts, tb) - self.start_us as f64 / 1e6
    }

    fn picture(&self, pkt: &codec::packet::Packet) -> Option<Ready> {
        let data = pkt.data()?;
        let bytes = match &self.codes {
            None => data.to_vec(),
            Some((length, sets)) => {
                let mut out = Vec::with_capacity(data.len() + sets.len() + 16);
                if pkt.is_key() {
                    out.extend_from_slice(sets);
                }
                if !with_start_codes(data, *length, &mut out) {
                    return None;
                }
                out
            }
        };
        let decoded = pkt.dts().map(|ts| self.seconds(ts, self.tb));
        let length = match pkt.duration() {
            ts if ts > 0 => ff::seconds(ts, self.tb),
            _ => self.sh.frame_secs.load(),
        };
        Some(Ready {
            data: bytes,
            shown: pkt.pts().map(|ts| self.seconds(ts, self.tb)).or(decoded)?,
            decoded,
            length,
            key: pkt.is_key(),
        })
    }

    fn sound(&self, ears: &mut Ears, pkt: &codec::packet::Packet, out: &mut VecDeque<Ready>) {
        let delay = self.sh.sound_delay.load();
        if !ears.here {
            let Some(data) = pkt.data() else { return };
            let decoded = pkt.dts().map(|ts| self.seconds(ts, ears.dec.tb) + delay);
            let shown = pkt.pts().map(|ts| self.seconds(ts, ears.dec.tb) + delay);
            let Some(shown) = shown.or(decoded) else {
                return;
            };
            // What a broadcast's AAC says before every piece was said once, when the film was opened.
            let skip = if ears.sound.codec == "aac" {
                adts(data)
            } else {
                0
            };
            out.push_back(Ready {
                data: data[skip..].to_vec(),
                shown,
                decoded,
                length: ff::seconds(pkt.duration().max(0), ears.dec.tb),
                key: true,
            });
            return;
        }
        if ears.dec.dec.send_packet(pkt).is_err() {
            return;
        }
        let mut f = frame::Audio::empty();
        while ears.dec.dec.receive_frame(&mut f).is_ok() {
            if !sane_sound(f.rate(), f.channels()) || f.samples() == 0 {
                continue;
            }
            let at = f
                .timestamp()
                .map_or(ears.next, |ts| self.seconds(ts, ears.dec.tb));
            let length = f.samples() as f64 / f64::from(f.rate());
            ears.next = at + length;
            if f.channel_layout().is_empty() {
                f.set_channel_layout(ChannelLayout::default(f.channels() as i32));
            }
            let layout = f.channel_layout();
            let like = (f.format(), f.rate(), layout.bits());
            if ears
                .swr
                .as_ref()
                .is_none_or(|(_, fmt, rate, bits)| (*fmt, *rate, *bits) != like)
            {
                let to =
                    crate::layout::target(f.channels() as usize, ears.sound.channels as usize).0;
                let to = if ears.sound.channels == 2 {
                    ChannelLayout::STEREO
                } else {
                    to
                };
                let pcm = format::Sample::I16(format::sample::Type::Packed);
                ears.swr = resampling::Context::get(
                    f.format(),
                    layout,
                    f.rate(),
                    pcm,
                    to,
                    ears.sound.rate,
                )
                .ok()
                .map(|swr| (swr, like.0, like.1, like.2));
            }
            let Some((swr, ..)) = ears.swr.as_mut() else {
                continue;
            };
            let mut pcm = crate::ff::room_for(swr, &f);
            if swr.run(&f, &mut pcm).is_err() || pcm.samples() == 0 {
                continue;
            }
            let width = pcm.channels() as usize;
            let bytes = &pcm.data(0)[..pcm.samples() * width * 2];
            let mut samples = Vec::with_capacity(bytes.len() / 2);
            crate::layout::widen(bytes, width, ears.sound.channels as usize, &mut samples);
            out.push_back(Ready {
                data: samples
                    .iter()
                    .flat_map(|sample| sample.to_le_bytes())
                    .collect(),
                shown: at + delay,
                decoded: Some(at + delay),
                length,
                key: true,
            });
        }
    }

    /// What the sound of a track is given as.
    fn ears(&self, dec: AudioDec) -> Ears {
        let coded = ff::sound_of(&dec.dec);
        if self.renderer.takes_sound(&coded) {
            return Ears {
                dec,
                sound: coded,
                here: false,
                swr: None,
                next: 0.0,
            };
        }
        let most = self
            .renderer
            .channels()
            .clamp(2, crate::audiooutput::MAX_CHANNELS);
        let width = crate::layout::target(coded.channels.max(1) as usize, most).1;
        let sound = Sound {
            codec: "pcm_s16le".into(),
            rate: coded.rate.clamp(8_000, 48_000),
            channels: width as u32,
            config: Vec::new(),
        };
        Ears {
            dec,
            sound,
            here: true,
            swr: None,
            next: 0.0,
        }
    }

    /// Puts the film where the window takes its pictures from, once for each film.
    fn show(&self, film: Option<&Arc<dyn Film>>) {
        let Some(film) = film else { return };
        let same = |frame: &Arc<VideoFrame>| matches!(&frame.pixels, Pixels::Elsewhere(last) if Arc::ptr_eq(last, film));
        if self.sh.got_frame.swap(true, Ordering::AcqRel)
            && lock(&self.sh.out.frame).as_ref().is_some_and(same)
        {
            return;
        }
        let frame = VideoFrame {
            width: self.picture.width,
            height: self.picture.height,
            pixels: Pixels::Elsewhere(film.clone()),
            hdr: self.picture.hdr,
            full_range: self.picture.full_range,
            matrix: Matrix::Bt709,
            serial: self.sh.out.serial.fetch_add(1, Ordering::AcqRel) + 1,
            pts: 0.0,
            sar: self.sar.unwrap_or((1, 1)),
        };
        *lock(&self.sh.out.frame) = Some(Arc::new(frame));
        self.sh.out.emit(Event::Frame);
    }

    /// Puts all of it on until the film is stopped. `first` is the sound it begins with.
    pub fn run(mut self, first: Option<AudioDec>) {
        let sh = self.sh.clone();
        if self.picture.rate > 0.0 {
            sh.frame_secs.store(1.0 / self.picture.rate);
        }
        let said = Arc::new(Said::default());
        let signal = sh.vq.given.clone();
        let mut ears = first.map(|dec| self.ears(dec));
        let mut film: Option<Arc<dyn Film>> = None;
        let mut has: Option<Sound> = None;
        // How many films were opened here: what an earlier one still says means nothing.
        let mut number = 0u64;
        // Samples there was no room for.
        let (mut pictures, mut sounds): (VecDeque<Ready>, VecDeque<Ready>) = Default::default();
        let (mut full_v, mut full_a, mut end_v, mut end_a) = (false, false, false, false);
        // Nothing is opened until a seek that was asked for has been carried out.
        let mut hold = false;
        let mut moved = false;
        let mut before = -1.0;
        // Since when it has all it can hold and doesn't move.
        let mut stuck: Option<Instant> = None;
        let mut seen = signal.seen();
        while !sh.stop.load(Ordering::Acquire) {
            let (mut flushed, mut idle, mut begin) = (false, true, false);
            // The sound first: another track's decoder comes before the seek that goes with it.
            for (queue, sound) in [(&sh.aq, true), (&sh.vq, false)] {
                match queue.next_is_packet() {
                    None => continue,
                    Some(true) if film.is_none() => {
                        begin = true;
                        continue;
                    }
                    Some(true) if !(if sound { &sounds } else { &pictures }).is_empty() => continue,
                    Some(_) => {}
                }
                let Some(item) = queue.try_pop() else {
                    continue;
                };
                idle = false;
                match item {
                    Item::Swap(dec) | Item::Join(dec) => {
                        ears = Some(self.ears(*dec));
                        sounds.clear();
                    }
                    Item::Flush(place) if place.generation != self.place.generation => {
                        self.place = place;
                        flushed = true;
                        // One track was let go of before the other: what is left of it is from before.
                        break;
                    }
                    Item::Flush(_) => {}
                    Item::Eof if sound => end_a = true,
                    Item::Eof => end_v = true,
                    Item::Packet(pkt) if sound => {
                        if let Some(ears) = ears.as_mut() {
                            self.sound(ears, &pkt, &mut sounds);
                        }
                    }
                    Item::Packet(pkt) => pictures.extend(self.picture(&pkt)),
                }
            }
            let sound = ears.as_ref().map(|ears| ears.sound.clone());
            let sound = sound.filter(|_| sh.a_index.load(Ordering::Acquire) >= 0);
            if flushed {
                pictures.clear();
                sounds.clear();
                (full_v, full_a, end_v, end_a, hold) = (false, false, false, false, false);
                before = -1.0;
                if let Some(ears) = ears.as_mut() {
                    ears.dec.dec.flush();
                    ears.swr = None;
                }
                let to = self.place.until.max(0.0);
                if sound != has {
                    // Other sound needs another film.
                    sh.end_film(&mut film);
                }
                if let Some(film) = &film {
                    lock(&sh.rendered).going = Some(to);
                    film.seek(to);
                }
            }
            if begin && film.is_none() && !hold {
                number += 1;
                let hears: Hears = {
                    let (said, signal) = (said.clone(), signal.clone());
                    Arc::new(move |heard| {
                        lock(&said.words).push_back((number, heard));
                        signal.notify();
                    })
                };
                match self.renderer.open(&self.picture, sound.as_ref(), hears) {
                    Ok(new) => {
                        let to = Some(self.place.until).filter(|to| *to > 0.0);
                        if let Some(to) = to {
                            new.seek(to);
                        }
                        *lock(&sh.rendered) = Now {
                            film: Some(new.clone()),
                            going: to,
                        };
                        // Read after the window's calls can reach it, so that none in between is lost.
                        new.volume(super::heard(sh.speed.load(), sh.volume.load()));
                        new.speed(sh.speed.load());
                        new.pause(sh.paused.load(Ordering::Acquire));
                        film = Some(new);
                        has = sound;
                        moved = false;
                    }
                    Err(why) => {
                        log::warn!("the system's player didn't start: {why}");
                        sh.fail(tr("This device's own player can't play this film."));
                        break;
                    }
                }
                continue;
            }

            let words = std::mem::take(&mut *lock(&said.words));
            let mut failed = None;
            for (of, heard) in words {
                if of != number {
                    continue;
                }
                match heard {
                    // It was woken by this, and offers more below.
                    Heard::Wants => {}
                    Heard::Ready => {
                        if sh.paused.load(Ordering::Acquire) {
                            self.show(film.as_ref());
                        }
                    }
                    Heard::There | Heard::Moving => {
                        moved = true;
                        lock(&sh.rendered).going = None;
                        sh.heard_any.store(true, Ordering::Release);
                        self.show(film.as_ref());
                        sh.out.bump();
                    }
                    Heard::Ended => {
                        // Not the end of what was before a seek.
                        if sh.eof.load(Ordering::Acquire)
                            && pictures.is_empty()
                            && sounds.is_empty()
                        {
                            sh.video_done.store(true, Ordering::Release);
                            sh.audio_done.store(true, Ordering::Release);
                            sh.check_ended();
                        }
                    }
                    Heard::Failed(why) => failed = Some(why),
                }
            }
            if moved || film.is_none() || sh.paused.load(Ordering::Acquire) || !(full_v || full_a) {
                stuck = None;
            } else if stuck.get_or_insert_with(Instant::now).elapsed() > STUCK {
                failed.get_or_insert_with(|| "it has samples and shows nothing".into());
            }
            if let Some(why) = failed {
                stuck = None;
                sh.end_film(&mut film);
                // It may want the picture as the file has it: that is tried once, if nothing was shown yet.
                let Some(picture) = self.as_stored.take().filter(|_| !moved) else {
                    log::warn!("the system's player stopped: {why}");
                    sh.fail(tr("This device's own player can't play this film."));
                    break;
                };
                log::info!("the system's player wants the picture as it is stored: {why}");
                self.picture = picture;
                self.codes = None;
                hold = true;
                sh.go_to(self.place.until.max(0.0));
                continue;
            }

            if let Some(film) = &film {
                for (track, ready, full, end) in [
                    (Track::Picture, &mut pictures, &mut full_v, &mut end_v),
                    (Track::Sound, &mut sounds, &mut full_a, &mut end_a),
                ] {
                    while let Some(one) = ready.front() {
                        let sample = Sample {
                            data: &one.data,
                            shown: one.shown,
                            decoded: one.decoded,
                            length: one.length,
                            key: one.key,
                        };
                        match film.give(track, sample) {
                            Given::Full => {
                                *full = true;
                                break;
                            }
                            Given::Taken if track == Track::Picture => {
                                sh.frames_decoded.fetch_add(1, Ordering::Relaxed);
                            }
                            Given::Taken => {}
                            Given::Refused => log::debug!("a sample was refused ({track:?})"),
                        }
                        ready.pop_front();
                        *full = false;
                        idle = false;
                    }
                    if *end && ready.is_empty() {
                        *end = false;
                        film.end(track);
                    }
                }
            }
            let repeats = lock(&sh.repeat).is_some();
            if repeats && let Some(at) = sh.rendered_at() {
                if let Some(a) = sh.repeat_back(before, at) {
                    sh.go_to(a);
                    before = -1.0;
                } else {
                    before = at;
                }
            }
            if let Some((shown, dropped)) = film.as_ref().and_then(|film| film.counts()) {
                sh.frames_shown.store(shown, Ordering::Relaxed);
                sh.frames_dropped.store(dropped, Ordering::Relaxed);
            }
            if idle {
                let full = full_v || full_a;
                signal.wait(
                    &mut seen,
                    if repeats {
                        REPEAT
                    } else if full {
                        FULL
                    } else {
                        LOOK
                    },
                );
            }
        }
        sh.end_film(&mut film);
    }
}
