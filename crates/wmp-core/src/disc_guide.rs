//! The disc engine's guide to an open disc, as the helper sends it with "open": which title (DVD) or
//! playlist (Blu-ray) it picked as the film, why, how sure it is, and what else there is to choose.

use crate::say;
use crate::words::tr;
use serde_json::Value;

use crate::theme::json_int;
use crate::video::format_time;

/// Lists longer than this are cut: a guide is a menu, not a catalogue.
pub const MAX_CHOICES: usize = 100;
pub const MAX_NOTES: usize = 16;

/// One thing the viewer can ask the engine to play, by its id.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct DiscChoice {
    pub id: String,
    /// feature, version, episode, playAll or title
    pub kind: String,
    pub label: String,
    pub detail: String,
    /// The title or playlist that plays it.
    pub title: i32,
    /// All of them, when a disc cuts one film into several titles.
    pub titles: Vec<i32>,
    pub duration: f64,
    pub chapters: i32,
    /// Where it begins inside its title.
    pub start_sec: f64,
    /// The version that is the film as picked.
    pub main: bool,
    pub one_stream: bool,
    pub source: String,
}

impl DiscChoice {
    pub fn valid(&self) -> bool {
        !self.id.is_empty()
    }

    /// "Episode 3, 21:36 (in title 1, from 0:43:30)": a line for a menu, with `&` doubled as a menu
    /// reads it as the mark of a shortcut key.
    pub fn menu_text(&self) -> String {
        self.menu_label().replace('&', "&&")
    }

    /// The same line with nothing doubled, for a menu that has no shortcut keys.
    pub fn menu_label(&self) -> String {
        let mut text = self.label.clone();
        if self.duration > 0.0 {
            text.push_str(&format!(", {}", format_time(self.duration)));
        }
        if self.main {
            text.push_str(tr(" (main feature)"));
        } else if !self.detail.is_empty() {
            text.push_str(&format!(" ({})", self.detail));
        }
        text
    }
}

fn s(o: &Value, k: &str) -> String {
    o.get(k).and_then(Value::as_str).unwrap_or("").to_string()
}

fn finite(v: Option<&Value>) -> f64 {
    match v.and_then(Value::as_f64) {
        Some(x) if x.is_finite() && x >= 0.0 => x,
        _ => 0.0,
    }
}

fn choice_from(o: &Value) -> DiscChoice {
    DiscChoice {
        id: s(o, "id"),
        kind: s(o, "kind"),
        label: s(o, "label"),
        detail: s(o, "detail"),
        title: json_int(o.get("title"), 0),
        titles: o
            .get("titles")
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .take(MAX_CHOICES)
                    .map(|v| json_int(Some(v), 0))
                    .collect()
            })
            .unwrap_or_default(),
        duration: finite(o.get("durationSec")),
        chapters: json_int(o.get("chapters"), 0),
        start_sec: finite(o.get("startSec")),
        main: o.get("main").and_then(Value::as_bool).unwrap_or(false),
        one_stream: o.get("oneStream").and_then(Value::as_bool).unwrap_or(false),
        source: s(o, "source"),
    }
}

fn choices_from(v: Option<&Value>) -> Vec<DiscChoice> {
    let mut out = Vec::new();
    for item in v
        .and_then(Value::as_array)
        .map(|a| a.as_slice())
        .unwrap_or(&[])
    {
        if out.len() >= MAX_CHOICES {
            break;
        }
        let c = choice_from(item);
        if c.valid() {
            out.push(c);
        }
    }
    out
}

