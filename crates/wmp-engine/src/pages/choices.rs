//! The settings page, the queue and the details of what plays. The choices are rows the window makes from
//! `wmp_core::options`; what the rows look like, and what a press on one asks for, is here.

use serde::{Deserialize, Serialize};
use serde_json::json;
use wmp_core::later;
use wmp_core::options::{
    CDS, DISCS, KEYS, LOOK, PICTURE, PLAYBACK, Row, SECTIONS, SOUND, SUBTITLES, UPDATES, finds,
    is_section,
};
use wmp_core::say;
use wmp_core::words::{tr, tr_any};

use super::screens::{base_name, dir_name, on_off};
use super::sdui::Node;
use super::*;

/// The settings page, and the pages it leads to.
const SETTINGS: &[&str] = &[PAGE_SETTINGS, PAGE_LOOK, PAGE_FILES, PAGE_MODULES];

/// The last section: what is for the settings as a whole.
const WHOLE: &str = "whole";
/// The section of what opens with the player.
const FILES: &str = "files";

/// A choice with more to pick from than this shows them when it is opened.
const PICKS_SHOWN: usize = 8;

/// What is looked for on the settings page.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Find {
    /// The words of the search.
    pub words: String,
    /// The one section on show. Empty is all of them.
    pub section: String,
    /// The choice whose long list is open, by its key.
    pub open: String,
}

/// Where copies of CDs go, and what they are called.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct CdCopies {
    /// The folder.
    pub folder: String,
    /// How the files are named.
    pub template: String,
    /// The drive's read offset, in samples.
    pub offset: i32,
}

/// One line of the settings page: a choice of the table, or something that does more than choose.
enum Line {
    Choice(Row),
    Item {
        id: String,
        title: String,
        note: String,
        trailing: String,
        icon: &'static str,
        action: Action,
    },
}

impl Line {
    fn found(&self, words: &str, section: &str) -> bool {
        match self {
            Line::Choice(r) => {
                let mut texts = vec![section, &r.title, &r.note, &r.english];
                texts.extend(r.picks.iter().map(|p| p.1.as_str()));
                finds(words, &texts)
            }
            Line::Item {
                title,
                note,
                trailing,
                ..
            } => finds(words, &[section, title, note, trailing]),
        }
    }

    /// The control of it that focus goes to first.
    fn first(&self) -> String {
        match self {
            Line::Choice(r) if r.on.is_some() || long(r) => format!("opt-{}", r.key),
            Line::Choice(r) if r.number.is_some() => format!("opt-{}-less", r.key),
            Line::Choice(r) => format!("opt-{}-0", r.key),
            Line::Item { id, .. } => id.clone(),
        }
    }
}

fn long(r: &Row) -> bool {
    r.picks.len() > PICKS_SHOWN
}

fn line(
    id: &str,
    title: &str,
    note: &str,
    trailing: &str,
    icon: &'static str,
    action: Action,
) -> Line {
    Line::Item {
        id: id.into(),
        title: title.into(),
        note: note.into(),
        trailing: trailing.into(),
        icon,
        action,
    }
}

/// The sections of the settings page and their lines, those a search leaves.
fn sections(st: &State) -> Vec<(&'static str, &'static str, Vec<Line>)> {
    let last = [
        (FILES, later!("Files")),
        (WHOLE, later!("All the settings")),
    ];
    SECTIONS
        .iter()
        .chain(&last)
        .filter(|(id, _)| st.find.section.is_empty() || st.find.section == *id)
        .filter_map(|(id, name)| {
            let mut lines: Vec<Line> = Vec::new();
            if *id == LOOK {
                let theme = st.themes.iter().find(|t| t.id == st.theme);
                lines.push(line(
                    "theme",
                    tr("Theme"),
                    tr("Colours and finish, dark and light, and themes of your own."),
                    &theme.map_or_else(String::new, |t| tr_any(&t.name)),
                    "palette",
                    navigate(&format!("/page/{PAGE_LOOK}")),
                ));
            }
            let rows = st.options.iter().filter(|r| r.section == *id);
            lines.extend(rows.cloned().map(Line::Choice));
            more_lines(st, id, &mut lines);
            lines.retain(|l| l.found(&st.find.words, tr(name)));
            (!lines.is_empty()).then_some((*id, *name, lines))
        })
        .collect()
}

