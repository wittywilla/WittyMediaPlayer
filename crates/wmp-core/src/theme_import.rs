//! Importing a theme from a ZIP, by the server's rules (WittyMediaServer docs/THEMES.md): `theme.json`
//! and `theme.css` at the top, the stylesheet holding only `:root` variables and `@font-face`, files
//! that stay inside the ZIP, up to 25 MB and 200 files, text readable.

use crate::say;
use crate::words::tr;
use std::collections::BTreeMap;
use std::io::Read;
use std::path::PathBuf;

use serde_json::{Map, Value};

use crate::color::{contrast_ratio, css_color};
use crate::theme::{Theme, Themes, builtin_json, is_builtin};

const MAX_ZIP: u64 = 25 << 20;
const MAX_FILE: u64 = 10 << 20;
const MAX_TOTAL: u64 = 100 << 20;
const MAX_FILES: usize = 200;

/// The result of importing a theme ZIP.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ThemeImport {
    pub ok: bool,
    pub id: String,
    pub name: String,
    pub error: String,
    /// Things that were left out: a font that isn't in the ZIP.
    pub notes: Vec<String>,
    /// Font files the stylesheet names that were unpacked, for the window to load.
    pub fonts: Vec<PathBuf>,
}

fn strip_comments(css: &str) -> String {
    let mut out = String::with_capacity(css.len());
    let mut rest = css;
    while let Some(i) = rest.find("/*") {
        match rest[i + 2..].find("*/") {
            Some(j) => {
                out.push_str(&rest[..i]);
                rest = &rest[i + 2 + j + 2..];
            }
            None => break,
        }
    }
    out.push_str(rest);
    out
}

/// The addresses in `url(...)`s of a value; `Err` when one is not written plainly.
fn urls_in(value: &str) -> Result<Vec<String>, ()> {
    let mut out = Vec::new();
    let mut rest = value;
    while let Some(i) = rest.find("url(") {
        let mut s = rest[i + 4..].trim_start();
        if s.starts_with(['\'', '"']) {
            s = &s[1..];
        }
        let end = s.find(['\'', '"', ')']).ok_or(())?;
        let target = &s[..end];
        let mut after = &s[end..];
        if after.starts_with(['\'', '"']) {
            after = &after[1..];
        }
        let after = after.trim_start();
        if !after.starts_with(')') {
            return Err(());
        }
        out.push(target.to_string());
        rest = &after[1..];
    }
    Ok(out)
}

const FACE_PROPS: [&str; 7] = [
    "font-family",
    "src",
    "font-weight",
    "font-style",
    "font-display",
    "font-stretch",
    "unicode-range",
];

/// What a stylesheet may hold: `:root { --variables; color-scheme }` and `@font-face { ... }`, nothing
/// else. An empty string means it is fine; otherwise the first rule that isn't.
pub fn bad_rule(
    raw: &str,
    vars: &mut BTreeMap<String, String>,
    font_urls: &mut Vec<String>,
) -> String {
    let css = strip_comments(raw);
    let mut i = 0;
    while i < css.len() {
        i += css[i..].len() - css[i..].trim_start().len();
        if i >= css.len() {
            break;
        }
        let Some(open) = css[i..].find('{').map(|o| o + i) else {
            return css[i..]
                .chars()
                .take(60)
                .collect::<String>()
                .trim()
                .to_string();
        };
        let selector = css[i..open].trim().to_string();
        let Some(close) = css[open..].find('}').map(|c| c + open) else {
            return selector;
        };
        let body = &css[open + 1..close];
        if body.contains('{') {
            return selector; // a nested rule, such as a media query
        }
        let root = selector == ":root";
        let face = selector == "@font-face";
        if !root && !face {
            return selector;
        }
        for decl in body.split(';') {
            let decl_t = decl.trim();
            if decl_t.is_empty() {
                continue;
            }
            let Some(colon) = decl.find(':') else {
                return format!("{selector} {{ {decl_t} }}");
            };
            let prop = decl[..colon].trim().to_lowercase();
            let value = decl[colon + 1..].trim();
            if root && !(prop.starts_with("--") || prop == "color-scheme") {
                return format!(":root {{ {decl_t} }}");
            }
            if face && !FACE_PROPS.contains(&prop.as_str()) {
                return format!("@font-face {{ {decl_t} }}");
            }
            // An address may only be a file in the ZIP: nothing that climbs out or leaves the computer.
            let Ok(urls) = urls_in(value) else {
                return format!("{selector} {{ {decl_t} }}");
            };
            for target in urls {
                if target.contains("..")
                    || target.contains(':')
                    || target.starts_with('/')
                    || target.contains('\\')
                {
                    return format!("{selector} {{ {decl_t} }}");
                }
                if face {
                    font_urls.push(target);
                }
            }
            let lower = value.to_lowercase();
            if lower.contains("@import") || lower.contains("expression(") {
                return format!("{selector} {{ {decl_t} }}");
            }
            if root && prop.starts_with("--") {
                vars.insert(prop, value.to_string());
            }
        }
        i = close + 1;
    }
    String::new()
}