fn lines_from(v: Option<&Value>) -> Vec<String> {
    let mut out = Vec::new();
    for item in v
        .and_then(Value::as_array)
        .map(|a| a.as_slice())
        .unwrap_or(&[])
    {
        if out.len() >= MAX_NOTES {
            break;
        }
        let t = item.as_str().unwrap_or("").trim();
        if !t.is_empty() {
            out.push(t.to_string());
        }
    }
    out
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct DiscGuide {
    /// The guide as the module sent it: the pages are made from it.
    pub raw: Value,
    /// An older disc module sends none.
    pub present: bool,
    /// dvd or bluray
    pub kind: String,
    pub feature: DiscChoice,
    pub why: String,
    pub reasons: Vec<String>,
    pub confidence: f64,
    /// high, medium or low
    pub level: String,
    pub versions: Vec<DiscChoice>,
    pub episodes: Vec<DiscChoice>,
    pub others: Vec<DiscChoice>,
    pub play_all: DiscChoice,
    pub decoys: i32,
    pub hidden: i32,
    pub warnings: Vec<String>,
    pub repairs: Vec<String>,
    pub repair_count: i32,
    pub padded_sectors: i64,
    pub read_retries: i64,
}

impl DiscGuide {
    /// What a disc module sent. Anything that isn't a non-empty object is "no guide".
    pub fn from_json(o: &Value) -> DiscGuide {
        if !o.as_object().is_some_and(|m| !m.is_empty()) {
            return DiscGuide::default();
        }
        let level = match o.get("level").and_then(Value::as_str) {
            Some("high") => "high",
            Some("medium") => "medium",
            _ => "low",
        };
        let repairs = lines_from(o.get("repairs"));
        let whole = |k: &str| o.get(k).and_then(Value::as_f64).unwrap_or(0.0).max(0.0);
        DiscGuide {
            raw: o.clone(),
            present: true,
            kind: s(o, "kind"),
            feature: choice_from(o.get("feature").unwrap_or(&Value::Null)),
            why: s(o, "why").trim().to_string(),
            reasons: lines_from(o.get("reasons")),
            confidence: o
                .get("confidence")
                .and_then(Value::as_f64)
                .unwrap_or(0.0)
                .clamp(0.0, 1.0),
            level: level.into(),
            versions: choices_from(o.get("versions")),
            episodes: choices_from(o.get("episodes")),
            others: choices_from(o.get("others")),
            play_all: choice_from(o.get("playAll").unwrap_or(&Value::Null)),
            decoys: json_int(o.get("decoys"), 0).max(0),
            hidden: json_int(o.get("hidden"), 0).max(0),
            warnings: lines_from(o.get("warnings")),
            repair_count: (repairs.len() as i32).max(json_int(o.get("repairCount"), 0)),
            repairs,
            padded_sectors: whole("paddedSectors") as i64,
            read_retries: whole("readRetries") as i64,
        }
    }

    /// "title" on a DVD, "playlist" on a Blu-ray.
    pub fn unit(&self) -> &'static str {
        if self.kind == "bluray" {
            tr("playlist")
        } else {
            tr("title")
        }
    }

    /// What a disc's other cuts are called: "Editions" on a Blu-ray, "Versions" on a DVD.
    pub fn versions_name(&self) -> &'static str {
        if self.kind == "bluray" {
            tr("Editions")
        } else {
            tr("Versions")
        }
    }

    /// Whether a title or playlist is one the guide lists by itself, not a decoy or one past its limits.
    pub fn lists(&self, title: i32) -> bool {
        if self.feature.valid()
            && (self.feature.title == title || self.feature.titles.contains(&title))
        {
            return true;
        }
        if self.play_all.valid() && self.play_all.title == title {
            return true;
        }
        [&self.versions, &self.episodes, &self.others]
            .iter()
            .any(|l| l.iter().any(|c| c.title == title))
    }

    /// The choice with this id, or an invalid one.
    pub fn find(&self, id: &str) -> DiscChoice {
        if id.is_empty() {
            return DiscChoice::default();
        }
        if self.feature.id == id {
            return self.feature.clone();
        }
        if self.play_all.id == id {
            return self.play_all.clone();
        }
        [&self.versions, &self.episodes, &self.others]
            .iter()
            .flat_map(|l| l.iter())
            .find(|c| c.id == id)
            .cloned()
            .unwrap_or_default()
    }

    /// What the guide says about a title, for the Titles menu: "trailer", "episode".
    pub fn detail_for(&self, title: i32) -> String {
        if self.feature.valid()
            && self.feature.titles.len() > 1
            && let Some(i) = self.feature.titles.iter().position(|&t| t == title)
        {
            return say!("part {i} of the main feature", i = i + 1);
        }
        self.others
            .iter()
            .find(|c| c.title == title)
            .map(|c| c.detail.clone())
            .unwrap_or_default()
    }

    /// The feature's label with its first letter lower case, as a sentence has it.
    pub fn feature_phrase(&self) -> String {
        lower_first(&self.feature.label)
    }

    /// One line: the pick, its length and how sure. Read out when a disc opens.
    pub fn summary(&self) -> String {
        if !self.present || !self.feature.valid() {
            return String::new();
        }
        let mut t = say!(
            "The main feature is {feature_phrase}, {format_time}.",
            feature_phrase = self.feature_phrase(),
            format_time = format_time(self.feature.duration)
        );
        match self.level.as_str() {
            "high" => t.push_str(tr(" The disc engine is sure of it.")),
            "medium" => t.push_str(tr(" The disc engine is fairly sure of it.")),
            _ => t.push_str(&say!(
                " The disc engine isn't sure of it: see Disc, Why this {unit}.",
                unit = self.unit()
            )),
        }
        t
    }
}

