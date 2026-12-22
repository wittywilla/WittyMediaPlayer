//! What a person meets first and when something goes wrong: the second step of the first run, the help page with every
//! key, and the page of what kept something from playing.

use serde::{Deserialize, Serialize};
use serde_json::json;
use wmp_core::keys::FIXED;
use wmp_core::options::{KEYS, LOOK};
use wmp_core::say;
use wmp_core::trouble;
use wmp_core::words::tr;

use super::screens::base_name;
use super::sdui::Node;
use super::*;

/// What kept something from playing.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Trouble {
    /// One of [`wmp_core::trouble::Trouble`], by its id.
    pub kind: String,
    /// What was opened. Empty when it isn't about one thing.
    pub path: String,
    /// More that is known of it, in words.
    pub detail: String,
    /// It is in the list of what was opened.
    pub listed: bool,
}

fn with_icon(mut n: Node, icon: &str) -> Node {
    set(&mut n, "icon", json!(icon));
    n
}

fn to_page(id: &str) -> Option<Action> {
    Some(navigate(&format!("/page/{id}")))
}

/// To one section of the settings.
fn to_section(id: &str) -> Option<Action> {
    Some(command("app.settings.section", id, None))
}

impl Builder {
    fn open_buttons(&mut self, first: &str) -> Vec<Node> {
        let file = command("app.openFile", "", None);
        let folder = command("app.openFolder", "", None);
        vec![
            with_icon(
                button("open-file", tr("Open a file"), first, Some(file)),
                "folder",
            ),
            with_icon(
                button(
                    "open-folder",
                    tr("Open a folder"),
                    "secondary",
                    Some(folder),
                ),
                "disc",
            ),
        ]
    }

    /// The first run's second step: what the player may keep, and something to open.
    pub(super) fn welcome(&mut self) {
        self.page(tr("Ready to play"), "play");
        self.add(caption("step", tr("Step 2 of 2")));
        self.add(text("welcome", tr("Ready to play"), "pageTitle"));
        self.add(para(
            "welcome-what",
            tr(
                "Open something, or drop it on this window: a video, music, a folder, a disc image. A disc in a drive is \
                 on the start page.",
            ),
        ));
        self.options();
        self.add(caption(
            "welcome-keep",
            tr("Both can be changed any time in Settings. Nothing you play is told to anyone."),
        ));
        let mut buttons = self.open_buttons("primary");
        buttons.push(button(
            "done",
            tr("To the start page"),
            "secondary",
            Some(command("app.firstRun.done", "", None)),
        ));
        self.add(row("first-run", buttons));
        self.add(dock("dock", &["select", "back"], vec![]));
    }

    /// The start page before anything was opened: what there is to do.
    pub(super) fn how_to_begin(&mut self) {
        let drive = self.req.drives.iter().any(|d| d.media);
        let disc = if drive {
            tr("There is one in the drive: play it from the list above.")
        } else if self.req.drives.is_empty() {
            tr(
                "This computer has no disc drive. A disc image or a copied disc folder opens like a file.",
            )
        } else {
            tr("Put it in the drive. It shows in the list above when the drive has read it.")
        };
        let rows = vec![
            item(
                "begin-file",
                tr("Play a video or a song"),
                tr("Choose it here, drop it on this window, or press Ctrl+O."),
                "",
                "video",
                Some(command("app.openFile", "", None)),
            ),
            item(
                "begin-folder",
                tr("Play a folder"),
                tr("An album or a series plays one after another."),
                "",
                "music",
                Some(command("app.openFolder", "", None)),
            ),
            item(
                "begin-disc",
                tr("Play a DVD, a Blu-ray or a CD"),
                disc,
                "",
                "disc",
                None,
            ),
            item(
                "begin-look",
                tr("Make it yours"),
                tr("The colours, the size of the text and the language."),
                "",
                "palette",
                to_section(LOOK),
            ),
            item(
                "begin-help",
                tr("See every key"),
                tr("Help is always on F1."),
                "",
                "info",
                to_page(PAGE_HELP),
            ),
        ];
        self.add(list("begin", tr("How to begin"), rows));
    }

