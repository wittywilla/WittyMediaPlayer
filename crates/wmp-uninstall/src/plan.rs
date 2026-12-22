// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! The plan: what's on the machine that's ours, and removing exactly that.
//!
//! It looks at the machine, lists everything of ours that it finds, and removes only what is on
//! the list. Three rules decide what can get on the list:
//!
//! - It is a name we made: a registry key, a known file or folder. A program folder is only
//!   touched if it has our list of package files in it, and only what's on that list goes, so a
//!   file someone put in the folder stays, and is reported as left there.
//! - Media is never touched. Nothing is found by searching. Files the player wrote where a person
//!   told it to (a copied CD, a disc image) are theirs, and it doesn't keep a record of them.
//! - One thing failing doesn't stop the rest, and it's said plainly at the end.
//!
//! Planning and removing run against an [`Env`], so the whole plan is tested on any system.

use std::collections::HashSet;
use std::fmt::{self, Write as _};
use std::rc::Rc;

use crate::texts;
use crate::words::{any, tr};

use crate::paths::{self, clean};

/// What a person is deciding about.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Group {
    /// Program files, shortcuts, registry entries.
    Program,
    /// Settings, downloaded modules.
    Data,
}

/// Steps run in this order: close what runs, let the installer remove what it put there, remove
/// what is left, then clear the folders that are now empty.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Step {
    Stop,
    Installer,
    Files,
    EmptyFolders,
}

/// Removing something: the reason it didn't work, in words.
pub type RemoveFn = Rc<dyn Fn() -> Result<(), String>>;

/// One thing to remove.
#[derive(Clone)]
pub struct Item {
    /// What it is, in plain words: "settings", "shortcut".
    pub kind: String,
    /// The path, or the name it goes by.
    pub name: String,
    pub group: Group,
    pub bytes: u64,
    /// Removing it needs an administrator.
    pub admin: bool,

    pub(crate) step: Step,
    pub(crate) remove: RemoveFn,
    /// Says there's nothing left to remove, because a step before took it with it.
    pub(crate) gone: Option<Rc<dyn Fn() -> bool>>,
}

impl fmt::Debug for Item {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.kind, self.name)
    }
}

/// Something left in place, and why.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Note {
    pub name: String,
    pub reason: String,
}

/// What removing would do.
#[derive(Default)]
pub struct Plan {
    pub items: Vec<Item>,
    pub kept: Vec<Note>,
    seen: HashSet<String>,
}

/// A person's answers.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Options {
    /// Settings and downloaded modules.
    pub remove_data: bool,
}

/// Something that couldn't be removed.
#[derive(Clone, Debug)]
pub struct Failure {
    pub item: Item,
    pub error: String,
}

/// What happened.
#[derive(Clone, Debug, Default)]
pub struct UninstallResult {
    pub removed: Vec<Item>,
    pub failed: Vec<Failure>,
    pub kept: Vec<Note>,
}

impl UninstallResult {
    /// Everything asked for was removed.
    pub fn ok(&self) -> bool {
        self.failed.is_empty()
    }

    /// The result in plain words.
    pub fn report(&self) -> String {
        let mut b = String::new();
        if !self.removed.is_empty() {
            let _ = writeln!(b, "{}", tr(texts::REMOVED_LIST));
            for it in &self.removed {
                let _ = writeln!(b, "  {}: {}", any(&it.kind), it.name);
            }
        }
        if !self.failed.is_empty() {
            let _ = writeln!(b, "\n{}", tr(texts::FAILED_LIST));
            for f in &self.failed {
                let _ = writeln!(
                    b,
                    "  {}: {} ({})",
                    any(&f.item.kind),
                    f.item.name,
                    any(&f.error)
                );
            }
        }
        if !self.kept.is_empty() {
            let _ = writeln!(b, "\n{}", tr(texts::KEPT_LIST));
            for k in &self.kept {
                let _ = writeln!(b, "  {}: {}", k.name, any(&k.reason));
            }
        }
        b
    }

