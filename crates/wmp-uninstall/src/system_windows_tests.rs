// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! The real registry and real programs. Windows only.

use std::os::windows::process::CommandExt;
use std::process::Command;
use std::time::{Duration, Instant};

use winreg::RegKey;
use winreg::enums::{HKEY_CURRENT_USER, KEY_ALL_ACCESS};

use crate::plan::System;
use crate::registry::prune_key;
use crate::system_windows::{current_user_sid, new_system};

fn make_key(key: &str) {
    RegKey::predef(HKEY_CURRENT_USER)
        .create_subkey_with_flags(key, KEY_ALL_ACCESS)
        .unwrap();
}

// Was: system_windows_test.go:TestTheRealRegistry
// The real registry, in a key of this test's own that it always takes away again.
#[test]
fn the_real_registry() {
    let base = format!(r"Software\WittyMediaPlayer-test-{}", std::process::id());
    let s = new_system("");
    struct Cleanup(String);
    impl Drop for Cleanup {
        fn drop(&mut self) {
            let _ = new_system("").reg_delete_tree("HKCU", &self.0);
        }
    }
    let _cleanup = Cleanup(base.clone());

    assert!(
        !s.reg_key_exists("HKCU", &base),
        "it's there before it was made"
    );
    s.reg_delete_tree("HKCU", &base)
        .expect("removing what isn't there");
    s.reg_delete_value("HKCU", &base, "x")
        .expect("removing a value that isn't there");
    make_key(&format!(r"{base}\one\deeper"));
    make_key(&format!(r"{base}\two"));
    assert!(
        s.reg_key_exists("HKCU", &base),
        "it isn't there after it was made"
    );
    let weird = r"C:\Some Folder\x.exe.FriendlyAppName";
    for (name, value) in [
        ("a", "first"),
        ("MRUList", "ab"),
        ("", "the default"),
        (weird, "with spaces"),
    ] {
        s.reg_set_value("HKCU", &base, name, value).unwrap();
    }
    for (name, want) in [("a", "first"), ("", "the default"), (weird, "with spaces")] {
        assert_eq!(
            s.reg_value("HKCU", &base, name).as_deref(),
            Some(want),
            "value {name:?}"
        );
    }
    assert!(
        s.reg_value("HKCU", &base, "absent").is_none(),
        "found a value that isn't there"
    );
    let mut names = s.reg_value_names("HKCU", &base);
    names.sort();
    assert_eq!(names.join("|"), format!("|{weird}|MRUList|a"));
    let mut subs = s.reg_subkeys("HKCU", &base);
    subs.sort();
    assert_eq!(subs.join("|"), "one|two");
    // The same key by way of the account's SID, as a worker raised to an administrator sees it.
    let sid = current_user_sid();
    assert!(sid.starts_with("S-1-"), "SID: {sid:?}");
    assert_eq!(
        new_system(&sid).reg_value("HKCU", &base, "a").as_deref(),
        Some("first"),
        "through the SID"
    );
    s.reg_delete_value("HKCU", &base, "a").unwrap();
    assert!(
        s.reg_value("HKCU", &base, "a").is_none(),
        "the value stayed"
    );
    // Removing the Open with entry prunes what it leaves empty, using the real calls.
    prune_key(&s, "HKCU", &format!(r"{base}\two")).unwrap();
    assert!(
        !s.reg_key_exists("HKCU", &format!(r"{base}\two")),
        "an empty key wasn't pruned"
    );
    prune_key(&s, "HKCU", &format!(r"{base}\one")).unwrap();
    assert!(
        s.reg_key_exists("HKCU", &format!(r"{base}\one")),
        "a key with something in it was pruned"
    );
    s.reg_delete_tree("HKCU", &base).unwrap();
    assert!(!s.reg_key_exists("HKCU", &base), "it's still there");
}

// Was: system_windows_test.go:TestSleeper
// Not a test: it's a program for the test below to find and stop.
#[test]
fn sleeper() {
    if std::env::var_os("WMP_TEST_SLEEP").is_none() {
        return; // only run by stop_programs_in
    }
    std::thread::sleep(Duration::from_secs(60));
}

// Was: system_windows_test.go:TestStopProgramsIn
#[test]
fn stop_programs_in() {
    let dir = tempfile::tempdir().unwrap();
    let dir_text = std::fs::canonicalize(dir.path())
        .unwrap()
        .to_string_lossy()
        .trim_start_matches(r"\\?\")
        .to_string();
    let copy = std::path::Path::new(&dir_text).join("helper.exe");
    std::fs::copy(std::env::current_exe().unwrap(), &copy).unwrap();
    let mut child = Command::new(&copy)
        .args(["system_windows_tests::sleeper", "--exact", "--nocapture"])
        .env("WMP_TEST_SLEEP", "1")
        .creation_flags(0x0800_0000)
        .spawn()
        .unwrap();
    let s = new_system("");
    // Give it a moment to start, as the test list shows when it's running.
    let deadline = Instant::now() + Duration::from_secs(20);
    std::thread::sleep(Duration::from_millis(1500));
    assert!(Instant::now() < deadline);
    assert!(
        child.try_wait().unwrap().is_none(),
        "the helper ended by itself"
    );
    s.stop_programs_in(&dir_text);
    let _ = child.wait();
    std::fs::remove_file(&copy).expect("its file is still held");
}
