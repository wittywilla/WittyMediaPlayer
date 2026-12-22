// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! The plan, run against a fake machine with real folders.

use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

use crate::cli::{dry_run, parse_args};
use crate::data::SCRIPT_SETTINGS_FOLDER;
use crate::paths::join;
use crate::plan::{Options, System, execute, make_plan};
use crate::registry::*;
use crate::testkit::*;
use crate::windows::{APP_NAME, MSI_WAIT, PACKAGE_LIST, PACKAGE_LIST_HEADER, read_package_list};

const FULL: Options = Options { remove_data: true };
const KEEP: Options = Options { remove_data: false };

fn lnk() -> String {
    format!("{APP_NAME}.lnk")
}

// Was: uninstall_test.go:TestFullRemovalPerUser
#[test]
fn full_removal_per_user() {
    let m = Machine::new();
    fill_package(&m.per_user);
    m.fill_data();
    m.fill_registry("HKCU");
    m.msi_removes("HKCU", &m.per_user);
    let film = join(&[&m.home, "Videos", "A Made-Up Film.mkv"]);
    let copied = join(&[&m.home, "Music", "A Made-Up Album", "01.flac"]);
    let notes = join(&[&m.local, "my-notes.txt"]);
    let mine = join(&[&m.per_user, "my-own-file.txt"]);
    for f in [&film, &copied, &notes, &mine] {
        write(f, "x");
    }
    let start = join(&[
        &m.var("APPDATA"),
        "Microsoft",
        "Windows",
        "Start Menu",
        "Programs",
        &lnk(),
    ]);
    let desk = join(&[&m.home, "Desktop", &lnk()]);
    write(&start, "x");
    write(&desk, "x");

    let pl = make_plan(&m.env);
    assert!(
        !pl.needs_admin(FULL),
        "a per-user install shouldn't need an administrator"
    );
    let r = execute(&pl, FULL);
    assert!(r.ok(), "it failed: {}", r.report());
    gone(&join(&[&m.per_user, "wittymediaplayer.exe"]));
    gone(&join(&[&m.per_user, "bin"]));
    gone(&join(&[&m.per_user, "resources"]));
    gone(&m.roaming);
    gone(&join(&[&m.local, "modules"]));
    gone(&join(&[&m.var("TEMP"), SCRIPT_SETTINGS_FOLDER]));
    gone(&start);
    gone(&desk);
    for f in [&film, &copied, &notes, &mine] {
        there(f);
    }
    let classes_video = format!(r"{CLASSES_KEY}\WittyMediaPlayer.Video");
    let classes_mkv = format!(r"{CLASSES_KEY}\.mkv");
    for k in [
        UNINSTALL_KEY,
        PRODUCT_KEY,
        PUBLISHER_KEY,
        APP_PATHS_KEY,
        APPLICATIONS_KEY,
        &classes_video,
        &classes_mkv,
    ] {
        assert!(
            !m.sys.reg_key_exists("HKCU", k),
            "{k} is still in the registry"
        );
    }
    assert!(
        m.sys.reg_value("HKCU", REGISTERED_APPS, APP_NAME).is_none(),
        "it's still in Default apps"
    );
    // The next program's place in the list stays, and so does the type.
    let flac = format!(r"{CLASSES_KEY}\.flac\OpenWithProgids");
    assert!(
        m.sys.has_value("HKCU", &flac, "SomePlayer.flac"),
        "another program's Open with entry was taken"
    );
    assert!(
        !m.sys.has_value("HKCU", &flac, "WittyMediaPlayer.Music"),
        "its own Open with entry stayed"
    );
    let report = r.report();
    for want in [&mine, &notes] {
        assert!(
            report.contains(want.as_str()),
            "the report doesn't say {want} was left:\n{report}"
        );
    }
    assert!(
        m.sys.stopped.borrow().join("\n").contains(&m.per_user),
        "it didn't close what was running"
    );
}