    /// The result for a person to read in a dialog: what's gone in a few plain lines, then in
    /// full what stayed, and why. [`report`](Self::report) has every registry key.
    pub fn summary(&self) -> String {
        let mut b = String::new();
        let (mut shortcuts, mut registry) = (0, 0);
        let mut lines: Vec<String> = Vec::new();
        for it in &self.removed {
            if it.step == Step::Stop || it.step == Step::Installer {
                continue;
            }
            if it.kind == "shortcut" {
                shortcuts += 1;
            } else if it.name.starts_with("HKCU")
                || it.name.starts_with("HKLM")
                || it.kind == crate::registry::NOTED
            {
                registry += 1;
            } else {
                lines.push(format!("  {}: {}", any(&it.kind), it.name));
            }
        }
        if shortcuts > 0 {
            lines.push(match shortcuts {
                1 => format!("  {}", tr(texts::ONE_SHORTCUT)),
                n => format!("  {}", tr(texts::SHORTCUTS).replace("{n}", &n.to_string())),
            });
        }
        if registry > 0 {
            lines.push(format!("  {}", tr(texts::REGISTRY)));
        }
        if !lines.is_empty() {
            let _ = writeln!(b, "{}", tr(texts::REMOVED_LIST));
            b.push_str(&lines.join("\n"));
            b.push('\n');
        }
        if !self.failed.is_empty() {
            let _ = writeln!(b, "\n{}", tr(texts::FAILED_LIST));
            for f in &self.failed {
                let _ = writeln!(
                    b,
                    "  {}: {} ({})",
                    any(&f.item.kind),
                    f.item.name,
                    any(&f.error)
                );
            }
        }
        if !self.kept.is_empty() {
            let _ = writeln!(b, "\n{}", tr(texts::KEPT_LIST));
            for k in &self.kept {
                let _ = writeln!(b, "  {}: {}", k.name, any(&k.reason));
            }
        }
        b
    }
}

/// What changes a machine other than through its files. Tests use a fake.
pub trait System {
    /// Starts a program and waits for it. The error says `exit status N` for a program that ran
    /// and failed.
    fn run(&self, name: &str, args: &[&str]) -> Result<String, String>;
    /// Closes every running program whose file is inside `dir`.
    fn stop_programs_in(&self, dir: &str);
    // The Windows registry. `hive` is "HKCU" or "HKLM".
    fn reg_key_exists(&self, hive: &str, key: &str) -> bool;
    fn reg_value(&self, hive: &str, key: &str, name: &str) -> Option<String>;
    fn reg_value_names(&self, hive: &str, key: &str) -> Vec<String>;
    fn reg_subkeys(&self, hive: &str, key: &str) -> Vec<String>;
    fn reg_set_value(&self, hive: &str, key: &str, name: &str, value: &str) -> Result<(), String>;
    /// Removes a key and everything under it. A key that isn't there is fine.
    fn reg_delete_tree(&self, hive: &str, key: &str) -> Result<(), String>;
    /// Removes a value. One that isn't there is fine.
    fn reg_delete_value(&self, hive: &str, key: &str, name: &str) -> Result<(), String>;
}

/// The machine being looked at.
pub struct Env {
    /// Reads an environment variable: "" when it isn't set.
    pub vars: Rc<dyn Fn(&str) -> String>,
    pub is_admin: bool,
    /// The package the running program belongs to, "" when it isn't in one.
    pub self_root: String,
    /// Changes the machine.
    pub sys: Rc<dyn System>,
}

impl Env {
    pub fn getenv(&self, name: &str) -> String {
        (self.vars)(name)
    }

    /// Looks in the folders of the person who asked, when a worker was given them.
    pub fn for_the_asker(&mut self, a: &crate::cli::Args) {
        let given: Vec<(&str, String)> = [
            ("USERPROFILE", &a.user_profile),
            ("APPDATA", &a.app_data),
            ("LOCALAPPDATA", &a.local_app_data),
        ]
        .into_iter()
        .filter(|(_, folder)| !folder.is_empty())
        .map(|(name, folder)| (name, folder.clone()))
        .collect();
        if given.is_empty() {
            return;
        }
        let own = self.vars.clone();
        self.vars = Rc::new(move |name| match given.iter().find(|(n, _)| *n == name) {
            Some((_, folder)) => folder.clone(),
            None => own(name),
        });
    }
}

/// Looks at the machine.
pub fn make_plan(e: &Env) -> Plan {
    let mut pl = Plan::default();
    crate::windows::plan_windows(e, &mut pl);
    pl.items.sort_by_key(|it| it.step);
    pl
}

impl Plan {
    pub(crate) fn add(&mut self, it: Item) {
        self.items.push(it);
    }

    pub(crate) fn keep(&mut self, name: &str, reason: &str) {
        if self.kept.iter().any(|k| k.name == name) {
            return;
        }
        self.kept.push(Note {
            name: name.into(),
            reason: reason.into(),
        });
    }

    /// Says a folder hasn't been looked through yet.
    pub(crate) fn first(&mut self, path: &str) -> bool {
        self.seen.insert(clean(path).to_lowercase())
    }

