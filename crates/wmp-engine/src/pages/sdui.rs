//! The part of WittyMediaServer's server-driven UI documents (catalogue revision 8) that the player's own pages use:
//! the tree of nodes, the actions, the focus order and the desktop device profile. Field names, their order and
//! which are left out when empty are the server's, so the window's renderer reads a page made here exactly as it
//! reads one a server sent.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

/// The wire version of a document.
pub const SCHEMA_VERSION: u32 = 1;
/// The catalogue revision the pages are written for.
pub const CATALOG_REVISION: u32 = 8;

/// Action types.
pub const ACT_NAVIGATE: &str = "navigate";
/// A command the window carries out.
pub const ACT_COMMAND: &str = "command";

/// Node properties, in the key order the server writes them (sorted).
pub type Props = Map<String, Value>;

/// One page rendered for one device.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Document {
    /// [`SCHEMA_VERSION`].
    pub version: u32,
    /// The catalogue revision.
    pub catalog: u32,
    /// Which page this is.
    pub page: PageInfo,
    /// The device profile the page was fitted to.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub layout: Option<Layout>,
    /// The tree; its type is `Page`.
    pub root: Node,
    /// Where it came from.
    pub meta: Meta,
}

/// Identifies a rendered page.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PageInfo {
    /// The page's id.
    pub id: String,
    /// What the page is for.
    pub kind: String,
    /// Its title.
    pub title: String,
    /// Its icon.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub icon: String,
    /// Its place in the app.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub route: String,
}

/// Information about a document that isn't the page.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Meta {
    /// `builtin`, `config` or `draft`.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub source: String,
    /// How long to show the page before asking again.
    #[serde(default, rename = "ttlSeconds", skip_serializing_if = "is_zero")]
    pub ttl_seconds: u32,
}

fn is_zero(n: &u32) -> bool {
    *n == 0
}

/// One component of a rendered tree.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Node {
    /// The component's type.
    #[serde(rename = "type")]
    pub kind: String,
    /// Unique in the document.
    pub id: String,
    /// The component's properties.
    #[serde(default, skip_serializing_if = "Map::is_empty")]
    pub props: Props,
    /// In display order.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub children: Vec<Node>,
    /// What activating the node does.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub action: Option<Action>,
    /// Its place in the focus order.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub focus: Option<Focus>,
    /// `""`, `deferred`, `empty` or `error`.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub state: String,
    /// The theme scope of the node and what is in it.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub scope: String,
    /// The colours that scope overrides.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub tokens: BTreeMap<String, String>,
}

/// What a client does when a node is activated.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Action {
    /// `navigate`, `command`, ...
    #[serde(rename = "type")]
    pub kind: String,
    /// A route.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub to: String,
    /// The thing acted on.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub item: String,
    /// A web address.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub url: String,
    /// The command.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub op: String,
    /// Extra, per command.
    #[serde(default, skip_serializing_if = "Map::is_empty")]
    pub params: Props,
}

/// A node's place in the focus order of a device driven by a remote or a keyboard.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Focus {
    /// Reading order, from 1, without gaps.
    pub order: u32,
    /// The row, grid or bar the node is in.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub group: String,
    /// The one node focus starts on.
    #[serde(default, skip_serializing_if = "is_false")]
    pub default: bool,
}

fn is_false(b: &bool) -> bool {
    !*b
}

// ---------------------------------------------------------------- the catalogue

/// The card styles of the catalogue, with their shape and aspect.
const CARD_STYLES: &[(&str, &str, &str)] = &[
    ("poster", "poster", "2/3"),
    ("landscape", "landscape", "16/9"),
    ("progress", "landscape", "16/9"),
    ("episode", "landscape", "16/9"),
    ("square", "square", "1/1"),
    ("album", "square", "1/1"),
    ("circle", "circle", "1/1"),
    ("person", "circle", "1/1"),
    ("book", "poster", "2/3"),
    ("game", "poster", "3/4"),
    ("photo", "square", "1/1"),
    ("channel", "landscape", "16/9"),
    ("tile", "landscape", "16/9"),
    ("plate", "poster", "2/3"),
    ("block", "landscape", "16/9"),
    ("logo", "landscape", "16/9"),
    ("chip", "chip", ""),
];

/// Every component of the catalogue, and whether its children form one focus section.
pub const COMPONENTS: &[(&str, bool)] = &[
    ("Page", false),
    ("Hero", false),
    ("Shelf", true),
    ("Grid", true),
    ("Card", false),
    ("Tabs", true),
    ("Tab", false),
    ("Carousel", true),
    ("CrossBar", true),
    ("WidgetGrid", true),
    ("Widget", true),
    ("NumberedRow", true),
    ("FilterBar", false),
    ("Dock", true),
    ("KeyLegend", false),
    ("DetailHeader", false),
    ("SeasonList", true),
    ("TrackList", true),
    ("Credits", true),
    ("Track", false),
    ("Banner", false),
    ("Text", false),
    ("Notice", false),
    ("Divider", false),
    ("Spacer", false),
    ("Stack", false),
    ("Split", false),
    ("Button", false),
    ("Image", false),
    ("SearchBox", false),
    ("List", true),
    ("ListItem", false),
    ("Form", true),
    ("QR", false),
    ("NativeView", false),
];

