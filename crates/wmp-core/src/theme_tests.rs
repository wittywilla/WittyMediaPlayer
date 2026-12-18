//! Tests of the themes, ported from tests/tst_core.cpp.

use std::io::Write;

use crate::color::{Rgba, contrast_ratio};
use crate::icons::{self, Icon};
use crate::theme::*;
use zip::write::SimpleFileOptions;

fn store() -> (tempfile::TempDir, Themes) {
    let d = tempfile::tempdir().unwrap();
    let t = Themes::new(d.path().join("themes"));
    (d, t)
}

// Was: tests/tst_core.cpp:themesAreReadable
// Words and controls must be readable on every theme, to the usual standard. (The old test also checked
// that no `@` placeholder was left in the Qt style sheet: there is no style sheet now, so every colour
// is checked to be a real, opaque colour instead.)
#[test]
fn themes_are_readable() {
    let (_d, themes) = store();
    for id in Themes::ids() {
        let t = themes.load(id);
        assert!(!t.name.is_empty(), "{id}");
        assert!(contrast_ratio(t.fg, t.bg) >= 7.0, "{id}");
        assert!(contrast_ratio(t.fg, t.bg2) >= 7.0, "{id}");
        assert!(contrast_ratio(t.fg2, t.bg2) >= 4.5, "{id}");
        assert!(contrast_ratio(t.fg3, t.bg) >= 3.0, "{id}");
        assert!(contrast_ratio(t.accent_fg, t.accent) >= 4.5, "{id}");
        assert!(contrast_ratio(t.control_line, t.bg2) >= 3.0, "{id}");
        assert!(contrast_ratio(t.focus, t.bg2) >= 3.0, "{id}");
        assert!(t.id == *id && !t.imported);
        for c in [
            t.bg,
            t.bg2,
            t.bg3,
            t.bg4,
            t.fg,
            t.fg2,
            t.fg3,
            t.accent,
            t.accent_hover,
            t.accent_fg,
            t.accent_text,
            t.danger,
            t.ok,
            t.warn,
            t.control_line,
            t.focus,
        ] {
            assert!(c.is_opaque(), "{id}");
        }
        assert!(
            t.palette.contains_key("border") && t.palette.contains_key("scrim"),
            "{id}"
        );
        assert!(
            t.radius_button > 0 && t.radius_dialog > 0 && t.shape.contains_key("dialog"),
            "{id}"
        );
    }
}

// Was: tests/tst_core.cpp:themesMatchTheProject
// The copies here must follow the project's themes when both are at hand: the themes folder of
// WittyMediaServer, named by WMP_TEST_REPO.
#[test]
fn themes_match_the_project() {
    let Some(repo) = std::env::var_os("WMP_TEST_REPO") else {
        return;
    };
    for id in Themes::ids() {
        let theirs = std::path::Path::new(&repo)
            .join("themes")
            .join(id)
            .join("theme.json");
        let theirs: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&theirs).unwrap()).unwrap();
        let mine: serde_json::Value = serde_json::from_str(builtin_json(id).unwrap()).unwrap();
        assert_eq!(mine["colors"], theirs["colors"], "{id}");
    }
}

