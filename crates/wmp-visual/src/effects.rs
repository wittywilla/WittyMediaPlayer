// SPDX-License-Identifier: GPL-3.0-or-later
//! What the visualizer decides, with no drawing in it: the effects' descriptions, the settings,
//! the order they come in, how much the picture is asked to do, and the colours. WittyVisualizer's
//! `engine.ts` (and `qt/wvengine.cpp`).

use serde::{Deserialize, Serialize};

/// A small seedable random source: nothing here needs more.
#[derive(Debug, Clone)]
pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Self {
        Rng(seed ^ 0x9E37_79B9_7F4A_7C15)
    }
    /// A seed from the clock, for when nobody cares which.
    pub fn from_clock() -> Self {
        let n = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos() as u64)
            .unwrap_or(1);
        Rng::new(n)
    }
    pub fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }
    pub fn below(&mut self, n: usize) -> usize {
        if n == 0 {
            0
        } else {
            (self.next_u64() % n as u64) as usize
        }
    }
    pub fn unit(&mut self) -> f64 {
        (self.next_u64() >> 11) as f64 / (1u64 << 53) as f64
    }
    fn shuffle<T>(&mut self, v: &mut [T]) {
        for i in (1..v.len()).rev() {
            v.swap(i, self.below(i + 1));
        }
    }
}

/// How long a cycle may be, in seconds; 0 stays on one effect.
pub const CYCLE_CHOICES: [u32; 7] = [0, 10, 15, 30, 60, 120, 300];
/// The resolutions a person can choose; 0 adapts by itself.
pub const SCALE_CHOICES: [f64; 5] = [0.0, 1.0, 0.75, 0.5, 0.33];

/// What a person has chosen. Everything from outside goes through [`Settings::normalize`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// Has read the flashing notice.
    pub notice: bool,
    /// Shows when music plays. Off until someone turns it on.
    pub on: bool,
    pub effect: String,
    pub random: bool,
    pub cycle_sec: u32,
    pub favourites: Vec<String>,
    pub favourites_only: bool,
    /// How strongly it reacts, 0.3 to 1.5.
    pub intensity: f64,
    /// How easily it hears the music, 0.25 to 2.
    pub sensitivity: f64,
    /// -1 follows the system, 0 off, 1 on.
    pub calm: i32,
    pub scale: f64,
    pub stats: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            notice: false,
            on: false,
            effect: String::new(),
            random: true,
            cycle_sec: 0,
            favourites: vec![],
            favourites_only: false,
            intensity: 1.0,
            sensitivity: 1.0,
            calm: -1,
            scale: 0.0,
            stats: false,
        }
    }
}

impl Settings {
    /// Makes anything read from a file safe to use.
    pub fn normalize(mut self) -> Self {
        self.effect.truncate(
            self.effect
                .char_indices()
                .nth(40)
                .map_or(self.effect.len(), |(i, _)| i),
        );
        if !CYCLE_CHOICES.contains(&self.cycle_sec) {
            self.cycle_sec = 0;
        }
        self.favourites.truncate(64);
        self.intensity = if self.intensity.is_finite() {
            self.intensity.clamp(0.3, 1.5)
        } else {
            1.0
        };
        self.sensitivity = if self.sensitivity.is_finite() {
            self.sensitivity.clamp(0.25, 2.0)
        } else {
            1.0
        };
        self.calm = self.calm.clamp(-1, 1);
        if !SCALE_CHOICES.iter().any(|s| (*s - self.scale).abs() < 1e-9) {
            self.scale = 0.0;
        }
        self
    }

    /// Reads settings from JSON, with anything wrong made safe or defaulted.
    pub fn from_json(text: &str) -> Settings {
        serde_json::from_str::<Settings>(text)
            .map(Settings::normalize)
            .unwrap_or_default()
    }

    pub fn to_json(&self) -> String {
        serde_json::to_string(self).unwrap_or_default()
    }

    /// Whether calm mode is in force, given what the system asks for.
    pub fn is_calm(&self, system_wants_less_motion: bool) -> bool {
        if self.calm >= 0 {
            self.calm == 1
        } else {
            system_wants_less_motion
        }
    }
}

