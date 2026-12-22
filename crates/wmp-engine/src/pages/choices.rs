//! The settings pages, the queue and the details of what plays. The choices are rows the window makes from
//! `wmp_core::options`; what the rows look like, and what a press on one asks for, is here.

use serde_json::json;
use wmp_core::options::Row;

use super::screens::{base_name, dir_name, on_off};
use super::sdui::Node;
use super::*;

/// The settings pages, in the order their buttons stand in.
const SETTINGS: &[(&str, &str)] = &[
    (PAGE_SETTINGS, "Playback"),
    (PAGE_PICTURE, "Picture"),
    (PAGE_SOUND, "Sound"),
    (PAGE_SUBTITLES, "Subtitles"),
    (PAGE_DISCS, "Discs"),
    (PAGE_KEYS, "Keys"),
    (PAGE_LOOK, "Look"),
    (PAGE_FILES, "File types"),
    (PAGE_MODULES, "Updates"),
];

pub(super) fn is_settings(id: &str) -> bool {
    SETTINGS.iter().any(|(p, _)| *p == id)
}

fn choose(key: &str, value: Value) -> Option<Action> {
    Some(command(
        "app.set",
        key,
        Some(props(json!({ "value": value }))),
    ))
}

fn at(op: &str, i: usize) -> Option<Action> {
    Some(command(op, &i.to_string(), None))
}

/// A button whose spoken name says more than what is written on it.
fn said(id: &str, label: &str, spoken: &str, variant: &str, a: Option<Action>) -> Node {
    let mut b = button(id, label, variant, a);
    set(&mut b, "a11y", json!(spoken));
    b
}

impl Builder {
    /// The buttons that move between the settings pages.
    pub(super) fn settings_nav(&mut self, current: &str) {
        let kids = SETTINGS
            .iter()
            .map(|(id, label)| {
                let here = *id == current;
                let variant = if here { "secondary" } else { "ghost" };
                let spoken = if here {
                    format!("{label} settings, this page")
                } else {
                    format!("{label} settings")
                };
                said(
                    &format!("settings-{id}"),
                    label,
                    &spoken,
                    variant,
                    Some(navigate(&format!("/page/{id}"))),
                )
            })
            .collect();
        self.add(row("settings-nav", kids));
    }

    /// The page's choices.
    pub(super) fn options(&mut self) {
        let rows = self.st().options.clone();
        let (switches, others): (Vec<Row>, Vec<Row>) =
            rows.into_iter().partition(|r| r.on.is_some());
        let items: Vec<Node> = switches
            .iter()
            .map(|r| {
                let on = r.on.unwrap_or_default();
                item(
                    &format!("opt-{}", r.key),
                    &r.title,
                    &r.note,
                    on_off(on),
                    "",
                    choose(&r.key, json!(!on)),
                )
            })
            .collect();
        if !items.is_empty() {
            self.add(list("switches", "", items));
        }
        for r in others {
            let id = format!("opt-{}", r.key);
            self.add(text(&id, &r.title, "heading"));
            if !r.note.is_empty() {
                self.add(caption(&format!("{id}-note"), &r.note));
            }
            let mut kids = Vec::new();
            for (i, (value, words, on)) in r.picks.iter().enumerate() {
                let (variant, spoken) = if *on {
                    ("primary", format!("{}: {words}, chosen", r.title))
                } else {
                    ("ghost", format!("{}: {words}", r.title))
                };
                kids.push(said(
                    &format!("{id}-{i}"),
                    words,
                    &spoken,
                    variant,
                    choose(&r.key, json!(value)),
                ));
            }
            if let Some((shown, less, more)) = &r.number {
                let to = |n: &Option<i64>| n.and_then(|n| choose(&r.key, json!(n)));
                kids.push(said(
                    &format!("{id}-less"),
                    "Less",
                    &format!("{}, now {shown}: less", r.title),
                    "ghost",
                    to(less),
                ));
                kids.push(para(&format!("{id}-now"), shown));
                kids.push(said(
                    &format!("{id}-more"),
                    "More",
                    &format!("{}, now {shown}: more", r.title),
                    "ghost",
                    to(more),
                ));
            }
            self.add(row(&format!("{id}-row"), kids));
        }
    }

    /// The button that sets a page back, and the dock.
    pub(super) fn settings_end(&mut self, page: &str) {
        let back = button(
            "reset",
            "Set this page back",
            "ghost",
            Some(command("app.settings.reset", page, None)),
        );
        self.add(row("reset-row", vec![back]));
        self.add(dock("dock", &["select", "back"], vec![]));
    }

    fn settings_page(&mut self, id: &str, title: &str, icon: &str) {
        self.page(title, icon);
        self.nav(id);
        self.page_notice();
    }