// Was: tests/tst_core.cpp:themesCarryTheirFinish
// The server's finish and scene reach the window: Aero is glossy glass, Satellite a silver bevel, the
// plain ones nothing, and a flat look draws none of it.
#[test]
fn themes_carry_their_finish() {
    let (_d, themes) = store();
    let aero = themes.load("aeroday");
    assert_eq!(aero.finish.glass, Amount::Full);
    assert_eq!(aero.finish.gloss, Amount::Full);
    assert!(!aero.scene.is_empty());
    assert!(aero.finish.gloss_gradient().is_some());
    assert!(aero.finish.glass_hi.a > 0 && aero.finish.glass_hi != aero.finish.glass_lo);
    assert_eq!(themes.load("satellite").finish.bevel, Amount::Full);
    assert_eq!(themes.load("cable").finish.bevel, Amount::Subtle);
    assert!(!themes.load("default").finish.any());
    assert!(themes.load("default").scene.is_empty());
    // Flat: nothing is drawn.
    assert!(!aero.finish_for(true).any());
    assert!(aero.scene_for(true).is_empty());
    assert!(aero.bevel(true).is_none());
    assert!(!aero.scene_for(false).is_empty());
    let b = themes.load("satellite").bevel(false).unwrap();
    assert_eq!(b.width, 2);
    assert!(b.light.luminance() > b.dark.luminance());
    // The scene's layers read: gradient, radial, circles and a hill.
    assert!(matches!(aero.scene[0], SceneLayer::Gradient { angle, .. } if angle == 180.0));
    assert!(aero.scene.iter().any(|l| matches!(
        l,
        SceneLayer::Shape {
            kind: ShapeKind::Hill,
            ..
        }
    )));
    assert_eq!(BUILTIN_IDS.len(), 15);
    let tokens: serde_json::Value = serde_json::from_str(TOKENS_JSON).unwrap();
    assert!(tokens.get("shape").is_some());
    assert_eq!(Themes::ids().len(), 15);
    // The gradient runs top to bottom at 180 degrees.
    let (a, z) = gradient_line(180.0, Rect::new(0.0, 0.0, 100.0, 200.0));
    assert!((a.1 - 0.0).abs() < 1e-9 && (z.1 - 200.0).abs() < 1e-9 && (a.0 - 50.0).abs() < 1e-9);
}

#[test]
fn qt_lighter_and_darker() {
    // Qt: QColor(0x40,0x40,0x40).lighter(150) is 0x60; darker(200) halves the value.
    assert_eq!(
        lighter(Rgba::rgb(0x40, 0x40, 0x40), 150),
        Rgba::rgb(0x60, 0x60, 0x60)
    );
    assert_eq!(
        darker(Rgba::rgb(0x80, 0x80, 0x80), 200),
        Rgba::rgb(0x40, 0x40, 0x40)
    );
    // Past white it spills into saturation.
    assert_eq!(
        lighter(Rgba::rgb(255, 255, 255), 150),
        Rgba::rgb(255, 255, 255)
    );
}

fn make_zip(path: &std::path::Path, files: &[(&str, &[u8])]) {
    let mut z = zip::ZipWriter::new(std::fs::File::create(path).unwrap());
    for (name, data) in files {
        z.start_file(
            *name,
            SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated),
        )
        .unwrap();
        z.write_all(data).unwrap();
    }
    z.finish().unwrap();
}