/// What a section has besides its choices.
fn more_lines(st: &State, section: &str, lines: &mut Vec<Line>) {
    let act = |op: &str, item: &str| command(op, item, None);
    match section {
        PLAYBACK => lines.push(line(
            "history-clear",
            tr("Clear what was opened"),
            tr("The list on the start page, and where each one was left."),
            "",
            "trash",
            act("app.clearRecent", ""),
        )),
        PICTURE => lines.push(line(
            "kept-folder",
            tr("Folder for the pictures you keep"),
            &st.pictures_folder,
            tr("Choose…"),
            "folder",
            act("app.pictures.folder", ""),
        )),
        SOUND => {
            if let Some(calm) = st.calm {
                let to = Some(props(json!({ "on": !calm })));
                lines.push(line(
                    "calm",
                    tr("Calm visualizer"),
                    tr("Slower and softer light, and only the gentle effects."),
                    on_off(calm),
                    "",
                    command("app.visuals.calm", "", to),
                ));
            }
        }
        CDS => {
            let copies = &st.cd_copies;
            lines.push(line(
                "cds-folder",
                tr("Folder for copies of CDs"),
                &copies.folder,
                tr("Choose…"),
                "folder",
                act("app.cd.folder", ""),
            ));
            lines.push(line(
                "cds-template",
                tr("How copied files are named"),
                &copies.template,
                tr("Change…"),
                "",
                act("app.cd.template", ""),
            ));
            lines.push(line(
                "cds-offset",
                tr("Drive offset"),
                tr("How many samples off the CD drive reads; leave it at 0 unless you know your drive's."),
                &copies.offset.to_string(),
                "",
                act("app.cd.offset", ""),
            ));
        }
        KEYS => {
            lines.extend(st.keys.iter().map(|k| {
                let note = if k.changed { tr("Changed") } else { "" };
                let id = format!("key-{}", k.id);
                line(&id, &k.name, note, &k.key, "", act("app.key.change", &k.id))
            }));
            lines.push(line(
                "keys-all",
                tr("Every key"),
                tr("Also those that are always the same, and a controller's buttons."),
                "",
                "info",
                navigate(&format!("/page/{PAGE_HELP}")),
            ));
        }
        UPDATES => lines.push(line(
            "updates-page",
            tr("Look for updates now"),
            tr("And see which version this is."),
            &st.version,
            "refresh",
            navigate(&format!("/page/{PAGE_MODULES}")),
        )),
        FILES => lines.push(line(
            "files-page",
            tr("Which files open"),
            tr("And how to have them open with this player by themselves."),
            "",
            "folder",
            navigate(&format!("/page/{PAGE_FILES}")),
        )),
        WHOLE => lines.extend([
            line(
                "export",
                tr("Save the settings to a file…"),
                tr("To take to another computer. What was opened and your folders are not in it."),
                "",
                "",
                act("app.settings.export", ""),
            ),
            line(
                "import",
                tr("Use the settings of a file…"),
                tr("One that was saved here or on another computer."),
                "",
                "",
                act("app.settings.import", ""),
            ),
            line(
                "reset-all",
                tr("Set everything back"),
                tr("Every section, as in a new player. What was opened stays."),
                "",
                "refresh",
                act("app.settings.reset", "all"),
            ),
        ]),
        _ => {}
    }
}

/// How many lines the settings page shows, and the first one's control.
pub fn settings_found(st: &State) -> (usize, Option<String>) {
    let all = sections(st);
    let lines = || all.iter().flat_map(|s| &s.2);
    (lines().count(), lines().next().map(Line::first))
}

/// How many of the queue its page shows.
const QUEUE_SHOWN: usize = 100;