// Was: uninstall_test.go:TestTheSummaryIsForPeople
#[test]
fn the_summary_is_for_people() {
    let m = Machine::new();
    fill_package(&m.per_user);
    m.fill_data();
    m.fill_registry("HKCU");
    m.msi_removes("HKCU", &m.per_user);
    let mine = join(&[&m.per_user, "my-own-file.txt"]);
    write(&mine, "x");
    write(&join(&[&m.home, "Desktop", &lnk()]), "x");
    write(
        &join(&[
            &m.var("APPDATA"),
            "Microsoft",
            "Windows",
            "Start Menu",
            "Programs",
            &lnk(),
        ]),
        "x",
    );
    let r = execute(&make_plan(&m.env), FULL);
    let s = r.summary();
    for want in [
        m.per_user.as_str(),
        "2 shortcuts",
        "entries in the registry",
        &mine,
        &join(&[&m.roaming, "settings.json"]),
    ] {
        assert!(s.contains(want), "the summary doesn't say {want:?}:\n{s}");
    }
    for not in ["HKCU", "{1111", "anything running"] {
        assert!(
            !s.contains(not),
            "the summary has {not:?} in it, which isn't for people:\n{s}"
        );
    }
    assert!(
        r.report().contains(UNINSTALL_KEY),
        "the full report lost a registry key:\n{}",
        r.report()
    );
}

// Was: uninstall_test.go:TestKeysLeftEmptyGoAndOthersStay
#[test]
fn keys_left_empty_go_and_others_stay() {
    let m = Machine::new();
    m.fill_registry("HKCU");
    m.sys.answer("msiexec.exe /x", || Ok(()));
    m.sys.set(
        "HKCU",
        &format!(r"{UNINSTALL_PARENT}\SomeOtherProgram"),
        "DisplayName",
        "x",
    );
    m.sys.set(
        "HKCU",
        &format!(r"{PUBLISHER_KEY}\WittyMediaServer"),
        "Desktop",
        "1",
    );
    let r = execute(&make_plan(&m.env), KEEP);
    assert!(r.ok(), "{}", r.report());
    for k in [REGISTERED_APPS, APPLICATIONS, APP_PATHS_PARENT] {
        assert!(!m.sys.reg_key_exists("HKCU", k), "{k} is empty and stayed");
    }
    assert!(
        m.sys
            .reg_key_exists("HKCU", &format!(r"{UNINSTALL_PARENT}\SomeOtherProgram")),
        "another program's entry went"
    );
    assert!(
        m.sys
            .reg_key_exists("HKCU", &format!(r"{PUBLISHER_KEY}\WittyMediaServer")),
        "the server's key went"
    );
    assert!(
        !execute(&make_plan(&m.env), KEEP)
            .report()
            .contains(REGISTERED_APPS),
        "it reports empty keys as things it removed"
    );
}

// Was: uninstall_test.go:TestKeepingDataKeepsIt
#[test]
fn keeping_data_keeps_it() {
    let m = Machine::new();
    fill_package(&m.per_user);
    m.fill_data();
    m.fill_registry("HKCU");
    m.msi_removes("HKCU", &m.per_user);
    let r = execute(&make_plan(&m.env), KEEP);
    assert!(r.ok(), "it failed: {}", r.report());
    gone(&m.per_user);
    there(&join(&[&m.roaming, "settings.json"]));
    there(&join(&[&m.local, "modules", "wittydvd", "state.json"]));
    assert!(
        r.report().contains("you chose to keep it"),
        "it doesn't say what it kept:\n{}",
        r.report()
    );
}

