// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! The uninstaller's texts in the system's language, from the same files as the player's words. They are picked out when
//! it is built, so it reads no files and needs no library for them.

use std::sync::LazyLock;

/// One language: its tag, and a text for each of [`crate::texts::ALL`], empty where there is none.
type Language = (&'static str, &'static [&'static str]);

const LANGUAGES: &[Language] = include!(concat!(env!("OUT_DIR"), "/languages.rs"));

static SPOKEN: LazyLock<Option<Language>> =
    LazyLock::new(|| pick(LANGUAGES, &crate::system::language()));

fn first(tag: &str) -> &str {
    tag.split(['-', '_']).next().unwrap_or_default()
}

/// The language with this tag, else the first of the same family; `None` is English.
fn pick(all: &[Language], wanted: &str) -> Option<Language> {
    all.iter()
        .find(|(tag, _)| tag.eq_ignore_ascii_case(wanted))
        .or_else(|| {
            all.iter()
                .find(|(tag, _)| first(tag).eq_ignore_ascii_case(first(wanted)))
        })
        .copied()
}

/// One of [`crate::texts`] in the system's language, or in English.
pub fn tr(english: &'static str) -> &'static str {
    let at = crate::texts::ALL.iter().position(|text| *text == english);
    SPOKEN
        .and_then(|(_, texts)| texts.get(at?).copied())
        .filter(|text| !text.is_empty())
        .unwrap_or(english)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_language_is_found_by_its_tag_and_else_by_its_family() {
        let all: &[Language] = &[("da", &["Ja"]), ("pt-BR", &["Sim"])];
        assert_eq!(pick(all, "da-DK").unwrap().0, "da");
        assert_eq!(pick(all, "pt-PT").unwrap().0, "pt-BR");
        assert!(pick(all, "en-US").is_none());
        assert!(pick(all, "").is_none());
    }
}
