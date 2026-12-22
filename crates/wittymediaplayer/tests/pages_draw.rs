//! The engine's SDUI pages are read and laid out by the client's page code, the same as a server's pages.

use std::path::Path;

use wmp_engine::disc::fake::FakeDisc;
use wmp_engine::disc::{Engines, Kind, Prefs};
use wmp_engine::pages::{self, CD, CDTrack, Disc, Guide, Request, State};

/// Renders a request, reads it as the window does and lays it out; returns the page's actions.
fn draw(name: &str, req: &Request) -> Vec<witty_screens::Action> {
    let theme = witty_screens::scene::Theme::sample();
    let mut text = witty_text::Text::default();
    let json = pages::render_json(req).unwrap_or_else(|e| panic!("{name}: {e:?}"));
    let bytes = serde_json::to_vec(&json).unwrap();
    let doc = witty_page::parse(&bytes)
        .unwrap_or_else(|e| panic!("{name} doesn't parse as a client page: {e}"));
    let space = witty_page::Space {
        size: (1000.0, 760.0),
        ..Default::default()
    };
    let mut laid = witty_page::Page::new(doc, space.clone(), &theme, &mut text);
    let scene = laid.scene(&space, None, &mut text);
    assert!(!scene.nodes.is_empty(), "{name} drew nothing");
    // The window acts on the actions of the same tree, read strictly as a server document.
    let doc: witty_screens::Document =
        serde_json::from_slice(&bytes).unwrap_or_else(|e| panic!("{name}: {e}"));
    let mut actions = Vec::new();
    fn walk(n: &witty_screens::Node, out: &mut Vec<witty_screens::Action>) {
        out.extend(n.action.as_deref().cloned());
        n.children.iter().for_each(|c| walk(c, out));
    }
    walk(&doc.root, &mut actions);
    for a in &actions {
        if a.kind == "command" {
            assert!(
                pages::ACTIONS.contains(&a.op.as_str()),
                "{name}: the window doesn't carry out {:?}",
                a.op
            );
        }
    }
    actions
}

fn request(page: &str, state: State) -> Request {
    Request {
        page: page.into(),
        width: 1000,
        height: 760,
        state,
        ..Default::default()
    }
}

fn base() -> State {
    State {
        version: "0.10.0-alpha".into(),
        ..State::default()
    }
}

fn touch(p: &Path) {
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, b"x").unwrap();
}

/// What a scripted disc's engine says of it, as the window keeps it.
fn open_disc(fake: FakeDisc, kind: Kind) -> Disc {
    let dir = tempfile::tempdir().unwrap();
    match kind {
        Kind::Bluray => {
            touch(&dir.path().join("BDMV/index.bdmv"));
            touch(&dir.path().join("BDMV/STREAM/00001.m2ts"));
        }
        _ => {
            touch(&dir.path().join("VIDEO_TS/VIDEO_TS.IFO"));
            touch(&dir.path().join("VIDEO_TS/VTS_01_1.VOB"));
        }
    }
    let engines = Engines::new().with(fake.engine());
    let mut session = engines
        .open(dir.path(), kind, false, Prefs::default())
        .expect("the scripted disc opens");
    let guide: Guide =
        serde_json::from_value(serde_json::to_value(session.guide().expect("a guide")).unwrap())
            .expect("the guide's shape");
    let kind = if kind == Kind::Bluray {
        "bluray"
    } else {
        "dvd"
    };
    Disc {
        kind: kind.into(),
        label: "FILM".into(),
        guide: Some(guide),
        ..Disc::default()
    }
}

// Was: tests/tst_core.cpp:sduiConformance and sduiDrawsAPage
#[test]
fn sdui_pages_parse_and_lay_out_with_the_clients_code() {
    for page in pages::ALL_PAGES {
        if matches!(
            *page,
            pages::PAGE_DISC | pages::PAGE_WHY | pages::PAGE_DIAGNOSIS | pages::PAGE_CD
        ) {
            continue; // Need a disc or a CD: the tests below.
        }
        draw(page, &request(page, base()));
    }
    // The first-run look picker and a page with a notice.
    draw(
        "look first run",
        &request(
            pages::PAGE_LOOK,
            State {
                first_run: true,
                ..base()
            },
        ),
    );
    draw(
        "start notice",
        &request(
            pages::PAGE_START,
            State {
                notice: "A note.".into(),
                ..base()
            },
        ),
    );
}