// Was: uninstall_test.go:TestEveryoneNeedsAnAdministrator
#[test]
fn everyone_needs_an_administrator() {
    let m = Machine::new();
    fill_package(&m.program_files);
    m.fill_registry("HKLM");
    m.msi_removes("HKLM", &m.program_files);
    let pl = make_plan(&m.env);
    assert!(
        pl.needs_admin(KEEP),
        "a for-everyone install should need an administrator"
    );
    let r = execute(&pl, FULL);
    assert!(r.ok(), "it failed: {}", r.report());
    gone(&m.program_files);
    assert!(
        !m.sys.reg_key_exists("HKLM", UNINSTALL_KEY) && !m.sys.reg_key_exists("HKLM", PRODUCT_KEY),
        "registry keys stayed"
    );
}

// Was: uninstall_test.go:TestWhereTheInstallerSaidItPutIt
#[test]
fn where_the_installer_said_it_put_it() {
    let m = Machine::new();
    let dir = join(&[&m.root, "Apps", APP_NAME]);
    fill_package(&dir);
    m.fill_registry("HKLM");
    m.sys.set(
        "HKLM",
        UNINSTALL_KEY,
        "InstallLocation",
        &format!("{dir}{}", std::path::MAIN_SEPARATOR),
    );
    m.sys
        .answer("msiexec.exe /x", || Err("exit status 1603".into()));
    let pl = make_plan(&m.env);
    assert!(
        pl.needs_admin(KEEP),
        "it's for everyone, so it needs an administrator"
    );
    let r = execute(&pl, KEEP);
    assert!(
        m.sys.stopped.borrow().join("\n").contains(&dir),
        "it didn't close what was running there"
    );
    assert!(
        std::fs::symlink_metadata(join(&[&dir, "wittymediaplayer.exe"])).is_err(),
        "it stayed, after Windows Installer failed:\n{}",
        r.report()
    );
}

// Was: uninstall_test.go:TestPortableCopyGoesWithoutAnInstaller
#[test]
fn portable_copy_goes_without_an_installer() {
    let mut m = Machine::new();
    let dir = join(&[&m.root, "Tools", "WittyMediaPlayer-0.1.1-windows-amd64"]);
    fill_package(&dir);
    m.fill_data();
    m.env.self_root = dir.clone();
    let r = execute(&make_plan(&m.env), FULL);
    assert!(r.ok(), "it failed: {}", r.report());
    gone(&dir);
    assert!(
        m.sys.calls.borrow().is_empty(),
        "it ran {:?} for a copy no installer put there",
        m.sys.calls.borrow()
    );
}

// Was: uninstall_test.go:TestAFolderWithoutItsListIsLeftAlone
#[test]
fn a_folder_without_its_list_is_left_alone() {
    let m = Machine::new();
    for f in [
        "wittymediaplayer.exe",
        "bin/wittymediaplayer-updater.exe",
        "photos/me.jpg",
    ] {
        write(&join(&[&m.per_user, &crate::paths::from_slash(f)]), "x");
    }
    let r = execute(&make_plan(&m.env), FULL);
    there(&join(&[&m.per_user, "photos", "me.jpg"]));
    there(&join(&[&m.per_user, "wittymediaplayer.exe"]));
    assert!(
        r.report().contains("left alone"),
        "it doesn't say so:\n{}",
        r.report()
    );
}

// Was: uninstall_test.go:TestAListCantReachOutOfItsFolder
#[test]
fn a_list_cant_reach_out_of_its_folder() {
    let m = Machine::new();
    let precious = join(&[&m.home, "Documents", "precious.txt"]);
    write(&precious, "x");
    for bad in [
        "../../../Documents/precious.txt",
        r"..\..\..\Documents\precious.txt",
        precious.as_str(),
    ] {
        write(
            &join(&[&m.per_user, PACKAGE_LIST]),
            &format!("{PACKAGE_LIST_HEADER}\n{bad}\n"),
        );
        assert!(
            read_package_list(&m.per_user).is_err(),
            "a list naming {bad} was accepted"
        );
        execute(&make_plan(&m.env), FULL);
        there(&precious);
    }
    write(
        &join(&[&m.per_user, PACKAGE_LIST]),
        "no header\nwittymediaplayer.exe\n",
    );
    assert!(
        read_package_list(&m.per_user).is_err(),
        "a list with no header was accepted"
    );
}

