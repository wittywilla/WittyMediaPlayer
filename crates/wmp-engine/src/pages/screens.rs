//! The start page, Settings, Disc modules, Look and About.

use serde_json::json;

use super::sdui::Node;
use super::*;

/// The credit the VLC option carries wherever the libraries are named.
pub const VLC_CREDIT: &str = "VLC and libVLC are made by VideoLAN and the VLC contributors (videolan.org), and are free software under the LGPL 2.1 or later. Thank you to them. WittyMediaPlayer isn't part of VLC or made by VideoLAN.";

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
        "no disc".into()
    } else if d.audio {
        "audio CD".into()
    } else if !d.label.is_empty() {
        d.label.clone()
    } else {
        "disc".into()
    }
}

pub(super) fn on_off(on: bool) -> &'static str {
    if on { "On" } else { "Off" }
}

fn sel_mark(on: bool) -> &'static str {
    if on { "Selected" } else { "" }
}

impl Builder {
    /// The row of buttons that moves between the app's pages.
    fn nav(&mut self, current: &str) {
        let entries = [
            (PAGE_START, "Start", "home"),
            (PAGE_SETTINGS, "Playback", "settings"),
            (PAGE_MODULES, "Disc modules", "plug"),
            (PAGE_LOOK, "Look", "palette"),
            (PAGE_CREDITS, "About", "info"),
        ];
        let mut kids = Vec::with_capacity(entries.len());
        for (id, label, icon) in entries {
            let v = if id == current { "primary" } else { "ghost" };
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
        self.add(text("brand", "WittyMediaPlayer", "display"));
        self.add(caption(
            "tagline",
            "Video, audio, DVDs and Blu-rays, on this computer.",
        ));
        self.page_notice();
        let mut open = button(
            "open-file",
            "Open a file",
            "primary",
            Some(command("app.openFile", "", None)),
        );
        set(&mut open, "icon", json!("folder"));
        let mut folder = button(
            "open-folder",
            "Open a disc folder",
            "secondary",
            Some(command("app.openFolder", "", None)),
        );
        set(&mut folder, "icon", json!("disc"));
        self.add(row("open", vec![open, folder]));
        self.add(caption(
            "drop",
            "Or drop a file, a disc image or a disc folder on this window.",
        ));

        if self.req.drives.is_empty() {
            self.add(list(
                "drives",
                "Disc drives",
                vec![item(
                    "no-drive",
                    "No disc drive found",
                    "",
                    "",
                    "disc",
                    None,
                )],
            ));
        } else {
            let mut rows = Vec::new();
            for (i, d) in self.req.drives.iter().enumerate() {
                let id = format!("drive-{i}");
                let verb = if d.audio { "Open CD" } else { "Play" };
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
                    json!(format!("{verb} the disc in {}", d.name)),
                );
                if !d.media {
                    play.action = None; // nothing to open: a button with no action is drawn disabled
                }
                let mut kids = vec![item(&id, &d.name, &drive_what(d), "", "disc", None), play];
                if d.media && !d.audio {
                    let mut img = button(
                        &format!("{id}-image"),
                        "Make image",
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
                        json!(format!("Make a disc image from {}", d.name)),
                    );
                    kids.push(img);
                }
                rows.push(row(&format!("{id}-row"), kids));
            }
            self.add(list("drives", "Disc drives", rows));
        }

        if self.st().recent.is_empty() {
            self.add(list(
                "recent",
                "Recent",
                vec![item("recent-none", "Nothing opened yet", "", "", "", None)],
            ));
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
                    trailing = "not found";
                    a = None;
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
            rows.push(button(
                "recent-clear",
                "Clear this list",
                "ghost",
                Some(command("app.clearRecent", "", None)),
            ));
            self.add(list("recent", "Recent", rows));
        }
        if self.st().use_vlc {
            self.add(notice(
                "vlc-credit",
                "info",
                "Playing through VLC's libraries",
                VLC_CREDIT,
            ));
        }
        let d = dock(
            "dock",
            &["select", "back", "options"],
            vec![
                button(
                    "dock-settings",
                    "Settings",
                    "ghost",
                    Some(navigate(&format!("/page/{PAGE_SETTINGS}"))),
                ),
                button(
                    "dock-look",
                    "Look",
                    "ghost",
                    Some(navigate(&format!("/page/{PAGE_LOOK}"))),
                ),
            ],
        );
        self.add(d);
    }

