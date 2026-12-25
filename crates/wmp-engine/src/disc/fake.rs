//! A disc engine that plays no real disc: it answers the contract from a script, so the helper, the guard and the
//! pages can be tested with nothing but synthetic folders (a `VIDEO_TS` or `BDMV` skeleton in a temporary folder).
//!
//! Files of the folder steer it, as a real disc's contents would steer a real engine:
//! `VIDEO_TS/SCRAMBLED` or `BDMV/ENCRYPTED` make the engine refuse the disc as copy-protected (nothing is ever
//! unlocked); `PANIC` or `HANG` anywhere in the disc's files make starting it panic or never return, and
//! `PANIC_ON_ACTION` or `HANG_ON_ACTION` do the same for the first action the player sends it.
//!
//! A test can also script what the disc does: [`FakeDisc::angles`] (a title with several camera angles),
//! [`FakeDisc::then`] (the clip that follows when one ends), [`FakeDisc::menu`] (a menu with buttons, pictures,
//! timers and a forced action) and [`FakeDisc::log`] (every action the player sent).

use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use witty_disc_session::{
    self as session, Action, BoxError, ButtonView, Extent, Info, Location, Media, Prefs,
    Presentation, Session, Start, SubEvent, TitleInfo, TitleView, new_media,
};

use super::{DiscEngine, DiscError, DiscFs, DiscSession, Guide, GuideChoice, Kind, ModuleInfo};

/// One title of the scripted disc.
#[derive(Debug, Clone, PartialEq)]
pub struct FakeTitle {
    /// Its number.
    pub n: i64,
    /// Its length in seconds.
    pub duration: f64,
    /// Its chapters.
    pub chapters: i64,
}

/// Every action the player sent a scripted disc, in order.
pub type ActionLog = Arc<Mutex<Vec<Action>>>;

/// One button of a scripted menu.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct FakeButton {
    /// The buttons the arrows lead to (button numbers from 1; 0 stays where it is).
    pub up: i64,
    /// Down.
    pub down: i64,
    /// Left.
    pub left: i64,
    /// Right.
    pub right: i64,
    /// The title pressing it plays: the button's command.
    pub plays: i64,
}

/// A scripted menu. Button `i` (counting from 1) lies one row below button `i - 1`, and the menu has an overlay
/// picture and a highlight picture for every button.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct FakeMenu {
    /// The buttons.
    pub buttons: Vec<FakeButton>,
    /// A clip that plays behind the menu: a file and its length in bytes. None: the pictures are all there is.
    pub clip: Option<(String, i64)>,
    /// A button the disc presses by itself `action_at_sec` into the clip.
    pub forced_action: i64,
    /// When.
    pub action_at_sec: f64,
    /// The buttons only work from this second of the clip.
    pub buttons_from_sec: f64,
    /// The disc's navigation timer: after this many seconds the player sends `tick`.
    pub timer_sec: f64,
    /// The title the disc goes to when its timer runs out.
    pub timer_plays: i64,
}

impl FakeMenu {
    /// A column of buttons, one for each title, the arrows moving between them.
    pub fn column(titles: &[i64]) -> FakeMenu {
        let n = titles.len() as i64;
        FakeMenu {
            buttons: titles
                .iter()
                .enumerate()
                .map(|(i, t)| FakeButton {
                    up: i as i64,
                    down: if i as i64 + 1 < n { i as i64 + 2 } else { 0 },
                    left: 0,
                    right: 0,
                    plays: *t,
                })
                .collect(),
            ..FakeMenu::default()
        }
    }
}

/// The scripted engine.
#[derive(Debug, Clone)]
pub struct FakeDisc {
    kind: Kind,
    titles: Vec<FakeTitle>,
    main: Option<i64>,
    editions: Vec<i64>,
    /// The title that plays every episode, and where each starts.
    episodes: Option<(i64, Vec<f64>)>,
    version: String,
    angles: i64,
    follows: Vec<(i64, i64)>,
    log: Option<ActionLog>,
    menu: Option<FakeMenu>,
}