// Was: uninstall_test.go:TestOtherAccountsNeedAnAdministrator
#[test]
fn other_accounts_need_an_administrator() {
    let mut m = Machine::new();
    let other = join(&[&m.root, "Users", "them"]);
    let ini = join(&[&other, "AppData", "Roaming", APP_NAME, "settings.json"]);
    let mods = join(&[
        &other,
        "AppData",
        "Local",
        APP_NAME,
        "modules",
        "wittydvd",
        "state.json",
    ]);
    let film = join(&[&other, "Videos", "A Made-Up Film.mkv"]);
    let desk = join(&[&other, "Desktop", &lnk()]);
    for f in [&ini, &mods, &film, &desk] {
        write(f, "x");
    }
    execute(&make_plan(&m.env), FULL);
    there(&ini);

    m.env.is_admin = true;
    let r = execute(&make_plan(&m.env), FULL);
    assert!(r.ok(), "it failed: {}", r.report());
    // Their shortcut would point at nothing. Their settings were never asked about.
    gone(&desk);
    there(&ini);
    there(&mods);
    there(&film);
}

// A worker raised with another account's password still clears the settings of the person who asked, and
// only those.
#[test]
fn a_raised_worker_looks_in_the_askers_folders() {
    let mut m = Machine::new();
    m.fill_data();
    let admin = join(&[&m.root, "Users", "admin"]);
    let admins = join(&[&admin, "AppData", "Roaming", APP_NAME, "settings.json"]);
    write(&admins, "x");
    let asker = crate::cli::Args {
        user_profile: m.home.clone(),
        app_data: m.var("APPDATA"),
        local_app_data: m.var("LOCALAPPDATA"),
        ..Default::default()
    };
    {
        let mut vars = m.vars.borrow_mut();
        vars.insert("USERPROFILE".into(), admin.clone());
        vars.insert("APPDATA".into(), join(&[&admin, "AppData", "Roaming"]));
        vars.insert("LOCALAPPDATA".into(), join(&[&admin, "AppData", "Local"]));
    }
    m.env.is_admin = true;
    m.env.for_the_asker(&asker);
    let r = execute(&make_plan(&m.env), FULL);
    assert!(r.ok(), "it failed: {}", r.report());
    gone(&join(&[&m.roaming, "settings.json"]));
    there(&admins);
}

// What Java menus saved goes with the settings when asked, and stays otherwise.
#[test]
fn what_java_menus_saved_is_settings() {
    let m = Machine::new();
    let saved = join(&[&m.roaming, "bdj", "discs", "made-up", "state"]);
    write(&saved, "x");
    execute(&make_plan(&m.env), KEEP);
    there(&saved);
    let r = execute(&make_plan(&m.env), FULL);
    assert!(r.ok(), "it failed: {}", r.report());
    gone(&m.roaming);
}

// The folder and drive menu entries go, and a neighbour's stays.
#[test]
fn folder_menu_entries_go_and_others_stay() {
    let m = Machine::new();
    for verb in FOLDER_VERBS {
        m.sys.set("HKCU", &format!(r"{verb}\command"), "", "x");
    }
    let other = r"Software\Classes\Directory\shell\SomeOtherPlayer";
    m.sys.set("HKCU", other, "", "x");
    execute(&make_plan(&m.env), KEEP);
    for verb in FOLDER_VERBS {
        assert!(!m.sys.reg_key_exists("HKCU", verb), "{verb} is left");
    }
    assert!(
        m.sys.reg_key_exists("HKCU", other),
        "another program's went"
    );
}

