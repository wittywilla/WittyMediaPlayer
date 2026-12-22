// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! A fake machine for the tests: a registry in memory, programs that answer as told, and real
//! folders in a temporary place.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::Path;
use std::rc::Rc;

use crate::data::SCRIPT_SETTINGS_FOLDER;
use crate::paths::{base_of, join};
use crate::plan::{Env, System};
use crate::registry::*;
use crate::windows::{APP_NAME, PACKAGE_LIST, PACKAGE_LIST_HEADER};

type Answer = Rc<dyn Fn() -> Result<(), String>>;

/// Answers like a machine and writes down what it's asked. A program name it has an answer for
/// exists; everything else fails, as a missing program does.
#[derive(Default)]
pub struct FakeSys {
    pub answers: RefCell<HashMap<String, Answer>>,
    pub calls: RefCell<Vec<String>>,
    pub stopped: RefCell<Vec<String>>,
    pub keys: RefCell<HashSet<String>>,
    /// `HIVE\key` -> name -> value
    pub values: RefCell<HashMap<String, HashMap<String, String>>>,
}

impl FakeSys {
    pub fn answer(&self, prefix: &str, f: impl Fn() -> Result<(), String> + 'static) {
        self.answers
            .borrow_mut()
            .insert(prefix.to_string(), Rc::new(f));
    }

