//! Tests of the pages. The documents are decoded strictly, as the window's renderer reads them.

use std::collections::BTreeMap;

use serde_json::Value;

use super::disc::MAX_CHOICES;
use super::remote::{RemoteTable, load_remote};
use super::sdui::{self, ACT_COMMAND, ACT_NAVIGATE, Document, Node};
use super::*;

fn sample_guide() -> Guide {
    let choice = |id: &str, label: &str, dur: f64, title: i64| Choice {
        id: id.into(),
        label: label.into(),
        duration_sec: dur,
        title,
        ..Choice::default()
    };
    Guide {
        feature: Choice {
            chapters: 12,
            titles: vec![3],
            main: true,
            ..choice("f", "Title 3", 6000.0, 3)
        },
        why: "It is the longest title with chapters.".into(),
        reasons: vec!["Twelve chapters".into(), "Longest by far".into()],
        level: "high".into(),
        confidence: 0.93,
        versions: vec![choice("v1", "Extended cut", 6600.0, 4)],
        episodes: vec![Choice {
            start_sec: 43.0,
            ..choice("e1", "Episode 1", 1300.0, 5)
        }],
        play_all: choice("all", "Play all", 0.0, 5),
        others: vec![Choice {
            detail: "trailer".into(),
            ..choice("o1", "Trailer", 90.0, 9)
        }],
        decoys: 2,
        repair_count: 5,
        repairs: ["a", "b", "c", "d", "e"].map(String::from).to_vec(),
        padded_sectors: 3,
        warnings: vec!["A warning".into()],
        ..Guide::default()
    }
}

fn state() -> State {
    State {
        version: "0.2.0".into(),
        recent: vec![
            Recent {
                path: "C:\\Movies\\film.mkv".into(),
                gone: false,
            },
            Recent {
                path: "/tmp/gone.iso".into(),
                gone: true,
            },
        ],
        player_update: Some(PlayerUpdate {
            version: "0.2.1".into(),
            url: "https://github.com/example/releases/v0.2.1".into(),
        }),
        themes: vec![
            Theme {
                id: "default".into(),
                name: "Witty".into(),
                scheme: "dark".into(),
                tokens: BTreeMap::from([
                    ("bg".into(), "#101114".into()),
                    ("accent".into(), "#e4e6eb".into()),
                ]),
                ..Theme::default()
            },
            Theme {
                id: "my".into(),
                name: "Mine".into(),
                scheme: "light".into(),
                imported: true,
                ..Theme::default()
            },
        ],
        theme: "default".into(),
        finishes: true,
        disc: Some(Disc {
            kind: "dvd".into(),
            label: "FILM".into(),
            guide: Some(sample_guide()),
            playing_title: 9,
            chosen: "v1".into(),
        }),
        cd: Some(CD {
            title: "Album".into(),
            artist: "Band".into(),
            formats: vec!["FLAC".into(), "MP3".into()],
            format: "FLAC".into(),
            qualities: vec!["5".into(), "8".into()],
            quality: "5".into(),
            tracks: vec![
                CDTrack {
                    number: 1,
                    title: "One".into(),
                    duration_sec: 180.0,
                    checked: true,
                    ..CDTrack::default()
                },
                CDTrack {
                    number: 2,
                    duration_sec: 200.0,
                    percent: 40,
                    ..CDTrack::default()
                },
                CDTrack {
                    number: 3,
                    data: true,
                    ..CDTrack::default()
                },
            ],
            template: "{artist}/{title}".into(),
            drive: true,
            can_look_up: true,
            ..CD::default()
        }),
        remote: RemoteState {
            kind: "dvd".into(),
            angles: 1,
            page: 0,
        },
        ..State::default()
    }
}