pub(super) fn is_settings(id: &str) -> bool {
    SETTINGS.contains(&id)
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
    /// The choices of a page that shows a few of them: the first run's.
    pub(super) fn options(&mut self) {
        let lines = self.st().options.clone().into_iter().map(Line::Choice);
        self.lines("first", lines.collect());
    }

    /// Lines, one under the other: what can be pressed whole in lists, a choice of several with its words over it.
    fn lines(&mut self, section: &str, lines: Vec<Line>) {
        let open = self.st().find.open.clone();
        let mut items: Vec<Node> = Vec::new();
        let mut lists = 0;
        for l in lines {
            let r = match l {
                Line::Item {
                    id,
                    title,
                    note,
                    trailing,
                    icon,
                    action,
                } => {
                    items.push(item(&id, &title, &note, &trailing, icon, Some(action)));
                    continue;
                }
                Line::Choice(r) => r,
            };
            let id = format!("opt-{}", r.key);
            if let Some(on) = r.on {
                let to = choose(&r.key, json!(!on));
                items.push(item(&id, &r.title, &r.note, on_off(on), "", to));
                continue;
            }
            if long(&r) {
                let now = r.picks.iter().find(|p| p.2).map_or("", |p| p.1.as_str());
                let to = if open == r.key { "" } else { &r.key };
                let to = Some(command("app.settings.open", to, None));
                items.push(item(&id, &r.title, &r.note, now, "", to));
                if open != r.key {
                    continue;
                }
                self.flush(section, &mut lists, &mut items);
            } else {
                self.flush(section, &mut lists, &mut items);
                self.add(text(&id, &r.title, "heading"));
                if !r.note.is_empty() {
                    self.add(caption(&format!("{id}-note"), &r.note));
                }
            }
            self.picks(&id, &r);
        }
        self.flush(section, &mut lists, &mut items);
    }

    /// The items so far, as a list.
    fn flush(&mut self, section: &str, lists: &mut usize, items: &mut Vec<Node>) {
        if !items.is_empty() {
            let id = format!("list-{section}-{lists}");
            self.add(list(&id, "", std::mem::take(items)));
            *lists += 1;
        }
    }

    /// The buttons of a choice of several, or of a number.
    fn picks(&mut self, id: &str, r: &Row) {
        let title = &r.title;
        let mut kids = Vec::new();
        for (i, (value, words, on)) in r.picks.iter().enumerate() {
            let (variant, spoken) = if *on {
                ("primary", say!("{title}: {words}, chosen", title, words))
            } else {
                ("ghost", format!("{title}: {words}"))
            };
            kids.push(said(
                &format!("{id}-{i}"),
                words,
                &spoken,
                variant,
                choose(&r.key, json!(value)),
            ));
        }
        if let Some((now, less, more)) = &r.number {
            let to = |n: &Option<i64>| n.and_then(|n| choose(&r.key, json!(n)));
            kids.push(said(
                &format!("{id}-less"),
                tr("Less"),
                &say!("{title}, now {now}: less", title, now),
                "ghost",
                to(less),
            ));
            kids.push(para(&format!("{id}-now"), now));
            kids.push(said(
                &format!("{id}-more"),
                tr("More"),
                &say!("{title}, now {now}: more", title, now),
                "ghost",
                to(more),
            ));
        }
        self.add(row(&format!("{id}-row"), kids));
    }

    /// Settings: every option of the player, by section, and a search over them.
    pub(super) fn settings(&mut self) {
        self.page(tr("Settings"), "settings");
        self.nav(PAGE_SETTINGS);
        self.page_notice();
        let find = self.st().find.clone();
        let label = if find.words.is_empty() {
            tr("Search the settings")
        } else {
            &find.words
        };
        // The window makes this one a search field, which text typed anywhere on the page goes to.
        let mut field = button(
            SETTINGS_SEARCH,
            label,
            "secondary",
            Some(command("app.settings.find", "", None)),
        );
        set(&mut field, "icon", json!("search"));
        let mut tools = vec![
            field,
            said(
                "settings-letters",
                tr("Letters"),
                tr("Letters on the screen"),
                "ghost",
                Some(command("app.settings.letters", "", None)),
            ),
        ];
        if !find.words.is_empty() {
            tools.push(button(
                "settings-clear",
                tr("Clear the search"),
                "ghost",
                Some(command("app.settings.clear", "", None)),
            ));
        }
        self.add(row("settings-tools", tools));

        // One section, or all of them.
        let mut kids = Vec::new();
        for (id, name) in [("", later!("Everything"))].iter().chain(SECTIONS) {
            let here = *id == find.section;
            let name = tr(name);
            let spoken = if here {
                say!("{name}, on show", name)
            } else {
                name.to_string()
            };
            kids.push(said(
                &format!("section-{id}"),
                name,
                &spoken,
                if here { "secondary" } else { "ghost" },
                Some(command("app.settings.section", id, None)),
            ));
        }
        self.add(row("settings-sections", kids));

        let all = sections(self.st());
        if !find.words.is_empty() {
            let n: usize = all.iter().map(|s| s.2.len()).sum();
            let words = match n {
                0 => tr("Nothing in the settings has these words.").to_string(),
                1 => tr("1 found").to_string(),
                n => say!("{n} found", n),
            };
            self.add(caption("settings-count", &words));
        }
        for (id, name, lines) in all {
            let title = tr(name);
            self.add(text(&format!("title-{id}"), title, "title"));
            match id {
                SUBTITLES => self.add(caption(
                    "subtitles-note",
                    tr("Subtitles that are pictures, as on most discs, look and stand as the disc has them."),
                )),
                KEYS => self.add(caption(
                    "keys-note",
                    tr("Choose one and press the key it should have."),
                )),
                _ => {}
            }
            self.lines(id, lines);
            if id == DISCS && !self.st().java.is_empty() {
                let words = self.st().java.clone();
                self.add(caption("java-status", &words));
            }
            if is_section(id) {
                let back = said(
                    &format!("reset-{id}"),
                    tr("Back to the usual"),
                    &say!("{title}: back to the usual", title),
                    "ghost",
                    Some(command("app.settings.reset", id, None)),
                );
                self.add(row(&format!("reset-{id}-row"), vec![back]));
            }
        }
        self.add(dock("dock", &["select", "back"], vec![]));
    }

    /// Settings, File types: what the player opens, and the way to the system's own choice of program.
    pub(super) fn file_types(&mut self) {
        self.page(tr("File types"), "folder");
        self.nav(PAGE_FILES);
        self.page_notice();
        self.add(para(
            "files-what",
            tr("What WittyMediaPlayer opens. Disc folders, and DVDs, Blu-rays and audio CDs in a drive, open too. \
             Playlists and web addresses don't: it plays only what is on this computer."),
        ));
        let rows = self
            .st()
            .file_kinds
            .iter()
            .enumerate()
            .map(|(i, k)| item(&format!("kind-{i}"), &k.name, &k.endings, "", "", None))
            .collect();
        self.add(list("kinds", tr("Files"), rows));
        let how = self.st().default_apps.clone();
        if !how.words.is_empty() {
            self.add(text(
                "default",
                tr("Open them with this player by themselves"),
                "heading",
            ));
            self.add(para("default-how", &how.words));
        }
        if how.page {
            let open = button(
                "default-open",
                tr("Open the system's settings"),
                "primary",
                Some(command("app.files.system", "", None)),
            );
            self.add(row("default-row", vec![open]));
        }
        self.add(dock("dock", &["select", "back"], vec![]));
    }

    /// The queue: what plays one after another.
    pub(super) fn queue(&mut self) {
        self.page(tr("Queue"), "play");
        self.nav(PAGE_QUEUE);
        self.page_notice();
        let mut add = button(
            "queue-add",
            tr("Add files…"),
            "primary",
            Some(command("app.queue.add", "", None)),
        );
        set(&mut add, "icon", json!("plus"));
        let queue = self.st().queue.clone();
        let mut tools = vec![add];
        if queue.len() > 1 {
            tools.push(button(
                "queue-mix",
                tr("Mix what is to come"),
                "secondary",
                Some(command("app.queue.mix", "", None)),
            ));
        }
        if !queue.is_empty() {
            tools.push(button(
                "queue-clear",
                tr("Empty the queue"),
                "ghost",
                Some(command("app.queue.clear", "", None)),
            ));
        }
        self.add(row("queue-tools", tools));
        self.add(caption(
            "queue-note",
            tr("Several files dropped on the window, or a folder of them, go here too. It is kept until you empty it."),
        ));
        if queue.is_empty() {
            self.add(list(
                "queue",
                "",
                vec![item(
                    "queue-none",
                    tr("Nothing is in the queue"),
                    "",
                    "",
                    "",
                    None,
                )],
            ));
        }
        let last = queue.len().saturating_sub(1);
        // A long queue shows the part of it around what plays: the rest would only cost time and memory.
        let here = queue.iter().position(|q| q.here).unwrap_or(0);
        let from = here
            .saturating_sub(QUEUE_SHOWN / 4)
            .min(queue.len().saturating_sub(QUEUE_SHOWN));
        let to = (from + QUEUE_SHOWN).min(queue.len());
        if from > 0 {
            self.add(caption(
                "queue-before",
                &say!("{n} more before these", n = from),
            ));
        }
        // As the drives on the start page: a row with buttons isn't a List's.
        for (i, q) in queue.iter().enumerate().take(to).skip(from) {
            let name = base_name(&q.path);
            let id = format!("queue-{i}");
            let trailing = match (q.gone, q.here) {
                (true, _) => tr("not found"),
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
                    tr("Up"),
                    &say!("Move {name} up", name),
                    "ghost",
                    at("app.queue.up", i),
                ));
            }
            if i < last {
                kids.push(said(
                    &format!("{id}-down"),
                    tr("Down"),
                    &say!("Move {name} down", name),
                    "ghost",
                    at("app.queue.down", i),
                ));
            }
            kids.push(said(
                &format!("{id}-out"),
                tr("Take out"),
                &say!("Take {name} out of the queue", name),
                "ghost",
                at("app.queue.remove", i),
            ));
            self.add(row(&format!("{id}-row"), kids));
        }
        if to < queue.len() {
            let words = say!("{n} more after these", n = queue.len() - to);
            self.add(caption("queue-after", &words));
        }
        self.add(dock("dock", &["select", "back"], vec![]));
    }

    /// What plays, in detail.
    pub(super) fn details(&mut self) {
        self.page(tr("Details"), "info");
        self.nav(PAGE_DETAILS);
        self.page_notice();
        let groups = self.st().details.clone();
        if groups.is_empty() {
            self.add(para("details-none", tr("Nothing plays.")));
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
