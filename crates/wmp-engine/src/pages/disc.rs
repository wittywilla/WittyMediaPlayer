//! A disc's guide, why a title was picked, and how the disc reads.

use serde::{Deserialize, Serialize};
use wmp_core::say;
use wmp_core::words::tr;

use super::sdui::Node;
use super::*;

/// The open disc as the window knows it.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Disc {
    /// `dvd` or `bluray`.
    pub kind: String,
    /// The disc's name.
    pub label: String,
    /// The disc module's answer, none from a module that predates it.
    pub guide: Option<Guide>,
    /// The id of the choice the viewer made the main feature, empty for the engine's pick.
    pub chosen: String,
    /// The title or playlist playing now, 0 when none.
    #[serde(rename = "playingTitle")]
    pub playing_title: i64,
}

/// One thing the viewer can ask the engine to play.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Choice {
    /// Asked for by this.
    pub id: String,
    /// `feature`, `version`, `episode`, `playAll` or `title`.
    pub kind: String,
    /// Its name.
    pub label: String,
    /// More about it.
    pub detail: String,
    /// The title that plays it.
    pub title: i64,
    /// All the titles, when the disc cuts a film into several.
    pub titles: Vec<i64>,
    /// How long it is.
    #[serde(rename = "durationSec")]
    pub duration_sec: f64,
    /// How many chapters.
    pub chapters: i64,
    /// Where it begins inside its title.
    #[serde(rename = "startSec")]
    pub start_sec: f64,
    /// The engine's pick.
    pub main: bool,
    /// Plays as one stream.
    #[serde(rename = "oneStream")]
    pub one_stream: bool,
    /// How a feature was found.
    pub source: String,
}

/// What WittyDVD and WittyBluray say about a disc: the same shape from both.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Guide {
    /// The film the engine picked.
    pub feature: Choice,
    /// One sentence on why.
    pub why: String,
    /// What else was decided.
    pub reasons: Vec<String>,
    /// How sure, 0 to 1.
    pub confidence: f64,
    /// `high`, `medium` or `low`.
    pub level: String,
    /// Other ways to see the feature.
    pub versions: Vec<Choice>,
    /// A TV disc's episodes.
    pub episodes: Vec<Choice>,
    /// The title that plays the episodes one after another.
    #[serde(rename = "playAll")]
    pub play_all: Choice,
    /// Other titles.
    pub others: Vec<Choice>,
    /// Decoy titles left out.
    pub decoys: i64,
    /// Titles that aren't listed.
    pub hidden: i64,
    /// The engine's notes for people.
    pub warnings: Vec<String>,
    /// Where the disc's tables disagreed.
    pub repairs: Vec<String>,
    /// How many such places there were in all.
    #[serde(rename = "repairCount")]
    pub repair_count: i64,
    /// Sectors taken as empty.
    #[serde(rename = "paddedSectors")]
    pub padded_sectors: i64,
    /// Reads tried again.
    #[serde(rename = "readRetries")]
    pub read_retries: i64,
}

/// A guide is a menu, not a catalogue: lists are cut.
pub(crate) const MAX_CHOICES: usize = 100;
/// The most notes of each kind.
pub(crate) const MAX_NOTES: usize = 16;

impl Guide {
    /// Cuts and tidies what a module sent: no choice without an id, no empty note, a confidence from 0 to 1.
    pub fn clean(&mut self) {
        fn cut(c: &mut Vec<Choice>) {
            c.retain(|x| !x.id.is_empty());
            c.truncate(MAX_CHOICES);
        }
        fn lines(l: &mut Vec<String>) {
            *l = l
                .iter()
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .take(MAX_NOTES)
                .collect();
        }
        cut(&mut self.versions);
        cut(&mut self.episodes);
        cut(&mut self.others);
        lines(&mut self.reasons);
        lines(&mut self.warnings);
        lines(&mut self.repairs);
        if self.confidence < 0.0 || self.confidence.is_nan() {
            self.confidence = 0.0;
        }
        if self.confidence > 1.0 {
            self.confidence = 1.0;
        }
        if self.level != "high" && self.level != "medium" {
            self.level = "low".into();
        }
        self.decoys = self.decoys.max(0);
        self.hidden = self.hidden.max(0);
        self.repair_count = self.repair_count.max(self.repairs.len() as i64);
        self.padded_sectors = self.padded_sectors.max(0);
        self.read_retries = self.read_retries.max(0);
        for c in [&mut self.feature, &mut self.play_all] {
            if c.duration_sec.is_nan() || c.duration_sec < 0.0 {
                c.duration_sec = 0.0;
            }
        }
    }
}