/// One effect's description, from the header of its own file.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct EffectInfo {
    pub id: String,
    pub name: String,
    pub description: String,
    /// 1 to 3: how much work it is for the graphics card.
    pub cost: u32,
    /// Gentle motion, so calm mode keeps it.
    pub gentle: bool,
    /// Reads its own last picture.
    pub feedback: bool,
    /// Quads it draws on top, if any.
    pub quads: u32,
}

/// Reads one description. `None` if it is not an effect file.
pub fn parse_effect(file: &str) -> Option<EffectInfo> {
    let open = "/*wittyvisualizer";
    let at = file.find(open)?;
    let end = file.find("*/")?;
    if end < at + open.len() {
        return None;
    }
    let v: serde_json::Value = serde_json::from_str(&file[at + open.len()..end]).ok()?;
    if v.get("format")?.as_i64()? != 1 {
        return None;
    }
    let text = |k: &str| v.get(k).and_then(|x| x.as_str()).unwrap_or("").to_string();
    let id = text("id");
    if id.is_empty()
        || !id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    {
        return None;
    }
    Some(EffectInfo {
        id,
        name: text("name"),
        description: text("description"),
        cost: v.get("cost").and_then(|x| x.as_u64()).unwrap_or(2) as u32,
        gentle: v.get("motion").and_then(|x| x.as_str()) == Some("gentle"),
        feedback: v.get("feedback").and_then(|x| x.as_bool()).unwrap_or(false),
        quads: v
            .get("geometry")
            .and_then(|g| g.get("quads"))
            .and_then(|q| q.as_u64())
            .unwrap_or(0) as u32,
    })
}

/// An effect: its description and its GLSL.
#[derive(Debug, Clone)]
pub struct Effect {
    pub info: EffectInfo,
    pub source: &'static str,
}

macro_rules! effect_files {
    ($($name:literal),* $(,)?) => {
        [$(include_str!(concat!("../effects/", $name, ".glsl"))),*]
    };
}

const FILES: [&str; 18] = effect_files![
    "aurora",
    "cascade",
    "embers",
    "hearth",
    "horizon",
    "inkdrift",
    "juliabloom",
    "lavalamp",
    "lissajous",
    "molten",
    "phosphor",
    "prism",
    "rings",
    "ripple",
    "skyline",
    "sundial",
    "warpstars",
    "wormhole",
];

/// The effects built in, by name.
pub fn builtin_effects() -> &'static [Effect] {
    use std::sync::OnceLock;
    static ALL: OnceLock<Vec<Effect>> = OnceLock::new();
    ALL.get_or_init(|| {
        let mut list: Vec<Effect> = FILES
            .iter()
            .filter_map(|src| parse_effect(src).map(|info| Effect { info, source: src }))
            .collect();
        list.sort_by_key(|e| e.info.name.to_lowercase());
        list
    })
}

pub fn builtin_infos() -> Vec<EffectInfo> {
    builtin_effects().iter().map(|e| e.info.clone()).collect()
}

/// Which effects may run, as ids: calm keeps the gentle ones, favourites narrow when asked, a
/// weak machine drops the costliest. A choice that leaves nothing is not taken literally.
pub fn eligible(all: &[EffectInfo], s: &Settings, calm: bool, weak: bool) -> Vec<String> {
    let mut list: Vec<&EffectInfo> = all.iter().collect();
    if calm {
        list.retain(|e| e.gentle);
    }
    if s.favourites_only && !s.favourites.is_empty() {
        let f: Vec<&EffectInfo> = list
            .iter()
            .copied()
            .filter(|e| s.favourites.contains(&e.id))
            .collect();
        if !f.is_empty() {
            list = f;
        }
    }
    if weak {
        let cheap: Vec<&EffectInfo> = list.iter().copied().filter(|e| e.cost < 3).collect();
        if !cheap.is_empty() {
            list = cheap;
        }
    }
    if list.is_empty() {
        list = all.iter().collect();
    }
    list.iter().map(|e| e.id.clone()).collect()
}