/// Whether a component type is in the catalogue.
pub fn is_component(t: &str) -> bool {
    COMPONENTS.iter().any(|(n, _)| *n == t)
}

fn is_group(t: &str) -> bool {
    COMPONENTS.iter().any(|(n, g)| *n == t && *g)
}

/// WittyRemote's keys and which stay dimmed, from the catalogue.
pub const REMOTE_TABLE: &str = include_str!("remote.json");

/// Says a route is one of the app: it starts with one `/`, has no scheme or host and no control characters.
pub fn valid_route(s: &str) -> bool {
    !(s.is_empty()
        || s.len() > 600
        || !s.starts_with('/')
        || s.starts_with("//")
        || s.chars().any(|c| matches!(c, '\\' | '\0' | '\r' | '\n' | '\t' | ' ')))
}

/// Whether a node takes a place in the focus order: anything with an action, and a track or tab.
pub fn focusable(n: &Node, in_hero: bool) -> bool {
    match n.kind.as_str() {
        "Card" => {
            if n.props.get("style").and_then(Value::as_str) == Some("person")
                && n.action.is_none()
                && n.props.get("focusable") != Some(&Value::Bool(true))
            {
                return false;
            }
            !in_hero
        }
        "Tab" | "Track" | "SearchBox" | "FilterBar" => true,
        "Form" => false,
        "ListItem" => n.action.is_some() || n.props.get("focusable") == Some(&Value::Bool(true)),
        "Hero" => !n.children.is_empty(),
        "DetailHeader" => n.props.contains_key("actions"),
        _ => n.action.is_some(),
    }
}

/// Numbers what a person can act on, in reading order, depth first: a row of a Stack or a group component makes a
/// focus section, and focus starts on the first.
pub fn stamp_focus(root: &mut Node) {
    fn walk(n: &mut Node, group: &str, in_hero: bool, order: &mut u32, first: &mut Option<Vec<usize>>, path: &mut Vec<usize>) {
        if focusable(n, in_hero) {
            *order += 1;
            n.focus = Some(Focus { order: *order, group: group.to_string(), default: false });
            if first.is_none() {
                *first = Some(path.clone());
            }
        }
        let g = if is_group(&n.kind) || (n.kind == "Stack" && n.props.get("direction") == Some(&Value::String("row".into()))) {
            n.id.clone()
        } else {
            group.to_string()
        };
        let hero = in_hero || n.kind == "Hero";
        for (i, c) in n.children.iter_mut().enumerate() {
            path.push(i);
            walk(c, &g, hero, order, first, path);
            path.pop();
        }
    }
    let (mut order, mut first, mut path) = (0, None, Vec::new());
    walk(root, "", false, &mut order, &mut first, &mut path);
    if let Some(p) = first {
        let mut n = root;
        for i in p {
            n = &mut n.children[i];
        }
        if let Some(f) = n.focus.as_mut() {
            f.default = true;
        }
    }
}

// ---------------------------------------------------------------- the desktop device profile

/// A size in points.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Viewport {
    /// Width.
    pub width: i64,
    /// Height.
    pub height: i64,
}

impl Viewport {
    fn is_zero(&self) -> bool {
        self.width == 0 && self.height == 0
    }
}

/// Distances from each edge of the screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Insets {
    /// Top.
    pub top: i64,
    /// Right.
    pub right: i64,
    /// Bottom.
    pub bottom: i64,
    /// Left.
    pub left: i64,
}

/// How big one card style is, in points.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CardMetrics {
    /// Poster, landscape, square, circle or chip.
    pub shape: String,
    /// Aspect of the picture.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub aspect: String,
    /// Width by card size (s, m, l).
    pub width: BTreeMap<String, i64>,
    /// Columns of a grid on a television; 0 elsewhere.
    #[serde(default, skip_serializing_if = "is_zero_i")]
    pub columns: i64,
}

fn is_zero_i(n: &i64) -> bool {
    *n == 0
}

/// How much of a page one device is sent at once.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Budget {
    /// Most sections.
    pub max_sections: i64,
    /// Sections that arrive with their items.
    pub eager_sections: i64,
    /// Items in a shelf.
    pub shelf_items: i64,
    /// Items in a grid.
    pub grid_items: i64,
    /// Items in a list.
    pub list_items: i64,
    /// Size of each page after the first.
    pub page_size: i64,
    /// Titles a hero rotates through.
    pub hero_items: i64,
    /// Copies a repeated section makes.
    pub repeats: i64,
}