// Was: new, the disc pages are drawn from a scripted disc
#[test]
fn disc_pages_draw_from_a_scripted_disc() {
    for (name, fake, kind) in [
        ("dvd", FakeDisc::dvd(), Kind::Dvd),
        (
            "dvd with episodes",
            FakeDisc::dvd().episodes(1, &[0.0, 1300.0, 2600.0]),
            Kind::Dvd,
        ),
        ("bluray", FakeDisc::bluray(), Kind::Bluray),
    ] {
        let disc = open_disc(fake, kind);
        assert!(
            disc.guide
                .as_ref()
                .is_some_and(|g| !g.feature.id.is_empty()),
            "{name}: the scripted guide has a feature"
        );
        for page in [pages::PAGE_DISC, pages::PAGE_WHY, pages::PAGE_DIAGNOSIS] {
            let state = State {
                disc: Some(disc.clone()),
                ..base()
            };
            let actions = draw(&format!("{name} {page}"), &request(page, state));
            if page == pages::PAGE_DISC {
                assert!(
                    actions.iter().any(|a| a.op == "app.disc.choose"),
                    "{name}: the guide offers its choices"
                );
            }
        }
    }
}

// Was: new, a module from before the guide says so on each disc page
#[test]
fn disc_pages_draw_for_a_module_with_no_guide() {
    for kind in ["dvd", "bluray"] {
        let disc = Disc {
            kind: kind.into(),
            label: "OLD".into(),
            guide: None,
            ..Disc::default()
        };
        for page in [pages::PAGE_DISC, pages::PAGE_WHY, pages::PAGE_DIAGNOSIS] {
            let state = State {
                disc: Some(disc.clone()),
                ..base()
            };
            draw(
                &format!("{kind} {page} without a guide"),
                &request(page, state),
            );
        }
    }
    // A guide that found no feature.
    let disc = Disc {
        kind: "dvd".into(),
        guide: Some(Guide::default()),
        ..Disc::default()
    };
    for page in [pages::PAGE_DISC, pages::PAGE_WHY, pages::PAGE_DIAGNOSIS] {
        draw(
            &format!("{page} with no feature"),
            &request(
                page,
                State {
                    disc: Some(disc.clone()),
                    ..base()
                },
            ),
        );
    }
}

// Was: new, the CD page is drawn from a synthetic CD state
#[test]
fn the_cd_page_draws_from_a_synthetic_cd() {
    let track = |number, title: &str| CDTrack {
        number,
        title: title.into(),
        duration_sec: 200.0 + number as f64,
        ..CDTrack::default()
    };
    let cd = CD {
        title: "Album".into(),
        artist: "Band".into(),
        year: "1999".into(),
        formats: vec!["FLAC".into(), "MP3".into()],
        format: "FLAC".into(),
        qualities: vec!["5".into(), "8".into()],
        quality: "5".into(),
        tracks: vec![
            CDTrack {
                checked: true,
                ..track(1, "One")
            },
            CDTrack {
                artist: "Guest".into(),
                ..track(2, "")
            },
            CDTrack {
                data: true,
                ..track(3, "")
            },
        ],
        template: "{artist}/{title}".into(),
        folder: "/tmp/out".into(),
        drive: true,
        can_look_up: true,
        ..CD::default()
    };
    let actions = draw(
        "cd",
        &request(
            pages::PAGE_CD,
            State {
                cd: Some(cd.clone()),
                ..base()
            },
        ),
    );
    for op in [
        "app.cd.play",
        "app.cd.copy",
        "app.cd.format",
        "app.cd.lookup",
    ] {
        assert!(
            actions.iter().any(|a| a.op == op),
            "the CD page offers {op}"
        );
    }
    // Busy, with a track being copied (it carries `progress`) and one done, and from a file's rip with no drive.
    let mut busy = CD {
        busy: true,
        percent: 30,
        status: "Copying".into(),
        report: "Done".into(),
        ..cd.clone()
    };
    busy.tracks[0].percent = 40;
    busy.tracks[0].result = "40%".into();
    busy.tracks[1].result = "Done, checked".into();
    busy.tracks[1].playing = true;
    draw(
        "cd busy",
        &request(
            pages::PAGE_CD,
            State {
                cd: Some(busy),
                ..base()
            },
        ),
    );
    draw(
        "cd image",
        &request(
            pages::PAGE_CD,
            State {
                cd: Some(CD { drive: false, ..cd }),
                ..base()
            },
        ),
    );
}