// Was: uninstall_test.go:TestWindowsInstallerAnswers
#[test]
fn windows_installer_answers() {
    MSI_WAIT.with(|w| w.set(Duration::ZERO));
    for (code, want_err) in [
        ("1605", false),
        ("3010", false),
        ("1641", false),
        ("1603", true),
        ("1602", true),
    ] {
        let m = Machine::new();
        m.fill_registry("HKCU");
        m.sys
            .answer("msiexec.exe /x", move || Err(format!("exit status {code}")));
        let r = execute(&make_plan(&m.env), KEEP);
        assert_eq!(!r.ok(), want_err, "code {code}\n{}", r.report());
    }
    // Busy with another install: it waits for that.
    let m = Machine::new();
    m.fill_registry("HKCU");
    let tries = Rc::new(Cell::new(0));
    let t = tries.clone();
    m.sys.answer("msiexec.exe /x", move || {
        t.set(t.get() + 1);
        if t.get() < 3 {
            Err("exit status 1618".into())
        } else {
            Ok(())
        }
    });
    let r = execute(&make_plan(&m.env), KEEP);
    assert!(
        r.ok() && tries.get() == 3,
        "tries={}\n{}",
        tries.get(),
        r.report()
    );
}

// Was: uninstall_test.go:TestWindowsOwnNotesAreCleared
// What File Explorer writes about a program once it's used.
#[test]
fn windows_own_notes_are_cleared() {
    let m = Machine::new();
    fill_package(&m.per_user);
    let s = &m.sys;
    let ext = format!(r"{FILE_EXTS_KEY}\.mkv");
    let (progids, choice, list) = (
        format!(r"{ext}\OpenWithProgids"),
        format!(r"{ext}\UserChoice"),
        format!(r"{ext}\OpenWithList"),
    );
    s.set("HKCU", &progids, "WittyMediaPlayer.Video", "");
    s.set("HKCU", &progids, "SomePlayer.mkv", "");
    s.set("HKCU", &choice, "ProgId", "WittyMediaPlayer.Video");
    s.set(
        "HKCU",
        &format!(r"{FILE_EXTS_KEY}\.mp4\UserChoice"),
        "ProgId",
        "SomePlayer.mp4",
    );
    s.set(
        "HKCU",
        &format!(r"{FILE_EXTS_KEY}\.iso\UserChoice"),
        "ProgId",
        r"Applications\WittyMediaPlayer.exe",
    );
    s.set("HKCU", &list, "a", "WittyMediaPlayer.exe");
    s.set("HKCU", &list, "b", "someplayer.exe");
    s.set("HKCU", &list, "MRUList", "ab");
    s.set("HKCU", TOASTS_KEY, "WittyMediaPlayer.Video_.mkv", "0");
    s.set("HKCU", TOASTS_KEY, "SomePlayer.mkv_.mkv", "0");
    let mine = format!(r"{}\WittyMediaPlayer.exe.FriendlyAppName", m.per_user);
    let theirs = format!(r"{}\Other\WittyMediaPlayer.exe.FriendlyAppName", m.root);
    s.set("HKCU", MUI_CACHE_KEY, &mine, "WittyMediaPlayer");
    s.set("HKCU", MUI_CACHE_KEY, &theirs, "Somebody else's");

    let r = execute(&make_plan(&m.env), KEEP);
    assert!(r.ok(), "it failed: {}", r.report());
    let mp4 = format!(r"{FILE_EXTS_KEY}\.mp4\UserChoice");
    let iso = format!(r"{FILE_EXTS_KEY}\.iso\UserChoice");
    let cases: Vec<(&str, &str, bool)> = vec![
        (&progids, "WittyMediaPlayer.Video", false),
        (&progids, "SomePlayer.mkv", true),
        (&choice, "ProgId", false),
        (&mp4, "ProgId", true),
        (&iso, "ProgId", false),
        (&list, "a", false),
        (&list, "b", true),
        (TOASTS_KEY, "WittyMediaPlayer.Video_.mkv", false),
        (TOASTS_KEY, "SomePlayer.mkv_.mkv", true),
        (MUI_CACHE_KEY, &mine, false),
        (MUI_CACHE_KEY, &theirs, true),
    ];
    for (key, name, want) in cases {
        assert_eq!(s.has_value("HKCU", key, name), want, "{key}\\{name}");
    }
    assert_eq!(
        s.reg_value("HKCU", &list, "MRUList").as_deref(),
        Some("b"),
        "the order of the list"
    );
}