fn request(page: &str) -> Request {
    Request {
        page: page.into(),
        width: 1100,
        height: 760,
        state: state(),
        modules: vec![Module {
            id: "wittydvdplayer".into(),
            name: "WittyDVD".into(),
            in_use: "0.2.0".into(),
            builtin: true,
            note: "ok".into(),
        }],
        drives: vec![
            Drive {
                path: "D:\\".into(),
                name: "D:".into(),
                media: true,
                label: "FILM".into(),
                audio: false,
            },
            Drive {
                path: "E:\\".into(),
                name: "E:".into(),
                media: true,
                audio: true,
                label: String::new(),
            },
            Drive {
                path: "F:\\".into(),
                name: "F:".into(),
                ..Drive::default()
            },
        ],
    }
}

/// Renders a page and reads it back strictly, as a client does.
fn decode_req(req: &Request) -> Document {
    let json = render_json(req).unwrap_or_else(|e| panic!("{}: {e}", req.page));
    serde_json::from_value(json).unwrap_or_else(|e| panic!("{}: {e}", req.page))
}

fn decode(page: &str) -> Document {
    decode_req(&request(page))
}

fn walk(n: &Node, f: &mut impl FnMut(&Node)) {
    f(n);
    for c in &n.children {
        walk(c, f);
    }
}

fn valid_id(s: &str) -> bool {
    (1..=128).contains(&s.len())
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | ':' | '~' | '-'))
}

fn texts_of(doc: &Document) -> String {
    let mut all = Vec::new();
    walk(&doc.root, &mut |n| {
        for k in ["text", "title", "subtitle", "trailing", "label"] {
            if let Some(s) = n.props.get(k).and_then(Value::as_str) {
                all.push(s.to_string());
            }
        }
    });
    all.join("\n")
}

// Was: engine/internal/pages/pages_test.go:TestEveryPageIsAValidDocument
#[test]
fn every_page_is_a_valid_document() {
    for p in ALL_PAGES {
        let doc = decode(p);
        assert!(
            doc.version == sdui::VERSION && doc.root.component == "Page" && doc.page.id == *p,
            "{p}"
        );
        let mut seen = std::collections::HashSet::new();
        let mut order = 0;
        walk(&doc.root, &mut |n| {
            assert!(valid_id(&n.id), "{p}: bad id {:?}", n.id);
            assert!(seen.insert(n.id.clone()), "{p}: duplicate id {:?}", n.id);
            assert!(
                witty_screens::catalogue::component(&n.component).is_some(),
                "{p}: {:?} is not in the catalogue",
                n.component
            );
            if let Some(f) = &n.focus {
                order += 1;
                assert_eq!(f.order, order, "{p}: focus order of {}", n.id);
            }
            assert!(
                !(witty_screens::focusable(n, false)
                    && n.component != "Card"
                    && n.focus.is_none()
                    && n.action.is_some()),
                "{p}: {} can be acted on and has no focus",
                n.id
            );
            if let Some(a) = &n.action {
                match a.kind.as_str() {
                    ACT_NAVIGATE => {
                        assert!(
                            witty_screens::valid_route(&a.to),
                            "{p}: {} routes to {:?}",
                            n.id,
                            a.to
                        );
                        if let Some(page) = a.to.strip_prefix("/page/") {
                            assert!(
                                ALL_PAGES.contains(&page),
                                "{p}: {} opens a page that doesn't exist: {:?}",
                                n.id,
                                a.to
                            );
                        }
                    }
                    ACT_COMMAND => assert!(
                        ACTIONS.contains(&a.op.as_str()),
                        "{p}: {} uses {:?}, which the window doesn't carry out",
                        n.id,
                        a.op
                    ),
                    other => panic!("{p}: {} has action type {other:?}", n.id),
                }
            }
        });
    }
}