    /// File, Settings: what plays the media.
    pub(super) fn settings(&mut self) {
        self.page("Settings", "settings");
        self.nav(PAGE_SETTINGS);
        self.page_notice();
        let use_vlc = self.st().use_vlc;
        self.add(list(
            "engine",
            "What plays your media",
            vec![
                item(
                    "engine-builtin",
                    "Built in (FFmpeg, built for this player)",
                    "The lightest choice, and the one tested most. Subtitles and menus are at their best here.",
                    sel_mark(!use_vlc),
                    "play",
                    Some(command("app.vlc.set", "", Some(props(json!({ "on": false }))))),
                ),
                item(
                    "engine-vlc",
                    "VLC libraries, from a VLC on this computer",
                    "Useful for a format the built-in choice can't play, and it plays surround sound. Disc menus still come from WittyDVD and WittyBluray, and copy-protected discs are still refused: VLC's own disc modules aren't used.",
                    sel_mark(use_vlc),
                    "play",
                    Some(command("app.vlc.set", "", Some(props(json!({ "on": true }))))),
                ),
            ],
        ));
        if use_vlc {
            let mut folder = self.st().vlc_folder.clone();
            if folder.is_empty() {
                folder = "Not chosen: look for VLC on this computer".into();
            }
            self.add(list(
                "vlc",
                "VLC",
                vec![item(
                    "vlc-folder",
                    "VLC's folder",
                    &folder,
                    "Choose…",
                    "folder",
                    Some(command("app.vlc.folder", "", None)),
                )],
            ));
            if !self.st().vlc_status.is_empty() {
                let n = notice("vlc-status", "info", "", &self.st().vlc_status.clone());
                self.add(n);
            }
        }
        self.add(caption("vlc-credit", VLC_CREDIT));
        let (locks, forced) = (self.st().obey_locks, self.st().forced_subs);
        self.add(list(
            "disc-options",
            "Discs",
            vec![
                item(
                    "obey-locks",
                    "Obey the disc's restrictions",
                    "Some discs forbid skipping warnings or changing tracks at certain points, as a disc player would.",
                    on_off(locks),
                    "lock",
                    Some(command("app.disc.locks", "", Some(props(json!({ "on": !locks }))))),
                ),
                item(
                    "forced",
                    "Show forced captions when subtitles are off",
                    "",
                    on_off(forced),
                    "subtitles",
                    Some(command("app.disc.forced", "", Some(props(json!({ "on": !forced }))))),
                ),
            ],
        ));
        if let Some(java) = self.st().java.clone() {
            let folder = if java.folder.is_empty() {
                "Not chosen: look for Java on this computer".to_string()
            } else {
                java.folder.clone()
            };
            self.add(list(
                "java",
                "Java, for Blu-ray menus that are programs",
                vec![item(
                    "java-folder",
                    "Java's folder",
                    &folder,
                    "Choose…",
                    "folder",
                    Some(command("app.java.folder", "", None)),
                )],
            ));
            if !java.status.is_empty() {
                let n = notice("java-status", "info", "", &java.status);
                self.add(n);
            }
        }
        self.add(dock("dock", &["select", "back"], vec![]));
    }