    /// The part of a plan a person's answers cover.
    pub fn select(&self, o: Options) -> Vec<&Item> {
        self.items
            .iter()
            .filter(|it| it.group != Group::Data || o.remove_data)
            .collect()
    }

    /// Says some of what these answers cover can't be removed by a normal account.
    pub fn needs_admin(&self, o: Options) -> bool {
        self.select(o).iter().any(|it| it.admin)
    }

    /// The size of everything in a group.
    pub fn bytes(&self, g: Group) -> u64 {
        self.items
            .iter()
            .filter(|it| it.group == g)
            .map(|it| it.bytes)
            .sum()
    }

    /// Says the group has something in it.
    pub fn has(&self, g: Group) -> bool {
        self.items
            .iter()
            .any(|it| it.group == g && it.step != Step::EmptyFolders)
    }

    /// What a plan covers, in plain words, for asking.
    pub fn describe(&self, g: Group) -> String {
        let mut b = String::new();
        for it in self
            .items
            .iter()
            .filter(|it| it.group == g && it.step != Step::EmptyFolders)
        {
            let _ = write!(b, "  {}: {}", it.kind, it.name);
            if it.bytes > 0 {
                let _ = write!(b, " ({})", size(it.bytes));
            }
            b.push('\n');
        }
        b
    }
}

/// Removes what the answers cover. One thing failing doesn't stop the rest, and what the data
/// question didn't cover is reported as kept.
pub fn execute(pl: &Plan, o: Options) -> UninstallResult {
    let mut r = UninstallResult {
        kept: pl.kept.clone(),
        ..Default::default()
    };
    for it in &pl.items {
        if it.group == Group::Data && !o.remove_data {
            if it.step != Step::EmptyFolders {
                r.kept.push(Note {
                    name: it.name.clone(),
                    reason: texts::YOURS.into(),
                });
            }
            continue;
        }
        if it.gone.as_ref().is_some_and(|gone| gone()) {
            if it.step != Step::EmptyFolders {
                r.removed.push(it.clone());
            }
            continue;
        }
        if let Err(error) = (it.remove)() {
            r.failed.push(Failure {
                item: it.clone(),
                error,
            });
            continue;
        }
        if it.step != Step::EmptyFolders {
            r.removed.push(it.clone());
        }
    }
    r
}

/// A number of bytes for people.
pub fn size(n: u64) -> String {
    const KB: u64 = 1 << 10;
    const MB: u64 = 1 << 20;
    const GB: u64 = 1 << 30;
    if n >= GB {
        format!("{:.1} GB", n as f64 / GB as f64)
    } else if n >= MB {
        format!("{:.0} MB", n as f64 / MB as f64)
    } else if n >= KB {
        format!("{:.0} KB", n as f64 / KB as f64)
    } else {
        format!("{n} bytes")
    }
}

/// A file or a whole folder that's entirely ours.
pub(crate) fn file_item(kind: &str, path: &str, g: Group, admin: bool) -> Item {
    let (p1, p2) = (path.to_string(), path.to_string());
    Item {
        kind: kind.into(),
        name: path.into(),
        group: g,
        bytes: paths::size_of(path),
        admin,
        step: Step::Files,
        remove: Rc::new(move || paths::remove_all(&p1).map_err(|e| e.to_string())),
        gone: Some(Rc::new(move || !paths::exists(&p2))),
    }
}

/// A folder removed once what we put in it has gone. Whatever is left in it isn't ours, and then
/// the folder stays.
pub(crate) fn empty_folder_item(path: &str, g: Group, admin: bool) -> Item {
    let (p1, p2) = (path.to_string(), path.to_string());
    Item {
        kind: "folder".into(),
        name: path.into(),
        group: g,
        bytes: 0,
        admin,
        step: Step::EmptyFolders,
        remove: Rc::new(move || match paths::remove(&p1) {
            Err(e) if !paths::is_not_found(&e) && !paths::not_empty(&p1) => Err(e.to_string()),
            _ => Ok(()),
        }),
        gone: Some(Rc::new(move || {
            !paths::exists(&p2) || paths::not_empty(&p2)
        })),
    }
}

/// A plain item with no `gone` check.
pub(crate) fn new_item(
    kind: &str,
    name: &str,
    g: Group,
    admin: bool,
    step: Step,
    remove: RemoveFn,
) -> Item {
    Item {
        kind: kind.into(),
        name: name.into(),
        group: g,
        bytes: 0,
        admin,
        step,
        remove,
        gone: None,
    }
}