impl FakeDisc {
    /// A scripted DVD: a feature, a short extra and a longer cut of the feature.
    pub fn dvd() -> FakeDisc {
        FakeDisc::new(Kind::Dvd)
            .title(1, 5400.2, 20)
            .title(2, 60.0, 1)
            .title(3, 5702.0, 21)
            .editions(&[3])
    }

    /// A scripted Blu-ray: a feature and a short extra.
    pub fn bluray() -> FakeDisc {
        FakeDisc::new(Kind::Bluray)
            .title(100, 6084.7, 11)
            .title(200, 90.0, 1)
    }

    /// A disc with no titles yet.
    pub fn new(kind: Kind) -> FakeDisc {
        FakeDisc {
            kind,
            titles: Vec::new(),
            main: None,
            editions: Vec::new(),
            episodes: None,
            version: "0.0.0-fake".into(),
            angles: 1,
            follows: Vec::new(),
            log: None,
            menu: None,
        }
    }

    /// Adds a title.
    #[must_use]
    pub fn title(mut self, n: i64, duration: f64, chapters: i64) -> FakeDisc {
        self.titles.push(FakeTitle {
            n,
            duration,
            chapters,
        });
        self
    }

    /// Says which title is the film; by default the longest that isn't an edition.
    #[must_use]
    pub fn main(mut self, n: i64) -> FakeDisc {
        self.main = Some(n);
        self
    }

    /// Says which titles are other cuts of the film.
    #[must_use]
    pub fn editions(mut self, n: &[i64]) -> FakeDisc {
        self.editions = n.to_vec();
        self
    }

    /// Says a title plays episodes one after another, each starting at these seconds.
    #[must_use]
    pub fn episodes(mut self, title: i64, starts: &[f64]) -> FakeDisc {
        self.episodes = Some((title, starts.to_vec()));
        self
    }

    /// Says every title has this many camera angles; an `angle` action plays the one asked for.
    #[must_use]
    pub fn angles(mut self, n: i64) -> FakeDisc {
        self.angles = n.max(1);
        self
    }

    /// Says title `next` plays when title `ended` ends (or is skipped); a title with nothing after it ends the disc.
    #[must_use]
    pub fn then(mut self, ended: i64, next: i64) -> FakeDisc {
        self.follows.push((ended, next));
        self
    }

    /// Keeps every action the player sends in `log`.
    #[must_use]
    pub fn log(mut self, log: ActionLog) -> FakeDisc {
        self.log = Some(log);
        self
    }

    /// Gives the disc a menu: it opens on it, and the menu key leads back to it.
    #[must_use]
    pub fn menu(mut self, menu: FakeMenu) -> FakeDisc {
        self.menu = Some(menu);
        self
    }

    /// The engine as an `Arc`, ready for [`Engines::with`](super::Engines::with).
    pub fn engine(self) -> Arc<dyn DiscEngine> {
        Arc::new(self)
    }

    fn main_title(&self) -> Option<i64> {
        self.main.or_else(|| {
            self.titles
                .iter()
                .filter(|t| !self.editions.contains(&t.n))
                .max_by(|a, b| a.duration.total_cmp(&b.duration))
                .map(|t| t.n)
        })
    }
}

fn marker(fs: &dyn DiscFs, name: &str) -> bool {
    fs.files().iter().any(|f| {
        f.path
            .rsplit('/')
            .next()
            .is_some_and(|b| b.eq_ignore_ascii_case(name))
    })
}

impl DiscEngine for FakeDisc {
    fn kind(&self) -> Kind {
        self.kind
    }

    fn module(&self) -> ModuleInfo {
        let (id, name) = if self.kind == Kind::Bluray {
            ("wittyblurayplayer", "WittyBluray")
        } else {
            ("wittydvdplayer", "WittyDVD")
        };
        ModuleInfo {
            id: id.into(),
            name: name.into(),
            version: self.version.clone(),
        }
    }

