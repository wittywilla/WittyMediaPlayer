//! Puts every language there is in the player: each `words/<tag>.po`, so that a translator adds a file and no code.

use std::fmt::Write;
use std::path::Path;

/// The text whose translation is the language's name, as `src/words.rs` has it.
const NAME: &str = "The name of this language, in the language itself";

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=words");
    let folder = Path::new(&std::env::var("CARGO_MANIFEST_DIR").unwrap()).join("words");
    let mut files: Vec<_> = std::fs::read_dir(&folder)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.extension().is_some_and(|e| e == "po"))
        .collect();
    files.sort();
    let mut code = String::from("&[\n");
    for path in files {
        let tag = path.file_stem().unwrap().to_string_lossy().into_owned();
        assert!(
            tag.chars().all(|c| c.is_ascii_alphanumeric() || c == '-'),
            "words/{tag}.po: a language's file is called by its tag, such as da.po or pt-BR.po"
        );
        let words = rspolib::pofile(&*path.to_string_lossy())
            .unwrap_or_else(|why| panic!("words/{tag}.po can't be read: {why}"));
        let name = words
            .entries
            .iter()
            .find(|entry| entry.msgid == NAME)
            .and_then(|entry| entry.msgstr.clone())
            .filter(|name| !name.is_empty())
            .unwrap_or_else(|| panic!("words/{tag}.po: \"{NAME}\" is not translated"));
        writeln!(code, "({tag:?}, {name:?}, include_str!({path:?})),").unwrap();
    }
    code.push(']');
    let out = std::env::var("OUT_DIR").unwrap();
    std::fs::write(Path::new(&out).join("languages.rs"), code).unwrap();
}
