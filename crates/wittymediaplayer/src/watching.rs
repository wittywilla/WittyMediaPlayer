//! Watching a file: going on from where it was left, the queue, chapters, speed, timing, the picture's shape, pictures
//! of it, the small window, and what the time line shows under the pointer.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use wmp_core::say;
use wmp_core::words::tr;

use witty_paint::Pictures;
use witty_scene::{NodeId, Rect, Rgba, Scene};
use witty_shell::Ask;
use wmp_core::keys;
use wmp_core::menus::{self, say};
use wmp_core::options::{DELAY_MOST, SHAPES};
use wmp_core::queue::Repeat;
use wmp_core::settings::Place;
use wmp_core::video::format_time;
use wmp_engine::pages::Details;
use wmp_media::VideoFrame;

use crate::app::{Player, Screen};
use crate::chrome::{self, Ui};
use crate::desktop::{Heard, Now};
use crate::playback::WHOLE;
use crate::thumbs::FILE;
use crate::work::Done;

/// How often the place is written down while something plays.
const KEEP_EVERY: Duration = Duration::from_secs(30);
/// Music shorter than this starts over.
const LONG_SOUND: f64 = 20.0 * 60.0;
/// A disc's title shorter than this isn't what the viewer came for.
const LONG_TITLE: f64 = 10.0 * 60.0;
/// What the player noticed about a file stays this long: there is more to read than in other words over the picture.
const NOTICED_FOR: Duration = Duration::from_secs(8);
/// Previous goes to the start of what plays when it is further in than this.
const INTO: f64 = 3.0;

impl Player {
    // ---------------------------------------------------------------- where it was left

    /// Where what plays is, when that is worth going back to.
    fn place_now(&self) -> Option<Place> {
        let at = self.pb.position();
        if at <= 0.0 {
            return None; // it hasn't begun, so it says nothing about where it was
        }
        if let Some(d) = &self.disc {
            let length = d.title_duration();
            return (d.in_title() && !d.fingerprint.is_empty() && length >= LONG_TITLE).then(
                || Place {
                    of: format!("disc:{}", d.fingerprint),
                    title: d.ttn(),
                    at,
                    length,
                },
            );
        }
        let length = self.pb.duration();
        let of = self.pb.path.clone()?;
        if length <= 0.0 || (self.pb.is_audio_only() && length < LONG_SOUND) {
            return None;
        }
        Some(Place {
            of,
            title: 0,
            at: if self.pb.ended { length } else { at },
            length,
        })
    }

    /// Writes down where what plays is.
    pub(crate) fn keep_place(&mut self) {
        self.keep_at = Some(Instant::now() + KEEP_EVERY);
        if let Some(place) = self.place_now()
            && self.settings.keep_place(place)
        {
            self.save();
            self.pages.changed();
        }
    }

    /// Where something was left, when the viewer wants to go on from there.
    pub(crate) fn left_at(&self, of: &str) -> Option<Place> {
        self.settings
            .place(of)
            .filter(|_| self.settings.choices.resume)
            .cloned()
    }

    /// The disc that was just opened was left somewhere: the Disc menu goes back there.
    pub(crate) fn disc_find_place(&mut self) {
        let of = self
            .disc
            .as_ref()
            .map(|d| format!("disc:{}", d.fingerprint));
        self.disc_left = of.and_then(|of| self.left_at(&of));
        if let Some(place) = &self.disc_left {
            let words = say!(
                "You were at {format_time}. The Disc menu goes back there.",
                format_time = format_time(place.at)
            );
            self.show_notice(&words);
        }
    }

    pub(crate) fn disc_go_on(&mut self) {
        let Some(place) = self.disc_left.take() else {
            return;
        };
        self.disc_play_title(i64::from(place.title), 0);
        self.disc_seek_to(place.at, true);
        self.show_notice(&say!(
            "Going on from {format_time}",
            format_time = format_time(place.at)
        ));
    }

    // ---------------------------------------------------------------- the queue

    pub(crate) fn repeat(&self) -> Repeat {
        Repeat::parse(&self.settings.choices.repeat)
    }

    /// Next and Previous have somewhere to go in a file.
    pub(crate) fn steps(&self) -> bool {
        self.queued() || (self.file_plays() && !self.pb.chapters.is_empty())
    }

    /// The queue has something beside what plays.
    pub(crate) fn queued(&self) -> bool {
        let queue = &self.settings.queue;
        self.file_plays() && (queue.after(self.repeat()).is_some() || queue.before().is_some())
    }

    /// A file plays: not a disc, and not an audio CD.
    pub(crate) fn file_plays(&self) -> bool {
        self.pb.has_media && self.pb.path.is_some() && self.disc.is_none() && self.cd.is_none()
    }

