//! WittyRemote.

use std::collections::{BTreeMap, BTreeSet};
use wmp_core::say;
use wmp_core::words::tr;

use serde::{Deserialize, Serialize};
use serde_json::json;

use super::sdui::Props;
use super::*;

/// What is playing, so the remote knows which keys stay dimmed.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct RemoteState {
    /// `dvd`, `bluray`, `video` or `cd`.
    pub kind: String,
    /// How many camera angles the disc has; one angle dims ANGLE on a Blu-ray.
    pub angles: i64,
    /// 0 (menus, options, pad, transport) or 1 (digits, colours); a window too small for both uses it.
    pub page: i64,
}

/// One key of the remote.
#[derive(Debug, Clone, Deserialize)]
pub struct RemoteKey {
    /// Its id.
    pub id: String,
    /// What is written on it.
    pub label: String,
    /// Its group.
    pub group: String,
}

/// What the table says about one kind of thing being played.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct RemoteKind {
    /// How a sentence names it.
    pub label: String,
    /// The keys it never uses.
    pub dimmed: Vec<String>,
    /// More keys it doesn't use under a condition.
    #[serde(rename = "dimmedWhen")]
    pub dimmed_when: BTreeMap<String, Vec<String>>,
}

/// The catalogue's `remote` table: WittyRemote's keys and which stay dimmed.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct RemoteTable {
    /// Every key.
    pub keys: Vec<RemoteKey>,
    /// The groups, in order.
    pub groups: Vec<String>,
    /// The groups on each page.
    pub pages: Vec<Vec<String>>,
    /// By kind of disc.
    pub kinds: BTreeMap<String, RemoteKind>,
    /// The rule the table follows.
    pub rule: String,
}

/// Reads the catalogue's remote table.
pub fn load_remote() -> Result<RemoteTable, PageError> {
    RemoteTable::deserialize(&*witty_screens::catalogue::catalogue().remote)
        .map_err(|e| PageError::RemoteTable(e.to_string()))
}

impl RemoteTable {
    /// The keys a kind of disc doesn't use.
    pub fn dimmed(&self, kind: &str, angles: i64) -> BTreeSet<String> {
        let mut out = BTreeSet::new();
        let Some(k) = self.kinds.get(kind) else {
            return out;
        };
        out.extend(k.dimmed.iter().cloned());
        if angles <= 1 {
            out.extend(k.dimmed_when.get("oneAngle").into_iter().flatten().cloned());
        }
        out
    }
}

impl Builder {
    /// Every key stays in place, a key the disc doesn't use dimmed and with no action, so it can't be pressed and is
    /// drawn with a dashed outline.
    pub(super) fn remote(&mut self) -> Result<(), PageError> {
        let t = load_remote()?;
        self.page(tr("Remote"), "devices");
        let st = self.st().remote.clone();
        let kind = if st.kind.is_empty() {
            "video".to_string()
        } else {
            st.kind.clone()
        };
        let dim = t.dimmed(&kind, st.angles);
        let mut label = match t.kinds.get(&kind) {
            Some(k) if !k.label.is_empty() => k.label.clone(),
            _ => kind.clone(),
        };
        if let Some(rest) = label.strip_prefix("A ") {
            label = say!("a {rest}", rest); // "A video file" in the middle of a sentence
        }
        self.add(caption(
            "remote-for",
            &say!(
                "For {label}. Keys it doesn't use stay where they are, dimmed.",
                label
            ),
        ));
        let pages = if t.pages.is_empty() {
            vec![t.groups.clone()]
        } else {
            t.pages.clone()
        };
        let want = st.page;
        // A window wide enough shows both pages at once; a narrow one, the page asked for.
        let both = self.layout.breakpoint != "compact" && self.layout.breakpoint != "medium";
        for (pi, groups) in pages.iter().enumerate() {
            if !both && pi as i64 != want {
                continue;
            }
            for g in groups {
                let mut keys = Vec::new();
                for k in t.keys.iter().filter(|k| &k.group == g) {
                    let mut n = node(
                        "Button",
                        &format!("key-{}", k.id),
                        props(
                            json!({ "label": k.label, "key": k.id, "group": g, "variant": "secondary" }),
                        ),
                        vec![],
                    );
                    match k.id.as_str() {
                        "enter" => set(&mut n, "variant", json!("primary")),
                        "eject" => set(&mut n, "tone", json!("danger")),
                        _ => {}
                    }
                    if dim.contains(&k.id) {
                        set(&mut n, "dimmed", json!(true));
                    } else {
                        n.action = Some(Box::new(command("app.remote.key", &k.id, None)));
                    }
                    keys.push(n);
                }
                if !keys.is_empty() {
                    let p: Props = props(
                        json!({ "direction": "row", "gap": "xs", "role": "remote", "group": g }),
                    );
                    self.add(node("Stack", &format!("keys-{g}"), p, keys));
                }
            }
        }
        if !both && pages.len() > 1 {
            let other = 1 - want;
            let label = match other {
                0 => tr("Keys"),
                1 => tr("Digits and colours"),
                _ => "",
            };
            self.add(button(
                "more-keys",
                label,
                "ghost",
                Some(command(
                    "app.remote.page",
                    "",
                    Some(props(json!({ "page": other }))),
                )),
            ));
        }
        self.add(dock("dock", &["select", "back"], vec![]));
        Ok(())
    }
}
