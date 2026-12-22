//! The player's local page provider: it makes the server-driven UI documents the window draws for every screen
//! that is not playback (the start page, Settings, Disc modules, the Look page, the CD page, a disc's guide and
//! WittyRemote), from the window's own state, with no server.
//!
//! A document is the same tree WittyMediaServer sends its apps (the version witty-screens speaks, see [`sdui::VERSION`]), so the window's renderer
//! can draw a page a server sent just the same. The provider is stateless: a request carries the page and a
//! [`State`] (what the window keeps in its settings, and what the disc and CD sessions know). Drives and disc
//! modules are read by the engine and put in the request. Actions the page offers are routes (`/page/<id>`) and
//! commands whose op starts with `app.` (see [`ACTIONS`]): the window carries them out and asks for the page again.

mod cd;
mod choices;
mod disc;
mod help;
mod music;
mod remote;
mod screens;
pub mod sdui;

#[cfg(test)]
mod tests;

use std::collections::BTreeMap;
use wmp_core::words::tr;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use sdui::{
    ACT_COMMAND, ACT_NAVIGATE, Action, Document, Layout, Meta, Node, PageInfo, Props, Viewport,
};

pub use cd::{CD, CDTrack};
pub use disc::{Choice, Disc, Guide, format_time};
pub use help::Trouble;
pub use music::{Album, Now, Song};
pub use remote::RemoteState;
pub use wmp_core::options::Row;

/// Page ids.
pub const PAGE_START: &str = "start";
/// Settings, Playback.
pub const PAGE_SETTINGS: &str = "settings";
/// Settings, Picture.
pub const PAGE_PICTURE: &str = "picture";
/// Settings, Sound.
pub const PAGE_SOUND: &str = "sound";
/// Settings, Subtitles.
pub const PAGE_SUBTITLES: &str = "subtitles";
/// Settings, Discs.
pub const PAGE_DISCS: &str = "discs";
/// Settings, Keys.
pub const PAGE_KEYS: &str = "keys";
/// Settings, File types.
pub const PAGE_FILES: &str = "files";
/// What plays one after another.
pub const PAGE_QUEUE: &str = "queue";
/// What plays, in detail.
pub const PAGE_DETAILS: &str = "details";
/// The disc modules and their updates.
pub const PAGE_MODULES: &str = "modules";
/// The theme picker.
pub const PAGE_LOOK: &str = "look";
/// The audio CD screen.
pub const PAGE_CD: &str = "cd";
/// A disc's guide.
pub const PAGE_DISC: &str = "disc";
/// Why a title was picked.
pub const PAGE_WHY: &str = "why";
/// How the disc reads.
pub const PAGE_DIAGNOSIS: &str = "diagnosis";
/// WittyRemote.
pub const PAGE_REMOTE: &str = "remote";
/// The credits.
pub const PAGE_CREDITS: &str = "about";

/// The first run's second step.
pub const PAGE_WELCOME: &str = "welcome";
/// Every key, and where the rest is.
pub const PAGE_HELP: &str = "help";
/// What kept something from playing.
pub const PAGE_TROUBLE: &str = "trouble";
/// The songs of the folder that plays.
pub const PAGE_ALBUM: &str = "album";

/// Every page of the player, a closed set.
pub const ALL_PAGES: &[&str] = &[
    PAGE_START,
    PAGE_SETTINGS,
    PAGE_PICTURE,
    PAGE_SOUND,
    PAGE_SUBTITLES,
    PAGE_DISCS,
    PAGE_KEYS,
    PAGE_FILES,
    PAGE_QUEUE,
    PAGE_DETAILS,
    PAGE_MODULES,
    PAGE_LOOK,
    PAGE_CD,
    PAGE_DISC,
    PAGE_WHY,
    PAGE_DIAGNOSIS,
    PAGE_REMOTE,
    PAGE_CREDITS,
    PAGE_WELCOME,
    PAGE_HELP,
    PAGE_TROUBLE,
    PAGE_ALBUM,
];

/// Why a page could not be made.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum PageError {
    /// The page isn't one of the player's.
    #[error("pages: {0:?} is not a page of this player")]
    UnknownPage(String),
    /// A disc page was asked for with no disc open.
    #[error("pages: no disc is open")]
    NoDisc,
    /// The catalogue's remote table couldn't be read.
    #[error("pages: the catalogue's remote table: {0}")]
    RemoteTable(String),
}

/// One call: the page, what the window knows, and how wide the window is.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Request {
    /// The page's id.
    pub page: String,
    /// Width of the area the page is drawn in, in points. The breakpoint follows.
    pub width: i64,
    /// Height of that area.
    pub height: i64,
    /// What the window keeps.
    pub state: State,
    /// Filled in by the engine, not the window.
    #[serde(skip)]
    pub modules: Vec<Module>,
    /// The optical drives the window last listed.
    pub drives: Vec<Drive>,
}