    /// Puts these at the end of the queue.
    pub(crate) fn queue_add(&mut self, paths: &[PathBuf]) -> usize {
        let paths = paths.iter().map(|p| p.display().to_string());
        let first = self.settings.queue.add(paths);
        self.save();
        self.pages.changed();
        first
    }

    pub(crate) fn queue_play(&mut self, i: usize) {
        if let Some(path) = self.settings.queue.go_to(i) {
            self.open_this(&path);
        }
    }

    /// The Queue page's buttons.
    pub(crate) fn queue_command(&mut self, what: &str, item: &str) {
        let i = item.parse::<usize>().ok();
        let queue = &mut self.settings.queue;
        match (what, i) {
            ("add", _) => {
                let files = crate::dialogs::open_files(&self.settings.last_dir);
                if !files.is_empty() {
                    self.queue_add(&files);
                }
                return;
            }
            ("play", Some(i)) => {
                self.going_on = None;
                return self.queue_play(i);
            }
            ("up", Some(i)) => queue.shift(i, -1),
            ("down", Some(i)) => queue.shift(i, 1),
            ("remove", Some(i)) => queue.remove(i),
            ("mix", _) => queue.mix(seed()),
            ("clear", _) => return self.ask_first(crate::sheets::Sure::Queue),
            _ => return,
        }
        self.save();
        self.pages.changed();
    }

    /// Next: a disc's chapter, a file's, or the next of the queue.
    pub(crate) fn step_next(&mut self) {
        if self.disc.is_some() {
            return self.disc_next_chapter();
        }
        if !self.file_plays() {
            return;
        }
        let at = self.pb.position();
        if let Some(i) = self.pb.chapters.iter().position(|c| c.0 > at + 0.5) {
            self.chapter_play(i);
        } else if let Some(i) = self.settings.queue.after(self.repeat()) {
            self.going_on = Some(0);
            self.queue_play(i);
        } else if !self.pb.chapters.is_empty() {
            self.show_notice(tr("This is the last chapter."));
        }
    }

    pub(crate) fn step_previous(&mut self) {
        if self.disc.is_some() {
            return self.disc_prev_chapter();
        }
        if !self.file_plays() {
            return;
        }
        let at = self.pb.position();
        let here = self.pb.chapters.iter().rposition(|c| c.0 <= at);
        let start = here.map_or(0.0, |i| self.pb.chapters[i].0);
        match here {
            _ if at - start > INTO => self.jump(start),
            Some(i) if i > 0 => self.chapter_play(i - 1),
            _ => match self.settings.queue.before() {
                Some(i) => {
                    self.going_on = None;
                    self.queue_play(i);
                }
                None => self.jump(0.0),
            },
        }
    }

    pub(crate) fn chapter_play(&mut self, i: usize) {
        let Some((at, title)) = self.pb.chapters.get(i).cloned() else {
            return;
        };
        self.jump(at);
        self.show_notice(&menus::chapter_text(i, &title, at));
    }

    fn jump(&mut self, at: f64) {
        self.pb.seek(at);
        self.sync_bar();
    }

    /// A file came to its end. Whether something plays on.
    pub(crate) fn file_ended(&mut self) -> bool {
        self.keep_place();
        let (repeat, again) = (self.repeat(), self.pb.duration() > 0.0);
        let next = self.settings.queue.after(repeat);
        match (repeat, next) {
            (Repeat::One, _) if again => {}
            (_, Some(i)) if self.settings.choices.go_on => {
                self.going_on = self.going_on.or(Some(0));
                self.queue_play(i);
                return true;
            }
            (Repeat::All, None) if again => {}
            _ => return false,
        }
        self.pb.toggle_pause(); // after the end, this starts it over
        self.start_tick();
        true
    }

    // ---------------------------------------------------------------- speed and timing

    pub(crate) fn speed_set(&mut self, speed: f64) {
        if self.file_plays() {
            self.pb.set_speed(speed);
            self.show_notice(&menus::speed_text(self.pb.speed()));
        }
    }

    /// One picture on or back, standing still, to look at it closely.
    pub(crate) fn frame_step(&mut self, forward: bool) {
        let menu = self.disc.is_some() && self.key_context().in_menu;
        if !self.pb.has_media || self.cd.is_some() || self.pb.is_audio_only() || menu {
            return;
        }
        self.pb.step_frame(forward);
        self.sync_bar();
    }

    /// The part that is repeated starts here.
    pub(crate) fn part_from(&mut self) {
        if !self.file_plays() {
            return;
        }
        let at = self.pb.position();
        self.pb.set_part((Some(at), None));
        self.show_notice(&say!(
            "Repeat from {time}. Press {key} again where it ends.",
            time = format_time(at),
            key = self.part_key()
        ));
    }