impl Disc {
    fn unit(&self) -> &'static str {
        if self.kind == "bluray" {
            "playlist"
        } else {
            "title"
        }
    }

    fn versions_name(&self) -> &'static str {
        if self.kind == "bluray" {
            tr("Editions")
        } else {
            tr("Versions")
        }
    }
}

/// `h:mm:ss`, or `m:ss` under an hour.
pub fn format_time(sec: f64) -> String {
    let sec = if sec.is_nan() || sec < 0.0 { 0.0 } else { sec };
    let s = sec as i64;
    if s >= 3600 {
        format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
    } else {
        format!("{}:{:02}", s / 60, s % 60)
    }
}

fn counted(n: i64, one: &str, many: &str) -> String {
    if n == 1 {
        format!("1 {one}")
    } else {
        format!("{n} {many}")
    }
}

fn lower_first(s: &str) -> String {
    let mut c = s.chars();
    match c.next() {
        // Go lowers the first byte only; the same for the ASCII a label starts with.
        Some(f) if f.is_ascii() => f.to_ascii_lowercase().to_string() + c.as_str(),
        _ => s.to_string(),
    }
}

fn choice_detail(c: &Choice) -> (String, String) {
    let mut sub = c.detail.clone();
    if c.main {
        sub = tr("main feature").into();
        if !c.detail.is_empty() {
            sub.push_str(", ");
            sub.push_str(&c.detail);
        }
    }
    let trailing = if c.duration_sec > 0.0 {
        format_time(c.duration_sec)
    } else {
        String::new()
    };
    (sub, trailing)
}

fn tone_of(level: &str) -> &'static str {
    match level {
        "high" => "success",
        "medium" => "info",
        _ => "warning",
    }
}

impl Builder {
    /// The open disc, its guide cleaned.
    fn disc(&self) -> Result<Disc, PageError> {
        let mut d = self.st().disc.clone().ok_or(PageError::NoDisc)?;
        if let Some(g) = d.guide.as_mut() {
            g.clean();
        }
        Ok(d)
    }

    /// The disc's guide: the film as picked, and the other things to play.
    pub(super) fn disc_page(&mut self) -> Result<(), PageError> {
        let d = self.disc()?;
        let name = if d.label.is_empty() {
            tr("This disc")
        } else {
            &d.label
        };
        self.page(name, "disc");
        let Some(g) = d.guide.as_ref() else {
            self.add(notice("no-guide", "info", "", tr("This disc's module is from before it could say which title is the film. A newer one may be in Settings, Disc modules.")));
            self.add(dock(
                "dock",
                &["select", "back"],
                vec![button(
                    "dock-modules",
                    tr("Disc modules"),
                    "ghost",
                    Some(navigate(&format!("/page/{PAGE_MODULES}"))),
                )],
            ));
            return Ok(());
        };
        if g.feature.id.is_empty() {
            self.add(notice(
                "no-feature",
                "warning",
                "",
                tr("The disc engine found nothing on this disc that could be its main feature."),
            ));
        } else {
            self.add(notice("summary", tone_of(&g.level), "", &summary(&d, g)));
            let (sub, trailing) = choice_detail(&g.feature);
            let mut rows = vec![item(
                "feature",
                &g.feature.label,
                &sub,
                &trailing,
                "play",
                Some(command("app.disc.choose", &g.feature.id, None)),
            )];
            if d.playing_title != 0
                && !g.feature.titles.contains(&d.playing_title)
                && g.feature.title != d.playing_title
            {
                rows.push(item(
                    "make-main",
                    &say!(
                        "Play {unit} {playing_title} as the main feature from now on",
                        unit = d.unit(),
                        playing_title = d.playing_title
                    ),
                    "",
                    "",
                    "star",
                    Some(command("app.disc.makeMain", "", None)),
                ));
            }
            if !d.chosen.is_empty() {
                rows.push(item(
                    "forget-main",
                    tr("Forget your main feature for this disc"),
                    tr("The engine's pick plays again"),
                    "",
                    "undo",
                    Some(command("app.disc.forget", "", None)),
                ));
            }
            self.add(list("main", tr("Main feature"), rows));
        }
        if !g.versions.is_empty() {
            self.add(choices("versions", d.versions_name(), &g.versions));
        }
        if !g.episodes.is_empty() {
            let mut all = Vec::new();
            if !g.play_all.id.is_empty() {
                let mut pa = g.play_all.clone();
                if pa.label.is_empty() {
                    pa.label = tr("Play all").into();
                }
                all.push(pa);
            }
            all.extend(g.episodes.iter().cloned());
            self.add(choices("episodes", tr("Episodes"), &all));
        }
        if !g.others.is_empty() {
            self.add(choices("titles", tr("More titles"), &g.others));
        }
        self.add(dock(
            "dock",
            &["select", "back"],
            vec![
                button(
                    "dock-why",
                    &say!("Why this {unit}", unit = d.unit()),
                    "ghost",
                    Some(navigate(&format!("/page/{PAGE_WHY}"))),
                ),
                button(
                    "dock-health",
                    tr("Disc health"),
                    "ghost",
                    Some(navigate(&format!("/page/{PAGE_DIAGNOSIS}"))),
                ),
            ],
        ));
        Ok(())
    }