// Was: engine/internal/pages/pages_test.go:TestStartListsDrivesAndRecent
#[test]
fn start_lists_drives_and_recent() {
    let doc = decode(PAGE_START);
    let (mut play, mut image, mut gone) = (Vec::new(), Vec::new(), Vec::new());
    walk(&doc.root, &mut |n| {
        if n.component == "Button" && n.id.ends_with("-play") {
            let mut label = n.props["label"].as_str().unwrap().to_string();
            if n.action.is_none() {
                label.push_str("(off)");
            }
            play.push(label);
        } else if n.component == "Button" && n.id.ends_with("-image") {
            image.push(n.id.clone());
        } else if n.component == "ListItem"
            && n.props.get("trailing").and_then(Value::as_str) == Some("not found")
        {
            gone.push(n.id.clone());
            assert!(n.action.is_none(), "a missing file must not open");
        }
    });
    assert_eq!(play, ["Play", "Open CD", "Play(off)"], "drive buttons");
    assert_eq!(
        image.len(),
        1,
        "a CD's image is made on its own screen, an empty drive has nothing: {image:?}"
    );
    assert_eq!(gone.len(), 1, "missing recent: {gone:?}");
}

// Was: engine/internal/pages/pages_test.go:TestRemoteKeepsEveryKeyAndDimsByKind
#[test]
fn remote_keeps_every_key_and_dims_by_kind() {
    let table = load_remote().unwrap();
    for kind in ["dvd", "bluray", "video", "cd"] {
        for angles in [1, 3] {
            let mut req = request(PAGE_REMOTE);
            req.width = 1600;
            req.state.remote = RemoteState {
                kind: kind.into(),
                angles,
                page: 0,
            };
            let doc = decode_req(&req);
            let mut got = std::collections::BTreeSet::new();
            let mut dimmed = BTreeMap::new();
            walk(&doc.root, &mut |n| {
                if let Some(k) = n.props.get("key").and_then(Value::as_str) {
                    got.insert(k.to_string());
                    let d = n.props.get("dimmed") == Some(&Value::Bool(true));
                    dimmed.insert(k.to_string(), d);
                    assert!(
                        !(d && n.action.is_some() || !d && n.action.is_none()),
                        "{kind}: key {k} dimmed {d} but action {:?}",
                        n.action
                    );
                }
            });
            for k in &table.keys {
                assert!(
                    got.contains(&k.id),
                    "{kind}: key {} is missing: keys are never hidden",
                    k.id
                );
            }
            let want = table.dimmed(kind, angles);
            for (id, d) in &dimmed {
                assert_eq!(*d, want.contains(id), "{kind}/{angles} angles: key {id}");
            }
        }
    }
    let dim = table.dimmed("dvd", 3);
    assert!(
        dim.contains("red") && !dim.contains("angle"),
        "a DVD dims the colour keys and not ANGLE: {dim:?}"
    );
    let dim = table.dimmed("bluray", 1);
    assert!(
        dim.contains("angle") && !dim.contains("red"),
        "a one-angle Blu-ray dims ANGLE only: {dim:?}"
    );
}

// Was: engine/internal/pages/pages_test.go:TestNarrowRemoteIsTwoPages
#[test]
fn narrow_remote_is_two_pages() {
    let mut req = request(PAGE_REMOTE);
    req.width = 420;
    req.state.remote = RemoteState {
        kind: "dvd".into(),
        angles: 1,
        page: 1,
    };
    let doc = decode_req(&req);
    let mut keys = std::collections::BTreeSet::new();
    walk(&doc.root, &mut |n| {
        if let Some(k) = n.props.get("key").and_then(Value::as_str) {
            keys.insert(k.to_string());
        }
    });
    assert!(
        keys.contains("1") && !keys.contains("play"),
        "page 1 holds the digits and colours: {keys:?}"
    );
}

// Was: engine/internal/pages/pages_test.go:TestDiscPagesNeedADiscAndSayWhy
#[test]
fn disc_pages_need_a_disc_and_say_why() {
    let mut req = request(PAGE_DISC);
    req.state.disc = None;
    assert_eq!(
        render(&req).unwrap_err(),
        PageError::NoDisc,
        "a disc page with no disc open must be an error"
    );
    let joined = texts_of(&decode(PAGE_WHY));
    for want in ["longest title", "93%", "never from unlocking"] {
        assert!(joined.contains(want), "why page lacks {want:?}:\n{joined}");
    }
}