/// The most characters sent for each kind of text.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TextLimits {
    /// Titles.
    pub title: i64,
    /// Subtitles.
    pub subtitle: i64,
    /// Synopses.
    pub synopsis: i64,
    /// Overviews.
    pub overview: i64,
}

/// Where a dock goes and how tall it is.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DockMetrics {
    /// `bottom` or `sheet`.
    pub placement: String,
    /// Height in points.
    pub height: i64,
    /// The key legend's text size.
    pub hint_size: i64,
}

fn whole_number<S: serde::Serializer>(v: &f64, s: S) -> Result<S::Ok, S::Error> {
    // The server writes 0 and 1, not 0.0 and 1.0.
    if v.fract() == 0.0 && v.abs() < 1e15 { s.serialize_i64(*v as i64) } else { s.serialize_f64(*v) }
}

/// A device profile: what a page has to fit, and the numbers a renderer lays out with.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Layout {
    /// `desktop`.
    pub form_factor: String,
    /// The window's size when the client said.
    #[serde(default, skip_serializing_if = "Viewport::is_zero")]
    pub canvas: Viewport,
    /// Picture pixels per point.
    pub scale: i64,
    /// `compact`, `medium`, `expanded` or `large`.
    pub breakpoint: String,
    /// The margin content keeps inside.
    pub safe_area: Insets,
    /// Focus is the only pointer.
    pub focus_engine: bool,
    /// `compact`, `comfortable` or `spacious`.
    pub density: String,
    /// Each spacing step in points.
    pub spacing: BTreeMap<String, i64>,
    /// Each text role's size.
    pub text: BTreeMap<String, i64>,
    /// The size of each card style.
    pub cards: BTreeMap<String, CardMetrics>,
    /// The size of a hero.
    pub hero: Viewport,
    /// How much of the next card shows at the edge of a row.
    #[serde(serialize_with = "whole_number")]
    pub peek: f64,
    /// The dock.
    pub dock: DockMetrics,
    /// The widths pictures are asked for at.
    pub image_widths: Vec<i64>,
    /// What a page is limited to.
    pub budget: Budget,
    /// The text limits.
    pub text_limits: TextLimits,
    /// The device can open a web page.
    pub external_links: bool,
}

/// The window class for a width in points.
pub fn breakpoint(width: i64) -> &'static str {
    match width {
        ..600 => "compact",
        600..840 => "medium",
        840..1200 => "expanded",
        _ => "large",
    }
}

impl Layout {
    /// The profile of a desktop window; with a width, the breakpoint follows it and the canvas is that size.
    pub fn desktop(viewport: Option<Viewport>) -> Layout {
        let map = |l: &[(&str, i64)]| l.iter().map(|(k, v)| ((*k).to_string(), *v)).collect::<BTreeMap<_, _>>();
        let base = |shape: &str| match shape {
            "poster" => 180,
            "landscape" => 320,
            "square" => 200,
            "circle" => 140,
            _ => 0,
        };
        let cards = CARD_STYLES
            .iter()
            .map(|(style, shape, aspect)| {
                let width = [("s", 80), ("m", 100), ("l", 125)]
                    .iter()
                    .map(|(size, f)| ((*size).to_string(), (base(shape) * f / 100) / 2 * 2))
                    .collect();
                ((*style).to_string(), CardMetrics { shape: (*shape).into(), aspect: (*aspect).into(), width, columns: 0 })
            })
            .collect();
        let mut l = Layout {
            form_factor: "desktop".into(),
            canvas: Viewport::default(),
            scale: 2,
            breakpoint: "large".into(),
            safe_area: Insets::default(),
            focus_engine: false,
            density: "comfortable".into(),
            spacing: map(&[("none", 0), ("xs", 4), ("s", 8), ("m", 16), ("l", 24), ("xl", 48)]),
            text: map(&[
                ("display", 28),
                ("pageTitle", 28),
                ("heading", 20),
                ("title", 16),
                ("body", 14),
                ("caption", 12),
                ("badge", 11),
            ]),
            cards,
            hero: Viewport { width: 1600, height: 620 },
            peek: 0.0,
            dock: DockMetrics { placement: "bottom".into(), height: 64, hint_size: 12 },
            image_widths: vec![120, 160, 240, 320, 480, 640, 960, 1280, 1920, 2560, 3840],
            budget: Budget {
                max_sections: 30,
                eager_sections: 8,
                shelf_items: 20,
                grid_items: 60,
                list_items: 50,
                page_size: 48,
                hero_items: 6,
                repeats: 16,
            },
            text_limits: TextLimits { title: 120, subtitle: 120, synopsis: 220, overview: 900 },
            external_links: true,
        };
        if let Some(v) = viewport.filter(|v| v.width > 0) {
            l.breakpoint = breakpoint(v.width).into();
            l.canvas = v;
        }
        l
    }
}