    /// The whole answer to "why this title", in lines a person can read.
    pub(super) fn why(&mut self) -> Result<(), PageError> {
        let d = self.disc()?;
        self.page(&say!("Why this {unit}", unit = d.unit()), "info");
        let Some(g) = d.guide.as_ref() else {
            self.add(notice("old", "info", "", tr("This disc's module is from before it could say why it picks a title. A newer one may be in Settings, Disc modules.")));
            return Ok(());
        };
        if g.feature.id.is_empty() {
            self.add(notice(
                "none",
                "warning",
                "",
                tr("The disc engine found nothing on this disc that could be its main feature."),
            ));
            return Ok(());
        }
        let why = if g.why.trim().is_empty() {
            say!(
                "{label} was picked as the main feature.",
                label = g.feature.label
            )
        } else {
            g.why.clone()
        };
        self.add(text("pick", &why, "title"));
        self.add(notice(
            "sure",
            tone_of(&g.level),
            tr("How sure"),
            &format!("{} ({}%).", g.level, (g.confidence * 100.0).round() as i64),
        ));
        let mut length = say!(
            "Length: {format_time}",
            format_time = format_time(g.feature.duration_sec)
        );
        if g.feature.chapters > 0 {
            length.push_str(", ");
            length.push_str(&counted(g.feature.chapters, "chapter", "chapters"));
        }
        self.add(para("length", &format!("{length}.")));
        let n = g.feature.titles.len();
        if n > 1 {
            let nums = g
                .feature
                .titles
                .iter()
                .map(i64::to_string)
                .collect::<Vec<_>>()
                .join(", ");
            let line = if g.feature.one_stream {
                say!(
                    "The disc cuts the film into {n} titles ({nums}). They play here as one film, in the disc's order.",
                    n,
                    nums
                )
            } else {
                say!(
                    "The disc cuts the film into {n} titles ({nums}), and its own program plays them one after another.",
                    n,
                    nums
                )
            };
            self.add(para("parts", &line));
        } else if g.feature.source == "commands" {
            self.add(para("parts", tr("The film is put together by the disc's own commands, and plays here in that order.")));
        }
        if !g.reasons.is_empty() {
            let rows = g
                .reasons
                .iter()
                .enumerate()
                .map(|(i, r)| item(&format!("reason-{i}"), r, "", "", "", None))
                .collect();
            self.add(list("reasons", tr("What the engine noticed"), rows));
        }
        for (i, w) in g.warnings.iter().enumerate() {
            self.add(notice(&format!("warn-{i}"), "warning", "", w));
        }
        self.add(caption("never", tr("This comes from reading the disc's index, never from unlocking anything: a copy-protected disc is refused.")));
        self.add(dock(
            "dock",
            &["back"],
            vec![
                button(
                    "dock-health",
                    tr("Disc health"),
                    "ghost",
                    Some(navigate(&format!("/page/{PAGE_DIAGNOSIS}"))),
                ),
                button(
                    "dock-disc",
                    tr("This disc"),
                    "ghost",
                    Some(navigate(&format!("/page/{PAGE_DISC}"))),
                ),
            ],
        ));
        Ok(())
    }

