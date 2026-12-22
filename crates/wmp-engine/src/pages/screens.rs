//! The start page, Updates, Look and About. The other settings pages are in `choices`.

use serde_json::json;
use wmp_core::say;
use wmp_core::words::{tr, tr_any};

use super::sdui::Node;
use super::*;

/// What a path is called, as the last part of it, with either kind of slash.
pub(super) fn base_name(p: &str) -> String {
    let q = p.replace('\\', "/");
    let t = q.trim_end_matches('/');
    let n = if q.is_empty() {
        "."
    } else if t.is_empty() {
        "/"
    } else {
        t.rsplit('/').next().unwrap_or(t)
    };
    if matches!(n, "." | "/" | "") {
        p.to_string()
    } else {
        n.to_string()
    }
}

/// Lexical clean of a `/` path, as the folder part of a path is written.
fn clean_path(p: &str) -> String {
    let rooted = p.starts_with('/');
    let mut out: Vec<&str> = Vec::new();
    for part in p.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                if out.last().is_some_and(|l| *l != "..") {
                    out.pop();
                } else if !rooted {
                    out.push("..");
                }
            }
            s => out.push(s),
        }
    }
    let joined = out.join("/");
    match (rooted, joined.is_empty()) {
        (true, _) => format!("/{joined}"),
        (false, true) => ".".into(),
        _ => joined,
    }
}

/// The folder a path is in, "" when there is none.
pub(super) fn dir_name(p: &str) -> String {
    let q = p.replace('\\', "/");
    let d = match q.rfind('/') {
        Some(i) => clean_path(&q[..=i]),
        None => ".".into(),
    };
    if d == "." { String::new() } else { d }
}

fn drive_what(d: &Drive) -> String {
    if !d.media {
        tr("no disc").into()
    } else if d.audio {
        tr("audio CD").into()
    } else if !d.label.is_empty() {
        d.label.clone()
    } else {
        tr("disc").into()
    }
}

pub(super) fn on_off(on: bool) -> &'static str {
    if on { tr("On") } else { tr("Off") }
}

fn sel_mark(on: bool) -> &'static str {
    if on { tr("Selected") } else { "" }
}

impl Builder {
    /// The row of buttons that moves between the app's pages, and under it the settings' own.
    pub(super) fn nav(&mut self, current: &str) {
        let entries = [
            (PAGE_START, tr("Start"), "home"),
            (PAGE_QUEUE, tr("Queue"), "play"),
            (PAGE_SETTINGS, tr("Settings"), "settings"),
            (PAGE_HELP, tr("Help"), "info"),
            (PAGE_CREDITS, tr("About"), "info"),
        ];
        let settings = choices::is_settings(current);
        let mut kids = Vec::with_capacity(entries.len());
        for (id, label, icon) in entries {
            let here = id == current || (id == PAGE_SETTINGS && settings);
            let v = if here { "primary" } else { "ghost" };
            let to = if id == PAGE_START {
                "/".to_string()
            } else {
                format!("/page/{id}")
            };
            let mut n = button(&format!("nav-{id}"), label, v, Some(navigate(&to)));
            set(&mut n, "icon", json!(icon));
            kids.push(n);
        }
        self.add(row("nav", kids));
        if settings {
            self.settings_nav(current);
        }
        self.now_row();
    }

    pub(super) fn page_notice(&mut self) {
        if !self.st().notice.is_empty() {
            let n = notice("note", "info", "", &self.st().notice.clone());
            self.add(n);
        }
    }