    /// And ends here.
    pub(crate) fn part_to(&mut self) {
        let Some(from) = self.pb.part().0.filter(|_| self.file_plays()) else {
            return;
        };
        let part = (Some(from), Some(self.pb.position()));
        if self.pb.set_part(part) {
            let words = menus::part_text(part).unwrap_or_default();
            let words = say!("{words}. {key} stops that.", words, key = self.part_key());
            self.show_notice(&words);
        } else {
            self.show_notice(tr("The part has to end after it starts."));
        }
    }

    pub(crate) fn part_off(&mut self) {
        self.pb.set_part((None, None));
        self.show_notice(tr("No part is repeated any more."));
    }

    fn part_key(&self) -> String {
        let part = keys::BINDABLE.iter().find(|b| b.id == "part");
        part.map_or_else(String::new, |b| {
            keys::key_name(keys::key_of(&self.settings.choices.keys, b))
        })
    }

    /// What the player noticed about the file is said once, calmly over the picture: after anything else that is said
    /// there, and never over a disc's menu. The details keep it. Whether it is said now.
    pub(crate) fn notice_new(&mut self) -> bool {
        let menu = self.disc.is_some() && self.key_context().in_menu;
        if self.notice.is_some() || menu {
            return false;
        }
        let Some(words) = self.pb.new_notice() else {
            return false;
        };
        self.notice_for(&words, NOTICED_FOR);
        self.pb.notice_said(words);
        true
    }

    /// The next of the menu's speeds up or down.
    pub(crate) fn speed_step(&mut self, faster: bool) {
        let now = self.pb.speed();
        let mut speeds = menus::SPEEDS.iter().copied();
        let to = if faster {
            speeds.find(|s| *s > now + 1e-6)
        } else {
            speeds.rfind(|s| *s < now - 1e-6)
        };
        self.speed_set(to.unwrap_or(now));
    }

    /// Moves the sound or the subtitles by milliseconds, or puts them back.
    pub(crate) fn delay_by(&mut self, sound: bool, by: Option<i64>) {
        let choices = &mut self.settings.choices;
        let (what, delay) = if sound {
            (tr("Sound"), &mut choices.sound_delay)
        } else {
            (tr("Subtitles"), &mut choices.subtitle_delay)
        };
        *delay = by.map_or(0, |by| (*delay + by).clamp(-DELAY_MOST, DELAY_MOST));
        let words = format!("{what}: {}", menus::delay_text(*delay));
        self.apply_delays();
        self.save();
        self.show_notice(&words);
    }

    pub(crate) fn apply_delays(&mut self) {
        let c = &self.settings.choices;
        self.pb.set_delays(c.sound_delay, c.subtitle_delay);
    }

    // ---------------------------------------------------------------- the picture

    pub(crate) fn shape_set(&mut self, id: &str) {
        let Some((id, words)) = SHAPES.iter().find(|s| s.0 == id) else {
            return;
        };
        self.settings.choices.shape = (*id).into();
        self.save();
        self.show_notice(&say!("Picture shape: {words}", words = tr(words)));
    }

    pub(crate) fn shape_next(&mut self) {
        let now = &self.settings.choices.shape;
        let i = SHAPES.iter().position(|s| s.0 == now).unwrap_or(0);
        self.shape_set(SHAPES[(i + 1) % SHAPES.len()].0);
    }

    /// Where the picture goes in an area: what of the window it takes, and where the whole of it would be when its edges
    /// are cut off. What is cut off is set for the drawing.
    pub(crate) fn picture_at(&mut self, area: Rect) -> Option<(Rect, Rect)> {
        let own = self.pb.aspect()? as f32;
        // A disc's menu is pressed where it is drawn, so it is drawn as it is.
        let plain = self.disc_in_menu() || self.disc_popup_open() || self.disc_java_on();
        let shape = self.settings.choices.shape.as_str();
        let (shown, whole, crop) = place_picture(if plain { "auto" } else { shape }, own, area);
        self.pb.crop = crop;
        Some((shown, whole))
    }

    /// Keeps what is on the screen as a PNG, on a thread of its own.
    pub(crate) fn picture_keep(&mut self) {
        let Some((frame, shape)) = self.pb.picture().zip(self.pb.aspect()) else {
            self.show_notice(tr("There is no picture to keep."));
            return;
        };
        let folder = self.pictures_folder();
        let name = picture_name(&self.pb.name, self.pb.position());
        self.work.spawn("picture", move || {
            Done::Picture(keep_picture(&frame, shape, &folder, &name))
        });
    }