    /// How the reading of the disc has gone: what was left out, mended or unreadable.
    pub(super) fn diagnosis(&mut self) -> Result<(), PageError> {
        let d = self.disc()?;
        self.page(tr("Disc health"), "heart");
        let Some(g) = d.guide.as_ref() else {
            self.add(notice("old", "info", "", tr("This disc's module is from before it reported how the disc reads. A newer one may be in Settings, Disc modules.")));
            return Ok(());
        };
        let clean = g.decoys == 0
            && g.repair_count == 0
            && g.padded_sectors == 0
            && g.read_retries == 0
            && g.warnings.is_empty();
        if clean {
            self.add(notice(
                "fine",
                "success",
                "",
                tr("Nothing needed mending, and every sector read so far was read."),
            ));
        }
        let unit = d.unit();
        let rows = vec![
            item(
                "decoys",
                &say!("Decoy {unit}s left out of the menus", unit),
                tr("Settings, More titles still lists them"),
                &g.decoys.to_string(),
                "",
                None,
            ),
            item(
                "hidden",
                &say!("Hidden {unit}s", unit),
                tr("Not offered because they are too short, repeated or past the disc's limits"),
                &g.hidden.to_string(),
                "",
                None,
            ),
            item(
                "repairs",
                tr("Places the disc's index disagreed with itself"),
                "",
                &g.repair_count.to_string(),
                "",
                None,
            ),
            item(
                "padded",
                tr("Sectors that couldn't be read and were taken as empty"),
                tr("So far"),
                &g.padded_sectors.to_string(),
                "",
                None,
            ),
            item(
                "retries",
                tr("Reads that had to be tried again"),
                tr("So far"),
                &g.read_retries.to_string(),
                "",
                None,
            ),
        ];
        self.add(list("facts", tr("What the engine found"), rows));
        if g.repair_count > 0 {
            let head = if d.kind == "bluray" {
                say!(
                    "The disc's playlists, clip information and stream files disagree in {counted}.",
                    counted = counted(g.repair_count, "place", "places")
                )
            } else {
                say!(
                    "The disc's tables disagreed in {counted}.",
                    counted = counted(g.repair_count, "place", "places")
                )
            };
            let mut rr: Vec<Node> = g
                .repairs
                .iter()
                .take(4)
                .enumerate()
                .map(|(i, r)| item(&format!("repair-{i}"), r, "", "", "", None))
                .collect();
            let more = g.repair_count - rr.len() as i64;
            if more > 0 {
                rr.push(item(
                    "repair-more",
                    &say!("and {more} more", more),
                    "",
                    "",
                    "",
                    None,
                ));
            }
            self.add(list("repairs-list", &head, rr));
        }
        for (i, w) in g.warnings.iter().enumerate() {
            self.add(notice(&format!("warn-{i}"), "warning", "", w));
        }
        self.add(dock(
            "dock",
            &["back"],
            vec![
                button(
                    "dock-why",
                    &say!("Why this {unit}", unit),
                    "ghost",
                    Some(navigate(&format!("/page/{PAGE_WHY}"))),
                ),
                button(
                    "dock-disc",
                    tr("This disc"),
                    "ghost",
                    Some(navigate(&format!("/page/{PAGE_DISC}"))),
                ),
            ],
        ));
        Ok(())
    }
}

fn summary(d: &Disc, g: &Guide) -> String {
    let s = say!(
        "The main feature is {lower_first}, {format_time}.",
        lower_first = lower_first(&g.feature.label),
        format_time = format_time(g.feature.duration_sec)
    );
    match g.level.as_str() {
        "high" => s + tr(" The disc engine is sure of it."),
        "medium" => s + tr(" The disc engine is fairly sure of it."),
        _ => {
            s + &say!(
                " The disc engine isn't sure of it: see Why this {unit}.",
                unit = d.unit()
            )
        }
    }
}

fn choices(id: &str, title: &str, cs: &[Choice]) -> Node {
    let rows = cs
        .iter()
        .enumerate()
        .map(|(i, c)| {
            let (mut sub, trailing) = choice_detail(c);
            if c.start_sec > 0.0 {
                sub = say!(
                    "{sub} from {format_time}",
                    sub,
                    format_time = format_time(c.start_sec)
                )
                .trim_start_matches([',', ' '])
                .to_string();
            }
            item(
                &format!("{id}-{i}"),
                &c.label,
                &sub,
                &trailing,
                "play",
                Some(command("app.disc.choose", &c.id, None)),
            )
        })
        .collect();
    list(id, title, rows)
}