    /// Every key, and the ways to the settings, About and the licences.
    pub(super) fn help(&mut self) {
        self.page(tr("Help"), "info");
        self.nav(PAGE_HELP);
        self.page_notice();
        self.add(para(
            "help-what",
            tr(
                "Open a file, a folder or a disc image from the File menu, or drop it on the window. Discs in a drive are \
                 on the start page. While something plays, the control bar and the menus have everything the keys do.",
            ),
        ));
        let mut buttons = self.open_buttons("primary");
        for (id, label, page) in [
            ("help-files", tr("Which files open"), PAGE_FILES),
            ("help-settings", tr("Settings"), PAGE_SETTINGS),
            ("help-about", tr("About and licences"), PAGE_CREDITS),
        ] {
            buttons.push(button(id, label, "secondary", to_page(page)));
        }
        self.add(row("help-more", buttons));
        let rows = self
            .st()
            .keys
            .iter()
            .map(|k| item(&format!("key-{}", k.id), &k.name, "", &k.key, "", None))
            .collect();
        self.add(list("keys", tr("Letters"), rows));
        let change = button(
            "keys-change",
            tr("Change the letters"),
            "ghost",
            to_section(KEYS),
        );
        self.add(row("keys-row", vec![change]));
        self.fixed_keys();
        self.add(dock("dock", &["select", "back"], vec![]));
    }

    /// The keys that are always the same.
    pub(super) fn fixed_keys(&mut self) {
        for (g, (name, keys)) in FIXED.iter().enumerate() {
            let rows = keys
                .iter()
                .enumerate()
                .map(|(i, (key, what))| {
                    item(&format!("fixed-{g}-{i}"), tr(what), "", tr(key), "", None)
                })
                .collect();
            self.add(list(&format!("fixed-{g}"), tr(name), rows));
        }
        self.add(caption(
            "keys-other",
            tr("On a Mac, Command is Ctrl. The media keys of a keyboard work too."),
        ));
    }

    /// What kept something from playing, and what to do next.
    pub(super) fn trouble(&mut self) {
        let t = self.st().trouble.clone();
        let kind = trouble::Trouble::of(&t.kind);
        self.page(kind.title(), "info");
        self.nav(PAGE_TROUBLE);
        self.page_notice();
        self.add(text("trouble-title", kind.title(), "pageTitle"));
        if !t.path.is_empty() {
            self.add(caption("trouble-name", &base_name(&t.path)));
        }
        self.add(para("trouble-what", kind.what()));
        self.add(text("trouble-next", tr("What to do next"), "heading"));
        let steps = kind.steps();
        for (i, step) in steps.iter().enumerate() {
            let words = if steps.len() == 1 {
                tr(step).to_string()
            } else {
                format!("{}. {}", i + 1, tr(step))
            };
            self.add(para(&format!("trouble-step-{i}"), &words));
        }
        let mut buttons = Vec::new();
        if kind == trouble::Trouble::NoSound {
            buttons.push(button(
                "trouble-sound",
                tr("Look again"),
                "primary",
                Some(command("app.sound.again", "", None)),
            ));
        } else if kind.again() && !t.path.is_empty() {
            let path = Some(props(json!({ "path": t.path })));
            buttons.push(with_icon(
                button(
                    "trouble-again",
                    tr("Try again"),
                    "primary",
                    Some(command("app.open", &t.path, path)),
                ),
                "refresh",
            ));
        }
        let first = if buttons.is_empty() {
            "primary"
        } else {
            "secondary"
        };
        buttons.extend(self.open_buttons(first));
        if matches!(
            kind,
            trouble::Trouble::Unsupported | trouble::Trouble::EmptyFolder
        ) {
            buttons.push(button(
                "trouble-files",
                tr("Which files open"),
                "secondary",
                to_page(PAGE_FILES),
            ));
        }
        if t.listed && kind == trouble::Trouble::Gone {
            buttons.push(button(
                "trouble-forget",
                tr("Take it off the start page"),
                "ghost",
                Some(command("app.recent.remove", &t.path, None)),
            ));
        }
        self.add(row("trouble-row", buttons));
        if !t.detail.is_empty() {
            self.add(caption(
                "trouble-detail",
                &say!("What the player found: {what}", what = t.detail),
            ));
        }
        self.add(dock("dock", &["select", "back"], vec![]));
    }
}