    /// Where pictures of the film are kept.
    pub(crate) fn pictures_folder(&self) -> PathBuf {
        match self.settings.choices.pictures.as_str() {
            "" => wmp_core::settings::pictures_folder(),
            chosen => chosen.into(),
        }
    }

    // ---------------------------------------------------------------- the window

    /// The small window in a corner, over the others, and back.
    pub(crate) fn small_set(&mut self, on: bool) {
        if self.small == on || (on && !self.pb.has_media) {
            return;
        }
        self.small = on;
        self.small_asked = Some(on);
        self.small_fits = false;
        self.held = None;
        // The shell puts the window back as it was, full screen too.
        let full = if on {
            self.full_before = self.is_fullscreen();
            false
        } else {
            self.full_before
        };
        self.fullscreen_is(full);
    }

    pub(crate) fn on_top_toggle(&mut self) {
        let on = !self.settings.choices.on_top;
        self.settings.choices.on_top = on;
        if self.on_top_apply() {
            self.show_notice(if on {
                tr("The window stays over the others")
            } else {
                tr("The window goes behind others again")
            });
        }
        self.save();
        self.pages.changed();
    }

    /// Puts the window over the others, or not, as was chosen. Says so when the desktop won't have it.
    pub(crate) fn on_top_apply(&mut self) -> bool {
        let on = self.settings.choices.on_top;
        if self.small || self.on_top_is == on {
            return true; // the small window always is
        }
        if let Err(why) = self.desktop.on_top(on) {
            self.settings.choices.on_top = false;
            self.show_message("", &why);
            return false;
        }
        self.on_top_is = on;
        true
    }

    // ---------------------------------------------------------------- the time line

    /// The pointer is over the time line of a file at a place (0 to 1), or has left it. Whether what is shown changes.
    pub(crate) fn time_hover(&mut self, fraction: Option<f32>) -> bool {
        let fraction = fraction.filter(|_| self.file_plays() && self.pb.duration() > 0.0);
        let changed = self.hover_at != fraction;
        self.hover_at = fraction;
        if changed {
            let pictures = self.settings.choices.previews && self.pb.aspect().is_some();
            self.thumbs.want = fraction.filter(|_| pictures).map(|f| (FILE, part_of(f)));
            self.time_pictures();
        }
        changed
    }

    /// Takes the pictures that were made, and has the next one made.
    pub(crate) fn time_pictures(&mut self) -> bool {
        if self.disc.is_some() {
            return false;
        }
        let made = self.thumbs.collect();
        for key in &made {
            if let Some(t) = self.thumbs.get(*key)
                && let Some(p) = Pictures::from_rgba(t.width, t.height, &t.rgba)
            {
                self.pictures
                    .insert(format!("disc:thumb:{}:{}", key.0, key.1), p);
            }
        }
        if let Some((FILE, part)) = self.thumbs.want
            && let Some(path) = self.pb.path.clone()
        {
            let at = (part as f64 + 0.5) / chrome::SEEK_SLICES as f64 * self.pb.duration();
            self.thumbs.start_file(&path, at);
        }
        !made.is_empty()
    }

    /// The pictures of another file go.
    pub(crate) fn time_forget(&mut self) {
        self.thumbs.clear();
        self.hover_at = None;
        self.dragging = None;
        self.pictures.retain(|u| !u.starts_with("disc:thumb:"));
    }

    /// The time under the pointer, its chapter and its picture.
    pub(crate) fn time_scene(&self, ui: &mut Ui<'_>, scene: &mut Scene) {
        let Some(at) = self.dragging.or(self.hover_at) else {
            return;
        };
        if !self.file_plays() {
            return;
        }
        let seconds = f64::from(at) * self.pb.duration();
        let chapter = self.pb.chapters.iter().rfind(|c| c.0 <= seconds);
        let label = match chapter {
            Some((_, title)) if !title.is_empty() => format!("{}, {title}", format_time(seconds)),
            _ => format_time(seconds),
        };
        self.preview_box(ui, scene, at, (FILE, part_of(at)), &label);
    }

    /// What is held on to with the pointer: `true` for the time line, `false` for the volume.
    pub(crate) fn slider_at(&self, scene: &Scene, id: NodeId) -> Option<bool> {
        let of = |name: &str| NodeId::of(name);
        if id == of("volume") || (0..=10).any(|i| of(&format!("volume-slice-{i}")) == id) {
            return Some(false);
        }
        let slice = (0..chrome::SEEK_SLICES).any(|i| of(&format!("seek-slice-{i}")) == id);
        let seeks = scene.node(of("seek")).is_some_and(|n| n.action.is_some());
        ((slice || id == of("seek")) && seeks).then_some(true)
    }