/// `var(--x)` and `var(--x, fallback)` followed through the variables.
pub fn resolve_var(vars: &BTreeMap<String, String>, value: &str, depth: u32) -> String {
    let v = value.trim();
    let plain = || v.to_string();
    if depth > 8 {
        return plain();
    }
    let Some(inner) = v.strip_prefix("var(").and_then(|s| s.strip_suffix(')')) else {
        return plain();
    };
    let inner = inner.trim_start();
    if !inner.starts_with("--") {
        return plain();
    }
    let name_len = inner
        .char_indices()
        .find(|(_, c)| !(c.is_alphanumeric() || *c == '_' || *c == '-'))
        .map_or(inner.len(), |(i, _)| i);
    if name_len <= 2 {
        return plain();
    }
    let (name, rest) = inner.split_at(name_len);
    let rest = rest.trim_start();
    let fallback = if rest.is_empty() {
        Some("")
    } else {
        rest.strip_prefix(',').map(str::trim_start)
    };
    let Some(fallback) = fallback else {
        return plain();
    };
    if let Some(x) = vars.get(name) {
        return resolve_var(vars, x, depth + 1);
    }
    if fallback.is_empty() {
        String::new()
    } else {
        resolve_var(vars, fallback, depth + 1)
    }
}

fn read_limited(f: &mut impl Read, limit: u64) -> Option<Vec<u8>> {
    let mut buf = Vec::new();
    f.take(limit + 1).read_to_end(&mut buf).ok()?;
    (buf.len() as u64 <= limit).then_some(buf)
}

fn fail(msg: impl Into<String>) -> ThemeImport {
    ThemeImport {
        error: msg.into(),
        ..ThemeImport::default()
    }
}

