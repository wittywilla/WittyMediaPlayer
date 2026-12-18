//! A disc engine that plays no real disc: it answers the contract from a script, so the helper, the guard and the
//! pages can be tested with nothing but synthetic folders (a `VIDEO_TS` or `BDMV` skeleton in a temporary folder).
//!
//! Files of the folder steer it, as a real disc's contents would steer a real engine:
//! `VIDEO_TS/SCRAMBLED` or `BDMV/ENCRYPTED` make the engine refuse the disc as copy-protected (nothing is ever
//! unlocked); `PANIC` or `HANG` anywhere in the disc's files make starting it panic or never return.

use std::sync::Arc;
use std::time::Duration;

use witty_disc_session::{
    self as session, Action, BoxError, Extent, Info, Location, Prefs, Presentation, Session, Start,
    SubEvent, TitleInfo, TitleView, new_media,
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
            serial: 0,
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
    serial: i64,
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
        let p = session::stop_presentation(self.serial + 1, reason);
        self.present(p)
    }

    fn menu(&mut self) -> Presentation {
        let p = Presentation {
            kind: "menu".into(),
            reason: String::new(),
            ..Presentation::default()
        };
        self.present(p)
    }

    fn play(&mut self, n: i64, start_sec: f64) -> Presentation {
        let Some(t) = self.title(n).cloned() else {
            return self.stop(&format!("There is no title {n} on this disc."));
        };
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
            &format!("fake-{n}"),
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
            angles: 1,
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
        match a.kind.as_str() {
            "title" => self.play(a.ttn, 0.0),
            "ended" => self.stop("The disc ended."),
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

    fn art(&mut self, art: i64, _kind: &str, _n: i64, _f: i64) -> Option<Vec<u8>> {
        // The eight bytes every PNG starts with.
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