    fn open(
        &self,
        fs: Box<dyn DiscFs>,
        _drive: bool,
        _prefs: Prefs,
    ) -> Result<Box<dyn DiscSession>, DiscError> {
        protected_marker(self.kind, fs.as_ref())?;
        Ok(Box::new(FakeSession {
            script: self.clone(),
            label: fs.label().to_string(),
            panics: marker(fs.as_ref(), "PANIC"),
            hangs: marker(fs.as_ref(), "HANG"),
            panics_on_action: marker(fs.as_ref(), "PANIC_ON_ACTION"),
            hangs_on_action: marker(fs.as_ref(), "HANG_ON_ACTION"),
            serial: 0,
            playing: None,
            angle: 1,
            selected: 1,
            now: Presentation::default(),
            closed: false,
        }))
    }

    fn check_protected(&self, fs: Box<dyn DiscFs>, _drive: bool) -> Result<(), DiscError> {
        let fs = fs.as_ref();
        match self.kind {
            Kind::Dvd if marker(fs, "SCRAMBLED") => Err(DiscError::refuse(
                session::CODE_PROTECTED,
                session::MSG_DVD_PROTECTED,
            )),
            Kind::Bluray if marker(fs, "ENCRYPTED") => Err(DiscError::refuse(
                session::CODE_PROTECTED,
                session::MSG_BLURAY_PROTECTED,
            )),
            _ => Ok(()),
        }
    }
}

struct FakeSession {
    script: FakeDisc,
    label: String,
    panics: bool,
    hangs: bool,
    panics_on_action: bool,
    hangs_on_action: bool,
    serial: i64,
    /// The title playing, if one is.
    playing: Option<i64>,
    /// The angle playing.
    angle: i64,
    /// The button selected in a scripted menu.
    selected: i64,
    now: Presentation,
    closed: bool,
}