    /// The pointer moves what it holds.
    pub(crate) fn slide(&mut self, seek: bool, x: f32, done: bool, ask: &mut Ask) {
        let Some(bar) = self.sliders[usize::from(!seek)].filter(|r| r.w > 0.0) else {
            return;
        };
        let to = ((x - bar.x) / bar.w).clamp(0.0, 1.0);
        if seek {
            self.dragging = (!done).then_some(to);
            if done {
                self.own_command("seek", &to.to_string(), ask);
            }
            return;
        }
        let percent = (to * 100.0).round() as i32;
        if done {
            self.own_command("volume", &percent.to_string(), ask);
        } else {
            self.pb.set_volume(percent);
        }
    }

    // ---------------------------------------------------------------- the desktop

    /// Tells the desktop what plays, and keeps the computer awake for it.
    pub(crate) fn desktop_follow(&mut self) {
        let picture = self.pb.aspect().is_some() || self.viz_showing();
        let awake = self.settings.choices.awake && self.pb.playing();
        self.desktop.awake(awake.then_some(picture));
        if !self.desktop.listens() {
            return;
        }
        let (at, length) = self
            .cd_place()
            .unwrap_or_else(|| (self.pb.position(), self.pb.duration()));
        let title = self.pb.title();
        let tags = self.pb.tags();
        let now = self.pb.has_media.then(|| Now {
            title: if title.is_empty() {
                self.pb.name.clone()
            } else {
                title
            },
            artist: tags.artist,
            album: tags.album,
            playing: self.pb.playing(),
            at,
            length,
        });
        self.desktop.now(now);
    }

    /// What was asked for from the desktop: its media keys, or its card.
    pub(crate) fn desktop_heard(&mut self, heard: Heard, ask: &mut Ask) {
        let cd = self.cd.is_some();
        match heard {
            Heard::Play | Heard::Pause | Heard::PlayPause => {
                let wanted = match heard {
                    Heard::Play => true,
                    Heard::Pause => false,
                    _ => !self.pb.playing(),
                };
                if wanted == self.pb.playing() {
                } else if cd {
                    self.cd_toggle_play();
                } else if wanted && self.screen() == Screen::Pages && !self.music_on() {
                    self.leave_pages_for_film();
                } else {
                    self.toggle_play();
                }
            }
            Heard::Stop if cd => self.cd_stop_playing(),
            Heard::Stop => self.go_home(),
            Heard::Next if cd => self.cd_next(),
            Heard::Next => self.step_next(),
            Heard::Previous if cd => self.cd_previous(),
            Heard::Previous => self.step_previous(),
            Heard::Step(forward, by) => {
                let by = by.unwrap_or(self.settings.choices.step as f64);
                self.seek_by(if forward { by } else { -by });
            }
            Heard::Seek(at) => {
                let length = self
                    .cd_place()
                    .map_or_else(|| self.seek_length(), |place| place.1);
                if length > 0.0 {
                    let to = (at / length).clamp(0.0, 1.0);
                    self.own_command("seek", &to.to_string(), ask);
                }
            }
            Heard::Front => ask.front(),
            Heard::Quit => ask.quit(),
        }
    }

    // ---------------------------------------------------------------- the details