    /// The disc modules and their updates.
    pub(super) fn modules(&mut self) {
        self.page("Disc modules", "plug");
        self.nav(PAGE_MODULES);
        self.page_notice();
        self.add(para("modules-note", "WittyDVD, WittyBluray and WittyCD are built into this player, and a newer one of them comes with a newer player. Looking for updates is the only time this player uses the internet, and it talks only to GitHub."));
        let mut rows = Vec::new();
        for m in &self.req.modules {
            let mut sub = "built in".to_string();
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
        self.add(list("modules", "Built in", rows));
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
                &format!("Version {} is ready. Get it from {}", u.version, u.url),
                &version,
                "refresh",
                None,
            ),
            None => item("player", "WittyMediaPlayer", "", &version, "refresh", None),
        };
        self.add(list("player-list", "Player", vec![player]));
        if !self.st().module_note.is_empty() {
            let n = notice("modules-status", "info", "", &self.st().module_note.clone());
            self.add(n);
        }
        let mut check = button(
            "check",
            "Look for updates now",
            "primary",
            Some(command("app.modules.check", "", None)),
        );
        set(&mut check, "icon", json!("refresh"));
        let at_start = self.st().check_modules;
        self.add(list(
            "updates",
            "Updates",
            vec![item(
                "at-start",
                "Look when the player starts",
                "",
                on_off(at_start),
                "refresh",
                Some(command(
                    "app.modules.atStart",
                    "",
                    Some(props(json!({ "on": !at_start }))),
                )),
            )],
        ));
        self.add(check);
        self.add(dock("dock", &["select", "back"], vec![]));
    }

    /// The theme picker, with the finish choice and theme import.
    pub(super) fn look(&mut self) {
        self.page("Look", "palette");
        if !self.st().first_run {
            self.nav(PAGE_LOOK);
        } else {
            self.add(text(
                "welcome",
                "Choose how WittyMediaPlayer looks",
                "pageTitle",
            ));
            self.add(caption("welcome-note", "You can change this any time in Settings, Look. Every theme here is one WittyMediaServer ships, and you can bring your own."));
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
                sub.push_str(", in use");
            }
            let mut c = node(
                "Card",
                &format!("theme-{}", t.id),
                props(
                    json!({ "style": "square", "shape": "square", "title": t.name, "subtitle": sub, "itemId": t.id, "kind": "view", "icon": "palette" }),
                ),
                vec![],
            );
            if !t.desc.is_empty() {
                set(&mut c, "synopsis", json!(t.desc));
            }
            if t.id == in_use {
                set(&mut c, "badges", json!(["In use"]));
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
            props(json!({ "title": "Themes", "cardStyle": "square", "cardSize": "m" })),
            cards,
        ));
        if self.st().finishes {
            let finish = self.st().finish.clone();
            let opts = [
                (
                    "theme",
                    "The theme's own",
                    "Gloss, glass or bevel where the theme asks for it",
                ),
                ("flat", "Flat", "No gloss, glass or bevel anywhere"),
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
            self.add(list("finish", "Finish", rows));
        }
        let removals: Vec<Node> = themes
            .iter()
            .filter(|t| t.imported)
            .map(|t| {
                item(
                    &format!("remove-{}", t.id),
                    &format!("Remove {}", t.name),
                    "Takes this imported theme off this computer",
                    "",
                    "trash",
                    Some(command("app.theme.remove", &t.id, None)),
                )
            })
            .collect();
        if !removals.is_empty() {
            self.add(list("imported", "Imported themes", removals));
        }
        let mut imp = button(
            "import",
            "Import a theme…",
            "secondary",
            Some(command("app.theme.import", "", None)),
        );
        set(&mut imp, "icon", json!("plus"));
        self.add(row("tools", vec![imp]));
        self.add(caption("import-note", "A ZIP with theme.json and theme.css, as WittyMediaServer reads: variables and fonts only. Anything else in the CSS is refused and the first rule is named."));
        if self.st().first_run {
            let done = button(
                "done",
                "Use this look",
                "primary",
                Some(command("app.firstRun.done", "", None)),
            );
            self.add(row("first-run", vec![done]));
        }
        self.add(dock("dock", &["select", "back"], vec![]));
    }

    pub(super) fn about(&mut self) {
        self.page("About", "info");
        self.nav(PAGE_CREDITS);
        let v = self.st().version.clone();
        self.add(text(
            "about-title",
            &format!("WittyMediaPlayer {v}"),
            "title",
        ));
        self.add(para("about-what", "A player for video, audio, DVDs and Blu-rays on your own computer, with real disc menus. No server, no account, no telemetry."));
        self.add(para("about-built", "Built in Rust on FFmpeg and WittyMediaClient's drawing, and on WittyDVD, WittyBluray, WittyCD, WittyDisc and WittyModule. Its pages and themes are WittyMediaServer's: server-driven UI, drawn here from the player's own data."));
        self.add(para("about-vlc", VLC_CREDIT));
        self.add(para("about-cd", "If you ask, CD names come from MusicBrainz and covers from the Cover Art Archive. Nothing else leaves this computer."));
        self.add(caption("about-licence", "GNU GPL v3.0 or later. The disc libraries it is built from are under the GNU AGPL v3.0 or later."));
        self.add(dock("dock", &["select", "back"], vec![]));
    }
}