impl FakeSession {
    fn stream(&self) -> &'static str {
        if self.script.kind == Kind::Bluray {
            "BDMV/STREAM/00001.m2ts"
        } else {
            "VIDEO_TS/VTS_01_1.VOB"
        }
    }

    fn title(&self, n: i64) -> Option<&FakeTitle> {
        self.script.titles.iter().find(|t| t.n == n)
    }

    fn present(&mut self, p: Presentation) -> Presentation {
        self.serial += 1;
        self.now = Presentation {
            serial: self.serial,
            ..p
        };
        self.now.clone()
    }

    fn stop(&mut self, reason: &str) -> Presentation {
        self.playing = None;
        let p = session::stop_presentation(self.serial + 1, reason);
        self.present(p)
    }

    fn menu(&mut self) -> Presentation {
        self.playing = None;
        self.selected = 1;
        let p = self.menu_picture();
        self.present(p)
    }

    /// The menu as it shows now.
    fn menu_picture(&self) -> Presentation {
        let Some(m) = &self.script.menu else {
            return Presentation {
                kind: "menu".into(),
                reason: String::new(),
                ..Presentation::default()
            };
        };
        let buttons = m
            .buttons
            .iter()
            .enumerate()
            .map(|(i, b)| ButtonView {
                n: i as i64 + 1,
                x1: 20,
                y1: 20 + 60 * i as i64,
                x2: 200,
                y2: 60 + 60 * i as i64,
                up: b.up,
                down: b.down,
                left: b.left,
                right: b.right,
                lit: true,
                ..ButtonView::default()
            })
            .collect();
        let media = m.clip.as_ref().map(|(file, len)| Media {
            kind: "clip".into(),
            token: "fake-menu".into(),
            files: vec![file.clone()],
            extents: vec![[0, 0, *len]],
            r#loop: true,
            duration: 2.0,
            still_sec: -1.0,
            ..Media::default()
        });
        Presentation {
            kind: "menu".into(),
            media,
            menu: Some(session::Menu {
                width: 720,
                height: 480,
                aspect: "16:9".into(),
                buttons,
                selected: self.selected,
                art: 1,
                has_overlay: true,
                has_highlights: true,
                buttons_from_sec: m.buttons_from_sec,
                forced_action: m.forced_action,
                action_at_sec: m.action_at_sec,
                ..session::Menu::default()
            }),
            timer_sec: m.timer_sec,
            ..Presentation::default()
        }
    }

    /// The same menu again with another button lit: the same screen, so the same serial.
    fn highlight(&mut self, n: i64) -> Presentation {
        let count = self
            .script
            .menu
            .as_ref()
            .map_or(0, |m| m.buttons.len() as i64);
        if (1..=count).contains(&n) {
            self.selected = n;
        }
        let p = self.menu_picture();
        self.now = Presentation {
            serial: self.serial,
            ..p
        };
        self.now.clone()
    }

    /// A button pressed: its command is to play its title.
    fn press(&mut self, n: i64) -> Presentation {
        let plays = self
            .script
            .menu
            .as_ref()
            .and_then(|m| m.buttons.get(usize::try_from(n - 1).ok()?))
            .map(|b| b.plays);
        match plays {
            Some(t) => self.play(t, 0.0),
            None => self.now.clone(),
        }
    }

    fn play(&mut self, n: i64, start_sec: f64) -> Presentation {
        let Some(t) = self.title(n).cloned() else {
            return self.stop(&format!("There is no title {n} on this disc."));
        };
        self.playing = Some(n);
        let angle = self.angle.clamp(1, self.script.angles);
        let extents = vec![Extent {
            file: self.stream().into(),
            offset: 0,
            length: (t.duration * 1000.0) as i64,
        }];
        let mut media = new_media(
            if self.script.kind == Kind::Bluray {
                "mpegts"
            } else {
                "mpeg"
            },
            &if angle > 1 {
                format!("fake-{n}-g{angle}")
            } else {
                format!("fake-{n}")
            },
            &[extents],
            &[t.duration],
        );
        media.video = 0xe0;
        media.audio = 0x80;
        media.duration = t.duration;
        media.start_sec = start_sec;
        let title = TitleView {
            ttn: n,
            chapter: 1,
            duration: t.duration,
            start_sec,
            chapters: (0..t.chapters)
                .map(|i| t.duration * i as f64 / t.chapters.max(1) as f64)
                .collect(),
            sub_n: -1,
            forced_stream: -1,
            angle,
            angles: self.script.angles,
            frame_w: 720,
            frame_h: 480,
            aspect: "16:9".into(),
            ..TitleView::default()
        };
        self.present(Presentation {
            kind: "title".into(),
            media: Some(media),
            title: Some(title),
            ..Presentation::default()
        })
    }
}

impl Session for FakeSession {
    fn info(&self) -> Info {
        Info {
            kind: self.script.kind.as_str().into(),
            label: self.label.clone(),
            main: self.script.main_title().unwrap_or(0),
            titles: self
                .script
                .titles
                .iter()
                .map(|t| TitleInfo {
                    n: t.n,
                    duration: t.duration,
                    chapters: t.chapters,
                    main: Some(t.n) == self.script.main_title(),
                    ..TitleInfo::default()
                })
                .collect(),
            has_menus: true,
            ..Info::default()
        }
    }

    fn start(&mut self, how: &Start) -> Presentation {
        if self.panics {
            panic!("the scripted disc is hostile");
        }
        if self.hangs {
            std::thread::sleep(Duration::from_secs(60));
        }
        match how {
            Start::Title { ttn, .. } => self.play(*ttn, 0.0),
            Start::From { ttn, sec, .. } => self.play(*ttn, *sec),
            Start::Item { ttn, .. } => self.play(*ttn, 0.0),
            Start::Disc | Start::Menu { .. } => self.menu(),
        }
    }

    fn current(&self) -> Presentation {
        self.now.clone()
    }