    /// What plays, in detail, for its page.
    pub(crate) fn details(&self) -> Vec<Details> {
        if !self.pb.has_media || self.cd.is_some() {
            return Vec::new();
        }
        let stats = self.pb.stats();
        let mut all = Vec::new();
        let mut add = |name: &str, rows: Vec<(&str, String)>| {
            let rows: Vec<(String, String)> = rows
                .into_iter()
                .filter(|r| !r.1.is_empty())
                .map(|(name, value)| (name.to_string(), value))
                .collect();
            if !rows.is_empty() {
                all.push(Details {
                    name: name.into(),
                    rows,
                });
            }
        };
        let path = self
            .pb
            .path
            .clone()
            .or_else(|| self.disc.as_ref().map(|d| d.path.clone()))
            .unwrap_or_default();
        let place = Path::new(&path);
        let size = std::fs::metadata(place)
            .ok()
            .filter(std::fs::Metadata::is_file)
            .map_or_else(String::new, |m| crate::sheets::size_text(m.len() as f64));
        let length = self.seek_length();
        let tags = self.pb.tags();
        add(
            if self.disc.is_some() {
                tr("Disc")
            } else {
                tr("File")
            },
            vec![
                (tr("Name"), self.pb.name.clone()),
                (tr("Title"), self.pb.title()),
                (tr("Artist"), tags.artist),
                (tr("Album"), tags.album),
                (tr("Year"), tags.year),
                (
                    tr("Folder"),
                    place
                        .parent()
                        .map_or_else(String::new, |p| p.display().to_string()),
                ),
                (tr("Size"), size),
                (
                    tr("Length"),
                    if length > 0.0 {
                        format_time(length)
                    } else {
                        String::new()
                    },
                ),
                (
                    tr("Chapters"),
                    match self.pb.chapters.len() {
                        0 => String::new(),
                        n => n.to_string(),
                    },
                ),
                (tr("Good to know"), self.pb.noticed().unwrap_or_default()),
            ],
        );
        if let Some(frame) = self.pb.picture() {
            let how = if stats.hw_decode {
                tr("By the graphics hardware").to_string()
            } else if stats.hw_note.is_empty() {
                tr("By the processor").to_string()
            } else {
                say!("By the processor: {hw_note}", hw_note = stats.hw_note)
            };
            let range = match frame.hdr.as_ref().map(|h| h.transfer) {
                Some(wmp_media::Transfer::Pq) => tr("High dynamic range, PQ"),
                Some(wmp_media::Transfer::Hlg) => tr("High dynamic range, HLG"),
                None => tr("Standard"),
            };
            add(
                tr("Picture"),
                vec![
                    (
                        tr("Size"),
                        say!(
                            "{width} by {height}",
                            width = frame.width,
                            height = frame.height
                        ),
                    ),
                    (
                        tr("Shape"),
                        say!(
                            "{aspect} to 1",
                            aspect = format_args!("{:.2}", self.pb.aspect().unwrap_or_default())
                        ),
                    ),
                    (tr("Format"), stats.video_codec.to_uppercase()),
                    (tr("Light"), range.to_string()),
                    (tr("Decoded"), how),
                    (
                        tr("Half pictures"),
                        if stats.deinterlacing {
                            tr("Put together").to_string()
                        } else {
                            String::new()
                        },
                    ),
                    (
                        tr("Pictures left out"),
                        say!(
                            "{frames_dropped} of {frames_decoded}",
                            frames_dropped = stats.frames_dropped,
                            frames_decoded = stats.frames_decoded
                        ),
                    ),
                ],
            );
        }
        let tracks = self.tracks();
        let menus = menus::track_menus(&tracks);
        let named = |entries: &[menus::Entry]| -> Vec<(&'static str, String)> {
            entries
                .iter()
                .filter_map(|e| match e {
                    menus::Entry::Item(i) => {
                        let now = if i.checked == Some(true) { ", on" } else { "" };
                        Some((
                            tr("Track"),
                            format!("{}{now}", chrome::plain_label(&i.label)),
                        ))
                    }
                    _ => None,
                })
                .collect()
        };
        let mut sound = named(&menus.audio.entries);
        if !stats.audio_codec.is_empty() {
            sound.insert(0, (tr("Format"), stats.audio_codec.to_uppercase()));
        }
        add(tr("Sound"), sound);
        add(tr("Subtitles"), named(&menus.subtitles.entries));
        all
    }

    pub(crate) fn picture_kept(&mut self, kept: Result<PathBuf, String>) {
        match kept {
            Ok(path) => {
                let name = crate::disc::file_name(&path.to_string_lossy()).to_string();
                self.show_notice(&say!("Kept as {name}", name));
            }
            Err(why) => self.show_message("", &why),
        }
    }

    /// Several files, or a folder of them: they go in the queue, and the first of them plays.
    pub(crate) fn play_these(&mut self, files: &[PathBuf]) {
        let first = self.queue_add(files);
        self.going_on = Some(0);
        self.queue_play(first);
        if self.is_opening() {
            self.show_notice(&say!("{files} files are in the queue", files = files.len()));
        }
    }

    /// Says that something is an address and not a file. Whether it was.
    pub(crate) fn refuse_address(&mut self, words: &str) -> bool {
        let address = wmp_core::kinds::is_address(words);
        if address {
            self.show_message("", tr(say::NO_ADDRESSES));
        }
        address
    }
}

fn part_of(fraction: f32) -> i64 {
    ((fraction * chrome::SEEK_SLICES as f32) as i64).clamp(0, chrome::SEEK_SLICES as i64 - 1)
}

/// Something that differs from one press to the next, for mixing the queue.
pub(crate) fn seed() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(1, |d| d.as_nanos() as u64)
}