/// What the window keeps.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct State {
    /// The player's version.
    pub version: String,
    /// Opened lately.
    pub recent: Vec<Recent>,
    /// The choices of the settings page on show, as they are now.
    pub options: Vec<Row>,
    /// The letters that can be changed, for the Keys page.
    pub keys: Vec<KeyRow>,
    /// What the player opens, for the File types page.
    #[serde(rename = "fileKinds")]
    pub file_kinds: Vec<FileKind>,
    /// How the system is told to open files with the player.
    #[serde(rename = "defaultApps")]
    pub default_apps: DefaultApps,
    /// Where pictures of the film are kept.
    #[serde(rename = "picturesFolder")]
    pub pictures_folder: String,
    /// What plays one after another.
    pub queue: Vec<Queued>,
    /// What plays, in detail.
    pub details: Vec<Details>,
    /// A newer player on offer, from the last look for updates.
    #[serde(rename = "playerUpdate")]
    pub player_update: Option<PlayerUpdate>,
    /// A line about the updates.
    #[serde(rename = "moduleNote")]
    pub module_note: String,
    /// The theme in use.
    pub theme: String,
    /// Every theme.
    pub themes: Vec<Theme>,
    /// `theme` or `flat`.
    pub finish: String,
    /// The finish choice is offered.
    pub finishes: bool,
    /// The first-run look picker.
    #[serde(rename = "firstRun")]
    pub first_run: bool,
    /// A line about the theme.
    #[serde(rename = "themeNote")]
    pub theme_note: String,
    /// A line the window wants shown on the page.
    pub notice: String,
    /// The open disc, as the disc module's guide gave it.
    pub disc: Option<Disc>,
    /// The open audio CD.
    pub cd: Option<CD>,
    /// WittyRemote.
    pub remote: RemoteState,
    /// What kept something from playing, for its page.
    pub trouble: Trouble,
    /// There is no sound device.
    #[serde(rename = "noSound")]
    pub no_sound: bool,
    /// The music that plays on while a page is open.
    pub now: Option<Now>,
    /// The songs of the folder that plays.
    pub album: Album,
    /// The visualizer is on.
    pub visualizer: bool,
    /// Which Java runs a Blu-ray's Java menus. `None` leaves the choice off the Settings page.
    pub java: Option<Java>,
    /// The visualizer's calm mode is on. `None` leaves the choice off the Settings page.
    pub calm: Option<bool>,
    /// Theme import is offered.
    #[serde(rename = "themeImport")]
    pub theme_import: bool,
}

/// What the Settings page says of Java, which runs a Blu-ray's menus that are programs.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Java {
    /// The folder of a Java of the viewer's own, empty for the one that comes with the player.
    pub folder: String,
    /// Which one runs, or why none can.
    pub status: String,
}

/// A letter that does something, on the Keys page.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct KeyRow {
    /// What the settings call it.
    pub id: String,
    /// What it does.
    pub name: String,
    /// The key it is on.
    pub key: String,
    /// The viewer put it there.
    pub changed: bool,
}

/// A kind of file the player opens.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct FileKind {
    /// What it is.
    pub name: String,
    /// How such files' names end.
    pub endings: String,
}

/// How the system is told to open files with the player.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct DefaultApps {
    /// How it is done here.
    pub words: String,
    /// The system has a page for it that the window can open.
    pub page: bool,
}

/// One of the queue.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Queued {
    /// Where it is.
    pub path: String,
    /// It is the one that plays.
    pub here: bool,
    /// The file is no longer where it was.
    pub gone: bool,
}

/// A group of the details of what plays.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Details {
    /// What the group is of.
    pub name: String,
    /// Each one's name, and what it is.
    pub rows: Vec<(String, String)>,
}

/// Something opened lately.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Recent {
    /// Where it is.
    pub path: String,
    /// The file is no longer where it was.
    pub gone: bool,
    /// Where it was left, in words. Empty when it starts from the beginning.
    pub left: String,
}

/// What the Look page shows of one theme: the colours of its card.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Theme {
    /// Its id.
    pub id: String,
    /// Its name.
    pub name: String,
    /// `dark` or `light`.
    pub scheme: String,
    /// A line about it.
    #[serde(rename = "description")]
    pub desc: String,
    /// Brought in by the viewer.
    pub imported: bool,
    /// Its own finish.
    pub finish: String,
    /// Its colours.
    pub tokens: BTreeMap<String, String>,
}

/// A newer player a look for updates found.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct PlayerUpdate {
    /// Its version.
    pub version: String,
    /// Where it is, for the viewer to open.
    pub url: String,
}