pub(crate) fn lower_first(s: &str) -> String {
    let mut c = s.chars();
    match c.next() {
        Some(f) => f.to_lowercase().collect::<String>() + c.as_str(),
        None => String::new(),
    }
}

pub(crate) fn upper_first(s: &str) -> String {
    let mut c = s.chars();
    match c.next() {
        Some(f) => f.to_uppercase().collect::<String>() + c.as_str(),
        None => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    // Was: tests/tst_core.cpp:discGuideReads
    #[test]
    fn disc_guide_reads() {
        let json: Value = serde_json::from_str(r#"{"kind":"dvd",
        "feature":{"id":"feature","kind":"feature","label":"Titles 7, 3, 9, 2","detail":"one film in 4 titles","title":7,"titles":[7,3,9,2],"durationSec":7200,"chapters":30,"source":"chain","oneStream":true},
        "why":"Title 7 is the main feature because the disc starts it by itself.",
        "reasons":["The feature runs through 4 titles (7, 3, 9, 2)."],
        "confidence":0.99,"level":"high",
        "versions":[{"id":"cut:1","kind":"version","label":"Shorter cut (title 1)","title":1,"durationSec":3600}],
        "episodes":[{"id":"episode:1","kind":"episode","label":"Episode 1","detail":"in title 5, from 0:00:00","title":5,"durationSec":1296},
                    {"id":"episode:2","kind":"episode","label":"Episode 2","detail":"in title 5, from 0:21:36","title":5,"durationSec":1314,"startSec":1296,"chapter":7}],
        "playAll":{"id":"playall","kind":"playAll","label":"Play all","title":5,"durationSec":8046},
        "others":[{"id":"title:6","kind":"title","label":"Title 6","detail":"trailer","title":6,"durationSec":150}],
        "decoys":9,"hidden":9,
        "warnings":["This disc has 9 decoy titles."],
        "repairs":["VTS 1: the cell table was mended from the backup."],"repairCount":3,
        "paddedSectors":2,"readRetries":5}"#).unwrap();
        let g = DiscGuide::from_json(&json);
        assert!(g.present && g.feature.valid());
        assert_eq!(g.feature.titles, [7, 3, 9, 2]);
        assert_eq!(g.unit(), "title");
        assert_eq!(g.versions_name(), "Versions");
        assert_eq!(
            g.summary(),
            "The main feature is titles 7, 3, 9, 2, 2:00:00. The disc engine is sure of it."
        );
        // What the menus say.
        assert_eq!(g.versions[0].menu_text(), "Shorter cut (title 1), 1:00:00");
        assert_eq!(
            g.episodes[1].menu_text(),
            "Episode 2, 21:54 (in title 5, from 0:21:36)"
        );
        assert_eq!(g.episodes[1].start_sec, 1296.0);
        assert_eq!(g.play_all.menu_text(), "Play all, 2:14:06");
        // Which titles it lists by themselves: the film's parts, the cut, the play-all, the trailer.
        for t in [7, 3, 9, 2, 1, 5, 6] {
            assert!(g.lists(t), "{t}");
        }
        assert!(!g.lists(4) && !g.lists(0));
        assert_eq!(g.detail_for(9), "part 3 of the main feature");
        assert_eq!(g.detail_for(6), "trailer");
        assert!(g.detail_for(4).is_empty());
        assert_eq!(
            (g.decoys, g.repair_count, g.padded_sectors, g.read_retries),
            (9, 3, 2, 5)
        );
        // A Blu-ray's words.
        let bd = DiscGuide::from_json(&serde_json::from_str(r#"{"kind":"bluray","level":"medium","confidence":0.7,
        "feature":{"id":"feature","kind":"feature","label":"Playlist 00100","title":100,"durationSec":6084.7,"chapters":11},
        "versions":[{"id":"edition:101","kind":"version","label":"Longest cut","detail":"playlist 00101","title":101,"durationSec":6804},
                    {"id":"edition:100","kind":"version","label":"Shortest cut","detail":"playlist 00100","title":100,"durationSec":6084,"main":true}],
        "repairs":["Clip 00003 is shorter than its information says."]}"#).unwrap());
        assert_eq!(bd.unit(), "playlist");
        assert_eq!(bd.versions_name(), "Editions");
        assert_eq!(
            bd.versions[1].menu_text(),
            "Shortest cut, 1:41:24 (main feature)"
        );
        assert_eq!(
            bd.versions[0].menu_text(),
            "Longest cut, 1:53:24 (playlist 00101)"
        );
        assert_eq!(
            bd.summary(),
            "The main feature is playlist 00100, 1:41:24. The disc engine is fairly sure of it."
        );
        assert_eq!(g.find("episode:2").title, 5);
        assert!(!g.find("nope").valid() && !g.find("").valid());
    }

    // Was: tests/tst_core.cpp:discGuideDoubtsWhatIsOdd
    // A guide is what a disc module sent: an older module sends none, and a damaged one may send anything.
    #[test]
    fn disc_guide_doubts_what_is_odd() {
        let none = DiscGuide::from_json(&json!({}));
        assert!(!none.present && none.summary().is_empty() && !none.lists(1));

        let mut many: Vec<Value> = (0..5000).map(|i| json!({"id": format!("title:{i}"), "label": format!("Title {i}"), "title": i, "durationSec": 60})).collect();
        many.push(json!({"label": "no id"}));
        many.push(json!("not an object"));
        let notes: Vec<Value> = (0..500).map(|i| json!(format!("note {i}"))).collect();
        let g = DiscGuide::from_json(
            &json!({"kind": "dvd", "level": "certain", "confidence": 7, "others": many, "episodes": 12, "warnings": notes,
            "reasons": "one", "feature": {"id": "feature", "label": "Title 1 & more", "title": 1, "durationSec": -5}, "decoys": -3, "paddedSectors": -1}),
        );
        assert!(g.present);
        assert_eq!(g.others.len(), MAX_CHOICES);
        assert!(g.episodes.is_empty() && g.reasons.is_empty());
        assert_eq!(g.warnings.len(), MAX_NOTES);
        assert_eq!(g.level, "low");
        assert_eq!(g.confidence, 1.0);
        assert_eq!(g.feature.duration, 0.0);
        assert_eq!(g.decoys, 0);
        assert_eq!(g.padded_sectors, 0);
        // A name with "&" in it isn't a shortcut key.
        assert_eq!(g.feature.menu_text(), "Title 1 && more");
        assert!(g.summary().contains("isn't sure"));
        // A feature that names nothing is no feature.
        let blank = DiscGuide::from_json(&json!({"kind": "bluray", "feature": {"title": 3}}));
        assert!(blank.present && !blank.feature.valid() && blank.summary().is_empty());
    }
}