/// A picture of shape `own` in an area: what is seen, where the whole of it would be, and the part of it that is seen.
fn place_picture(shape: &str, own: f32, area: Rect) -> (Rect, Rect, [f32; 4]) {
    let middle = |w: f32, h: f32| {
        Rect::new(
            area.x + (area.w - w) / 2.0,
            area.y + (area.h - h) / 2.0,
            w,
            h,
        )
    };
    let inside = |a: f32| {
        if area.w > area.h * a {
            middle(area.h * a, area.h)
        } else {
            middle(area.w, area.w / a)
        }
    };
    let whole = |r: Rect| (r, r, WHOLE);
    if own <= 0.0 || area.w <= 0.0 || area.h <= 0.0 {
        return whole(area);
    }
    match shape {
        "stretch" => whole(area),
        "fill" => {
            let all = if area.w > area.h * own {
                middle(area.w, area.w / own)
            } else {
                middle(area.h * own, area.h)
            };
            let (w, h) = ((area.w / all.w).min(1.0), (area.h / all.h).min(1.0));
            (area, all, [(1.0 - w) / 2.0, (1.0 - h) / 2.0, w, h])
        }
        "4:3" => whole(inside(4.0 / 3.0)),
        "16:9" => whole(inside(16.0 / 9.0)),
        "2.39:1" => whole(inside(2.39)),
        _ => whole(inside(own)),
    }
}

/// What a kept picture is called: the film's name and the time, with nothing a file system won't take.
fn picture_name(film: &str, at: f64) -> String {
    let stem = Path::new(film)
        .file_stem()
        .map_or_else(|| film.to_string(), |s| s.to_string_lossy().into_owned());
    let clean: String = stem
        .chars()
        .map(|c| {
            if c.is_control() || r#"<>:"/\|?*"#.contains(c) {
                ' '
            } else {
                c
            }
        })
        .take(120)
        .collect();
    let clean = clean.trim().trim_matches('.');
    let name = if clean.is_empty() {
        tr("Picture")
    } else {
        clean
    };
    format!("{name} {}", format_time(at).replace(':', "."))
}