/// One disc module's status.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Module {
    /// Its id.
    pub id: String,
    /// Its name.
    pub name: String,
    /// The version in use.
    #[serde(rename = "inUse")]
    pub in_use: String,
    /// The built-in copy is in use.
    #[serde(rename = "isBuiltin")]
    pub builtin: bool,
    /// A line about it.
    pub note: String,
}

/// An optical drive.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Drive {
    /// Where the disc's files are.
    pub path: String,
    /// What to call the drive.
    pub name: String,
    /// The disc's label.
    pub label: String,
    /// A disc is in the drive.
    pub media: bool,
    /// The disc is an audio CD.
    pub audio: bool,
}

impl From<&crate::drives::Drive> for Drive {
    fn from(d: &crate::drives::Drive) -> Drive {
        Drive {
            path: d.path.clone(),
            name: d.name.clone(),
            label: d.label.clone(),
            media: d.media,
            audio: d.audio,
        }
    }
}

/// The document for a request, as the typed tree.
pub fn render(req: &Request) -> Result<Document, PageError> {
    let mut b = Builder::new(req);
    match req.page.as_str() {
        PAGE_START => b.start(),
        PAGE_SETTINGS => b.settings(),
        PAGE_PICTURE => b.picture(),
        PAGE_SOUND => b.sound(),
        PAGE_SUBTITLES => b.subtitles(),
        PAGE_DISCS => b.discs(),
        PAGE_KEYS => b.keys(),
        PAGE_FILES => b.file_types(),
        PAGE_QUEUE => b.queue(),
        PAGE_DETAILS => b.details(),
        PAGE_MODULES => b.modules(),
        PAGE_LOOK => b.look(),
        PAGE_CD => b.cd(),
        PAGE_DISC => b.disc_page()?,
        PAGE_WHY => b.why()?,
        PAGE_DIAGNOSIS => b.diagnosis()?,
        PAGE_REMOTE => b.remote()?,
        PAGE_CREDITS => b.about(),
        PAGE_WELCOME => b.welcome(),
        PAGE_HELP => b.help(),
        PAGE_TROUBLE => b.trouble(),
        PAGE_ALBUM => b.album(),
        other => return Err(PageError::UnknownPage(other.to_string())),
    }
    Ok(b.document())
}

/// The document for a request as the JSON the window reads.
pub fn render_json(req: &Request) -> Result<Value, PageError> {
    let doc = render(req)?;
    Ok(serde_json::to_value(doc).expect("a document is plain data"))
}

/// Actions the window carries out. Every op is `app.` and a verb; the table is the contract between this module
/// and the window, checked by a test.
pub const ACTIONS: &[&str] = &[
    "app.openFile",
    "app.openFolder",
    "app.open",
    "app.makeImage",
    "app.clearRecent",
    "app.forget",
    "app.recent.remove",
    "app.set",
    "app.settings.reset",
    "app.settings.export",
    "app.settings.import",
    "app.pictures.folder",
    "app.key.change",
    "app.files.system",
    "app.queue.add",
    "app.queue.play",
    "app.queue.up",
    "app.queue.down",
    "app.queue.remove",
    "app.queue.mix",
    "app.queue.clear",
    "app.java.folder",
    "app.java.own",
    "app.modules.check",
    "app.update.open",
    "app.theme.set",
    "app.theme.import",
    "app.theme.remove",
    "app.finish.set",
    "app.cd.toggle",
    "app.cd.all",
    "app.cd.none",
    "app.cd.play",
    "app.cd.copy",
    "app.cd.stop",
    "app.cd.image",
    "app.cd.lookup",
    "app.cd.album",
    "app.cd.rename",
    "app.cd.format",
    "app.cd.quality",
    "app.cd.folder",
    "app.cd.secure",
    "app.cd.compare",
    "app.cd.offset",
    "app.cd.template",
    "app.disc.choose",
    "app.disc.makeMain",
    "app.disc.forget",
    "app.remote.key",
    "app.remote.page",
    "app.remote.close",
    "app.firstRun.next",
    "app.firstRun.done",
    "app.sound.help",
    "app.sound.again",
    "app.now.play",
    "app.now.next",
    "app.now.previous",
    "app.now.show",
    "app.album.play",
    "app.album.mix",
    "app.album.add",
    "app.credits",
    "app.visuals.calm",
];

// ---------------------------------------------------------------- builder

/// Properties from a JSON object literal.
fn props(v: Value) -> Props {
    match v {
        Value::Object(m) => m,
        _ => Props::new(),
    }
}

struct Builder {
    req: Request,
    title: String,
    icon: String,
    layout: Layout,
    kids: Vec<Node>,
}