    /// The page with nothing open: open something, drives, recent items.
    pub(super) fn start(&mut self) {
        self.page("WittyMediaPlayer", "play");
        self.add(caption(
            "tagline",
            tr("Video, audio, DVDs and Blu-rays, on this computer."),
        ));
        self.page_notice();
        if self.st().no_sound {
            let words = tr("Everything plays, but nothing will be heard.");
            self.add(notice(
                "no-sound",
                "warning",
                tr("No sound device was found"),
                words,
            ));
            let help = button(
                "no-sound-help",
                tr("What to do"),
                "secondary",
                Some(command("app.sound.help", "", None)),
            );
            self.add(row("no-sound-row", vec![help]));
        }
        self.now_row();
        let mut open = button(
            "open-file",
            tr("Open a file"),
            "primary",
            Some(command("app.openFile", "", None)),
        );
        set(&mut open, "icon", json!("folder"));
        let mut folder = button(
            "open-folder",
            tr("Open a folder"),
            "secondary",
            Some(command("app.openFolder", "", None)),
        );
        set(&mut folder, "icon", json!("disc"));
        let mut queue = button(
            "open-queue",
            tr("Queue"),
            "secondary",
            Some(navigate(&format!("/page/{PAGE_QUEUE}"))),
        );
        set(&mut queue, "icon", json!("play"));
        self.add(row("open", vec![open, folder, queue]));
        self.add(caption(
            "drop",
            tr("Or drop files, a disc image or a folder on this window."),
        ));

        if self.req.drives.is_empty() {
            self.add(list(
                "drives",
                tr("Disc drives"),
                vec![item(
                    "no-drive",
                    tr("No disc drive found"),
                    "",
                    "",
                    "disc",
                    None,
                )],
            ));
        } else {
            // Not a List: its rows are drawn from their own words, so a drive with its buttons would be blank.
            let mut rows = Vec::new();
            for (i, d) in self.req.drives.iter().enumerate() {
                let id = format!("drive-{i}");
                let verb = if d.audio { tr("Open CD") } else { tr("Play") };
                let mut play = button(
                    &format!("{id}-play"),
                    verb,
                    "secondary",
                    Some(command(
                        "app.open",
                        &d.path,
                        Some(props(json!({ "path": d.path }))),
                    )),
                );
                set(
                    &mut play,
                    "a11y",
                    json!(say!("{verb} the disc in {name}", verb, name = d.name)),
                );
                let mut kids = vec![item(&id, &d.name, &drive_what(d), "", "disc", None)];
                if d.media {
                    kids.push(play);
                }
                if d.media && !d.audio {
                    let mut img = button(
                        &format!("{id}-image"),
                        tr("Make image"),
                        "ghost",
                        Some(command(
                            "app.makeImage",
                            &d.path,
                            Some(props(json!({ "path": d.path }))),
                        )),
                    );
                    set(
                        &mut img,
                        "a11y",
                        json!(say!("Make a disc image from {name}", name = d.name)),
                    );
                    kids.push(img);
                }
                rows.push(row(&format!("{id}-row"), kids));
            }
            self.add(text("drives", tr("Disc drives"), "heading"));
            for drive in rows {
                self.add(drive);
            }
        }

        if self.st().recent.is_empty() {
            self.how_to_begin();
        } else {
            let mut rows = Vec::new();
            for (i, r) in self.st().recent.iter().enumerate() {
                let mut trailing = "";
                let mut a = Some(command(
                    "app.open",
                    &r.path,
                    Some(props(json!({ "path": r.path }))),
                ));
                if r.gone {
                    trailing = tr("not found");
                    a = None;
                } else if !r.left.is_empty() {
                    trailing = &r.left;
                }
                rows.push(item(
                    &format!("recent-{i}"),
                    &base_name(&r.path),
                    &dir_name(&r.path),
                    trailing,
                    "video",
                    a,
                ));
            }
            self.add(list("recent", tr("Recent"), rows));
            let mut tools = Vec::new();
            for (i, r) in self.st().recent.iter().enumerate().filter(|(_, r)| r.gone) {
                let name = base_name(&r.path);
                let mut out = button(
                    &format!("recent-{i}-out"),
                    &say!("Forget {name}", name),
                    "ghost",
                    Some(command("app.recent.remove", &r.path, None)),
                );
                set(
                    &mut out,
                    "a11y",
                    json!(say!(
                        "Take {name} off this list, it isn't there any more",
                        name
                    )),
                );
                tools.push(out);
            }
            tools.push(button(
                "recent-clear",
                tr("Clear this list"),
                "ghost",
                Some(command("app.clearRecent", "", None)),
            ));
            self.add(row("recent-tools", tools));
        }
        let d = dock(
            "dock",
            &["select", "back", "options"],
            vec![
                button(
                    "dock-settings",
                    tr("Settings"),
                    "ghost",
                    Some(navigate(&format!("/page/{PAGE_SETTINGS}"))),
                ),
                button(
                    "dock-look",
                    tr("Look"),
                    "ghost",
                    Some(navigate(&format!("/page/{PAGE_LOOK}"))),
                ),
                button(
                    "dock-help",
                    tr("Help"),
                    "ghost",
                    Some(navigate(&format!("/page/{PAGE_HELP}"))),
                ),
            ],
        );
        self.add(d);
    }