impl Themes {
    /// Reads a ZIP of theme.json and theme.css (and fonts and pictures) by the server's rules, and
    /// unpacks it into its own folder, replacing an earlier import of the same id.
    pub fn import_zip(&self, zip_path: &std::path::Path) -> ThemeImport {
        let Ok(meta) = std::fs::metadata(zip_path) else {
            return fail(tr("That file isn't there."));
        };
        if meta.len() > MAX_ZIP {
            return fail(tr("That ZIP is over 25 MB."));
        }
        let Ok(file) = std::fs::File::open(zip_path) else {
            return fail(tr("That file isn't there."));
        };
        let Ok(mut zip) = zip::ZipArchive::new(file) else {
            return fail(tr("That isn't a ZIP this player can read."));
        };
        if zip.len() > MAX_FILES {
            return fail(tr("That ZIP has more than 200 files."));
        }
        let mut json = Vec::new();
        let mut css_bytes = Vec::new();
        let mut files: Vec<(String, bool)> = Vec::new(); // path, is a directory
        let mut total = 0u64;
        for i in 0..zip.len() {
            let Ok(mut f) = zip.by_index(i) else {
                return fail(tr("That isn't a ZIP this player can read."));
            };
            let Ok(name) = f.name().map(|n| n.into_owned()) else {
                return fail(tr("That isn't a ZIP this player can read."));
            };
            if f.size() > MAX_FILE {
                return fail(say!("{name} is over 10 MB.", name));
            }
            total += f.size();
            if total > MAX_TOTAL {
                return fail(tr("That ZIP holds more than 100 MB once unpacked."));
            }
            if name.contains("..")
                || name.starts_with('/')
                || name.contains(':')
                || name.contains('\\')
            {
                return fail(say!("{name} isn't a path a theme may have.", name));
            }
            if f.is_symlink() {
                return fail(say!("{name} is a link, which a theme may not hold.", name));
            }
            let dir = f.is_dir();
            if name == "theme.json" || name == "theme.css" {
                let Some(data) = read_limited(&mut f, MAX_FILE) else {
                    return fail(say!("{name} is over 10 MB.", name));
                };
                if name == "theme.json" {
                    json = data
                } else {
                    css_bytes = data
                }
            }
            files.push((name, dir));
        }
        if json.is_empty() || css_bytes.is_empty() {
            return fail(tr(
                "theme.json and theme.css must be at the top of the ZIP, not inside a folder.",
            ));
        }
        let mut o: Value = match serde_json::from_slice(&json) {
            Ok(v @ Value::Object(_)) if v.as_object().is_some_and(|m| !m.is_empty()) => v,
            Ok(_) => return fail(tr("theme.json can't be read: it holds no theme.")),
            Err(e) => return fail(say!("theme.json can't be read: {e}", e)),
        };
        if o.get("builtin").and_then(Value::as_bool).unwrap_or(false) {
            return fail(tr(
                "theme.json says \"builtin\", which is only for the themes that come with the program. Delete that line.",
            ));
        }
        let mut vars = BTreeMap::new();
        let mut font_urls = Vec::new();
        let bad = bad_rule(
            &String::from_utf8_lossy(&css_bytes),
            &mut vars,
            &mut font_urls,
        );
        if !bad.is_empty() {
            let shown: String = bad.chars().take(80).collect();
            return fail(say!(
                "theme.css may hold only :root variables and @font-face, and this isn't: {shown}",
                shown
            ));
        }
        let id = o
            .get("id")
            .and_then(Value::as_str)
            .map(str::to_string)
            .unwrap_or_else(|| {
                zip_path
                    .file_stem()
                    .map(|s| s.to_string_lossy().into_owned())
                    .unwrap_or_default()
            })
            .to_lowercase();
        let id_ok = {
            let mut cs = id.chars();
            id.chars().count() <= 41
                && cs
                    .next()
                    .is_some_and(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
                && cs.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
        };
        if !id_ok {
            return fail(say!(
                "The id \"{id}\" must be lower case letters, digits and hyphens.",
                id
            ));
        }
        if is_builtin(&id) {
            return fail(say!(
                "The id \"{id}\" is one of the built-in themes. Choose another in theme.json.",
                id
            ));
        }
        // Colours: theme.json's `colors`, else the stylesheet's variables over the nearest built-in theme.
        let base_id = if o.get("scheme").and_then(Value::as_str) == Some("light") {
            "light"
        } else {
            "default"
        };
        let base: Value =
            serde_json::from_str(builtin_json(base_id).unwrap_or("{}")).unwrap_or(Value::Null);
        let mut colors: Map<String, Value> = base
            .get("colors")
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        const NAMES: [(&str, &str); 15] = [
            ("--bg", "bg"),
            ("--bg-2", "bg2"),
            ("--bg-3", "bg3"),
            ("--bg-4", "bg4"),
            ("--fg", "fg"),
            ("--fg-2", "fg2"),
            ("--fg-3", "fg3"),
            ("--accent", "accent"),
            ("--accent-2", "accentHover"),
            ("--accent-fg", "accentFg"),
            ("--accent-text", "accentText"),
            ("--danger", "danger"),
            ("--ok", "ok"),
            ("--warn", "warn"),
            ("--control-line", "controlLine"),
        ];
        for (var, key) in NAMES {
            let raw = vars.get(var).cloned().unwrap_or_default();
            if let Some(c) = css_color(&resolve_var(&vars, &raw, 0)).filter(|c| c.is_opaque()) {
                colors.insert(key.to_string(), Value::String(c.to_hex()));
            }
        }
        if !colors.contains_key("focus") || vars.contains_key("--accent") {
            let at = colors.get("accentText").cloned().unwrap_or(Value::Null);
            colors.insert("focus".to_string(), at);
        }
        if let Some(given) = o.get("colors").and_then(Value::as_object) {
            for (k, v) in given {
                colors.insert(k.clone(), v.clone());
            }
        }
        o["colors"] = Value::Object(colors);
        if o.get("radius").is_none()
            && let Some(vr) = vars.get("--radius")
            && let Ok(px) = resolve_var(&vars, vr, 0)
                .replace("px", "")
                .trim()
                .parse::<i32>()
        {
            o["radius"] = Value::from(px);
        }
        let t = Theme::from_json(&id, &o, true);
        // Readable, as the server's own checks have it: words 4.5 to 1 on the page and on panels.
        if contrast_ratio(t.fg, t.bg) < 4.5 || contrast_ratio(t.fg, t.bg2) < 4.5 {
            return fail(tr(
                "The text colour is too close to the background colour to read: it needs a contrast of 4.5 to 1 on --bg and --bg-2.",
            ));
        }
        if contrast_ratio(t.accent_fg, t.accent) < 4.5 {
            return fail(tr(
                "Text on the accent colour needs a contrast of 4.5 to 1: change --accent-fg or --accent.",
            ));
        }
        // All is well: unpack into the theme's own folder, replacing an earlier import of the same id.
        let dest = self.import_dir().join(&id);
        let _ = std::fs::remove_dir_all(&dest);
        let unpack = |zip: &mut zip::ZipArchive<std::fs::File>| -> Result<(), String> {
            std::fs::create_dir_all(&dest)
                .map_err(|_| tr("Couldn't write the theme's folder.").to_string())?;
            for (name, dir) in &files {
                if *dir {
                    continue;
                }
                let target = dest.join(name);
                let werr = || say!("Couldn't write {name}.", name);
                if let Some(parent) = target.parent() {
                    std::fs::create_dir_all(parent).map_err(|_| werr())?;
                }
                let data = if name == "theme.json" {
                    serde_json::to_vec_pretty(&o).map_err(|_| werr())?
                } else {
                    let mut f = zip.by_name(name).map_err(|_| werr())?;
                    read_limited(&mut f, MAX_FILE).ok_or_else(werr)?
                };
                let tmp = target.with_extension("part");
                std::fs::write(&tmp, data).map_err(|_| werr())?;
                std::fs::rename(&tmp, &target).map_err(|_| werr())?;
            }
            Ok(())
        };
        if let Err(e) = unpack(&mut zip) {
            let _ = std::fs::remove_dir_all(&dest);
            return fail(e);
        }
        let mut r = ThemeImport {
            ok: true,
            id,
            name: t.name.clone(),
            ..ThemeImport::default()
        };
        // Fonts the stylesheet names: one that isn't there is noted, and the theme's colours still apply.
        for rel in font_urls {
            let p = dest.join(&rel);
            if p.is_file() {
                r.fonts.push(p);
            } else {
                r.notes.push(say!(
                    "The font {rel} couldn't be loaded, so the usual one is used.",
                    rel
                ));
            }
        }
        r
    }
}