    /// Settings, Playback: also the visualizer's calm mode, and the settings as a file.
    pub(super) fn settings(&mut self) {
        self.settings_page(PAGE_SETTINGS, "Settings", "settings");
        self.options();
        if let Some(calm) = self.st().calm {
            self.add(list(
                "visuals",
                "Visualizer",
                vec![item(
                    "calm",
                    "Calm mode",
                    "Slower and softer light, and only the gentle effects.",
                    on_off(calm),
                    "",
                    Some(command(
                        "app.visuals.calm",
                        "",
                        Some(props(json!({ "on": !calm }))),
                    )),
                )],
            ));
        }
        self.add(list(
            "history",
            "History",
            vec![item(
                "history-clear",
                "Clear what was opened",
                "The list on the start page, and where each one was left.",
                "",
                "trash",
                Some(command("app.clearRecent", "", None)),
            )],
        ));
        self.add(list(
            "file",
            "Settings as a file",
            vec![
                item(
                    "export",
                    "Save the settings to a file…",
                    "To take to another computer. What was opened and your folders are not in it.",
                    "",
                    "",
                    Some(command("app.settings.export", "", None)),
                ),
                item(
                    "import",
                    "Use the settings of a file…",
                    "",
                    "",
                    "",
                    Some(command("app.settings.import", "", None)),
                ),
                item(
                    "reset-all",
                    "Set everything back",
                    "Every settings page, as in a new player. What was opened stays.",
                    "",
                    "refresh",
                    Some(command("app.settings.reset", "all", None)),
                ),
            ],
        ));
        self.settings_end(PAGE_SETTINGS);
    }

    /// Settings, Picture: also where pictures of the film are kept.
    pub(super) fn picture(&mut self) {
        self.settings_page(PAGE_PICTURE, "Picture", "video");
        self.options();
        let folder = self.st().pictures_folder.clone();
        self.add(list(
            "kept",
            "Pictures you keep",
            vec![item(
                "kept-folder",
                "Folder",
                &folder,
                "Choose…",
                "folder",
                Some(command("app.pictures.folder", "", None)),
            )],
        ));
        self.settings_end(PAGE_PICTURE);
    }

    pub(super) fn sound(&mut self) {
        self.settings_page(PAGE_SOUND, "Sound", "settings");
        self.options();
        self.settings_end(PAGE_SOUND);
    }

    pub(super) fn subtitles(&mut self) {
        self.settings_page(PAGE_SUBTITLES, "Subtitles", "subtitles");
        self.add(caption(
            "subtitles-note",
            "Subtitles that are pictures, as on most discs, look and stand as the disc has them.",
        ));
        self.options();
        self.settings_end(PAGE_SUBTITLES);
    }

    /// Settings, Discs: also the Java of Blu-ray menus.
    pub(super) fn discs(&mut self) {
        self.settings_page(PAGE_DISCS, "Discs", "disc");
        self.options();
        if let Some(java) = self.st().java.clone() {
            let own = java.folder.is_empty();
            let folder = if own {
                "The one that comes with the player".to_string()
            } else {
                java.folder.clone()
            };
            let mut rows = vec![item(
                "java-folder",
                "Use another Java",
                &folder,
                "Choose…",
                "folder",
                Some(command("app.java.folder", "", None)),
            )];
            if !own {
                rows.push(item(
                    "java-own",
                    "Use the one that comes with the player",
                    "",
                    "",
                    "",
                    Some(command("app.java.own", "", None)),
                ));
            }
            self.add(list(
                "java",
                "Java, for Blu-ray menus that are programs",
                rows,
            ));
            if !java.status.is_empty() {
                self.add(notice("java-status", "info", "", &java.status));
            }
        }
        self.settings_end(PAGE_DISCS);
    }

    /// Settings, Keys: the letters, which can be changed, and the rest, which can't.
    pub(super) fn keys(&mut self) {
        self.settings_page(PAGE_KEYS, "Keys", "settings");
        self.add(caption(
            "keys-note",
            "Choose one and press the key it should have.",
        ));
        let rows = self
            .st()
            .keys
            .iter()
            .map(|k| {
                item(
                    &format!("key-{}", k.id),
                    &k.name,
                    if k.changed { "Changed" } else { "" },
                    &k.key,
                    "",
                    Some(command("app.key.change", &k.id, None)),
                )
            })
            .collect();
        self.add(list("keys", "Letters", rows));
        let fixed = [
            ("Space", "Play or pause"),
            ("Left and Right", "Back and forward"),
            ("Up and Down", "Volume"),
            (
                "Numbers",
                "A tenth of the way per number, or a disc's chapter",
            ),
            ("Escape", "Leave full screen, close, go back"),
            ("Arrows and Enter", "Choose in a disc's menu"),
            ("Ctrl+O, Ctrl+Shift+O", "Open a file, a folder"),
            ("Ctrl+I", "Make a disc image"),
            ("Ctrl+R", "WittyRemote"),
            ("Ctrl+W, Ctrl+Q", "Close what plays, quit"),
        ];
        let rows = fixed
            .iter()
            .enumerate()
            .map(|(i, (key, what))| item(&format!("fixed-{i}"), what, "", key, "", None))
            .collect();
        self.add(list("fixed", "Always the same", rows));
        self.add(caption(
            "keys-other",
            "On a Mac, Command is Ctrl. The media keys of a keyboard work too, and on a controller the left button \
             goes to the controls, the top one to subtitles or a disc's menu, the shoulders to what is next and \
             before, the triggers back and forward, Start plays and pauses, and the right stick is full screen.",
        ));
        self.settings_end(PAGE_KEYS);
    }