/// Writes a picture of the film. One that is there already is never written over.
fn keep_picture(
    frame: &VideoFrame,
    shape: f64,
    folder: &Path,
    name: &str,
) -> Result<PathBuf, String> {
    let rgba = crate::playback::as_video(frame)
        .to_rgba()
        .ok_or(tr("This picture couldn't be read."))?;
    let (width, height, rgba) = in_shape(frame.width, frame.height, &rgba, shape);
    let sorry = |why: &dyn std::fmt::Display| {
        say!(
            "The picture couldn't be kept in {folder}: {why}. Another folder can be chosen in Settings, Picture.",
            folder = folder.display(),
            why
        )
    };
    let mut bytes = Vec::new();
    let mut png = png::Encoder::new(&mut bytes, width, height);
    png.set_color(png::ColorType::Rgba);
    png.set_depth(png::BitDepth::Eight);
    png.write_header()
        .and_then(|mut w| w.write_image_data(&rgba))
        .map_err(|e| sorry(&e))?;
    std::fs::create_dir_all(folder).map_err(|e| sorry(&e))?;
    for n in 1..1000 {
        let file = if n == 1 {
            format!("{name}.png")
        } else {
            format!("{name} ({n}).png")
        };
        let path = folder.join(file);
        match std::fs::File::create_new(&path) {
            Ok(mut out) => {
                return match out.write_all(&bytes) {
                    Ok(()) => Ok(path),
                    Err(e) => {
                        drop(out);
                        let _ = std::fs::remove_file(&path);
                        Err(sorry(&e))
                    }
                };
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(sorry(&e)),
        }
    }
    Err(sorry(&tr("there are too many of that name")))
}

/// A picture as wide as it is shown: a DVD's pixels aren't square.
fn in_shape(width: u32, height: u32, rgba: &[u8], shape: f64) -> (u32, u32, Vec<u8>) {
    let wide = (f64::from(height) * shape).round() as u32;
    if wide == 0 || wide.abs_diff(width) <= 1 || wide > width.saturating_mul(4) {
        return (width, height, rgba.to_vec());
    }
    let mut out = Vec::with_capacity(wide as usize * height as usize * 4);
    for row in rgba.chunks_exact(width as usize * 4) {
        for x in 0..wide {
            // Between the two pixels it falls on.
            let at = (f64::from(x) + 0.5) * f64::from(width) / f64::from(wide) - 0.5;
            let at = at.clamp(0.0, f64::from(width - 1));
            let (left, part) = (at as usize, at.fract());
            let right = (left + 1).min(width as usize - 1);
            for c in 0..4 {
                let (a, b) = (f64::from(row[left * 4 + c]), f64::from(row[right * 4 + c]));
                out.push((a + (b - a) * part).round() as u8);
            }
        }
    }
    (wide, height, out)
}

/// How the viewer wants subtitles, for the drawing.
pub(crate) fn subtitle_look(c: &wmp_core::options::Choices) -> chrome::TextLook {
    chrome::TextLook {
        scale: c.subtitle_size as f32 / 100.0,
        colour: match c.subtitle_colour.as_str() {
            "yellow" => Rgba([255, 235, 59, 255]),
            "cyan" => Rgba([128, 222, 234, 255]),
            "green" => Rgba([129, 230, 134, 255]),
            _ => Rgba([255, 255, 255, 255]),
        },
        back: match c.subtitle_back.as_str() {
            "shade" => Some(Rgba([0, 0, 0, 150])),
            "solid" => Some(Rgba([0, 0, 0, 255])),
            _ => None,
        },
        place: match c.subtitle_place.as_str() {
            "top" => chrome::TextPlace::Top,
            "raised" => chrome::TextPlace::Raised,
            _ => chrome::TextPlace::Low,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_picture_fits_fills_and_is_stretched() {
        let area = Rect::new(0.0, 30.0, 1000.0, 500.0);
        let (shown, whole, crop) = place_picture("auto", 1.0, area);
        assert_eq!(
            (shown.x, shown.y, shown.w, shown.h),
            (250.0, 30.0, 500.0, 500.0)
        );
        assert_eq!((whole.w, crop), (500.0, WHOLE));
        let (shown, whole, crop) = place_picture("fill", 1.0, area);
        assert_eq!((shown.w, shown.h), (1000.0, 500.0));
        assert_eq!(
            (whole.w, whole.h, whole.y),
            (1000.0, 1000.0, -220.0),
            "as much is cut off above as below"
        );
        assert_eq!(crop, [0.0, 0.25, 1.0, 0.5]);
        let (shown, _, crop) = place_picture("fill", 4.0, area);
        assert_eq!((shown.w, crop), (1000.0, [0.25, 0.0, 0.5, 1.0]));
        assert_eq!(place_picture("stretch", 1.0, area).0.w, 1000.0);
        let r = place_picture("4:3", 1.0, area).0;
        assert!((r.w / r.h - 4.0 / 3.0).abs() < 0.001);
    }

    #[test]
    fn a_kept_picture_has_a_name_any_system_takes() {
        assert_eq!(picture_name("a: b?.mkv", 3725.0), "a  b 1.02.05");
        assert_eq!(picture_name("..", 5.0), "Picture 0.05");
    }

    #[test]
    fn a_picture_is_never_written_over() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("kept");
        let frame = VideoFrame {
            width: 4,
            height: 2,
            pixels: wmp_media::Pixels::Rgba(vec![200; 32]),
            hdr: None,
            full_range: true,
            matrix: wmp_media::Matrix::Bt709,
            serial: 1,
            pts: 0.0,
            sar: (2, 1),
        };
        let one = keep_picture(&frame, 4.0, &folder, "film 0.05").unwrap();
        let first = std::fs::read(&one).unwrap();
        let two = keep_picture(&frame, 4.0, &folder, "film 0.05").unwrap();
        assert!(two.ends_with("film 0.05 (2).png"));
        assert_eq!(std::fs::read(&one).unwrap(), first);
        let info = png::Decoder::new(std::io::Cursor::new(first))
            .read_info()
            .unwrap();
        assert_eq!((info.info().width, info.info().height), (8, 2), "in shape");
        // A folder that can't be made is said, with a way out.
        let why = keep_picture(&frame, 4.0, &one, "x").unwrap_err();
        assert!(why.contains("Settings, Picture"), "{why}");
    }

    #[test]
    fn every_choice_of_the_subtitle_look_is_drawn_differently() {
        use wmp_core::options::Choices;
        let look = |f: fn(&mut Choices)| {
            let mut c = Choices::default();
            f(&mut c);
            subtitle_look(&c)
        };
        let usual = look(|_| {});
        assert_eq!(
            (usual.scale, usual.colour, usual.back, usual.place),
            (
                1.0,
                Rgba([255, 255, 255, 255]),
                None,
                chrome::TextPlace::Low
            )
        );
        assert_eq!(look(|c| c.subtitle_size = 150).scale, 1.5);
        let colours = [
            look(|c| c.subtitle_colour = "yellow".into()).colour,
            look(|c| c.subtitle_colour = "cyan".into()).colour,
            look(|c| c.subtitle_colour = "green".into()).colour,
            usual.colour,
        ];
        for (i, a) in colours.iter().enumerate() {
            assert!(!colours[i + 1..].contains(a), "two are the same");
        }
        let shade = look(|c| c.subtitle_back = "shade".into()).back.unwrap();
        let solid = look(|c| c.subtitle_back = "solid".into()).back.unwrap();
        assert!(shade.0[3] < 255 && solid.0[3] == 255);
        let raised = look(|c| c.subtitle_place = "raised".into()).place;
        let top = look(|c| c.subtitle_place = "top".into()).place;
        assert_eq!(
            (raised, top),
            (chrome::TextPlace::Raised, chrome::TextPlace::Top)
        );
    }
}
