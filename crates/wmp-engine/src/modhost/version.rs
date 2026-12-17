//! Versions as modules use them: `1.2.3-alpha.1`, with a leading `v` and `+build` ignored.

use std::cmp::Ordering;

#[derive(Debug, Clone, PartialEq, Eq)]
struct Version {
    core: [u64; 3],
    pre: Vec<String>,
}

fn parse(s: &str) -> Option<Version> {
    let s = s.trim();
    let s = s.strip_prefix('v').unwrap_or(s);
    // Versions become folder names, so nothing else can be allowed in one.
    if !s.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '+')) {
        return None;
    }
    let s = s.split('+').next().unwrap_or("");
    let (core, pre) = match s.split_once('-') {
        Some((c, p)) => (c, Some(p)),
        None => (s, None),
    };
    let parts: Vec<&str> = core.split('.').collect();
    if parts.len() != 3 {
        return None;
    }
    let mut v = Version { core: [0; 3], pre: Vec::new() };
    for (i, p) in parts.iter().enumerate() {
        if p.is_empty() || !p.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        v.core[i] = p.parse().ok()?;
    }
    if let Some(pre) = pre {
        if pre.is_empty() {
            return None;
        }
        v.pre = pre.split('.').map(str::to_string).collect();
        if v.pre.iter().any(String::is_empty) {
            return None;
        }
    }
    Some(v)
}

/// Whether `s` is a version that can be compared.
pub fn valid(s: &str) -> bool {
    parse(s).is_some()
}

/// Whether `s` is a pre-release such as `0.4.0-alpha`.
pub fn prerelease(s: &str) -> bool {
    parse(s).is_some_and(|v| !v.pre.is_empty())
}

/// Orders two versions. A pre-release comes before its release; versions that can't be read sort before
/// everything else.
pub fn compare(a: &str, b: &str) -> Ordering {
    let (va, vb) = match (parse(a), parse(b)) {
        (None, None) => return Ordering::Equal,
        (None, _) => return Ordering::Less,
        (_, None) => return Ordering::Greater,
        (Some(x), Some(y)) => (x, y),
    };
    let c = va.core.cmp(&vb.core);
    if c != Ordering::Equal {
        return c;
    }
    match (va.pre.is_empty(), vb.pre.is_empty()) {
        (true, true) => return Ordering::Equal,
        (true, false) => return Ordering::Greater,
        (false, true) => return Ordering::Less,
        _ => {}
    }
    for (x, y) in va.pre.iter().zip(&vb.pre) {
        let c = match (x.parse::<u64>(), y.parse::<u64>()) {
            (Ok(nx), Ok(ny)) => nx.cmp(&ny),
            (Ok(_), Err(_)) => Ordering::Less, // numbers sort before words
            (Err(_), Ok(_)) => Ordering::Greater,
            (Err(_), Err(_)) => x.cmp(y),
        };
        if c != Ordering::Equal {
            return c;
        }
    }
    va.pre.len().cmp(&vb.pre.len())
}

/// A maxServer value: an exact version, or a series such as `0.5.x` or `0.x`.
pub(super) enum Max {
    Exact(String),
    Series(Vec<u64>),
}

pub(super) fn parse_max(s: &str) -> Option<Max> {
    if valid(s) {
        return Some(Max::Exact(s.to_string()));
    }
    let s = s.trim();
    let s = s.strip_prefix('v').unwrap_or(s);
    let parts: Vec<&str> = s.split('.').collect();
    if parts.len() < 2 || parts.len() > 3 || *parts.last()? != "x" {
        return None;
    }
    let mut series = Vec::new();
    for p in &parts[..parts.len() - 1] {
        if p.is_empty() || !p.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        series.push(p.parse().ok()?);
    }
    Some(Max::Series(series))
}

/// Whether `v` is not past `max`, a version or a series such as `0.9.x`.
pub fn at_most(v: &str, max: &str) -> bool {
    match parse_max(max) {
        None => false,
        Some(Max::Exact(e)) => compare(v, &e) != Ordering::Greater,
        Some(Max::Series(series)) => {
            let Some(p) = parse(v) else { return false };
            for (i, n) in series.iter().enumerate() {
                match p.core[i].cmp(n) {
                    Ordering::Equal => {}
                    c => return c == Ordering::Less,
                }
            }
            true
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_order() {
        assert_eq!(compare("0.1.1", "0.1.2"), Ordering::Less);
        assert_eq!(compare("v0.2.0", "0.1.9"), Ordering::Greater);
        assert_eq!(compare("0.6.0-beta", "0.6.0"), Ordering::Less);
        assert_eq!(compare("0.6.0-beta.2", "0.6.0-beta.10"), Ordering::Less);
        assert_eq!(compare("0.6.0-1", "0.6.0-beta"), Ordering::Less);
        assert_eq!(compare("nonsense", "0.0.1"), Ordering::Less);
        assert!(valid("1.2.3+build") && !valid("1.2") && !valid("../1.2.3") && !valid("1.2.3-"));
        assert!(prerelease("0.1.0-alpha") && !prerelease("0.1.0"));
    }

    #[test]
    fn series_cover_their_releases() {
        assert!(at_most("0.1.0", "0.1.x") && at_most("0.1.9-beta", "0.1.x") && !at_most("0.2.0", "0.1.x"));
        assert!(at_most("0.1.0", "0.1.0") && !at_most("0.1.1", "0.1.0"));
        assert!(!at_most("0.1.0", "x") && !at_most("0.1.0", "0.1.y"));
    }
}