// Was: uninstall_test.go:TestAMovedDesktopIsFound
#[test]
fn a_moved_desktop_is_found() {
    let m = Machine::new();
    let moved = join(&[&m.home, "OneDrive", "Desktop"]);
    m.sys.set("HKCU", SHELL_FOLDERS_KEY, "Desktop", &moved);
    let l = join(&[&moved, &lnk()]);
    write(&l, "x");
    let r = execute(&make_plan(&m.env), KEEP);
    assert!(r.ok(), "{}", r.report());
    gone(&l);
}

// Was: uninstall_test.go:TestAFailureDoesntStopTheRest
#[test]
fn a_failure_doesnt_stop_the_rest() {
    let m = Machine::new();
    fill_package(&m.per_user);
    m.fill_data();
    m.fill_registry("HKCU");
    m.sys
        .answer("msiexec.exe /x", || Err("exit status 1603".into()));
    let r = execute(&make_plan(&m.env), FULL);
    assert!(!r.ok(), "it should say something failed");
    assert!(
        r.report().contains("Couldn't be removed") && r.report().contains("code 1603"),
        "the report doesn't say what failed:\n{}",
        r.report()
    );
    gone(&join(&[&m.per_user, "wittymediaplayer.exe"]));
    gone(&join(&[&m.roaming, "settings.json"]));
}

// Was: uninstall_test.go:TestFlags
#[test]
fn flags() {
    let cases: Vec<(Vec<&str>, bool, bool)> = vec![
        (vec!["/S"], true, false),
        (vec!["/S", "/RemoveData"], true, true),
        (vec!["--uninstall", "--yes", "--remove-data"], true, true),
        (vec!["-s", "/removedata"], true, true),
        (vec![], false, false),
    ];
    for (argv, yes, data) in cases {
        let a = parse_args(&argv).unwrap_or_else(|e| panic!("{argv:?}: {e}"));
        assert!(
            a.yes == yes && a.options.remove_data == data,
            "{argv:?}: {a:?}"
        );
    }
    let bads: Vec<Vec<&str>> = vec![
        vec!["/RemoveData", "/KeepData"],
        vec!["--nonsense"],
        vec!["--report"],
        vec!["--parent", "x"],
    ];
    for bad in bads {
        assert!(parse_args(&bad).is_err(), "{bad:?} was accepted");
    }
    let a = parse_args(&[
        "/S",
        "/RemoveData",
        "--report",
        r"C:\a b.txt",
        "--program-folder",
        r"C:\p q",
        "--user-sid",
        "S-1-5",
        "--parent",
        "7",
        "--unattended",
        "--app-data",
        r"C:\u\me\AppData\Roaming",
    ])
    .unwrap();
    let back = parse_args(&a.flags()).unwrap();
    assert!(back.options.remove_data && back.unattended);
    assert_eq!(back.report, r"C:\a b.txt");
    assert_eq!(back.program_folder, r"C:\p q");
    assert_eq!(back.user_sid, "S-1-5");
    assert_eq!(back.app_data, r"C:\u\me\AppData\Roaming");
    assert_eq!(
        back.parent, 7,
        "the worker's flags lost something: {back:?}"
    );
}

// Was: uninstall_test.go:TestNothingFound
#[test]
fn nothing_found() {
    let m = Machine::new();
    let pl = make_plan(&m.env);
    assert!(
        pl.items.is_empty(),
        "found {:?} on an empty machine",
        pl.items
    );
    assert!(
        dry_run(&make_plan(&m.env)).contains("Nothing of WittyMediaPlayer"),
        "a dry run doesn't say so"
    );
}