// Was: engine/internal/pages/pages_test.go:TestDiscPageOffersTheViewersChoices
#[test]
fn disc_page_offers_the_viewers_choices() {
    let doc = decode(PAGE_DISC);
    let mut ops = std::collections::BTreeSet::new();
    walk(&doc.root, &mut |n| {
        if let Some(a) = n.action.as_ref().filter(|a| a.kind == ACT_COMMAND) {
            ops.insert(a.op.clone());
        }
    });
    for op in ["app.disc.choose", "app.disc.makeMain", "app.disc.forget"] {
        assert!(ops.contains(op), "missing {op}");
    }
}

// Was: engine/internal/pages/pages_test.go:TestLookGivesEachThemeItsOwnColours
#[test]
fn look_gives_each_theme_its_own_colours() {
    let doc = decode(PAGE_LOOK);
    let mut cards = Vec::new();
    walk(&doc.root, &mut |n| {
        if n.component == "Card" {
            cards.push(n.clone());
        }
    });
    assert!(
        cards.len() == 2 && cards[0].props["itemId"] == "my",
        "imported themes come first: {cards:?}"
    );
    assert_eq!(
        cards[1].tokens.get("accent").map(String::as_str),
        Some("#e4e6eb"),
        "a theme's card wears its own tokens"
    );
}

// Was: engine/internal/pages/pages_test.go:TestCDPage
#[test]
fn cd_page() {
    let doc = decode(PAGE_CD);
    let (mut tracks, mut ticked) = (0, 0);
    walk(&doc.root, &mut |n| {
        if n.component == "Track" {
            tracks += 1;
            if n.props["checked"] == true {
                ticked += 1;
            }
            assert!(
                !(n.props["number"] == 3 && n.action.is_some()),
                "a data track can't be played from here"
            );
        }
    });
    assert_eq!((tracks, ticked), (3, 1));
}

// The header counts tracks in words that fit one, and what a lookup found is said under its button.
#[test]
fn cd_page_says_one_track_and_the_lookup() {
    let texts = texts_of(&decode(PAGE_CD));
    assert!(
        texts.contains("Band · 3 tracks") && !texts.contains("names from"),
        "{texts}"
    );
    let mut req = request(PAGE_CD);
    let cd = req.state.cd.as_mut().expect("the state has a CD");
    cd.tracks.truncate(1);
    cd.lookup = "Names from the lookup.".into();
    let texts = texts_of(&decode_req(&req));
    assert!(
        texts.contains("Band · 1 track") && !texts.contains("1 tracks"),
        "{texts}"
    );
    assert!(texts.contains("Names from the lookup."), "{texts}");
}

// Was: engine/internal/pages/pages_test.go:TestUnknownPage
#[test]
fn unknown_page() {
    let req = Request {
        page: "nope".into(),
        ..Request::default()
    };
    assert_eq!(
        render(&req).unwrap_err(),
        PageError::UnknownPage("nope".into())
    );
}

// Was: engine/internal/pages/pages_test.go:TestDocumentIsJSONAsTheServerWritesIt
#[test]
fn document_is_json_as_the_server_writes_it() {
    let m = render_json(&request(PAGE_START)).unwrap();
    for k in ["version", "page", "layout", "root", "meta"] {
        assert!(m.get(k).is_some(), "no {k:?}");
    }
}