/// The order effects come in: random plays everything before anything comes round again, and
/// never the same twice running.
#[derive(Debug, Clone)]
pub struct Cycle {
    pub current: String,
    queue: Vec<String>,
    past: Vec<String>,
    rng: Rng,
}

impl Cycle {
    pub fn new(seed: u64) -> Self {
        Cycle {
            current: String::new(),
            queue: vec![],
            past: vec![],
            rng: Rng::new(seed),
        }
    }

    pub fn from_clock() -> Self {
        Cycle {
            current: String::new(),
            queue: vec![],
            past: vec![],
            rng: Rng::from_clock(),
        }
    }

    pub fn next(&mut self, ids: &[String], random: bool) -> String {
        if ids.is_empty() {
            return self.current.clone();
        }
        let n = if random {
            self.queue.retain(|q| ids.contains(q));
            if self.queue.is_empty() {
                self.queue = ids
                    .iter()
                    .filter(|i| **i != self.current)
                    .cloned()
                    .collect();
                let mut q = std::mem::take(&mut self.queue);
                self.rng.shuffle(&mut q);
                self.queue = q;
            }
            if self.queue.is_empty() {
                ids[0].clone()
            } else {
                self.queue.remove(0)
            }
        } else {
            let i = if self.current.is_empty() {
                None
            } else {
                ids.iter().position(|x| *x == self.current)
            };
            ids[i.map_or(0, |i| (i + 1) % ids.len())].clone()
        };
        if !self.current.is_empty() {
            self.past.push(self.current.clone());
            if self.past.len() > 32 {
                self.past.remove(0);
            }
        }
        self.current = n.clone();
        n
    }

    pub fn previous(&mut self, ids: &[String], random: bool) -> String {
        if ids.is_empty() {
            return self.current.clone();
        }
        if random {
            while let Some(p) = self.past.pop() {
                if ids.contains(&p) && p != self.current {
                    if !self.current.is_empty() {
                        self.queue.insert(0, self.current.clone());
                    }
                    self.current = p.clone();
                    return p;
                }
            }
        }
        let i = if self.current.is_empty() {
            0
        } else {
            ids.iter().position(|x| *x == self.current).unwrap_or(0)
        };
        self.current = ids[(i + ids.len() - 1) % ids.len()].clone();
        self.current.clone()
    }

    pub fn select(&mut self, id: &str) {
        if !self.current.is_empty() && self.current != id {
            self.past.push(self.current.clone());
        }
        self.current = id.to_string();
    }
}

/// How much the picture is asked to do: resolution falls under load, frames fall only when that
/// is not enough, and both recover when there is time.
#[derive(Debug, Clone)]
pub struct Budget {
    /// Share of the pixels, `floor` to `ceiling`.
    pub scale: f64,
    /// Seconds between frames when held to fewer (0 for as many as the display gives).
    pub frame_gap: f64,
    pub fps: f64,
    floor: f64,
    ceiling: f64,
    avg: f64,
    held: f64,
    calm_for: f64,
    counted_for: f64,
    patience: f64,
    rose: bool,
    counted: u32,
}

impl Budget {
    pub fn new(start: f64, floor: f64, ceiling: f64) -> Self {
        Budget {
            scale: start,
            frame_gap: 0.0,
            fps: 0.0,
            floor,
            ceiling,
            avg: 1.0 / 60.0,
            held: 0.0,
            calm_for: 0.0,
            counted_for: 0.0,
            patience: 6.0,
            rose: false,
            counted: 0,
        }
    }

    pub fn floor(&self) -> f64 {
        self.floor
    }

