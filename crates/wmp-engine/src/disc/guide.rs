//! The engine's guide to a disc, the shape WittyDVD and WittyBluray both answer: the title or playlist picked as the
//! film, why, how sure, and what else the viewer can choose.

use serde::{Deserialize, Serialize};

fn is_false(b: &bool) -> bool {
    !*b
}
fn is_zero(n: &i64) -> bool {
    *n == 0
}
fn is_zero_f(n: &f64) -> bool {
    *n == 0.0
}

/// One thing a viewer can ask for by its id.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct GuideChoice {
    /// What it is asked for by.
    pub id: String,
    /// `feature`, `version`, `episode`, `playAll` or `title`.
    pub kind: String,
    /// Its name.
    pub label: String,
    /// More about it.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub detail: String,
    /// The title that plays it.
    pub title: i64,
    /// All the titles, in order, when the disc cuts a film into several.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub titles: Vec<i64>,
    /// How long it is.
    #[serde(rename = "durationSec")]
    pub duration: f64,
    /// How many chapters.
    #[serde(skip_serializing_if = "is_zero")]
    pub chapters: i64,
    /// Where it begins inside its title: an episode of a title that plays them all.
    #[serde(rename = "startSec", skip_serializing_if = "is_zero_f")]
    pub start_sec: f64,
    /// The chapter that is.
    #[serde(skip_serializing_if = "is_zero")]
    pub chapter: i64,
    /// The angle a version sets before it plays.
    #[serde(skip_serializing_if = "is_zero")]
    pub angle: i64,
    /// The parental level a version sets before it plays.
    #[serde(rename = "parentalLevel", skip_serializing_if = "is_zero")]
    pub parental_level: i64,
    /// How a feature was found: `chapters`, `commands` or `chain`.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub source: String,
    /// A feature in several titles plays as one stream with one seek bar.
    #[serde(rename = "oneStream", skip_serializing_if = "is_false")]
    pub one_stream: bool,
}

/// The engine's reading of a disc, in a form for a window.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Guide {
    /// `dvd` or `bluray`.
    pub kind: String,
    /// What the engine picked as the film, none when the disc has no title.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub feature: Option<GuideChoice>,
    /// One sentence on why that pick.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub why: String,
    /// What else was decided.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub reasons: Vec<String>,
    /// How sure the pick is, 0 to 1.
    pub confidence: f64,
    /// The same as `high`, `medium` or `low`.
    pub level: String,
    /// Other ways to see the feature.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub versions: Vec<GuideChoice>,
    /// A TV disc's episodes in viewing order.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub episodes: Vec<GuideChoice>,
    /// The title that plays the episodes one after another.
    #[serde(rename = "playAll", skip_serializing_if = "Option::is_none")]
    pub play_all: Option<GuideChoice>,
    /// The titles a viewer might want instead, best first.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub others: Vec<GuideChoice>,
    /// Decoy titles left out of the lists.
    #[serde(skip_serializing_if = "is_zero")]
    pub decoys: i64,
    /// Everything that isn't listed.
    #[serde(skip_serializing_if = "is_zero")]
    pub hidden: i64,
    /// The engine's notes for people.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
    /// Where the disc's tables disagreed.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub repairs: Vec<String>,
    /// How many such places there were in all.
    #[serde(rename = "repairCount", skip_serializing_if = "is_zero")]
    pub repair_count: i64,
    /// How many sectors couldn't be read and were taken as empty so far.
    #[serde(rename = "paddedSectors", skip_serializing_if = "is_zero")]
    pub padded_sectors: i64,
    /// How many reads were tried again.
    #[serde(rename = "readRetries", skip_serializing_if = "is_zero")]
    pub read_retries: i64,
}