// Was: engine/internal/pages/pages_test.go:TestWhyPageSaysEverythingTheOldTextDid
#[test]
fn why_page_says_everything_the_old_text_did() {
    let mut req = request(PAGE_WHY);
    req.state.disc = Some(Disc {
        kind: "dvd".into(),
        label: "FILM".into(),
        guide: Some(Guide {
            feature: Choice {
                id: "feature".into(),
                label: "Titles 7, 3, 9, 2".into(),
                title: 7,
                titles: vec![7, 3, 9, 2],
                duration_sec: 7200.0,
                chapters: 30,
                one_stream: true,
                ..Choice::default()
            },
            why: "Title 7 is the main feature because the disc starts it by itself.".into(),
            level: "high".into(),
            confidence: 0.99,
            reasons: vec!["It plays first".into()],
            warnings: vec!["The disc has 9 decoy titles.".into()],
            ..Guide::default()
        }),
        ..Disc::default()
    });
    let got = texts_of(&decode_req(&req));
    for want in [
        "Title 7 is the main feature because the disc starts it by itself.",
        "high (99%).",
        "Length: 2:00:00, 30 chapters.",
        "4 titles (7, 3, 9, 2). They play here as one film",
        "The disc has 9 decoy titles.",
        "never from unlocking anything",
    ] {
        assert!(got.contains(want), "missing {want:?} in:\n{got}");
    }
    // A Blu-ray says playlist, and a module with no guide says why there is none.
    req.state.disc = Some(Disc {
        kind: "bluray".into(),
        guide: Some(Guide {
            feature: Choice {
                id: "f".into(),
                label: "Playlist 00100".into(),
                duration_sec: 6084.7,
                chapters: 11,
                ..Choice::default()
            },
            level: "medium".into(),
            confidence: 0.7,
            ..Guide::default()
        }),
        ..Disc::default()
    });
    assert_eq!(decode_req(&req).page.title, "Why this playlist");
    req.state.disc = Some(Disc {
        kind: "dvd".into(),
        ..Disc::default()
    });
    let got = texts_of(&decode_req(&req));
    assert!(
        got.contains("from before it could say why"),
        "no guide: {got}"
    );
}

// Was: engine/internal/pages/pages_test.go:TestDiagnosisCountsWhatWasMendedAndLost
#[test]
fn diagnosis_counts_what_was_mended_and_lost() {
    let mut req = request(PAGE_DIAGNOSIS);
    req.state.disc = Some(Disc {
        kind: "bluray".into(),
        guide: Some(Guide {
            feature: Choice {
                id: "f".into(),
                ..Choice::default()
            },
            repair_count: 5,
            repairs: ["a", "b", "c", "d", "e"].map(String::from).to_vec(),
            padded_sectors: 2,
            decoys: 9,
            ..Guide::default()
        }),
        ..Disc::default()
    });
    let got = texts_of(&decode_req(&req));
    for want in [
        "playlists, clip information and stream files disagree in 5 places",
        "and 1 more",
        "Sectors that couldn't be read",
        "9",
    ] {
        assert!(got.contains(want), "missing {want:?} in:\n{got}");
    }
    req.state.disc = Some(Disc {
        kind: "dvd".into(),
        guide: Some(Guide {
            feature: Choice {
                id: "f".into(),
                ..Choice::default()
            },
            ..Guide::default()
        }),
        ..Disc::default()
    });
    assert!(
        texts_of(&decode_req(&req)).contains("Nothing needed mending"),
        "a clean disc says so"
    );
}

// Was: engine/internal/pages/pages_test.go:TestSettingsCreditsVLCWhereItIsChosen
#[test]
fn settings_credits_vlc_where_it_is_chosen() {
    assert!(
        texts_of(&decode(PAGE_SETTINGS)).contains("VideoLAN"),
        "the VLC credit must be on the page that chooses it"
    );
}

// Was: engine/internal/pages/pages_test.go:TestAGuideIsCutAndCleaned
#[test]
fn a_guide_is_cut_and_cleaned() {
    let mut g = Guide {
        level: "weird".into(),
        confidence: 7.0,
        decoys: -3,
        warnings: vec![" ".into(), "x".into()],
        ..Guide::default()
    };
    for _ in 0..500 {
        g.others.push(Choice {
            id: "t".into(),
            label: "T".into(),
            ..Choice::default()
        });
    }
    g.others.push(Choice {
        label: "no id".into(),
        ..Choice::default()
    });
    g.clean();
    assert!(
        g.others.len() == MAX_CHOICES
            && g.level == "low"
            && g.confidence == 1.0
            && g.decoys == 0
            && g.warnings.len() == 1,
        "{} {} {} {} {:?}",
        g.others.len(),
        g.level,
        g.confidence,
        g.decoys,
        g.warnings
    );
}