impl Builder {
    fn new(req: &Request) -> Builder {
        let viewport = (req.width > 0).then_some(Viewport {
            width: req.width,
            height: req.height,
        });
        Builder {
            req: req.clone(),
            title: String::new(),
            icon: String::new(),
            layout: sdui::desktop_layout(viewport),
            kids: Vec::new(),
        }
    }

    fn st(&self) -> &State {
        &self.req.state
    }

    fn page(&mut self, title: &str, icon: &str) {
        self.title = title.to_string();
        self.icon = icon.to_string();
    }

    fn add(&mut self, n: Node) {
        self.kids.push(n);
    }

    fn document(self) -> Document {
        let mut root = Node {
            component: "Page".into(),
            id: "page".into(),
            props: props(json!({ "title": self.title })),
            children: self.kids,
            ..Node::default()
        };
        sdui::stamp_focus(&mut root);
        let id = self.req.page.clone();
        Document {
            version: sdui::VERSION,
            page: PageInfo {
                route: format!("/page/{id}"),
                id,
                kind: "custom".into(),
                title: self.title,
                icon: self.icon,
                ..PageInfo::default()
            },
            layout: Some(self.layout),
            root,
            meta: Meta {
                source: "builtin".into(),
                ..Meta::default()
            },
            ..Document::default()
        }
    }
}

fn node(kind: &str, id: &str, p: Props, children: Vec<Node>) -> Node {
    Node {
        component: kind.into(),
        id: clean_id(id),
        props: p,
        children,
        ..Node::default()
    }
}

/// Keeps to the characters a node id may have, and at most 128 of them.
fn clean_id(s: &str) -> String {
    let mut out: String = s
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | ':' | '-' | '~') {
                c
            } else {
                '~'
            }
        })
        .collect();
    out.truncate(128);
    out
}

fn navigate(to: &str) -> Action {
    Action {
        kind: ACT_NAVIGATE.into(),
        to: to.into(),
        ..Action::default()
    }
}

/// An app command: `op` is one of [`ACTIONS`].
fn command(op: &str, item: &str, params: Option<Props>) -> Action {
    Action {
        kind: ACT_COMMAND.into(),
        op: op.into(),
        item: item.into(),
        params: params.unwrap_or_default(),
        ..Action::default()
    }
}

fn text(id: &str, s: &str, role: &str) -> Node {
    node(
        "Text",
        id,
        props(json!({ "text": s, "role": role })),
        vec![],
    )
}

fn para(id: &str, s: &str) -> Node {
    text(id, s, "body")
}

fn caption(id: &str, s: &str) -> Node {
    text(id, s, "caption")
}

fn notice(id: &str, tone: &str, title: &str, body: &str) -> Node {
    let mut p = props(json!({ "tone": tone, "text": body }));
    if !title.is_empty() {
        p.insert("title".into(), json!(title));
    }
    node("Notice", id, p, vec![])
}

fn button(id: &str, label: &str, variant: &str, a: Option<Action>) -> Node {
    let mut n = node(
        "Button",
        id,
        props(json!({ "label": label, "variant": variant })),
        vec![],
    );
    n.action = a.map(Box::new);
    n
}

fn row(id: &str, kids: Vec<Node>) -> Node {
    node(
        "Stack",
        id,
        props(json!({ "direction": "row", "gap": "s", "wrap": true })),
        kids,
    )
}

fn list(id: &str, title: &str, kids: Vec<Node>) -> Node {
    let mut p = Props::new();
    if !title.is_empty() {
        p.insert("title".into(), json!(title));
    }
    node("List", id, p, kids)
}

/// A ListItem that does something when chosen. No action makes a plain row.
fn item(
    id: &str,
    title: &str,
    subtitle: &str,
    trailing: &str,
    icon: &str,
    a: Option<Action>,
) -> Node {
    let mut p = props(json!({ "title": title }));
    for (k, v) in [
        ("subtitle", subtitle),
        ("trailing", trailing),
        ("icon", icon),
    ] {
        if !v.is_empty() {
            p.insert(k.into(), json!(v));
        }
    }
    let mut n = node("ListItem", id, p, vec![]);
    n.action = a.map(Box::new);
    n
}

/// The Dock every page ends with: its buttons and its key legend.
fn dock(id: &str, actions: &[&str], mut buttons: Vec<Node>) -> Node {
    buttons.push(node(
        "KeyLegend",
        &format!("{id}-keys"),
        props(json!({ "actions": actions })),
        vec![],
    ));
    node(
        "Dock",
        id,
        props(json!({ "title": tr("Options"), "legend": true })),
        buttons,
    )
}

fn set(n: &mut Node, key: &str, v: Value) {
    n.props.insert(key.into(), v);
}