    fn do_action(&mut self, a: Action) -> Presentation {
        if self.panics_on_action {
            panic!("the scripted disc is hostile");
        }
        if self.hangs_on_action {
            std::thread::sleep(Duration::from_secs(60));
        }
        if let Some(log) = &self.script.log {
            log.lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push(a.clone());
        }
        let scripted = self.script.menu.is_some();
        match a.kind.as_str() {
            "title" => self.play(a.ttn, 0.0),
            // The clip is over or skipped: the next one, or the end of the disc.
            "ended" => {
                let next = self.playing.and_then(|t| {
                    self.script
                        .follows
                        .iter()
                        .find(|(from, _)| *from == t)
                        .map(|(_, to)| *to)
                });
                match next {
                    Some(n) => self.play(n, 0.0),
                    None => self.stop("The disc ended."),
                }
            }
            "angle" => {
                self.angle = if (1..=self.script.angles).contains(&a.stream) {
                    a.stream
                } else {
                    1
                };
                match self.playing {
                    Some(t) => self.play(t, a.position_sec),
                    None => self.now.clone(),
                }
            }
            "select" if scripted => self.highlight(a.button),
            "press" if scripted => self.press(a.button),
            // The disc's own timer ran out.
            "tick" if scripted => match self.script.menu.as_ref().map(|m| m.timer_plays) {
                Some(t) if t != 0 => self.play(t, 0.0),
                _ => self.now.clone(),
            },
            "tick" => self.now.clone(),
            // Says where the press landed, so a test can see it arrive.
            "pointer" => self.stop(&format!("pointer {},{}", a.x, a.y)),
            _ => self.menu(),
        }
    }

    fn locate(&mut self, sec: f64) -> Result<Location, BoxError> {
        if !sec.is_finite() || sec < 0.0 {
            return Err(Box::new(DiscError::Failed("no such time".into())));
        }
        Ok(Location {
            offset: (sec * 1000.0) as i64 / 2048 * 2048,
            sec,
            pts: (sec * 90_000.0) as i64,
        })
    }

    fn art(
        &mut self,
        art: i64,
        _kind: &str,
        _n: i64,
        _f: i64,
        _size: Option<(u32, u32)>,
    ) -> Option<Vec<u8>> {
        // The eight bytes every PNG starts with.
        if self.script.menu.is_some() {
            return (art == 1).then(tiny_png);
        }
        (art == 1).then(|| vec![0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a])
    }

    fn sound(&mut self, _id: i64) -> Option<Vec<u8>> {
        None
    }

    fn subtitles(
        &mut self,
        _ttn: i64,
        _n: i64,
        _from: f64,
        _to: f64,
    ) -> Result<Vec<SubEvent>, BoxError> {
        Ok(Vec::new())
    }

    fn sub_pic(&mut self, _key: &str) -> Option<Vec<u8>> {
        None
    }

    fn close(&mut self) -> Result<(), BoxError> {
        self.closed = true;
        Ok(())
    }
}

impl FakeSession {
    fn choice(&self, id: &str, kind: &str, label: String, title: i64, start: f64) -> GuideChoice {
        let t = self.title(title);
        GuideChoice {
            id: id.into(),
            kind: kind.into(),
            label,
            title,
            titles: vec![title],
            duration: t.map_or(0.0, |t| t.duration),
            chapters: t.map_or(0, |t| t.chapters),
            start_sec: start,
            ..GuideChoice::default()
        }
    }
}

impl DiscSession for FakeSession {
    fn contract(&mut self) -> &mut dyn Session {
        self
    }

    fn guide(&mut self) -> Result<Guide, DiscError> {
        let unit = if self.script.kind == Kind::Bluray {
            "Playlist"
        } else {
            "Title"
        };
        let main = self.script.main_title();
        let feature =
            main.map(|m| self.choice("feature", "feature", format!("{unit} {m}"), m, 0.0));
        let mut g = Guide {
            kind: self.script.kind.as_str().into(),
            feature,
            level: "high".into(),
            confidence: 0.9,
            ..Guide::default()
        };
        if let Some(m) = main {
            g.why = format!("{unit} {m} is the longest with chapters.");
            g.reasons = vec!["It is the longest.".into()];
        }
        for n in &self.script.editions {
            g.versions.push(self.choice(
                &format!("version:{n}"),
                "version",
                format!("{unit} {n}"),
                *n,
                0.0,
            ));
        }
        if let Some((title, starts)) = &self.script.episodes {
            for (i, s) in starts.iter().enumerate() {
                g.episodes.push(self.choice(
                    &format!("episode:{}", i + 1),
                    "episode",
                    format!("Episode {}", i + 1),
                    *title,
                    *s,
                ));
            }
            g.play_all = Some(self.choice("playAll", "playAll", "Play all".into(), *title, 0.0));
        }
        for t in &self.script.titles {
            let used = Some(t.n) == main
                || self.script.editions.contains(&t.n)
                || self.script.episodes.as_ref().is_some_and(|e| e.0 == t.n);
            if !used {
                g.others.push(self.choice(
                    &format!("title:{}", t.n),
                    "title",
                    format!("{unit} {}", t.n),
                    t.n,
                    0.0,
                ));
            }
        }
        Ok(g)
    }