    /// The disc modules and their updates.
    pub(super) fn modules(&mut self) {
        self.page(tr("Updates"), "plug");
        self.nav(PAGE_MODULES);
        self.page_notice();
        self.add(para("modules-note", tr("WittyDVD, WittyBluray and WittyCD are built into this player, and a newer one of them comes with a newer player. Looking for updates is the only time this player uses the internet, and it talks only to GitHub.")));
        let mut rows = Vec::new();
        for m in &self.req.modules {
            let mut sub = tr("built in").to_string();
            if !m.note.is_empty() {
                sub.push_str(". ");
                sub.push_str(&m.note);
            }
            rows.push(item(
                &format!("mod-{}", m.id),
                &m.name,
                &sub,
                &m.in_use,
                "plug",
                None,
            ));
        }
        self.add(list("modules", tr("Built in"), rows));
        let version = self.st().version.clone();
        let player = match self
            .st()
            .player_update
            .clone()
            .filter(|u| !u.version.is_empty())
        {
            Some(u) => item(
                "player",
                "WittyMediaPlayer",
                &say!(
                    "Version {version} is ready. Get it from {url}",
                    version = u.version,
                    url = u.url
                ),
                &version,
                "refresh",
                None,
            ),
            None => item("player", "WittyMediaPlayer", "", &version, "refresh", None),
        };
        self.add(list("player-list", tr("Player"), vec![player]));
        if !self.st().module_note.is_empty() {
            let n = notice("modules-status", "info", "", &self.st().module_note.clone());
            self.add(n);
        }
        let mut check = button(
            "check",
            tr("Look for updates now"),
            "primary",
            Some(command("app.modules.check", "", None)),
        );
        set(&mut check, "icon", json!("refresh"));
        self.options();
        let mut buttons = vec![check];
        if self.st().player_update.is_some() {
            buttons.push(button(
                "update-open",
                tr("Open its page in the browser"),
                "secondary",
                Some(command("app.update.open", "", None)),
            ));
        }
        self.add(row("updates-row", buttons));
        self.settings_end(PAGE_MODULES);
    }