    /// Settings, File types: what the player opens, and the way to the system's own choice of program.
    pub(super) fn file_types(&mut self) {
        self.settings_page(PAGE_FILES, "File types", "folder");
        self.add(para(
            "files-what",
            "What WittyMediaPlayer opens. Disc folders, and DVDs, Blu-rays and audio CDs in a drive, open too. \
             Playlists and web addresses don't: it plays only what is on this computer.",
        ));
        let rows = self
            .st()
            .file_kinds
            .iter()
            .enumerate()
            .map(|(i, k)| item(&format!("kind-{i}"), &k.name, &k.endings, "", "", None))
            .collect();
        self.add(list("kinds", "Files", rows));
        let how = self.st().default_apps.clone();
        if !how.words.is_empty() {
            self.add(text(
                "default",
                "Open them with this player by themselves",
                "heading",
            ));
            self.add(para("default-how", &how.words));
        }
        if how.page {
            let open = button(
                "default-open",
                "Open the system's settings",
                "primary",
                Some(command("app.files.system", "", None)),
            );
            self.add(row("default-row", vec![open]));
        }
        self.add(dock("dock", &["select", "back"], vec![]));
    }

    /// The queue: what plays one after another.
    pub(super) fn queue(&mut self) {
        self.page("Queue", "play");
        self.nav(PAGE_QUEUE);
        self.page_notice();
        let mut add = button(
            "queue-add",
            "Add files…",
            "primary",
            Some(command("app.queue.add", "", None)),
        );
        set(&mut add, "icon", json!("plus"));
        let queue = self.st().queue.clone();
        let mut tools = vec![add];
        if queue.len() > 1 {
            tools.push(button(
                "queue-mix",
                "Mix what is to come",
                "secondary",
                Some(command("app.queue.mix", "", None)),
            ));
        }
        if !queue.is_empty() {
            tools.push(button(
                "queue-clear",
                "Empty the queue",
                "ghost",
                Some(command("app.queue.clear", "", None)),
            ));
        }
        self.add(row("queue-tools", tools));
        self.add(caption(
            "queue-note",
            "Several files dropped on the window, or a folder of them, go here too. It is kept until you empty it.",
        ));
        if queue.is_empty() {
            self.add(list(
                "queue",
                "",
                vec![item(
                    "queue-none",
                    "Nothing is in the queue",
                    "",
                    "",
                    "",
                    None,
                )],
            ));
        }
        let last = queue.len().saturating_sub(1);
        // As the drives on the start page: a row with buttons isn't a List's.
        for (i, q) in queue.iter().enumerate() {
            let name = base_name(&q.path);
            let id = format!("queue-{i}");
            let trailing = match (q.gone, q.here) {
                (true, _) => "not found",
                (_, true) => "playing",
                _ => "",
            };
            let play = (!q.gone).then(|| command("app.queue.play", &i.to_string(), None));
            let mut kids = vec![item(
                &id,
                &format!("{}. {name}", i + 1),
                &dir_name(&q.path),
                trailing,
                "video",
                play,
            )];
            if i > 0 {
                kids.push(said(
                    &format!("{id}-up"),
                    "Up",
                    &format!("Move {name} up"),
                    "ghost",
                    at("app.queue.up", i),
                ));
            }
            if i < last {
                kids.push(said(
                    &format!("{id}-down"),
                    "Down",
                    &format!("Move {name} down"),
                    "ghost",
                    at("app.queue.down", i),
                ));
            }
            kids.push(said(
                &format!("{id}-out"),
                "Take out",
                &format!("Take {name} out of the queue"),
                "ghost",
                at("app.queue.remove", i),
            ));
            self.add(row(&format!("{id}-row"), kids));
        }
        self.add(dock("dock", &["select", "back"], vec![]));
    }

    /// What plays, in detail.
    pub(super) fn details(&mut self) {
        self.page("Details", "info");
        self.nav(PAGE_DETAILS);
        self.page_notice();
        let groups = self.st().details.clone();
        if groups.is_empty() {
            self.add(para("details-none", "Nothing plays."));
        }
        for (i, g) in groups.iter().enumerate() {
            let rows = g
                .rows
                .iter()
                .enumerate()
                .map(|(n, (name, value))| {
                    item(&format!("detail-{i}-{n}"), name, value, "", "", None)
                })
                .collect();
            self.add(list(&format!("details-{i}"), &g.name, rows));
        }
        self.add(dock("dock", &["select", "back"], vec![]));
    }
}