    /// Takes one frame's time. True when the resolution or frame rate changed.
    pub fn frame(&mut self, dt: f64) -> bool {
        self.counted += 1;
        self.counted_for += dt;
        if self.counted_for >= 1.0 {
            self.fps = self.counted as f64 / self.counted_for;
            self.counted = 0;
            self.counted_for = 0.0;
        }
        if dt > 0.5 {
            return false;
        }
        self.avg += (dt - self.avg) * 0.08;
        self.held += dt;
        if self.held < 1.2 {
            return false;
        }
        // Judged against the rate it is aiming for: 30 a second on purpose is not slow.
        let aim = if self.frame_gap > 0.0 {
            self.frame_gap
        } else {
            1.0 / 60.0
        };
        let slow = self.avg > aim * 1.33;
        let fast = self.avg < aim * 1.11;
        if slow {
            // If it has just tried more pixels and that failed, it waits longer before the next try.
            if self.calm_for == 0.0 && self.rose {
                self.patience = (self.patience * 2.0).min(120.0);
            }
            self.rose = false;
            self.calm_for = 0.0;
            self.held = 0.0;
            if self.scale > self.floor + 1e-3 {
                self.scale = self
                    .floor
                    .max(self.scale * if self.avg > 1.0 / 25.0 { 0.7 } else { 0.85 });
                return true;
            }
            if self.frame_gap < 1.0 / 31.0 {
                self.frame_gap = 1.0 / 30.0;
                return true;
            }
            return false;
        }
        if fast {
            self.calm_for += dt;
            if self.calm_for > self.patience && self.scale < self.ceiling - 1e-3 {
                self.calm_for = 0.0;
                self.held = 0.0;
                self.rose = true;
                self.scale = self.ceiling.min(self.scale * 1.12);
                return true;
            }
        }
        false
    }
}

/// A colour family: `a + b * cos(2 pi (c t + d))`.
#[derive(Debug, Clone, PartialEq)]
pub struct PaletteDef {
    pub id: String,
    pub a: [f32; 3],
    pub b: [f32; 3],
    pub c: [f32; 3],
    pub d: [f32; 3],
}

const PALETTES_JSON: &str = include_str!("../effects/palettes.json");

pub fn builtin_palettes() -> Vec<PaletteDef> {
    let mut list = Vec::new();
    if let Ok(v) = serde_json::from_str::<serde_json::Value>(PALETTES_JSON) {
        let read = |o: &serde_json::Value, k: &str| {
            let mut out = [0.0f32; 3];
            if let Some(a) = o.get(k).and_then(|x| x.as_array()) {
                for (i, x) in a.iter().take(3).enumerate() {
                    out[i] = x.as_f64().unwrap_or(0.0) as f32;
                }
            }
            out
        };
        for o in v
            .get("palettes")
            .and_then(|p| p.as_array())
            .into_iter()
            .flatten()
        {
            list.push(PaletteDef {
                id: o
                    .get("id")
                    .and_then(|x| x.as_str())
                    .unwrap_or("")
                    .to_string(),
                a: read(o, "a"),
                b: read(o, "b"),
                c: read(o, "c"),
                d: read(o, "d"),
            });
        }
    }
    if list.is_empty() {
        list.push(PaletteDef {
            id: "rainbow".into(),
            a: [0.5; 3],
            b: [0.48; 3],
            c: [1.0; 3],
            d: [0.0, 0.33, 0.67],
        });
    }
    list
}

/// Colours that move with the beat, slowly, through the families.
#[derive(Debug, Clone)]
pub struct Palettes {
    list: Vec<PaletteDef>,
    from: usize,
    to: usize,
    t: f64,
    since: f64,
    beats_at_change: u32,
    rng: Rng,
    /// a, b, c, d
    pub out: [[f32; 3]; 4],
}

impl Palettes {
    pub fn new(list: Vec<PaletteDef>, seed: u64) -> Self {
        let mut rng = Rng::new(seed);
        let list = if list.is_empty() {
            builtin_palettes()
        } else {
            list
        };
        let from = rng.below(list.len());
        let mut p = Palettes {
            list,
            from,
            to: from,
            t: 1.0,
            since: 0.0,
            beats_at_change: 0,
            rng,
            out: [[0.0; 3]; 4],
        };
        p.blend();
        p
    }

    fn blend(&mut self) {
        let k = (self.t * self.t * (3.0 - 2.0 * self.t)) as f32;
        let (f, t) = (&self.list[self.from], &self.list[self.to]);
        for i in 0..3 {
            self.out[0][i] = f.a[i] + (t.a[i] - f.a[i]) * k;
            self.out[1][i] = f.b[i] + (t.b[i] - f.b[i]) * k;
            self.out[2][i] = f.c[i] + (t.c[i] - f.c[i]) * k;
            self.out[3][i] = f.d[i] + (t.d[i] - f.d[i]) * k;
        }
    }