    /// The theme picker, with the finish choice and theme import.
    pub(super) fn look(&mut self) {
        self.page(tr("Look"), "palette");
        if !self.st().first_run {
            self.nav(PAGE_LOOK);
        } else {
            self.add(caption("step", tr("Step 1 of 2")));
            self.add(text(
                "welcome",
                tr("Choose how WittyMediaPlayer looks"),
                "pageTitle",
            ));
            self.add(caption(
                "welcome-note",
                tr("You can change this any time in Settings, Look."),
            ));
            let on = || Some(command("app.firstRun.next", "", None));
            self.add(row(
                "first-run",
                vec![
                    button("done", tr("Use this look"), "primary", on()),
                    button(
                        "skip",
                        tr("Skip both steps"),
                        "ghost",
                        Some(command("app.firstRun.done", "", None)),
                    ),
                ],
            ));
            self.options();
        }
        self.page_notice();
        // Imported themes first, each group in the order it came.
        let mut themes = self.st().themes.clone();
        themes.sort_by_key(|t| !t.imported);
        let in_use = self.st().theme.clone();
        let mut cards = Vec::new();
        for t in &themes {
            let mut sub = t.scheme.clone();
            if t.imported {
                sub = format!("imported, {}", t.scheme);
            }
            if t.id == in_use {
                sub.push_str(tr(", in use"));
            }
            let mut c = node(
                "Card",
                &format!("theme-{}", t.id),
                props(
                    json!({ "style": "square", "shape": "square", "title": tr_any(&t.name), "subtitle": sub, "itemId": t.id, "kind": "view", "icon": "palette" }),
                ),
                vec![],
            );
            if !t.desc.is_empty() {
                set(&mut c, "synopsis", json!(t.desc));
            }
            if t.id == in_use {
                set(&mut c, "badges", json!([tr("In use")]));
            }
            c.action = Some(Box::new(command("app.theme.set", &t.id, None)));
            // The card wears the theme it offers: its colours are the page's tokens for it.
            c.tokens = t.tokens.clone();
            cards.push(c);
        }
        if !self.st().theme_note.is_empty() {
            let n = notice("theme-note", "info", "", &self.st().theme_note.clone());
            self.add(n);
        }
        self.add(node(
            "Grid",
            "themes",
            props(json!({ "title": tr("Themes"), "cardStyle": "square", "cardSize": "m" })),
            cards,
        ));
        if self.st().finishes {
            let finish = self.st().finish.clone();
            let opts = [
                (
                    "theme",
                    tr("The theme's own"),
                    tr("Gloss, glass or bevel where the theme asks for it"),
                ),
                ("flat", tr("Flat"), tr("No gloss, glass or bevel anywhere")),
            ];
            let mut rows = Vec::new();
            for (id, label, note) in opts {
                let on = finish == id || (finish.is_empty() && id == "theme");
                rows.push(item(
                    &format!("finish-{id}"),
                    label,
                    note,
                    sel_mark(on),
                    "",
                    Some(command("app.finish.set", id, None)),
                ));
            }
            self.add(list("finish", tr("Finish"), rows));
        }
        let removals: Vec<Node> = themes
            .iter()
            .filter(|t| t.imported)
            .map(|t| {
                item(
                    &format!("remove-{}", t.id),
                    &say!("Remove {name}", name = t.name),
                    tr("Takes this imported theme off this computer"),
                    "",
                    "trash",
                    Some(command("app.theme.remove", &t.id, None)),
                )
            })
            .collect();
        if !removals.is_empty() {
            self.add(list("imported", tr("Imported themes"), removals));
        }
        let mut imp = button(
            "import",
            tr("Import a theme…"),
            "secondary",
            Some(command("app.theme.import", "", None)),
        );
        set(&mut imp, "icon", json!("plus"));
        self.add(row("tools", vec![imp]));
        self.add(caption("import-note", tr("A ZIP with theme.json and theme.css, as WittyMediaServer reads: variables and fonts only. Anything else in the CSS is refused and the first rule is named.")));
        if self.st().first_run {
            self.add(dock("dock", &["select", "back"], vec![]));
        } else {
            self.options();
            self.settings_end(PAGE_LOOK);
        }
    }

    pub(super) fn about(&mut self) {
        self.page(tr("About"), "info");
        self.nav(PAGE_CREDITS);
        let v = self.st().version.clone();
        self.add(text(
            "about-title",
            &say!("WittyMediaPlayer {v}", v),
            "title",
        ));
        self.add(para("about-what", tr("A player for video, audio, DVDs and Blu-rays on your own computer, with real disc menus. No server, no account, no telemetry.")));
        self.add(para("about-built", tr("Built in Rust on FFmpeg and WittyMediaClient's drawing, and on WittyDVD, WittyBluray, WittyCD, WittyDisc and WittyModule. Its pages and themes are WittyMediaServer's: server-driven UI, drawn here from the player's own data.")));
        self.add(para("about-cd", tr("If you ask, CD names come from MusicBrainz and covers from the Cover Art Archive, and copies of CDs are compared with other people's in the AccurateRip and CUETools databases. They are sent the disc's table of contents, and nothing else leaves this computer.")));
        self.add(caption("about-licence", tr("GNU GPL v3.0 or later. The disc libraries it is built from are under the GNU AGPL v3.0 or later.")));
        let mut credits = button(
            "about-credits",
            tr("Open-source credits"),
            "secondary",
            Some(command("app.credits", "", None)),
        );
        set(&mut credits, "icon", json!("info"));
        self.add(row("about-more", vec![credits]));
        self.add(dock("dock", &["select", "back"], vec![]));
    }
}
