//! The player's own words in the language somebody chose, the way WittyMediaClient has them: the English is in the
//! program and is the key, so words nobody translated yet are shown in English and nothing is ever blank. A language is
//! one file, `words/<tag>.po`, which any translation tool opens and which is in the player as soon as it is in that
//! folder; `words/player.pot` is what a new one starts from. A file in the folder `words` beside the settings is used too,
//! before the player's own of that language, so a translator sees their work without building anything
//! (`docs/TRANSLATING.md`).
//!
//! Names of files, what a disc says and what people wrote are never looked up.

use std::collections::{BTreeSet, HashMap};
use std::fmt::Display;
use std::path::Path;
use std::sync::{LazyLock, PoisonError, RwLock};

/// The catalogues in the player: the language's tag, its name in itself, and its file. English needs none.
const FILES: &[(&str, &str, &str)] = include!(concat!(env!("OUT_DIR"), "/languages.rs"));

/// The text whose translation is the language's name: the list of languages shows it. `build.rs` has it too.
const NAME: &str = "The name of this language, in the language itself";
/// The longest file a translator may put beside the settings.
const MOST: u64 = 4 << 20;

type Language = (&'static str, &'static str, &'static str);

/// The languages there are: the translator's own files before the player's.
static LANGUAGES: LazyLock<Vec<Language>> = LazyLock::new(|| {
    let mut all = beside(&crate::theme::settings_dir().join("words"));
    for file in FILES {
        if !all.iter().any(|(tag, ..)| tag.eq_ignore_ascii_case(file.0)) {
            all.push(*file);
        }
    }
    all.sort_by_key(|(tag, ..)| *tag);
    all
});

/// A translator's files: every `<tag>.po` of the folder.
fn beside(folder: &Path) -> Vec<Language> {
    let Ok(entries) = std::fs::read_dir(folder) else {
        return Vec::new();
    };
    let mut all = Vec::new();
    for path in entries.flatten().map(|entry| entry.path()) {
        let Some(tag) = path.file_stem().and_then(|tag| tag.to_str()) else {
            continue;
        };
        if path.extension().is_none_or(|e| e != "po")
            || first(tag) == "en"
            || std::fs::metadata(&path).is_ok_and(|m| m.len() > MOST)
        {
            continue;
        }
        let Ok(text) = std::fs::read_to_string(&path) else {
            log::warn!("{} can't be read as words", path.display());
            continue;
        };
        // Kept as long as the player runs, as its own are.
        let (tag, text): (&str, &str) = (tag.to_owned().leak(), text.leak());
        all.push((tag, read(text).get(NAME).copied().unwrap_or(tag), text));
    }
    all
}

/// The languages that are read from the right.
const FROM_THE_RIGHT: &[&str] = &["ar", "ckb", "dv", "fa", "he", "ps", "sd", "ug", "ur", "yi"];

type Words = HashMap<String, &'static str>;

struct Spoken {
    words: Words,
    from_the_right: bool,
}

static WORN: LazyLock<RwLock<Option<Spoken>>> = LazyLock::new(|| RwLock::new(None));

/// The languages the player's words can be had in, as a tag and a name.
pub fn languages() -> impl Iterator<Item = (&'static str, &'static str)> {
    std::iter::once(("en", "English")).chain(LANGUAGES.iter().map(|(tag, name, _)| (*tag, *name)))
}

fn first(tag: &str) -> String {
    tag.split(['-', '_'])
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase()
}

/// The tag to use for what somebody chose, or else for what the system speaks.
fn settled(chosen: Option<&str>) -> &'static str {
    let system = sys_locale::get_locale();
    let wanted = chosen.or(system.as_deref()).unwrap_or("en");
    languages()
        .find(|(tag, _)| tag.eq_ignore_ascii_case(wanted))
        .or_else(|| languages().find(|(tag, _)| first(tag) == first(wanted)))
        .map_or("en", |(tag, _)| tag)
}

fn read(file: &str) -> Words {
    match rspolib::pofile(file) {
        Ok(catalogue) => catalogue
            .entries
            .into_iter()
            .filter(|entry| !entry.fuzzy() && !entry.obsolete)
            .filter_map(|entry| {
                let words = entry.msgstr.filter(|words| !words.is_empty())?;
                if places(&words) != places(&entry.msgid) {
                    log::warn!(
                        "a translation has other places than its text: {:?}",
                        entry.msgid
                    );
                    return None;
                }
                Some((entry.msgid, &*words.leak()))
            })
            .collect(),
        Err(problem) => {
            log::error!("a file of words can't be read: {problem}");
            Words::new()
        }
    }
}

/// The places in words, `{name}`, that are filled in: a translation has to have the same ones.
fn places(words: &str) -> BTreeSet<&str> {
    words
        .split('{')
        .skip(1)
        .filter_map(|rest| rest.split_once('}'))
        .map(|(name, _)| name)
        .filter(|name| !name.is_empty() && name.chars().all(|c| c.is_ascii_lowercase() || c == '_'))
        .collect()
}