    /// Makes a key and every key above it, as the registry has them.
    pub fn set_key(&self, h: &str, k: &str) {
        let parts: Vec<&str> = k.split('\\').collect();
        for i in 0..parts.len() {
            self.keys
                .borrow_mut()
                .insert(format!(r"{h}\{}", parts[..=i].join(r"\")));
        }
    }

    pub fn set(&self, h: &str, k: &str, n: &str, v: &str) {
        self.set_key(h, k);
        self.values
            .borrow_mut()
            .entry(format!(r"{h}\{k}"))
            .or_default()
            .insert(n.into(), v.into());
    }

    pub fn has_value(&self, h: &str, k: &str, n: &str) -> bool {
        self.reg_value(h, k, n).is_some()
    }
}

impl System for FakeSys {
    fn run(&self, name: &str, args: &[&str]) -> Result<String, String> {
        let call = format!("{} {}", base_of(name), args.join(" "));
        self.calls.borrow_mut().push(call.clone());
        let found = self
            .answers
            .borrow()
            .iter()
            .find(|(k, _)| call.starts_with(k.as_str()))
            .map(|(_, v)| v.clone());
        match found {
            Some(f) => f().map(|()| String::new()),
            None => Err("exit status 1".into()),
        }
    }
    fn stop_programs_in(&self, dir: &str) {
        self.stopped.borrow_mut().push(dir.to_string());
    }
    fn reg_key_exists(&self, h: &str, k: &str) -> bool {
        self.keys.borrow().contains(&format!(r"{h}\{k}"))
    }
    fn reg_value(&self, h: &str, k: &str, n: &str) -> Option<String> {
        self.values
            .borrow()
            .get(&format!(r"{h}\{k}"))?
            .get(n)
            .cloned()
    }
    fn reg_value_names(&self, h: &str, k: &str) -> Vec<String> {
        let mut out: Vec<String> = self
            .values
            .borrow()
            .get(&format!(r"{h}\{k}"))
            .map(|m| m.keys().cloned().collect())
            .unwrap_or_default();
        out.sort();
        out
    }
    fn reg_subkeys(&self, h: &str, k: &str) -> Vec<String> {
        let prefix = format!(r"{h}\{k}\");
        self.keys
            .borrow()
            .iter()
            .filter_map(|key| key.strip_prefix(&prefix))
            .filter(|rest| !rest.contains('\\'))
            .map(String::from)
            .collect()
    }
    fn reg_set_value(&self, h: &str, k: &str, n: &str, v: &str) -> Result<(), String> {
        self.set(h, k, n, v);
        Ok(())
    }
    fn reg_delete_tree(&self, h: &str, k: &str) -> Result<(), String> {
        let full = format!(r"{h}\{k}");
        let under = format!(r"{full}\");
        self.keys
            .borrow_mut()
            .retain(|key| *key != full && !key.starts_with(&under));
        self.values
            .borrow_mut()
            .retain(|key, _| *key != full && !key.starts_with(&under));
        Ok(())
    }
    fn reg_delete_value(&self, h: &str, k: &str, n: &str) -> Result<(), String> {
        if let Some(m) = self.values.borrow_mut().get_mut(&format!(r"{h}\{k}")) {
            m.remove(n);
        }
        Ok(())
    }
}

pub fn write(path: &str, body: &str) {
    let p = Path::new(path);
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    fs::write(p, body).unwrap();
}

pub fn gone(p: &str) {
    assert!(fs::symlink_metadata(p).is_err(), "{p} is still there");
}

pub fn there(p: &str) {
    assert!(fs::symlink_metadata(p).is_ok(), "{p} was taken");
}

pub struct Machine {
    _tmp: tempfile::TempDir,
    pub root: String,
    pub program_files: String,
    pub per_user: String,
    pub local: String,
    pub roaming: String,
    pub home: String,
    pub vars: Rc<RefCell<HashMap<String, String>>>,
    pub sys: Rc<FakeSys>,
    pub env: Env,
}

impl Machine {
    pub fn new() -> Machine {
        let tmp = tempfile::tempdir().unwrap();
        // Real names: on some systems the temp folder is a link.
        let root = fs::canonicalize(tmp.path())
            .unwrap()
            .to_string_lossy()
            .into_owned();
        let sys = Rc::new(FakeSys::default());
        let home = join(&[&root, "Users", "me"]);
        let mut v = HashMap::new();
        let mut put = |k: &str, val: String| {
            v.insert(k.to_string(), val);
        };
        put("SystemRoot", join(&[&root, "Windows"]));
        put("ProgramFiles", join(&[&root, "Program Files"]));
        put("ProgramData", join(&[&root, "ProgramData"]));
        put("LOCALAPPDATA", join(&[&home, "AppData", "Local"]));
        put("APPDATA", join(&[&home, "AppData", "Roaming"]));
        put("USERPROFILE", home.clone());
        put("PUBLIC", join(&[&root, "Users", "Public"]));
        put("TEMP", join(&[&home, "Temp"]));
        let program_files = join(&[&v["ProgramFiles"], APP_NAME]);
        let per_user = join(&[&v["LOCALAPPDATA"], "Programs", APP_NAME]);
        let local = join(&[&v["LOCALAPPDATA"], APP_NAME]);
        let roaming = join(&[&v["APPDATA"], APP_NAME]);
        let vars = Rc::new(RefCell::new(v));
        let lookup = vars.clone();
        let env = Env {
            vars: Rc::new(move |k| lookup.borrow().get(k).cloned().unwrap_or_default()),
            is_admin: false,
            self_root: String::new(),
            sys: sys.clone(),
        };
        Machine {
            _tmp: tmp,
            root,
            program_files,
            per_user,
            local,
            roaming,
            home,
            vars,
            sys,
            env,
        }
    }

    pub fn var(&self, k: &str) -> String {
        self.vars.borrow()[k].clone()
    }

    /// Writes what a player that has been used leaves.
    pub fn fill_data(&self) {
        write(&join(&[&self.roaming, "settings.json"]), "{\"volume\":1}");
        write(&join(&[&self.roaming, "settings.json.tmp"]), "{}");
        write(&join(&[&self.roaming, "themes", "mine.json"]), "{}");
        write(
            &join(&[&self.local, "modules", "wittydvd", "state.json"]),
            "{}",
        );
        write(
            &join(&[
                &self.local,
                "modules",
                "wittydvd",
                "versions",
                "0.2.0",
                "helper.exe",
            ]),
            "x",
        );
        write(
            &join(&[
                &self.var("TEMP"),
                SCRIPT_SETTINGS_FOLDER,
                APP_NAME,
                "settings.json",
            ]),
            "x",
        );
    }

    /// Writes what the installer writes, with the file types it was asked for.
    pub fn fill_registry(&self, h: &str) {
        let s = &self.sys;
        s.set(
            h,
            UNINSTALL_KEY,
            "ProductCode",
            "{11111111-2222-3333-4444-555555555555}",
        );
        s.set(h, UNINSTALL_KEY, "DisplayName", APP_NAME);
        s.set(h, PRODUCT_KEY, "ChoseDesktop", "1-");
        s.set(
            h,
            &format!(r"{PRODUCT_KEY}\Capabilities\FileAssociations"),
            ".mkv",
            "WittyMediaPlayer.Video",
        );
        s.set(
            h,
            REGISTERED_APPS,
            APP_NAME,
            &format!(r"{PRODUCT_KEY}\Capabilities"),
        );
        s.set(h, APP_PATHS_KEY, "", "x");
        s.set(
            h,
            &format!(r"{APPLICATIONS_KEY}\shell\open\command"),
            "",
            "x",
        );
        s.set(
            h,
            &format!(r"{CLASSES_KEY}\WittyMediaPlayer.Video\shell\open\command"),
            "",
            "x",
        );
        s.set(
            h,
            &format!(r"{CLASSES_KEY}\.mkv\OpenWithProgids"),
            "WittyMediaPlayer.Video",
            "",
        );
        s.set(
            h,
            &format!(r"{CLASSES_KEY}\.flac\OpenWithProgids"),
            "WittyMediaPlayer.Music",
            "",
        );
        s.set(
            h,
            &format!(r"{CLASSES_KEY}\.flac\OpenWithProgids"),
            "SomePlayer.flac",
            "",
        );
    }

    /// Makes msiexec succeed, doing what a real one does.
    pub fn msi_removes(&self, h: &'static str, dir: &str) {
        let (sys, dir) = (self.sys.clone(), dir.to_string());
        self.sys.answer("msiexec.exe /x", move || {
            for f in PACKAGE_FILES {
                let _ = fs::remove_file(join(&[&dir, &crate::paths::from_slash(f)]));
            }
            let _ = sys.reg_delete_tree(h, UNINSTALL_KEY);
            Ok(())
        });
    }
}

pub const PACKAGE_FILES: &[&str] = &[
    "wittymediaplayer.exe",
    "Uninstall WittyMediaPlayer.exe",
    PACKAGE_LIST,
    "bin/wittymediaplayer-updater.exe",
    "avcodec-62.dll",
    "avformat-62.dll",
    "resources/tokens.json",
    "resources/themes/dark.json",
    "licenses/LGPL-3.0.txt",
    "LICENSE",
    "NOTICE",
    "README.md",
];

/// Writes a program folder as the build makes it.
pub fn fill_package(dir: &str) {
    for f in PACKAGE_FILES {
        write(&join(&[dir, &crate::paths::from_slash(f)]), "x");
    }
    write(
        &join(&[dir, PACKAGE_LIST]),
        &format!("{PACKAGE_LIST_HEADER}\n{}\n", PACKAGE_FILES.join("\n")),
    );
}