// Was: engine/internal/pages/pages_test.go:TestWhyPageForAGuideWithNoFeature
#[test]
fn why_page_for_a_guide_with_no_feature() {
    let mut req = request(PAGE_WHY);
    req.state.disc = Some(Disc {
        kind: "bluray".into(),
        guide: Some(Guide::default()),
        ..Disc::default()
    });
    let got = texts_of(&decode_req(&req));
    assert!(
        got.contains("found nothing"),
        "a guide with no feature says so: {got}"
    );
}

// Was: engine/pages_helper_test.go:TestHelperMakesPages (the page half; the helper half is in helper.rs)
// The page no longer installs or goes back (RUST-PORT.md, decision 3): it lists the built-in modules and a player
// update on offer.
#[test]
fn modules_page_lists_each_module_and_the_player_update() {
    let mut req = Request {
        page: PAGE_MODULES.into(),
        width: 900,
        height: 700,
        ..Request::default()
    };
    req.state.version = "0.2.0".into();
    req.state.player_update = Some(PlayerUpdate {
        version: "9.9.9".into(),
        url: "https://github.com/example/releases/v9.9.9".into(),
    });
    req.modules = ["wittydvdplayer", "wittyblurayplayer", "wittycdplayer"]
        .iter()
        .map(|id| Module {
            id: (*id).into(),
            name: (*id).into(),
            ..Module::default()
        })
        .collect();
    let doc = decode_req(&req);
    let (mut names, mut offered, mut changes) = (0, false, 0);
    walk(&doc.root, &mut |n| {
        if n.component == "ListItem" && n.id.starts_with("mod-") {
            names += 1;
        }
        offered |= n.id == "player" && serde_json::to_string(n).unwrap().contains("9.9.9");
        if n.action
            .as_ref()
            .is_some_and(|a| a.op == "app.modules.install" || a.op == "app.modules.back")
        {
            changes += 1;
        }
    });
    assert_eq!(
        (names, offered, changes),
        (3, true, 0),
        "modules listed {names}, offer shown {offered}, install or back buttons {changes}"
    );
    assert!(!ACTIONS.contains(&"app.modules.install") && !ACTIONS.contains(&"app.modules.back"));
}

#[test]
fn a_path_is_named_and_placed_as_the_window_shows_it() {
    use super::screens::{base_name, dir_name};
    assert_eq!(base_name("C:\\Movies\\film.mkv"), "film.mkv");
    assert_eq!(dir_name("C:\\Movies\\film.mkv"), "C:/Movies");
    assert_eq!(base_name("plain.mkv"), "plain.mkv");
    assert_eq!(dir_name("plain.mkv"), "");
    assert_eq!(dir_name("/film.mkv"), "/");
    assert_eq!(base_name("/"), "/");
    assert_eq!(base_name("/a/b/"), "b");
}

#[test]
fn format_times_read_like_a_clock() {
    assert_eq!(format_time(0.0), "0:00");
    assert_eq!(format_time(f64::NAN), "0:00");
    assert_eq!(format_time(-3.0), "0:00");
    assert_eq!(format_time(3599.9), "59:59");
    assert_eq!(format_time(3600.0), "1:00:00");
    assert_eq!(format_time(7384.0), "2:03:04");
}

#[test]
fn the_remote_table_is_the_catalogues() {
    let t: RemoteTable = load_remote().unwrap();
    assert_eq!(t.keys.len(), 33);
    assert_eq!(t.pages.len(), 2);
    for k in ["dvd", "bluray", "video", "cd"] {
        assert!(t.kinds.contains_key(k), "{k}");
    }
}

/// Reads a document the Go provider wrote (SDUI 1, catalogue 8) as a current one: the envelope is replaced, the tree
/// is the same shape.
fn as_current(mut v: Value) -> witty_screens::Document {
    let m = v.as_object_mut().expect("a document is an object");
    m.remove("catalog");
    m.remove("layout");
    m.insert("version".into(), sdui::VERSION.into());
    serde_json::from_value(v).expect("the old tree reads as a current one")
}