// Was: tests/tst_core.cpp:themeImportFollowsTheServersRules
// A theme ZIP is variables and fonts only, readable, and named by an id of its own.
#[test]
fn theme_import_follows_the_servers_rules() {
    let (d, themes) = store();
    let json: &[u8] = br#"{"id":"plum","name":"Plum","scheme":"dark"}"#;
    let css = ":root { color-scheme: dark; --bg: #1a0f1e; --bg-2: #241429; --bg-3: #2e1a34; --bg-4: #3a2242; --fg: #f4e9f7; --fg-2: #cbb6d1; \
         --fg-3: #a98fb1; --accent: #d98cf0; --accent-fg: #1a0f1e; --radius: 6px; }\n";
    let zip = |name: &str, f: &[(&str, &[u8])]| {
        let p = d.path().join(name);
        make_zip(&p, f);
        p
    };
    let with = |extra: &str| format!("{css}{extra}");

    let ok = themes.import_zip(&zip(
        "plum.zip",
        &[("theme.json", json), ("theme.css", css.as_bytes())],
    ));
    assert!(ok.ok, "{}", ok.error);
    assert_eq!(ok.id, "plum");
    assert_eq!(ok.name, "Plum");
    assert!(themes.imported_ids().contains(&"plum".to_string()));
    let plum = themes.load("plum");
    assert!(plum.imported);
    assert_eq!(plum.bg, Rgba::hex(0x1a0f1e));
    assert_eq!(plum.radius, 6);
    assert_eq!(themes.all_ids()[0], "plum"); // imported themes are offered first

    // Anything but variables and fonts is refused, naming the rule.
    let bad = themes.import_zip(&zip(
        "rules.zip",
        &[
            ("theme.json", json),
            ("theme.css", with(".sidebar { display: none; }").as_bytes()),
        ],
    ));
    assert!(!bad.ok);
    assert!(bad.error.contains(".sidebar"), "{}", bad.error);
    let bad = themes.import_zip(&zip(
        "media.zip",
        &[
            ("theme.json", json),
            (
                "theme.css",
                with("@media (min-width: 1px) { :root { --x: 1 } }").as_bytes(),
            ),
        ],
    ));
    assert!(!bad.ok);
    // A font may only be a file in the ZIP.
    let bad = themes.import_zip(&zip(
        "font.zip",
        &[
            ("theme.json", json),
            (
                "theme.css",
                with("@font-face { font-family: X; src: url(https://example.org/x.woff2); }")
                    .as_bytes(),
            ),
        ],
    ));
    assert!(!bad.ok);
    let bad = themes.import_zip(&zip(
        "climb.zip",
        &[
            ("theme.json", json),
            (
                "theme.css",
                with("@font-face { font-family: X; src: url(../x.woff2); }").as_bytes(),
            ),
        ],
    ));
    assert!(!bad.ok);
    // The reserved word, the built-in ids, unreadable text, a folder inside the ZIP and a missing file.
    assert!(
        !themes
            .import_zip(&zip(
                "b.zip",
                &[
                    ("theme.json", br#"{"id":"plum","builtin":true}"#),
                    ("theme.css", css.as_bytes())
                ]
            ))
            .ok
    );
    assert!(
        !themes
            .import_zip(&zip(
                "id.zip",
                &[
                    ("theme.json", br#"{"id":"default"}"#),
                    ("theme.css", css.as_bytes())
                ]
            ))
            .ok
    );
    let faint = css.replace("--fg: #f4e9f7", "--fg: #2a1a30");
    assert!(
        !themes
            .import_zip(&zip(
                "faint.zip",
                &[("theme.json", json), ("theme.css", faint.as_bytes())]
            ))
            .ok
    );
    assert!(
        !themes
            .import_zip(&zip(
                "deep.zip",
                &[
                    ("folder/theme.json", json),
                    ("folder/theme.css", css.as_bytes())
                ]
            ))
            .ok
    );
    assert!(
        !themes
            .import_zip(&zip("one.zip", &[("theme.json", json)]))
            .ok
    );
    assert!(!themes.import_zip(&d.path().join("nothing.zip")).ok);
    // A refused import leaves the earlier one alone.
    assert!(themes.imported_ids().contains(&"plum".to_string()));

    assert!(themes.remove_imported("plum"));
    assert!(!themes.imported_ids().contains(&"plum".to_string()));
    assert_eq!(themes.load("plum").id, "default"); // a theme that has gone is the house look
    assert!(!themes.remove_imported("default"));
}

#[test]
fn theme_import_edges() {
    let (d, themes) = store();
    let css = ":root { --bg: #101010; --fg: #ffffff; --accent: #ffcc00; --accent-fg: #000000; --accent-2: var(--accent); --radius: var(--r, 4px); }\n\
        @font-face { font-family: Fancy; src: url('fonts/fancy.woff2'); }\n/* a comment */";
    // No id in theme.json: the file's name, lower-cased, is the id.
    let p = d.path().join("My-Theme.zip");
    make_zip(
        &p,
        &[
            ("theme.json", br#"{"name":"Mine","scheme":"dark"}"#),
            ("theme.css", css.as_bytes()),
            ("fonts/fancy.woff2", b"wOF2"),
        ],
    );
    let r = themes.import_zip(&p);
    assert!(r.ok, "{}", r.error);
    assert_eq!(r.id, "my-theme");
    assert_eq!(r.fonts.len(), 1);
    assert!(r.fonts[0].is_file() && r.notes.is_empty());
    let t = themes.load("my-theme");
    assert_eq!(t.accent, Rgba::hex(0xffcc00));
    assert_eq!(t.accent_hover, Rgba::hex(0xffcc00)); // var() followed
    assert_eq!(t.radius, 4); // the fallback of var(--r, 4px)
    assert_eq!(t.focus, t.accent_text);
    // A font the ZIP doesn't hold is noted, and the colours still apply.
    let p2 = d.path().join("nofont.zip");
    make_zip(
        &p2,
        &[
            ("theme.json", br#"{"name":"N"}"#),
            ("theme.css", css.as_bytes()),
        ],
    );
    let r2 = themes.import_zip(&p2);
    assert!(
        r2.ok && r2.notes.len() == 1 && r2.fonts.is_empty(),
        "{r2:?}"
    );
    // A name with a space is no id.
    let p3 = d.path().join("My Theme.zip");
    make_zip(
        &p3,
        &[
            ("theme.json", br#"{"name":"N"}"#),
            ("theme.css", css.as_bytes()),
        ],
    );
    assert!(!themes.import_zip(&p3).ok);
    // A file that is no ZIP.
    let junk = d.path().join("junk.zip");
    std::fs::write(&junk, "hello").unwrap();
    assert!(!themes.import_zip(&junk).ok);
    // A theme whose folder name climbs is never loaded.
    assert_eq!(themes.load("../x").id, "default");
}

// Was: tests/tst_core.cpp:oldThemesMoveToTheClosest
// The player's ten earlier themes became the server's fifteen: nobody is left without one.
#[test]
fn old_themes_move_to_the_closest() {
    for old in [
        "dark",
        "dark-blue",
        "dark-teal",
        "dark-green",
        "dark-gold",
        "dark-orange",
        "dark-red",
        "dark-pink",
        "dark-purple",
    ] {
        assert!(Themes::ids().contains(&migrate(old).as_str()), "{old}");
    }
    assert_eq!(migrate("oled"), "oled");
    assert_eq!(migrate("dark-blue"), "midnight");
    let (_d, themes) = store();
    assert_eq!(themes.load("dark-gold").id, "cinema");
}

// Was: tests/tst_core.cpp:iconsShowWhenDisabled
// A control that can't be used must look different, and every icon has a picture big enough for 300%.
// The old test compared two rendered pixmaps; drawing is the renderer's now, so this checks what makes
// the difference: every icon has shapes on the grid, there are pictures for 300%, and a disabled icon
// is drawn in the theme's faintest text colour, which is less bright than the usual one.
#[test]
fn icons_show_when_disabled() {
    let (_d, themes) = store();
    assert!(icons::SIZES.contains(&96) && icons::SIZES.contains(&72));
    for icon in Icon::ALL {
        assert!(!icons::shapes(icon).is_empty(), "{}", icon.name());
        assert_eq!(Icon::from_name(icon.name()), Some(icon));
    }
    for id in Themes::ids() {
        let t = themes.load(id);
        assert!(icons::disabled_differs(&t), "{id}");
        assert_ne!(t.icon_color(true), t.icon_color(false));
        // Fainter against the background than the enabled colour.
        assert!(
            contrast_ratio(t.icon_color(false), t.bg) < contrast_ratio(t.icon_color(true), t.bg),
            "{id}"
        );
    }
}

// Was: tests/tst_core.cpp:frameFollowsTheTheme
// Windows draws the title bar from the colour scheme, so a dark theme asks for a dark one.
#[test]
fn frame_follows_the_theme() {
    let (_d, themes) = store();
    for id in Themes::ids() {
        let t = themes.load(id);
        let want = if t.scheme == "light" {
            ColorScheme::Light
        } else {
            ColorScheme::Dark
        };
        assert_eq!(t.color_scheme(), want, "{id}");
    }
}

#[test]
fn settings_dir_can_be_pointed_elsewhere() {
    // The default lands in a folder called WittyMediaPlayer, which is where the uninstaller looks.
    let d = settings_dir();
    if std::env::var_os("WMP_SETTINGS_DIR").is_none() {
        assert_eq!(d.file_name().unwrap(), "WittyMediaPlayer");
    }
}
