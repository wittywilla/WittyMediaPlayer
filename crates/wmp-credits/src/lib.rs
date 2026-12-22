//! The open-source credits, without drawing them: what the build embedded for this target (`build.rs`), the search,
//! and a licence's text cut into paragraphs. The same data and the same words as WittyMediaClient's credits.
//! Nothing of it is in memory until [`Credits::open`].

pub use witty_credits::{Bundle, Entry, Kind};

static PACKED: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/credits.bin"));

/// Everything the credits hold, in the order the list shows it.
pub struct Credits {
    bundle: Bundle,
    /// Entries by name, then version.
    order: Vec<usize>,
}

impl Credits {
    /// Opens what the build embedded.
    pub fn open() -> Result<Self, String> {
        Ok(Self::from_bundle(Bundle::unpack(PACKED)?))
    }

    pub fn from_bundle(bundle: Bundle) -> Self {
        let mut order: Vec<usize> = (0..bundle.entries.len()).collect();
        order.sort_by_cached_key(|at| {
            let e = &bundle.entries[*at];
            (e.name.to_lowercase(), e.version.clone())
        });
        Self { bundle, order }
    }

    pub fn len(&self) -> usize {
        self.order.len()
    }

    pub fn is_empty(&self) -> bool {
        self.order.is_empty()
    }

    pub fn entry(&self, at: usize) -> Option<&Entry> {
        self.bundle.entries.get(at)
    }

    /// The entries that match every word of the query, in the list's order. A word matches a name, a version, a
    /// licence or what kind of thing it is.
    pub fn search(&self, query: &str) -> Vec<usize> {
        let words: Vec<String> = query.split_whitespace().map(str::to_lowercase).collect();
        self.order
            .iter()
            .copied()
            .filter(|at| {
                let e = &self.bundle.entries[*at];
                let hay = format!(
                    "{} {} {} {}",
                    e.name,
                    e.version,
                    e.licence,
                    kind_words(e.kind)
                )
                .to_lowercase();
                words.iter().all(|word| hay.contains(word.as_str()))
            })
            .collect()
    }

    /// The whole licence text of an entry, as it came.
    pub fn text_of(&self, at: usize) -> String {
        self.entry(at)
            .map(|e| self.bundle.text_of(e))
            .unwrap_or_default()
    }

    /// The same as paragraphs, ready to be drawn and read.
    pub fn paragraphs_of(&self, at: usize) -> Vec<String> {
        paragraphs(&self.text_of(at))
    }
}

pub fn kind_words(kind: Kind) -> &'static str {
    match kind {
        Kind::Crate => "Rust library",
        Kind::Library => "Native library",
        Kind::Asset => "Font or artwork",
    }
}

/// A name with its version, when it has one.
pub fn title_of(entry: &Entry) -> String {
    format!("{} {}", entry.name, entry.version)
        .trim_end()
        .to_owned()
}

/// What the list says under a name.
pub fn line_of(entry: &Entry) -> String {
    if entry.version.is_empty() {
        entry.licence.clone()
    } else {
        format!("{} · {}", entry.version, entry.licence)
    }
}

/// A licence text as paragraphs: blank lines divide them, and the lines of one that were broken to fit a page of
/// eighty columns are joined again, so that it fills the width of the screen. Lines that are indented, or that begin a
/// list, stay lines of their own.
pub fn paragraphs(text: &str) -> Vec<String> {
    let mut found = Vec::new();
    let mut now = String::new();
    for line in text.lines() {
        if line.trim().is_empty() {
            if !now.is_empty() {
                found.push(std::mem::take(&mut now));
            }
            continue;
        }
        let own =
            line.starts_with("  ") || line.starts_with('\t') || starts_list(line.trim_start());
        if now.is_empty() {
            now.push_str(line.trim_end());
        } else if own {
            now.push('\n');
            now.push_str(line.trim_end());
        } else {
            now.push(' ');
            now.push_str(line.trim());
        }
    }
    if !now.is_empty() {
        found.push(now);
    }
    found
}

fn starts_list(line: &str) -> bool {
    let mut chars = line.chars();
    match chars.next() {
        Some('*' | '-' | '•') => chars.next() == Some(' '),
        Some('(') => line.find(')').is_some_and(|end| end <= 4),
        Some(first) if first.is_ascii_digit() => {
            let rest = line.trim_start_matches(|c: char| c.is_ascii_digit());
            rest.starts_with(". ") || rest.starts_with(") ")
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(name: &str, version: &str, licence: &str, kind: Kind) -> Entry {
        Entry {
            name: name.into(),
            version: version.into(),
            licence: licence.into(),
            texts: vec![0],
            source: format!("https://example.org/{name}"),
            note: String::new(),
            kind,
        }
    }

    #[test]
    fn the_list_is_by_name_and_every_word_of_a_search_must_match() {
        let credits = Credits::from_bundle(Bundle {
            texts: vec!["The licence\nbroken at eighty.\n\nSecond paragraph.".into()],
            entries: vec![
                entry("zeta", "1.0.0", "MIT", Kind::Crate),
                entry("Alpha", "2.0.0", "Apache-2.0 OR MIT", Kind::Crate),
                entry("alpha", "1.0.0", "MIT", Kind::Crate),
                entry("shapes", "", "OFL-1.1", Kind::Asset),
            ],
        });
        let lines: Vec<_> = credits
            .search("")
            .into_iter()
            .map(|at| line_of(credits.entry(at).unwrap()))
            .collect();
        assert_eq!(
            lines,
            [
                "1.0.0 · MIT",
                "2.0.0 · Apache-2.0 OR MIT",
                "OFL-1.1",
                "1.0.0 · MIT"
            ]
        );
        assert_eq!(credits.search("ALPHA mit").len(), 2);
        assert_eq!(credits.search("alpha apache").len(), 1);
        assert_eq!(credits.search("artwork").len(), 1);
        assert_eq!(credits.search("alpha ofl").len(), 0);
        assert_eq!(
            credits.paragraphs_of(0),
            ["The licence broken at eighty.", "Second paragraph."]
        );
    }

    #[test]
    fn a_text_keeps_its_lists_and_its_indented_lines() {
        assert_eq!(
            paragraphs("The licence is\nbroken.\n  indented\n* one\n\n\n(a) first\n(b) second\n"),
            [
                "The licence is broken.\n  indented\n* one",
                "(a) first\n(b) second"
            ]
        );
        assert!(paragraphs("\n \n").is_empty());
    }

    #[test]
    fn everything_that_ships_is_credited_with_its_text() {
        let credits = Credits::open().expect("the build embedded it");
        assert!(credits.len() > 100, "{}", credits.len());
        for at in credits.search("") {
            let e = credits.entry(at).unwrap();
            assert!(!e.licence.is_empty(), "{}", e.name);
            assert!(!credits.paragraphs_of(at).is_empty(), "{}", e.name);
            assert!(e.source.starts_with("https://"), "{}", e.name);
        }
        for name in ["wgpu", "ffmpeg 9.1", "witty-shell", "rust standard library"] {
            assert!(!credits.search(name).is_empty(), "{name}");
        }
        let ffmpeg = credits.search("ffmpeg 9.1 native")[0];
        let text = credits.text_of(ffmpeg);
        assert!(text.contains("GNU LESSER GENERAL PUBLIC LICENSE"));
        assert!(text.contains("END OF TERMS AND CONDITIONS"));
    }
}