/// What a page says and does, as a renderer is told it and without pixels: every part's text and action, and the
/// order focus goes in; and each action in full, as the window carries it out.
fn says_and_does(doc: &witty_screens::Document) -> Value {
    let mut actions = Vec::new();
    walk(&doc.root, &mut |n| {
        if let Some(a) = &n.action {
            actions.push(serde_json::json!({ "id": n.id, "action": a }));
        }
    });
    let n = witty_screens::normalise(doc);
    let text: Vec<Value> = n
        .visible
        .iter()
        .map(|e| serde_json::json!({ "id": e.id, "type": e.kind, "text": e.text, "buttons": e.buttons, "action": e.action }))
        .collect();
    serde_json::json!({
        "title": doc.page.title,
        "text": text,
        "plain": n.visible.iter().flat_map(|e| e.text.values()).map(|t| witty_screens::plain_text(t)).collect::<Vec<_>>(),
        "actions": actions,
        "focus": n.focus.order,
        "start": n.focus.default,
    })
}

/// Every page of a set of requests the Go provider answered, compared with what this one makes: the same text, the
/// same actions and the same focus order. The expected documents are the Go provider's own (SDUI 1), kept as it
/// wrote them; they are read as current documents and both are compared through `witty_screens::normalise`.
// Was: new, the old pages were checked against the server's decoder only (replaces the comparison of raw v1 JSON)
#[test]
fn documents_say_and_do_what_the_go_provider_wrote() {
    #[derive(serde::Deserialize)]
    struct Item {
        request: Request,
        modules: Vec<Module>,
        drives: Vec<Drive>,
    }
    #[derive(serde::Deserialize)]
    struct Fixture {
        requests: Vec<Item>,
        expected: Vec<Value>,
    }
    let fx: Fixture = serde_json::from_str(include_str!("parity.json")).unwrap();
    assert_eq!(fx.requests.len(), fx.expected.len());
    for (i, (it, want)) in fx.requests.into_iter().zip(fx.expected).enumerate() {
        let mut req = it.request;
        req.modules = it.modules;
        req.drives = it.drives;
        let name = format!("#{i} {} at {}", req.page, req.width);
        match render_json(&req) {
            Ok(mut got) => {
                got.as_object_mut().unwrap().remove("layout");
                let got = serde_json::from_value::<witty_screens::Document>(got).expect(&name);
                let want = as_current(want);
                assert_eq!(says_and_does(&got), says_and_does(&want), "{name}");
            }
            Err(e) => assert_eq!(
                serde_json::json!({ "error": e.to_string() }),
                want,
                "{name}"
            ),
        }
    }
}

/// Properties the player's own pages carry that the catalogue doesn't list. The window reads them: a key of
/// WittyRemote (`key`, `dimmed`, `group`, `role`), the ticks and the rename of a CD track (`checked`, `toggle`,
/// `rename`, `note`, `selectable`), a button's spoken name (`a11y`) and its tone. A client that doesn't know one
/// ignores it, and the page still reads and acts.
const PLAYER_PROPERTIES: &[&str] = &[
    "Button.a11y",
    "Button.dimmed",
    "Button.group",
    "Button.key",
    "Button.tone",
    "Stack.group",
    "Stack.role",
    "Track.checked",
    "Track.note",
    "Track.rename",
    "Track.toggle",
    "TrackList.selectable",
];

// Was: new, the catalogue of the version the window reads says which properties a node has
#[test]
fn every_property_is_one_the_catalogue_gives_the_component() {
    let mut bad = std::collections::BTreeSet::new();
    for p in ALL_PAGES {
        walk(&decode(p).root, &mut |n| {
            let spec = witty_screens::catalogue::component(&n.component).unwrap();
            for key in n.props.keys() {
                let full = format!("{}.{key}", n.component);
                if !spec
                    .props
                    .iter()
                    .chain(&spec.rendered)
                    .any(|s| s.name == *key)
                    && !PLAYER_PROPERTIES.contains(&full.as_str())
                {
                    bad.insert(full);
                }
            }
        });
    }
    assert!(
        bad.is_empty(),
        "properties the catalogue doesn't have: {bad:?}"
    );
}
