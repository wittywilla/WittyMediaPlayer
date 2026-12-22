// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Paths and files, the way the plan needs them. Paths are text here because they're shown to
//! people, compared without regard to case, and kept in reports.

use std::fs;
use std::io;
use std::path::{Component, MAIN_SEPARATOR_STR, Path, PathBuf};

/// A path with `.`, doubled separators, a trailing separator and `..` taken out, as text.
pub fn clean(p: &str) -> String {
    let mut out = PathBuf::new();
    let mut rooted = false;
    for c in Path::new(p).components() {
        match c {
            Component::Prefix(_) | Component::RootDir => {
                rooted = true;
                out.push(c.as_os_str());
            }
            Component::CurDir => {}
            Component::ParentDir => {
                let last_is_name =
                    matches!(out.components().next_back(), Some(Component::Normal(_)));
                if last_is_name {
                    out.pop();
                } else if !rooted {
                    out.push("..");
                }
            }
            Component::Normal(n) => out.push(n),
        }
    }
    if out.as_os_str().is_empty() {
        ".".into()
    } else {
        out.to_string_lossy().into_owned()
    }
}

/// Joins what isn't empty with the system's separator, and cleans the result: an empty part
/// (an unset variable) is left out, and nothing at all gives "".
pub fn join(parts: &[&str]) -> String {
    let used: Vec<&str> = parts.iter().copied().filter(|p| !p.is_empty()).collect();
    if used.is_empty() {
        return String::new();
    }
    clean(&used.join(MAIN_SEPARATOR_STR))
}

/// The folder a path is in ("." when it has none), as `filepath.Dir` has it.
pub fn dir_of(p: &str) -> String {
    clean(&Path::new(p).parent().map_or_else(
        || ".".to_string(),
        |d| {
            let s = d.to_string_lossy();
            if s.is_empty() {
                ".".into()
            } else {
                s.into_owned()
            }
        },
    ))
}

/// The last part of a path.
#[cfg(any(windows, test))]
pub fn base_of(p: &str) -> String {
    Path::new(p)
        .file_name()
        .map_or_else(String::new, |n| n.to_string_lossy().into_owned())
}

/// `a/b` as the system writes it.
pub fn from_slash(p: &str) -> String {
    p.replace('/', MAIN_SEPARATOR_STR)
}

/// The system's separators as `/`.
pub fn to_slash(p: &str) -> String {
    if MAIN_SEPARATOR_STR == "/" {
        p.to_string()
    } else {
        p.replace(MAIN_SEPARATOR_STR, "/")
    }
}

/// Says a slash path stays inside the folder it's relative to: it isn't rooted, has no drive,
/// and never climbs out with `..`.
pub fn is_local(slash_path: &str) -> bool {
    if slash_path.is_empty()
        || slash_path.starts_with('/')
        || slash_path.contains('\\')
        || slash_path.contains(':')
    {
        return false;
    }
    let mut depth = 0i32;
    for part in slash_path.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                depth -= 1;
                if depth < 0 {
                    return false;
                }
            }
            _ => depth += 1,
        }
    }
    depth > 0
}

pub fn exists(p: &str) -> bool {
    fs::symlink_metadata(p).is_ok()
}

pub fn is_dir(p: &str) -> bool {
    fs::symlink_metadata(p).is_ok_and(|m| m.is_dir())
}

pub fn not_empty(p: &str) -> bool {
    fs::read_dir(p).is_ok_and(|mut r| r.next().is_some())
}

/// Two paths that name the same place, whatever their case or trailing separator.
pub fn same_path(a: &str, b: &str) -> bool {
    clean(a).to_lowercase() == clean(b).to_lowercase()
}

/// What's in a folder, by name. A folder that can't be read has nothing in it.
pub fn read_dir_sorted(p: &str) -> io::Result<Vec<(String, fs::FileType)>> {
    let mut out = Vec::new();
    for ent in fs::read_dir(p)? {
        let ent = ent?;
        out.push((
            ent.file_name().to_string_lossy().into_owned(),
            ent.file_type()?,
        ));
    }
    out.sort_by(|a, b| a.0.cmp(&b.0));
    Ok(out)
}

/// Calls `each` for every file under a folder that isn't a folder, links included and not
/// followed.
pub fn walk_files(dir: &str, each: &mut dyn FnMut(&str)) {
    let Ok(entries) = read_dir_sorted(dir) else {
        return;
    };
    for (name, kind) in entries {
        let p = join(&[dir, &name]);
        if kind.is_dir() {
            walk_files(&p, each);
        } else {
            each(&p);
        }
    }
}

/// The bytes in the regular files under a path.
pub fn size_of(p: &str) -> u64 {
    let mut n = 0;
    let Ok(meta) = fs::symlink_metadata(p) else {
        return 0;
    };
    if meta.is_file() {
        return meta.len();
    }
    walk_files(p, &mut |f| {
        if let Ok(m) = fs::symlink_metadata(f)
            && m.is_file()
        {
            n += m.len();
        }
    });
    n
}

/// Removes a file, or a folder with everything in it. Nothing there is fine.
pub fn remove_all(p: &str) -> io::Result<()> {
    match fs::symlink_metadata(p) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e),
        Ok(m) if m.is_dir() => fs::remove_dir_all(p),
        Ok(_) => fs::remove_file(p),
    }
}

/// Removes a file or an empty folder.
pub fn remove(p: &str) -> io::Result<()> {
    match fs::remove_file(p) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Err(e),
        Err(_) => fs::remove_dir(p),
    }
}

pub fn is_not_found(e: &io::Error) -> bool {
    e.kind() == io::ErrorKind::NotFound
}