    pub fn step(&mut self, dt: f64, beat_count: u32, calm: bool) {
        self.since += dt;
        let every_beats = if calm { 64 } else { 24 };
        let every_sec = if calm { 60.0 } else { 25.0 };
        if self.t >= 1.0
            && (beat_count.saturating_sub(self.beats_at_change) >= every_beats
                || self.since >= every_sec)
        {
            self.beats_at_change = beat_count;
            self.since = 0.0;
            self.from = self.to;
            for _ in 0..8 {
                if self.to != self.from {
                    break;
                }
                self.to = self.rng.below(self.list.len());
            }
            self.t = 0.0;
        }
        if self.t < 1.0 {
            self.t = (self.t + dt / if calm { 6.0 } else { 2.5 }).min(1.0);
            self.blend();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ids(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    // Was: WittyVisualizer qt/tests/tst_visualizer.cpp:everyEffectIsListedAndDifferent, tests/format.test.mjs: every built-in effect reads, and they are all different
    #[test]
    fn every_effect_is_listed_and_different() {
        let all = builtin_infos();
        assert!(all.len() >= 12);
        assert_eq!(all.len(), FILES.len(), "every file reads");
        let mut seen = std::collections::HashSet::new();
        for e in &all {
            assert!(!e.id.is_empty() && !e.name.is_empty() && !e.description.is_empty());
            assert!(seen.insert(e.id.clone()), "{} twice", e.id);
        }
        let names: std::collections::HashSet<_> = all.iter().map(|e| e.name.clone()).collect();
        assert_eq!(names.len(), all.len(), "names differ too");
        assert!(builtin_palettes().len() >= 4);
    }

    // Was: tests/format.test.mjs: a calm mode has effects to show
    #[test]
    fn a_calm_mode_has_effects_to_show() {
        assert!(builtin_infos().iter().filter(|e| e.gentle).count() >= 6);
    }

    #[test]
    fn effects_with_geometry_say_how_many_quads() {
        let all = builtin_infos();
        let quads = |id: &str| all.iter().find(|e| e.id == id).unwrap().quads;
        assert_eq!(quads("embers"), 1800);
        assert_eq!(quads("skyline"), 0);
        assert!(all.iter().any(|e| e.feedback));
    }

    #[test]
    fn bad_descriptions_are_turned_away() {
        assert!(parse_effect("vec4 effect(vec2 uv) { return vec4(0.0); }").is_none());
        assert!(
            parse_effect("/*wittyvisualizer\n{\"format\": 2, \"id\": \"x\", \"name\": \"X\"}\n*/")
                .is_none()
        );
        assert!(
            parse_effect(
                "/*wittyvisualizer\n{\"format\": 1, \"id\": \"../x\", \"name\": \"X\"}\n*/"
            )
            .is_none()
        );
        assert!(parse_effect("/*wittyvisualizer\nnot json\n*/").is_none());
        let ok = parse_effect("/*wittyvisualizer\n{\"format\": 1, \"id\": \"x\", \"name\": \"X\", \"motion\": \"gentle\"}\n*/").unwrap();
        assert!(ok.gentle && ok.cost == 2);
    }

    // Was: tests/engine.test.mjs: random order plays everything before anything comes round again, and never twice running
    #[test]
    fn random_order_plays_everything_before_anything_comes_round_again() {
        let list = ids(&["a", "b", "c", "d", "e"]);
        let mut c = Cycle::new(1);
        let mut last = String::new();
        for _ in 0..40 {
            let mut seen = std::collections::HashSet::new();
            for _ in 0..list.len() - 1 {
                let n = c.next(&list, true);
                assert_ne!(n, last);
                assert!(seen.insert(n.clone()));
                last = n;
            }
        }
    }

    // Was: tests/engine.test.mjs: in order it goes round, and previous really goes back
    #[test]
    fn in_order_it_goes_round_and_previous_really_goes_back() {
        let list = ids(&["a", "b", "c", "d", "e"]);
        let mut c = Cycle::new(1);
        assert_eq!(
            [
                c.next(&list, false),
                c.next(&list, false),
                c.next(&list, false)
            ],
            ["a", "b", "c"]
        );
        assert_eq!(c.previous(&list, false), "b");
        let mut r = Cycle::new(1);
        let (first, second) = (r.next(&list, true), r.next(&list, true));
        assert_ne!(first, second);
        assert_eq!(r.previous(&list, true), first);
        assert_eq!(r.next(&list, true), second, "and forward again returns");
    }

    // Was: tests/engine.test.mjs: a list that shrinks or has one thing in it is fine
    #[test]
    fn a_list_that_shrinks_or_has_one_thing_in_it_is_fine() {
        let mut c = Cycle::new(1);
        let only = ids(&["only"]);
        assert_eq!(c.next(&only, true), "only");
        assert_eq!(c.next(&only, true), "only");
        assert_eq!(c.previous(&only, true), "only");
        assert_eq!(c.next(&[], true), "only");
    }

    fn item(id: &str, gentle: bool, cost: u32) -> EffectInfo {
        EffectInfo {
            id: id.into(),
            name: id.into(),
            gentle,
            cost,
            ..Default::default()
        }
    }

    // Was: tests/engine.test.mjs: calm mode, favourites and a weak machine each narrow the running
    #[test]
    fn calm_mode_favourites_and_a_weak_machine_each_narrow_the_running() {
        let items = vec![
            item("gentle1", true, 1),
            item("gentle2", true, 3),
            item("lively1", false, 1),
            item("lively2", false, 2),
        ];
        let none = Settings::default();
        assert_eq!(
            eligible(&items, &none, false, false),
            ids(&["gentle1", "gentle2", "lively1", "lively2"])
        );
        assert_eq!(
            eligible(&items, &none, true, false),
            ids(&["gentle1", "gentle2"])
        );
        assert_eq!(
            eligible(&items, &none, false, true),
            ids(&["gentle1", "lively1", "lively2"])
        );
        let fav = Settings {
            favourites: ids(&["lively2"]),
            favourites_only: true,
            ..Default::default()
        };
        assert_eq!(eligible(&items, &fav, false, false), ids(&["lively2"]));
        // A choice that leaves nothing is not taken literally.
        assert_eq!(
            eligible(&items, &fav, true, false),
            ids(&["gentle1", "gentle2"])
        );
        let empty = Settings {
            favourites_only: true,
            ..Default::default()
        };
        assert_eq!(eligible(&items, &empty, false, false).len(), 4);
    }

    // Was: tests/engine.test.mjs: resolution falls under load, frames fall only when that is not enough, and it recovers (and tst_visualizer.cpp:cycleAndBudget)
    #[test]
    fn resolution_falls_under_load_frames_fall_only_when_that_is_not_enough_and_it_recovers() {
        let mut b = Budget::new(1.0, 0.25, 1.0);
        let mut changed = 0;
        for _ in 0..400 {
            if b.frame(1.0 / 15.0) {
                changed += 1;
            }
        }
        assert!(changed > 0);
        assert_eq!(b.scale, 0.25, "all the way down");
        assert_eq!(b.frame_gap, 1.0 / 30.0, "then fewer frames");
        let mut up = Budget::new(0.5, 0.25, 1.0);
        for _ in 0..3600 {
            up.frame(1.0 / 60.0);
        }
        assert_eq!(up.scale, 1.0, "back up on a fast machine");
        let mut fine = Budget::new(1.0, 0.25, 1.0);
        for _ in 0..1800 {
            assert!(!fine.frame(1.0 / 60.0), "and left alone at full speed");
        }
    }

    // Was: tests/engine.test.mjs: aiming at thirty frames a second, on purpose, is not taken for being slow
    #[test]
    fn aiming_at_thirty_frames_a_second_on_purpose_is_not_taken_for_being_slow() {
        let mut b = Budget::new(0.33, 0.2, 1.0);
        b.frame_gap = 1.0 / 30.0;
        for _ in 0..30 * 90 {
            b.frame(1.0 / 30.0);
        }
        assert_eq!(b.scale, 1.0, "it can use more pixels when there is time");
        let mut held = Budget::new(0.33, 0.2, 1.0);
        held.frame_gap = 1.0 / 30.0;
        for _ in 0..400 {
            held.frame(1.0 / 20.0);
        }
        assert_eq!(held.scale, 0.2, "and fewer when there is not");
    }

    // Was: tests/engine.test.mjs: it stops trying for more pixels when they keep failing
    #[test]
    fn it_stops_trying_for_more_pixels_when_they_keep_failing() {
        let mut b = Budget::new(0.5, 0.25, 1.0);
        let limit = b.scale;
        let mut changes = 0;
        for _ in 0..60 * 300 {
            let dt = if b.scale > limit + 1e-6 {
                1.0 / 40.0
            } else {
                1.0 / 60.0
            };
            if b.frame(dt) {
                changes += 1;
            }
        }
        assert!(
            changes < 16,
            "changed resolution {changes} times in five minutes"
        );
    }

    // Was: tests/engine.test.mjs: a chosen resolution stays, and a long pause is not taken for slowness
    #[test]
    fn a_chosen_resolution_stays_and_a_long_pause_is_not_taken_for_slowness() {
        let mut b = Budget::new(0.5, 0.5, 0.5);
        for _ in 0..200 {
            b.frame(1.0 / 15.0);
        }
        assert_eq!(b.scale, 0.5);
        let mut p = Budget::new(1.0, 0.25, 1.0);
        for _ in 0..100 {
            p.frame(1.0 / 60.0);
        }
        assert!(!p.frame(5.0));
        assert_eq!(p.scale, 1.0);
    }

    // Was: tst_visualizer.cpp:settingsSurviveBadValues, tests/engine.test.mjs: settings from anywhere are made safe
    #[test]
    fn settings_survive_bad_values() {
        assert_eq!(Settings::from_json("null"), Settings::default());
        assert_eq!(Settings::from_json("\"x\""), Settings::default());
        assert_eq!(Settings::from_json("{not json"), Settings::default());
        let s = Settings::from_json(&format!(
            r#"{{"effect":"{}","cycle_sec":7,"favourites":{},"intensity":90,"sensitivity":-4,"calm":5,"scale":0.2,"on":true}}"#,
            "x".repeat(99),
            format_args!("[{}]", vec!["\"a\""; 500].join(","))
        ));
        assert_eq!(s.effect.len(), 40);
        assert_eq!(s.cycle_sec, 0);
        assert_eq!(s.favourites.len(), 64);
        assert_eq!(s.intensity, 1.5);
        assert_eq!(s.sensitivity, 0.25);
        assert_eq!(s.calm, 1);
        assert_eq!(s.scale, 0.0);
        let d = Settings::default();
        assert!(!d.on, "off until someone turns it on");
        assert!(!d.notice, "and the notice comes first");
        let nan = Settings {
            intensity: f64::NAN,
            ..Default::default()
        }
        .normalize();
        assert_eq!(nan.intensity, 1.0);
        let round = Settings::from_json(
            &Settings {
                favourites: ids(&["a"]),
                intensity: 0.7,
                ..Default::default()
            }
            .to_json(),
        );
        assert_eq!(round.favourites, ids(&["a"]));
        assert_eq!(round.intensity, 0.7);
    }

    // Was: tests/engine.test.mjs: colours move with the beats, slowly, and stay in range
    #[test]
    fn colours_move_with_the_beats_slowly_and_stay_in_range() {
        let list = vec![
            PaletteDef {
                id: "x".into(),
                a: [0.0; 3],
                b: [1.0; 3],
                c: [1.0; 3],
                d: [0.0; 3],
            },
            PaletteDef {
                id: "y".into(),
                a: [1.0; 3],
                b: [0.0; 3],
                c: [1.0; 3],
                d: [1.0; 3],
            },
        ];
        let mut p = Palettes::new(list, 5);
        let start = p.out[0][0];
        p.step(1.0 / 60.0, 24, false);
        assert!((p.out[0][0] - start).abs() < 0.01, "a change begins gently");
        for _ in 0..300 {
            p.step(1.0 / 60.0, 24, false);
        }
        assert_ne!(p.out[0][0], start);
    }
}
