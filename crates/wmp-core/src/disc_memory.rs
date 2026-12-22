//! The film a viewer chose for a disc, instead of the one the disc engine picked: kept on this computer,
//! in the player's settings, by the disc's fingerprint (which the helper works out from the disc's
//! index). Nothing about the disc but that name and the choice is kept.

use crate::settings::{DiscFilmEntry, Settings};

/// How many discs' choices are kept; the oldest go first.
pub const MAX_DISCS: usize = 500;
// Labels come from a disc; a menu line is enough of one.
const MAX_LABEL: usize = 80;
const MAX_ID: usize = 64;

#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct DiscPick {
    /// The guide's id for it, or empty for a title the guide doesn't list.
    pub id: String,
    /// The title or playlist that plays it.
    pub title: i32,
    /// What the menus call it: "Extended cut", "Title 4".
    pub label: String,
}

impl DiscPick {
    pub fn new(id: &str, title: i32, label: &str) -> DiscPick {
        DiscPick {
            id: id.into(),
            title,
            label: label.into(),
        }
    }

    pub fn valid(&self) -> bool {
        self.title > 0
    }
}

/// Whether a fingerprint is one the helper makes: 32 lower-case hexadecimal digits.
pub fn valid_fingerprint(fp: &str) -> bool {
    fp.len() == 32
        && fp
            .bytes()
            .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
}

fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

fn clip(s: &str, n: usize) -> String {
    s.chars().take(n).collect()
}

/// The viewer's choice for this disc; an invalid pick if there is none.
pub fn load(settings: &Settings, fingerprint: &str) -> DiscPick {
    if !valid_fingerprint(fingerprint) {
        return DiscPick::default();
    }
    match settings.disc_film.get(fingerprint) {
        Some(e) => DiscPick {
            id: clip(&e.id, MAX_ID),
            title: e.title.max(0),
            label: clip(&e.label, MAX_LABEL),
        },
        None => DiscPick::default(),
    }
}

pub fn save(settings: &mut Settings, fingerprint: &str, pick: &DiscPick) {
    save_at(settings, fingerprint, pick, now());
}

/// As [`save`], with the time it counts as (seconds since 1970).
pub fn save_at(settings: &mut Settings, fingerprint: &str, pick: &DiscPick, when: i64) {
    if !valid_fingerprint(fingerprint) || !pick.valid() {
        return;
    }
    settings.disc_film.insert(
        fingerprint.to_string(),
        DiscFilmEntry {
            id: clip(&pick.id, MAX_ID),
            title: pick.title,
            label: clip(&pick.label, MAX_LABEL),
            when,
        },
    );
    // A viewer with a library of discs keeps the newest choices.
    if settings.disc_film.len() > MAX_DISCS {
        let mut by_age: Vec<(i64, String)> = settings
            .disc_film
            .iter()
            .map(|(k, v)| (v.when, k.clone()))
            .collect();
        by_age.sort();
        let excess = by_age.len() - MAX_DISCS;
        for (_, k) in by_age.into_iter().take(excess) {
            settings.disc_film.remove(&k);
        }
    }
}

pub fn forget(settings: &mut Settings, fingerprint: &str) {
    if valid_fingerprint(fingerprint) {
        settings.disc_film.remove(fingerprint);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Was: tests/tst_core.cpp:discMemoryKeepsTheViewersFilm
    #[test]
    fn disc_memory_keeps_the_viewers_film() {
        let mut s = Settings::default();
        let fp = "0123456789abcdef0123456789abcdef";
        assert!(!load(&s, fp).valid());
        save(&mut s, fp, &DiscPick::new("cut:3", 3, "Title 3"));
        let p = load(&s, fp);
        assert_eq!(
            (p.id.as_str(), p.title, p.label.as_str()),
            ("cut:3", 3, "Title 3")
        );
        // A name that isn't a fingerprint is never a settings key.
        let long = format!("{fp}0");
        for bad in [
            "",
            "../x",
            "0123456789ABCDEF0123456789ABCDEF",
            long.as_str(),
        ] {
            assert!(!valid_fingerprint(bad));
            save(&mut s, bad, &p);
            assert!(!load(&s, bad).valid());
        }
        assert_eq!(s.disc_film.keys().collect::<Vec<_>>(), [fp]);
        forget(&mut s, fp);
        assert!(!load(&s, fp).valid());
        // A library of discs keeps the newest choices.
        for i in 0..=MAX_DISCS {
            save_at(
                &mut s,
                &format!("{i:032x}"),
                &DiscPick::new("", 1, "Title 1"),
                i as i64,
            );
        }
        assert_eq!(s.disc_film.len(), MAX_DISCS);
        assert!(!s.disc_film.contains_key(&format!("{:032x}", 0)));
        assert!(s.disc_film.contains_key(&format!("{:032x}", MAX_DISCS)));
    }

    #[test]
    fn long_labels_are_cut() {
        let mut s = Settings::default();
        let fp = "f".repeat(32);
        save(
            &mut s,
            &fp,
            &DiscPick::new(&"i".repeat(200), 2, &"l".repeat(200)),
        );
        let p = load(&s, &fp);
        assert_eq!((p.id.len(), p.label.len()), (64, 80));
    }
}