    fn choose(&mut self, id: &str) -> Result<Presentation, DiscError> {
        let missing =
            || DiscError::refuse(session::CODE_MISSING, &format!("no such choice {id:?}"));
        let g = self.guide()?;
        let all = g
            .feature
            .iter()
            .chain(&g.versions)
            .chain(&g.episodes)
            .chain(g.play_all.iter())
            .chain(&g.others);
        let c = all
            .into_iter()
            .find(|c| c.id == id)
            .cloned()
            .ok_or_else(missing)?;
        Ok(self.play(c.title, c.start_sec))
    }
}

fn protected_marker(kind: Kind, fs: &dyn DiscFs) -> Result<(), DiscError> {
    match kind {
        Kind::Dvd if marker(fs, "SCRAMBLED") => Err(DiscError::refuse(
            session::CODE_PROTECTED,
            session::MSG_DVD_PROTECTED,
        )),
        Kind::Bluray if marker(fs, "ENCRYPTED") => Err(DiscError::refuse(
            session::CODE_PROTECTED,
            session::MSG_BLURAY_PROTECTED,
        )),
        _ => Ok(()),
    }
}

/// A picture of four by four opaque blue pixels, as a PNG: what a scripted menu draws for its overlay and highlights.
fn tiny_png() -> Vec<u8> {
    fn crc32(parts: &[&[u8]]) -> u32 {
        let mut c = !0u32;
        for part in parts {
            for &b in *part {
                c ^= u32::from(b);
                for _ in 0..8 {
                    c = if c & 1 != 0 {
                        0xedb8_8320 ^ (c >> 1)
                    } else {
                        c >> 1
                    };
                }
            }
        }
        !c
    }
    fn chunk(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
        out.extend_from_slice(&(data.len() as u32).to_be_bytes());
        out.extend_from_slice(kind);
        out.extend_from_slice(data);
        out.extend_from_slice(&crc32(&[kind, data]).to_be_bytes());
    }
    // Four rows of a filter byte (none) and four RGBA pixels.
    let row: Vec<u8> = std::iter::once(0)
        .chain([0, 0, 255, 255].repeat(4))
        .collect();
    let raw = row.repeat(4);
    let (mut a, mut b) = (1u32, 0u32);
    for &x in &raw {
        a = (a + u32::from(x)) % 65521;
        b = (b + a) % 65521;
    }
    // zlib: a header, one stored block, the checksum.
    let mut z = vec![0x78, 0x01, 0x01];
    z.extend_from_slice(&(raw.len() as u16).to_le_bytes());
    z.extend_from_slice(&(!(raw.len() as u16)).to_le_bytes());
    z.extend_from_slice(&raw);
    z.extend_from_slice(&((b << 16) | a).to_be_bytes());
    let mut ihdr = Vec::new();
    ihdr.extend_from_slice(&4u32.to_be_bytes());
    ihdr.extend_from_slice(&4u32.to_be_bytes());
    ihdr.extend_from_slice(&[8, 6, 0, 0, 0]);
    let mut out = vec![0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a];
    chunk(&mut out, b"IHDR", &ihdr);
    chunk(&mut out, b"IDAT", &z);
    chunk(&mut out, b"IEND", &[]);
    out
}