/// Speaks this language from now on: a tag, or `None` for the system's.
pub fn speak(chosen: Option<&str>) {
    let tag = settled(chosen);
    let spoken = LANGUAGES
        .iter()
        .find(|(known, ..)| *known == tag)
        .map(|(.., file)| Spoken {
            words: read(file),
            from_the_right: from_the_right(tag),
        });
    *WORN.write().unwrap_or_else(PoisonError::into_inner) = spoken;
}

fn from_the_right(tag: &str) -> bool {
    FROM_THE_RIGHT.contains(&first(tag).as_str())
}

/// The language that is spoken is read from the right.
pub fn right_to_left() -> bool {
    let worn = WORN.read().unwrap_or_else(PoisonError::into_inner);
    worn.as_ref().is_some_and(|spoken| spoken.from_the_right)
}

fn found(english: &str) -> Option<&'static str> {
    let worn = WORN.read().unwrap_or_else(PoisonError::into_inner);
    worn.as_ref()?.words.get(english).copied()
}

/// The player's own words, in the language that is spoken.
pub fn tr(english: &'static str) -> &'static str {
    found(english).unwrap_or(english)
}

/// The same for words that came from another part of the player: a translation if there is one, else as they are.
pub fn tr_any(words: &str) -> String {
    found(words).map_or_else(|| words.to_owned(), str::to_owned)
}

/// Words from another part of the player that may have no translation, and the player's own `instead`, which may: the
/// first that has one, else the words as they came, which say more than ours.
pub fn tr_or(words: &str, instead: Option<&'static str>) -> String {
    found(words)
        .or_else(|| found(instead?))
        .map_or_else(|| words.to_owned(), str::to_owned)
}

/// Words with places in them, `{name}`, each filled with what is given for it. A place that isn't given stays as it is.
pub fn filled(english: &'static str, given: &[(&str, &dyn Display)]) -> String {
    fill(tr(english), given)
}

fn fill(words: &str, given: &[(&str, &dyn Display)]) -> String {
    let mut out = String::with_capacity(words.len() + 16);
    let mut rest = words;
    while let Some(at) = rest.find('{') {
        out.push_str(&rest[..at]);
        rest = &rest[at..];
        let place = rest
            .find('}')
            .and_then(|end| Some((end, given.iter().find(|g| g.0 == &rest[1..end])?.1)));
        match place {
            Some((end, value)) => {
                out.push_str(&value.to_string());
                rest = &rest[end + 1..];
            }
            None => {
                out.push('{');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

/// `say!("Playing {name}", name)`: the player's words with something in them, in the language that is spoken. A place is
/// filled with the variable of its name, or with what is given: `say!("{n} files", n = files.len())`.
#[macro_export]
macro_rules! say {
    ($english:literal $(, $name:ident $(= $value:expr)?)* $(,)?) => {
        $crate::words::filled($english, &[$((stringify!($name), &$crate::say!(@ $name $(= $value)?))),*])
    };
    (@ $name:ident = $value:expr) => { $value };
    (@ $name:ident) => { $name };
}

/// Words that stand in a table or a constant, to be looked up when they are shown.
#[macro_export]
macro_rules! later {
    ($english:literal) => {
        $english
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A literal of the source as the program has it, and what follows it.
    fn literal(source: &str) -> Option<(String, &str)> {
        let mut out = String::new();
        let mut rest = source.trim_start().strip_prefix('"')?;
        loop {
            let c = rest.chars().next()?;
            rest = &rest[c.len_utf8()..];
            match c {
                '"' => return Some((out, rest)),
                '\\' => {
                    let e = rest.chars().next()?;
                    rest = &rest[e.len_utf8()..];
                    match e {
                        'n' => out.push('\n'),
                        'r' => out.push('\r'),
                        't' => out.push('\t'),
                        '\n' => rest = rest.trim_start(),
                        other => out.push(other),
                    }
                }
                other => out.push(other),
            }
        }
    }

    /// Every text of the player that is looked up: what the source gives to `tr`, `say!` and `later!`, what its errors
    /// say as they are, and the names of the themes and of the visualizer's effects.
    fn looked_up(folder: &Path, found: &mut BTreeSet<String>) {
        for entry in std::fs::read_dir(folder).unwrap() {
            let path = entry.unwrap().path();
            let name = path.file_name().unwrap().to_string_lossy().into_owned();
            if path.is_dir() {
                looked_up(&path, found);
            } else if name.ends_with(".rs") && !name.contains("test") && name != "words.rs" {
                let source = std::fs::read_to_string(&path).unwrap();
                let source = source.split("#[cfg(test)]\nmod tests {").next().unwrap();
                for call in [
                    " tr(", "(tr(", "&tr(", "[tr(", "|tr(", "say!(", "later!(", "#[error(",
                ] {
                    for after in source.split(call).skip(1) {
                        if let Some((words, _)) = literal(after)
                            && !(call == "#[error(" && words.contains('{'))
                        {
                            found.insert(words);
                        }
                    }
                }
            }
        }
    }

    fn quoted(words: &str) -> String {
        let words = words.replace('\\', "\\\\").replace('"', "\\\"");
        format!(
            "\"{}\"",
            words
                .replace('\n', "\\n")
                .replace('\r', "\\r")
                .replace('\t', "\\t")
        )
    }

    /// `words/player.pot`, which a translation starts from, has every text and no other. `WMP_WRITE_WORDS=1` writes it.
    #[test]
    fn the_template_has_every_text() {
        let here = Path::new(env!("CARGO_MANIFEST_DIR"));
        let mut found = BTreeSet::new();
        for part in [
            "wittymediaplayer",
            "wmp-core",
            "wmp-engine",
            "wmp-media",
            "wmp-uninstall",
        ] {
            looked_up(&here.join("..").join(part).join("src"), &mut found);
        }
        for entry in std::fs::read_dir(here.join("themes")).unwrap() {
            let text = std::fs::read_to_string(entry.unwrap().path()).unwrap();
            let theme: serde_json::Value = serde_json::from_str(&text).unwrap();
            found.extend(theme["name"].as_str().map(str::to_owned));
        }
        for entry in std::fs::read_dir(here.join("../wmp-visual/effects")).unwrap() {
            let path = entry.unwrap().path();
            if path.extension().is_some_and(|e| e == "glsl") {
                let text = std::fs::read_to_string(path).unwrap();
                let (_, name) = text.split_once("\"name\":").unwrap();
                found.insert(literal(name).unwrap().0);
            }
        }
        found.insert(NAME.to_owned());
        let mut wanted = String::from(
            "msgid \"\"\nmsgstr \"\"\n\"Content-Type: text/plain; charset=UTF-8\\n\"\n",
        );
        for words in &found {
            wanted += &format!("\nmsgid {}\nmsgstr \"\"\n", quoted(words));
        }
        let file = here.join("words/player.pot");
        if std::env::var_os("WMP_WRITE_WORDS").is_some() {
            std::fs::write(&file, &wanted).unwrap();
        }
        let is = std::fs::read_to_string(&file).unwrap_or_default();
        assert!(
            is == wanted,
            "words/player.pot is old: WMP_WRITE_WORDS=1 writes it"
        );
    }

    #[test]
    fn words_nobody_translated_stay_english_and_unsure_ones_are_left_out() {
        let file = "msgid \"\"\nmsgstr \"\"\n\"Content-Type: text/plain; charset=UTF-8\\n\"\n\n\
            msgid \"Settings\"\nmsgstr \"Indstillinger\"\n\n#, fuzzy\nmsgid \"Home\"\nmsgstr \"Hus\"\n\n\
            msgid \"Look\"\nmsgstr \"\"\n";
        let words = read(file);
        assert_eq!(words.get("Settings"), Some(&"Indstillinger"));
        assert!(!words.contains_key("Home") && !words.contains_key("Look"));
        assert_eq!(settled(Some("en-GB")), "en");
        assert_eq!(settled(Some("no such language")), "en");
        assert_eq!(tr("Never translated"), "Never translated");
        assert_eq!(tr_or("As it came", Some("Ours")), "As it came");
    }

    #[test]
    fn a_translation_that_lost_a_place_is_left_out() {
        let file = "msgid \"\"\nmsgstr \"\"\n\"Content-Type: text/plain; charset=UTF-8\\n\"\n\n\
            msgid \"Title {n} of {of}\"\nmsgstr \"{of}, titel {n}\"\n\n\
            msgid \"{n} files\"\nmsgstr \"{antal} filer\"\n";
        let words = read(file);
        assert_eq!(words.get("Title {n} of {of}"), Some(&"{of}, titel {n}"));
        assert!(!words.contains_key("{n} files"));
    }

    #[test]
    fn a_translators_own_file_is_a_language() {
        let dir = tempfile::tempdir().unwrap();
        assert!(beside(dir.path()).is_empty());
        let file = format!(
            "msgid \"\"\nmsgstr \"\"\n\"Content-Type: text/plain; charset=UTF-8\\n\"\n\nmsgid \"{NAME}\"\nmsgstr \"Dansk\"\n"
        );
        std::fs::write(dir.path().join("da.po"), file).unwrap();
        std::fs::write(dir.path().join("en.po"), "").unwrap();
        std::fs::write(dir.path().join("notes.txt"), "").unwrap();
        let all = beside(dir.path());
        assert_eq!(all.len(), 1);
        assert_eq!((all[0].0, all[0].1), ("da", "Dansk"));
    }

    #[test]
    fn places_are_filled_by_name_in_any_order() {
        let (n, of) = (2, "Three");
        assert_eq!(say!("Title {n} of {of}", n, of), "Title 2 of Three");
        assert_eq!(say!("{a}{a} {b}", a = 1 + 1, b = "x"), "22 x");
        assert_eq!(fill("{of}, {n}", &[("n", &n), ("of", &of)]), "Three, 2");
        assert_eq!(fill("{no} { {n", &[("n", &n)]), "{no} { {n");
    }

    #[test]
    fn some_languages_are_read_from_the_right() {
        assert!(from_the_right("he") && from_the_right("ar-EG"));
        assert!(!from_the_right("en") && !from_the_right("da"));
    }
}
