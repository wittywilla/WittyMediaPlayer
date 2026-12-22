//! What the window draws itself, as scene nodes: the menu bar and its drop-downs, the control bar with its seek bar,
//! the message box, the notice over the picture and the subtitles. The same on every platform, in the theme's colours;
//! each control has its name for a screen reader, and takes the keyboard's focus.
//!
//! Nothing here keeps state: the window passes what to draw, and reads what was pressed from the actions the nodes
//! carry (`Command { op, item }` for the ones with a value, `App(name)` for the plain ones).

use witty_scene::{
    Access, Action, Align, Axis, Fill, Focus, NodeId, Paint, Range, Rect, Rgba, Role, Scene,
    Scroller, TextMeasure, TextStyle, Theme, When,
};
use wmp_core::icons::Icon;
use wmp_core::menus::{ControlBarModel, ControlButton, ControlId, Entry, Menu};
use wmp_core::say;
use wmp_core::theme::{Finish, lighter};
use wmp_core::words::tr;

pub const MENU_H: f32 = 30.0;
pub const CONTROLS_H: f32 = 84.0;
/// One of the window's own commands, as a press on something drawn here asks for it.
pub fn command(op: impl Into<String>, item: impl Into<String>) -> Action {
    Action::Command {
        op: op.into(),
        item: item.into(),
        section: String::new(),
        params: String::new(),
        confirm: String::new(),
    }
}

/// The CD screen's now-playing strip, over the control bar.
pub const NOW_H: f32 = 76.0;
/// The CD screen's own visuals, over its now-playing strip.
pub const VISUALS_H: f32 = 160.0;
/// A press on the CD screen's visuals, which moves to the next style.
pub const APP_CD_VISUAL: &str = "cd.visual";
/// The press on the CD screen's Look choice: Classic or the app's theme.
pub const APP_CD_LOOK: &str = "cd.look";
/// The press on the CD screen's readout, which switches between time gone and time left.
pub const APP_CD_LCD: &str = "cd.lcd";
pub const TEXT: f32 = 14.0;

/// The number of places a click on the seek bar can land.
pub const SEEK_SLICES: usize = 100;

pub const APP_MESSAGE_OK: &str = "message.ok";
pub const APP_OPEN_CANCEL: &str = "open.cancel";
pub const APP_MENU_CLOSE: &str = "menu.close";

/// What the window needs to draw with.
pub struct Ui<'a> {
    pub theme: &'a Theme,
    pub finish: &'a Finish,
    pub text: &'a mut dyn TextMeasure,
    /// Everything stands the other way round, for a language read from the right.
    pub rtl: bool,
    /// How much larger than usual this is drawn ([`Zoom`]).
    pub zoom: f32,
}

impl Ui<'_> {
    /// The same, drawing in another theme's colours.
    fn with<'b>(&'b mut self, theme: &'b Theme) -> Ui<'b> {
        Ui {
            theme,
            finish: self.finish,
            text: &mut *self.text,
            rtl: self.rtl,
            zoom: self.zoom,
        }
    }
}

/// The narrowest and lowest window the bars fit in, and a dialog: larger text makes them larger up to that.
const BARS_NEED: (f32, f32) = (620.0, 300.0);
const SMALL_NEED: (f32, f32) = (300.0, 130.0);
const DIALOG_NEED: (f32, f32) = (330.0, 260.0);

/// What is drawn larger, or smaller, because the viewer's text is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    Bars,
    SmallBar,
    Dialog,
}

/// How much larger a part is drawn in a window of this size.
pub fn zoom_of(part: Part, text_scale: f32, size: (f32, f32)) -> f32 {
    let need = match part {
        Part::Bars => BARS_NEED,
        Part::SmallBar => SMALL_NEED,
        Part::Dialog => DIALOG_NEED,
    };
    let room = (size.0 / need.0).min(size.1 / need.1);
    text_scale.min(room.max(1.0)).max(0.5)
}

/// Draws a part of a scene larger. Between [`Zoom::begin`] and [`Zoom::end`] the scene is as much smaller, so what draws
/// knows nothing of it: words, boxes, lines and the room between them all grow alike.
pub struct Zoom {
    zoom: f32,
    size: (f32, f32),
    nodes: usize,
    scrollers: usize,
}

impl Zoom {
    pub fn begin(scene: &mut Scene, zoom: f32) -> Zoom {
        let size = scene.size;
        scene.size = (size.0 / zoom, size.1 / zoom);
        Zoom {
            zoom,
            size,
            nodes: scene.nodes.len(),
            scrollers: scene.scrollers.len(),
        }
    }

    /// A place of the window, as it is while the part is drawn.
    pub fn inside(&self, r: Rect) -> Rect {
        times(r, 1.0 / self.zoom)
    }

    pub fn end(self, scene: &mut Scene) {
        let z = self.zoom;
        scene.size = self.size;
        if z == 1.0 {
            return;
        }
        for node in &mut scene.nodes[self.nodes..] {
            node.rect = times(node.rect, z);
            match &mut node.paint {
                Paint::Box { radius, border, .. } => {
                    *radius *= z;
                    if let Some((width, _)) = border {
                        *width *= z;
                    }
                }
                Paint::Text { style, .. } => {
                    style.size *= z;
                    style.line *= z;
                }
                Paint::Image { radius, .. } => *radius *= z,
                _ => {}
            }
        }
        for s in &mut scene.scrollers[self.scrollers..] {
            s.viewport = times(s.viewport, z);
            s.content *= z;
            s.offset *= z;
            s.margin *= z;
            s.covers = (s.covers.0 * z, s.covers.1 * z);
        }
    }
}

fn times(r: Rect, by: f32) -> Rect {
    Rect::new(r.x * by, r.y * by, r.w * by, r.h * by)
}

/// Where a part of a scene begins, to turn it round when it is drawn.
#[derive(Clone, Copy)]
struct Mark {
    node: usize,
    scroller: usize,
}

fn from_here(scene: &Scene) -> Mark {
    Mark {
        node: scene.nodes.len(),
        scroller: scene.scrollers.len(),
    }
}

/// Turns what was drawn since `from` round, for a language read from the right.
fn turn(ui: &Ui<'_>, scene: &mut Scene, from: Mark) {
    if !ui.rtl {
        return;
    }
    let width = scene.size.0;
    let Scene {
        nodes, scrollers, ..
    } = scene;
    for node in &mut nodes[from.node..] {
        let across = node.scroller.map_or(width, |s| scrollers[s].viewport.w);
        node.rect.x = across - node.rect.right();
        if let Paint::Text { style, .. } = &mut node.paint {
            style.align = match style.align {
                Align::Start | Align::Left => Align::Right,
                Align::Right => Align::Left,
                Align::Center => Align::Center,
            };
        }
    }
    for s in &mut scrollers[from.scroller..] {
        s.viewport.x = width - s.viewport.right();
    }
}

/// Moves what was drawn since `from`, which is as wide as `block`, to the other side, but leaves it as it is inside: a
/// time line and a volume go from the left in every language.
fn move_over(ui: &Ui<'_>, scene: &mut Scene, from: Mark, block: Rect) {
    if !ui.rtl {
        return;
    }
    let by = scene.size.0 - block.right() - block.x;
    for node in &mut scene.nodes[from.node..] {
        node.rect.x += by;
    }
}

pub(crate) fn nobody(scene: &mut Scene, rect: Rect, scroller: Option<usize>, paint: Paint) {
    scene.push("", rect, scroller, paint).id = NodeId(0);
}

/// A piece that is only drawn, shown while a node has focus, the pointer, or a press.
pub(crate) fn shown(
    scene: &mut Scene,
    rect: Rect,
    scroller: Option<usize>,
    paint: Paint,
    when: When,
) {
    let node = scene.push("", rect, scroller, paint);
    node.id = NodeId(0);
    node.when = when;
}

pub(crate) fn solid(c: Rgba) -> Fill {
    Fill::Solid(c)
}

pub(crate) fn box_paint(fill: Fill, radius: f32, border: Option<(f32, Rgba)>) -> Paint {
    Paint::Box {
        fill,
        radius,
        border,
    }
}

/// How well a bar's words have to read against it at its worst place. Its quieter words are mixed from these, and those
/// still pass the 4.5 that reading asks for.
const READS: f64 = 5.6;

/// How well one colour reads on another, both solid.
fn reads(a: Rgba, b: Rgba) -> f64 {
    use wmp_core::color::{Rgba as Colour, contrast_ratio};
    let of = |c: Rgba| Colour::new(c.0[0], c.0[1], c.0[2], 255);
    contrast_ratio(of(a), of(b))
}

/// A colour with this much of another over it, solid.
fn mixed(under: Rgba, over: Rgba, much: f32) -> Rgba {
    let part = |i: usize| {
        let (u, o) = (f32::from(under.0[i]), f32::from(over.0[i]));
        (u + (o - u) * much.clamp(0.0, 1.0)).round() as u8
    };
    Rgba([part(0), part(1), part(2), 255])
}

/// The bars' colours: the top and the foot, and the theme what stands on them is drawn in. A bar is the theme's card, or
/// its gloss when the theme has one and the viewer hasn't chosen Flat. The theme's words are made for its card: on gloss
/// they turn white or black when they would be hard to read, and the gloss gives way a little where even that isn't
/// enough. Nothing shows through a bar.
fn bars(theme: &Theme, finish: &Finish) -> ([Rgba; 2], Theme) {
    let whole = |c: Rgba| mixed(theme.background, c, f32::from(c.0[3]) / 255.0);
    let card = whole(theme.card);
    let mut on = theme.clone();
    let Some(g) = finish.gloss_gradient() else {
        let mut top = card;
        if finish.any() {
            let [r, g, b, a] = card.0;
            let up = lighter(wmp_core::color::Rgba::new(r, g, b, a), 118);
            top = Rgba([up.r, up.g, up.b, 255]);
        }
        return ([top, card], on);
    };
    let c = |c: wmp_core::color::Rgba| Rgba([c.r, c.g, c.b, 255]);
    let mut ends = [c(g.top), c(g.foot)];
    let worst = |words: Rgba, ends: [Rgba; 2]| reads(words, ends[0]).min(reads(words, ends[1]));
    if worst(whole(theme.text), ends) >= READS && worst(whole(theme.text_secondary), ends) >= 4.5 {
        return (ends, on);
    }
    let (white, black) = (Rgba([255; 4]), Rgba([0, 0, 0, 255]));
    let (words, away) = if worst(white, ends) >= worst(black, ends) {
        (white, black)
    } else {
        (black, white)
    };
    for end in &mut ends {
        let was = *end;
        let mut step = 0.0;
        while reads(words, *end) < READS && step < 1.0 {
            step += 0.02;
            *end = mixed(was, away, step);
        }
    }
    on.text = words;
    on.text_secondary = mixed(mixed(ends[0], ends[1], 0.5), words, 0.85);
    on.border = words.with_opacity(0.4);
    (ends, on)
}

fn bar_fill(ends: [Rgba; 2]) -> Fill {
    if ends[0] == ends[1] {
        solid(ends[0])
    } else {
        Fill::Vertical(ends[0], ends[1])
    }
}

/// The window's title bar: whether the system is to draw it dark, and its colour, its words' and the window's edge. It
/// goes on from the top of the menu bar under it. A Mac writes the title in its own white or black, so it is told the
/// one that reads better.
pub fn title_bar(theme: &Theme, finish: &Finish) -> (bool, [Rgba; 3]) {
    let ([ground, _], on) = bars(theme, finish);
    let dark = reads(ground, Rgba([255; 4])) >= reads(ground, Rgba([0, 0, 0, 255]));
    let whole = |c: Rgba| mixed(ground, c, f32::from(c.0[3]) / 255.0);
    (dark, [ground, whole(on.text), whole(on.border)])
}

/// Text style at a size.
pub fn style(size: f32, color: Rgba) -> TextStyle {
    TextStyle::new(size, color)
}

pub(crate) fn line_height(text: &mut dyn TextMeasure, size: f32) -> f32 {
    text.measure("Ag", &style(size, Rgba::TRANSPARENT), 1000.0)
        .height
        .max(size)
}

pub(crate) fn width_of(text: &mut dyn TextMeasure, words: &str, size: f32) -> f32 {
    text.measure(words, &style(size, Rgba::TRANSPARENT), 4000.0)
        .width
}

/// Text on one line, centred up and down in a box.
pub(crate) fn line(
    ui: &mut Ui<'_>,
    scene: &mut Scene,
    scroller: Option<usize>,
    rect: Rect,
    words: &str,
    st: TextStyle,
) {
    let h = line_height(ui.text, st.size);
    let at = Rect::new(rect.x, rect.y + (rect.h - h) / 2.0, rect.w, h);
    nobody(
        scene,
        at,
        scroller,
        Paint::Text {
            text: words.to_string(),
            style: st,
        },
    );
}

/// A control the keyboard, the pointer and a screen reader can all reach: it shows when it's focused or hovered.
#[allow(clippy::too_many_arguments)]
pub(crate) fn control(
    ui: &Ui<'_>,
    scene: &mut Scene,
    key: &str,
    rect: Rect,
    scroller: Option<usize>,
    access: Access,
    action: Option<Action>,
    order: u32,
    group: &str,
    radius: f32,
) -> NodeId {
    let id = NodeId::of(key);
    if action.is_some() {
        shown(
            scene,
            rect,
            scroller,
            box_paint(solid(ui.theme.border.with_opacity(0.55)), radius, None),
            When::Hovered(id),
        );
        shown(
            scene,
            rect,
            scroller,
            box_paint(
                solid(Rgba::TRANSPARENT),
                radius,
                Some((2.5, ui.theme.focus)),
            ),
            When::Focused(id),
        );
    }
    let node = scene.push(key, rect, scroller, Paint::None);
    node.access = Some(access);
    if action.is_some() {
        node.focus = Some(Focus {
            order,
            group: Some(group.to_string()),
        });
    }
    node.action = action;
    id
}

pub(crate) fn access(role: Role, label: &str) -> Access {
    Access::new(role, label)
}

// ------------------------------------------------------------------ the menu bar

/// Where a menu's title is in the bar.
#[derive(Clone, Copy, Debug)]
pub struct Title {
    pub x: f32,
}

/// The bar across the top, and where each menu's title is.
pub fn menu_bar(
    ui: &mut Ui<'_>,
    scene: &mut Scene,
    menus: &[Menu],
    open: Option<usize>,
    width: f32,
) -> Vec<Title> {
    let from = from_here(scene);
    let bar = Rect::new(0.0, 0.0, width, MENU_H);
    let (ends, on) = bars(ui.theme, ui.finish);
    let ui = &mut ui.with(&on);
    let fill = bar_fill(ends);
    nobody(scene, bar, None, box_paint(fill, 0.0, None));
    nobody(
        scene,
        Rect::new(0.0, MENU_H - 1.0, width, 1.0),
        None,
        box_paint(solid(ui.theme.border), 0.0, None),
    );
    let mut x = 6.0;
    let mut titles = Vec::new();
    let nav = scene.push("menu-bar", bar, None, Paint::None);
    nav.access = Some(access(Role::Toolbar, tr("Menu bar")));
    for (i, menu) in menus.iter().enumerate() {
        let name = menu.plain_title();
        let w = width_of(ui.text, &name, TEXT) + 22.0;
        let rect = Rect::new(x, 2.0, w, MENU_H - 4.0);
        let on = open == Some(i);
        if on {
            nobody(
                scene,
                rect,
                None,
                box_paint(solid(ui.theme.accent.with_opacity(0.85)), 5.0, None),
            );
        }
        let color = if on {
            ui.theme.on_accent
        } else if menu.enabled {
            ui.theme.text
        } else {
            ui.theme.text_secondary
        };
        line(ui, scene, None, rect, &name, style(TEXT, color).centered());
        let mut a = access(Role::Button, &name);
        a.expanded = Some(on);
        let action = menu.enabled.then(|| command("menu", i.to_string()));
        control(
            ui,
            scene,
            &format!("menu:{i}"),
            rect,
            None,
            a,
            action,
            1 + i as u32,
            "menubar",
            5.0,
        );
        titles.push(Title { x });
        x += w + 2.0;
    }
    turn(ui, scene, from);
    titles
}

/// One line of an open menu, flattened.
enum Row {
    Item {
        label: String,
        shortcut: String,
        checked: Option<bool>,
        enabled: bool,
        path: String,
        indent: u32,
    },
    Note {
        text: String,
        indent: u32,
    },
    Heading {
        text: String,
        indent: u32,
    },
    Separator,
}

/// A label without the `&` that marks its mnemonic: `&Open` is `Open`; a lone `&` stays.
pub fn plain_label(label: &str) -> String {
    let mut out = String::with_capacity(label.len());
    let mut chars = label.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '&' && chars.peek().is_some_and(|n| n.is_alphanumeric()) {
            continue;
        }
        out.push(c);
    }
    out
}

fn rows_of(entries: &[Entry], path: &str, indent: u32, out: &mut Vec<Row>) {
    for (k, entry) in entries.iter().enumerate() {
        let here = format!("{path}.{k}");
        match entry {
            Entry::Item(item) => out.push(Row::Item {
                label: plain_label(&item.label),
                shortcut: item.shortcut.clone().unwrap_or_default(),
                checked: item.checked,
                enabled: item.enabled,
                path: here,
                indent,
            }),
            Entry::Note(text) => out.push(Row::Note {
                text: text.clone(),
                indent,
            }),
            Entry::Separator => out.push(Row::Separator),
            Entry::Submenu(sub) if sub.visible => {
                out.push(Row::Heading {
                    text: plain_label(&sub.label),
                    indent,
                });
                if !sub.enabled {
                    out.push(Row::Note {
                        text: tr("Not available").into(),
                        indent: indent + 1,
                    });
                }
                rows_of(&sub.entries, &here, indent + 1, out);
            }
            Entry::Submenu(_) => {}
        }
    }
}

const ROW_H: f32 = 28.0;
const SEP_H: f32 = 9.0;
const PAD: f32 = 4.0;

/// The id of the first entry that can be chosen in a drop-down, for focus to start on.
pub fn first_entry(menu_index: usize, menu: &Menu) -> Option<NodeId> {
    let mut rows = Vec::new();
    rows_of(&menu.entries, &menu_index.to_string(), 0, &mut rows);
    rows.iter().find_map(|r| match r {
        Row::Item {
            path,
            enabled: true,
            ..
        } => Some(NodeId::of(&format!("menuitem:{path}"))),
        _ => None,
    })
}

/// An open menu under its title, over everything. A click anywhere else closes it. `before` is the scene on the
/// screen, which knows how far the list is scrolled.
pub fn dropdown(
    ui: &mut Ui<'_>,
    scene: &mut Scene,
    menu: &Menu,
    index: usize,
    title: Title,
    before: Option<&Scene>,
) {
    let (width, height) = scene.size;
    let from = from_here(scene);
    let mut rows = Vec::new();
    rows_of(&menu.entries, &index.to_string(), 0, &mut rows);
    // The closing sheet.
    let sheet = scene.push(
        "menu-sheet",
        Rect::new(0.0, MENU_H, width, height - MENU_H),
        None,
        Paint::None,
    );
    sheet.action = Some(Action::App(APP_MENU_CLOSE));
    let mut wide = 180.0f32;
    let mut tall = PAD * 2.0;
    for row in &rows {
        match row {
            Row::Item {
                label,
                shortcut,
                indent,
                ..
            } => {
                let w = width_of(ui.text, label, TEXT)
                    + if shortcut.is_empty() {
                        0.0
                    } else {
                        width_of(ui.text, shortcut, TEXT - 1.0) + 28.0
                    };
                wide = wide.max(w + 52.0 + *indent as f32 * 14.0);
                tall += ROW_H;
            }
            Row::Note { text, indent } | Row::Heading { text, indent } => {
                wide = wide.max(width_of(ui.text, text, TEXT) + 40.0 + *indent as f32 * 14.0);
                tall += ROW_H;
            }
            Row::Separator => tall += SEP_H,
        }
    }
    let wide = wide.min(width - 8.0);
    let room = (height - MENU_H - 8.0).max(ROW_H);
    let shown_h = tall.min(room);
    let x = title.x.min((width - wide - 4.0).max(0.0));
    let panel = Rect::new(x, MENU_H, wide, shown_h);
    nobody(
        scene,
        panel.translated(3.0, 4.0),
        None,
        box_paint(solid(Rgba([0, 0, 0, 70])), 7.0, None),
    );
    nobody(
        scene,
        panel,
        None,
        box_paint(solid(ui.theme.card), 7.0, Some((1.0, ui.theme.border))),
    );
    let group = scene.push(&format!("menu-list:{index}"), panel, None, Paint::None);
    group.access = Some(access(Role::List, &menu.plain_title()));
    let list_id = NodeId::of(&format!("menu-list:{index}"));
    // A menu taller than the window scrolls.
    let scroller = (tall > shown_h).then(|| {
        let offset = before
            .and_then(|b| {
                b.scrollers
                    .iter()
                    .find(|s| s.id == NodeId::of("menu-scroll"))
            })
            .map_or(0.0, |s| s.offset / ui.zoom);
        scene.scrollers.push(Scroller {
            id: NodeId::of("menu-scroll"),
            parent: None,
            viewport: panel,
            axis: Axis::Vertical,
            content: tall,
            offset: offset.clamp(0.0, tall - shown_h),
            margin: ROW_H,
            reversed: false,
            covers: witty_scene::EVERYTHING,
        });
        scene.scrollers.len() - 1
    });
    // Inside a scroller, places are from its own corner.
    let (ox, oy) = if scroller.is_some() {
        (0.0, 0.0)
    } else {
        (panel.x, panel.y)
    };
    let inner_w = wide;
    let mut y = oy + PAD;
    let total = rows
        .iter()
        .filter(|r| matches!(r, Row::Item { .. }))
        .count();
    let mut place = 0;
    for row in &rows {
        match row {
            Row::Separator => {
                nobody(
                    scene,
                    Rect::new(ox + 8.0, y + SEP_H / 2.0, inner_w - 16.0, 1.0),
                    scroller,
                    box_paint(solid(ui.theme.border), 0.0, None),
                );
                y += SEP_H;
            }
            Row::Heading { text, indent } => {
                let r = Rect::new(ox + 14.0 + *indent as f32 * 14.0, y, inner_w - 28.0, ROW_H);
                line(
                    ui,
                    scene,
                    scroller,
                    r,
                    text,
                    style(TEXT - 1.0, ui.theme.text_secondary),
                );
                y += ROW_H;
            }
            Row::Note { text, indent } => {
                let r = Rect::new(ox + 28.0 + *indent as f32 * 14.0, y, inner_w - 40.0, ROW_H);
                line(
                    ui,
                    scene,
                    scroller,
                    r,
                    text,
                    style(TEXT, ui.theme.text_secondary),
                );
                y += ROW_H;
            }
            Row::Item {
                label,
                shortcut,
                checked,
                enabled,
                path,
                indent,
            } => {
                place += 1;
                let r = Rect::new(ox + 4.0, y, inner_w - 8.0, ROW_H);
                let ink = if *enabled {
                    ui.theme.text
                } else {
                    ui.theme.text_secondary.with_opacity(0.7)
                };
                if *checked == Some(true) {
                    nobody(
                        scene,
                        Rect::new(
                            r.x + 8.0 + *indent as f32 * 14.0,
                            y + ROW_H / 2.0 - 3.5,
                            7.0,
                            7.0,
                        ),
                        scroller,
                        box_paint(solid(ui.theme.accent), 3.5, None),
                    );
                }
                let text_x = r.x + 24.0 + *indent as f32 * 14.0;
                line(
                    ui,
                    scene,
                    scroller,
                    Rect::new(text_x, y, r.w - 30.0, ROW_H),
                    label,
                    style(TEXT, ink),
                );
                if !shortcut.is_empty() {
                    line(
                        ui,
                        scene,
                        scroller,
                        Rect::new(r.x, y, r.w - 12.0, ROW_H),
                        shortcut,
                        TextStyle {
                            align: Align::Right,
                            ..style(TEXT - 1.0, ui.theme.text_secondary)
                        },
                    );
                }
                let mut a = access(Role::Button, label);
                a.parent = Some(list_id);
                a.place = Some((place, total));
                if let Some(on) = checked {
                    a.value = Some(if *on { "on".into() } else { "off".into() });
                }
                let action = enabled.then(|| command("menu-item", path.clone()));
                control(
                    ui,
                    scene,
                    &format!("menuitem:{path}"),
                    r,
                    scroller,
                    a,
                    action,
                    100 + place as u32,
                    &format!("menu-{place}"),
                    4.0,
                );
                y += ROW_H;
            }
        }
    }
    turn(ui, scene, from);
}

// ------------------------------------------------------------------ the control bar

/// What the control bar draws besides the model.
pub struct BarView<'a> {
    pub model: &'a ControlBarModel,
    pub position: f64,
    pub duration: f64,
    /// 0 to 100.
    pub volume: i32,
    pub muted: bool,
    /// The seek bar's name: "Seek", or on the CD screen "Position in this track".
    pub seek_name: &'a str,
}

fn icon_colour(ui: &Ui<'_>, enabled: bool) -> Rgba {
    if enabled {
        ui.theme.text
    } else {
        ui.theme.text_secondary.with_opacity(0.55)
    }
}

/// The name a control's press carries, and back.
pub fn control_name(id: ControlId) -> &'static str {
    match id {
        ControlId::Previous => "previous",
        ControlId::PlayPause => "play-pause",
        ControlId::Stop => "stop",
        ControlId::Next => "next",
        ControlId::Mute => "mute",
        ControlId::DiscMenu => "disc-menu",
        ControlId::TitleMenu => "title-menu",
        ControlId::Audio => "audio",
        ControlId::Subtitles => "subtitles",
        ControlId::Visualizer => "visualizer",
        ControlId::Fullscreen => "fullscreen",
    }
}

const CONTROLS: [ControlId; 11] = [
    ControlId::Previous,
    ControlId::PlayPause,
    ControlId::Stop,
    ControlId::Next,
    ControlId::Mute,
    ControlId::DiscMenu,
    ControlId::TitleMenu,
    ControlId::Audio,
    ControlId::Subtitles,
    ControlId::Visualizer,
    ControlId::Fullscreen,
];

pub fn control_of(name: &str) -> Option<ControlId> {
    CONTROLS.into_iter().find(|id| control_name(*id) == name)
}

/// A node is one of the control bar's buttons.
pub fn is_control(id: NodeId) -> bool {
    CONTROLS
        .iter()
        .any(|c| NodeId::of(&format!("ctl:{}", control_name(*c))) == id)
}

/// The node of this button.
pub fn is_button(id: NodeId, button: ControlId) -> bool {
    NodeId::of(&format!("ctl:{}", control_name(button))) == id
}

/// What a button does, over it, while the pointer rests on it. A screen reader has the button's name already.
pub fn tip(ui: &mut Ui<'_>, scene: &mut Scene, over: Rect, words: &str) {
    // What was drawn was measured in the window's points, and this is drawn in the bars' own.
    let over = Rect::new(
        over.x / ui.zoom,
        over.y / ui.zoom,
        over.w / ui.zoom,
        over.h / ui.zoom,
    );
    let w = width_of(ui.text, words, TEXT) + 20.0;
    let most = (scene.size.0 - w - 6.0).max(6.0);
    let x = (over.x + over.w / 2.0 - w / 2.0).clamp(6.0, most);
    let rect = Rect::new(x, over.y - 34.0, w, 26.0);
    let edge = Some((1.0, ui.theme.border));
    nobody(
        scene,
        rect,
        None,
        box_paint(solid(ui.theme.card), 6.0, edge),
    );
    line(
        ui,
        scene,
        None,
        rect,
        words,
        style(TEXT, ui.theme.text).centered(),
    );
}

/// Where the seek bar's track is in a window of this size: the control bar's geometry, for what is drawn above it.
pub fn seek_track(size: (f32, f32)) -> Rect {
    let (width, height) = size;
    let label_w = 56.0;
    Rect::new(
        10.0 + label_w + 6.0,
        height - CONTROLS_H + 8.0,
        (width - 2.0 * (10.0 + label_w + 6.0)).max(20.0),
        24.0,
    )
}

/// The strip along the bottom. Icons are asked of `icons`, which makes the picture and says its name.
pub fn control_bar(
    ui: &mut Ui<'_>,
    scene: &mut Scene,
    view: &BarView<'_>,
    icons: &mut dyn FnMut(Icon, [u8; 4]) -> String,
) {
    let (width, height) = scene.size;
    let top = height - CONTROLS_H;
    let strip = Rect::new(0.0, top, width, CONTROLS_H);
    let (ends, mut on) = bars(ui.theme, ui.finish);
    if on.text != ui.theme.text {
        // On gloss the accent is lost too: it is much the same colour.
        on.accent = on.text;
    }
    let ui = &mut ui.with(&on);
    nobody(scene, strip, None, box_paint(bar_fill(ends), 0.0, None));
    nobody(
        scene,
        Rect::new(0.0, top, width, 1.0),
        None,
        box_paint(solid(ui.theme.border), 0.0, None),
    );
    let group = scene.push("controls", strip, None, Paint::None);
    group.access = Some(access(Role::Toolbar, tr("Playback controls")));

    // The seek bar.
    let (time_left, time_right) = view.model.time_texts();
    let seek_y = top + 8.0;
    let label_w = 56.0;
    line(
        ui,
        scene,
        None,
        Rect::new(10.0, seek_y, label_w, 24.0),
        &time_left,
        style(TEXT - 1.0, ui.theme.text_secondary).centered(),
    );
    line(
        ui,
        scene,
        None,
        Rect::new(width - 10.0 - label_w, seek_y, label_w, 24.0),
        &time_right,
        style(TEXT - 1.0, ui.theme.text_secondary).centered(),
    );
    let track = Rect::new(
        10.0 + label_w + 6.0,
        seek_y,
        (width - 2.0 * (10.0 + label_w + 6.0)).max(20.0),
        24.0,
    );
    let fraction = if view.duration > 0.0 {
        (view.position / view.duration).clamp(0.0, 1.0) as f32
    } else {
        0.0
    };
    let line_rect = Rect::new(track.x, track.y + 9.0, track.w, 6.0);
    nobody(
        scene,
        line_rect,
        None,
        box_paint(solid(ui.theme.border), 3.0, None),
    );
    nobody(
        scene,
        Rect::new(
            line_rect.x,
            line_rect.y,
            (line_rect.w * fraction).max(0.0),
            6.0,
        ),
        None,
        box_paint(solid(ui.theme.accent), 3.0, None),
    );
    if view.duration > 0.0 {
        // The part that is repeated: a band under the line, and a mark at each end.
        let place =
            |at: f64| line_rect.x + line_rect.w * (at / view.duration).clamp(0.0, 1.0) as f32;
        let part = view.model.part();
        if let (Some(from), Some(to)) = part {
            let (from, to) = (place(from), place(to));
            nobody(
                scene,
                Rect::new(from, line_rect.y + 8.0, (to - from).max(2.0), 3.0),
                None,
                box_paint(solid(ui.theme.accent), 1.5, None),
            );
        }
        for at in [part.0, part.1].into_iter().flatten() {
            nobody(
                scene,
                Rect::new(place(at) - 1.5, line_rect.y - 5.0, 3.0, 16.0),
                None,
                box_paint(solid(ui.theme.accent), 1.5, None),
            );
        }
        for chapter in view.model.chapters() {
            let at = (chapter / view.duration).clamp(0.0, 1.0) as f32;
            nobody(
                scene,
                Rect::new(
                    line_rect.x + line_rect.w * at - 1.0,
                    line_rect.y - 3.0,
                    2.0,
                    12.0,
                ),
                None,
                box_paint(solid(ui.theme.text_secondary), 1.0, None),
            );
        }
    }
    nobody(
        scene,
        Rect::new(
            line_rect.x + line_rect.w * fraction - 7.0,
            track.y + 5.0,
            14.0,
            14.0,
        ),
        None,
        box_paint(solid(ui.theme.text), 7.0, Some((2.0, ui.theme.accent))),
    );
    let seekable = view.model.seekable() && view.duration > 0.0;
    let words = if view.duration > 0.0 {
        say!(
            "{format_time} of {format_time2}",
            format_time = wmp_core::video::format_time(view.position),
            format_time2 = wmp_core::video::format_time(view.duration)
        )
    } else {
        tr("Nothing to seek").to_string()
    };
    let mut a = access(Role::Slider, view.seek_name);
    a.value = Some(match wmp_core::menus::part_text(view.model.part()) {
        Some(part) => format!("{words}. {part}"),
        None => words,
    });
    if seekable {
        let mut range = Range::new(0.0, view.duration, view.position.clamp(0.0, view.duration));
        range.step = Some(10.0);
        a.range = Some(range);
    }
    control(
        ui,
        scene,
        "seek",
        track,
        None,
        a,
        seekable.then(|| command("seek", "key")),
        50,
        "seek",
        8.0,
    );
    if seekable {
        // A click lands on one of the slices.
        let slice = track.w / SEEK_SLICES as f32;
        for i in 0..SEEK_SLICES {
            let n = scene.push(
                &format!("seek-slice-{i}"),
                Rect::new(track.x + slice * i as f32, track.y, slice + 0.5, track.h),
                None,
                Paint::None,
            );
            n.action = Some(command(
                "seek",
                format!("{}", (i as f32 + 0.5) / SEEK_SLICES as f32),
            ));
        }
    }

    // The buttons.
    let from = from_here(scene);
    let buttons: Vec<ControlButton> = view
        .model
        .buttons()
        .into_iter()
        .filter(|b| b.visible)
        .collect();
    let by = top + 40.0;
    let size = 38.0;
    let right_side = |id: ControlId| {
        matches!(
            id,
            ControlId::Audio | ControlId::Subtitles | ControlId::Visualizer | ControlId::Fullscreen
        )
    };
    let mut left = 10.0;
    let mut right = width - 10.0;
    let mut order = 60;
    let mut volume_at = None;
    for button in buttons
        .iter()
        .filter(|b| !right_side(b.id))
        .chain(buttons.iter().rev().filter(|b| right_side(b.id)))
    {
        let rect = if right_side(button.id) {
            right -= size;
            let r = Rect::new(right, by, size, size);
            right -= 4.0;
            r
        } else {
            let r = Rect::new(left, by, size, size);
            left += size + 4.0;
            if button.id == ControlId::Mute {
                volume_at = Some(left);
                left += 112.0;
            }
            r
        };
        order += 1;
        let colour = icon_colour(ui, button.enabled);
        let url = icons(button.icon, colour.0);
        nobody(
            scene,
            Rect::new(rect.x + 7.0, rect.y + 7.0, 24.0, 24.0),
            None,
            Paint::Image {
                url,
                fill: false,
                radius: 0.0,
                placeholder: Rgba::TRANSPARENT,
            },
        );
        if button.checked == Some(true) {
            nobody(
                scene,
                Rect::new(rect.x + 9.0, rect.bottom() - 4.0, 20.0, 3.0),
                None,
                box_paint(solid(ui.theme.accent), 1.5, None),
            );
        }
        let mut a = access(Role::Button, &button.name);
        if let Some(on) = button.checked {
            a.value = Some(if on { "on".into() } else { "off".into() });
        } else if !button.enabled {
            a.value = Some("unavailable".into());
        }
        let action = button
            .enabled
            .then(|| command("control", control_name(button.id)));
        control(
            ui,
            scene,
            &format!("ctl:{}", control_name(button.id)),
            rect,
            None,
            a,
            action,
            order,
            "controls",
            8.0,
        );
    }
    turn(ui, scene, from);
    // The volume: ten places to click.
    if let Some(x) = volume_at {
        let from = from_here(scene);
        let rect = Rect::new(x + 2.0, by + 6.0, 100.0, 26.0);
        let level = if view.muted {
            0
        } else {
            view.volume.clamp(0, 100)
        };
        let line_rect = Rect::new(rect.x, rect.y + 10.0, rect.w, 6.0);
        nobody(
            scene,
            line_rect,
            None,
            box_paint(solid(ui.theme.border), 3.0, None),
        );
        nobody(
            scene,
            Rect::new(
                line_rect.x,
                line_rect.y,
                line_rect.w * level as f32 / 100.0,
                6.0,
            ),
            None,
            box_paint(solid(ui.theme.accent), 3.0, None),
        );
        nobody(
            scene,
            Rect::new(
                line_rect.x + line_rect.w * level as f32 / 100.0 - 6.0,
                rect.y + 7.0,
                12.0,
                12.0,
            ),
            None,
            box_paint(solid(ui.theme.text), 6.0, Some((2.0, ui.theme.accent))),
        );
        let mut a = access(Role::Slider, tr("Volume"));
        let mut range = Range::new(0.0, 100.0, f64::from(level));
        range.step = Some(5.0);
        a.range = Some(range);
        a.value = Some(if view.muted {
            "muted".to_string()
        } else {
            format!("{level}%")
        });
        control(
            ui,
            scene,
            "volume",
            rect,
            None,
            a,
            Some(command("volume", "key")),
            90,
            "volume",
            8.0,
        );
        for i in 0..=10 {
            let w = rect.w / 11.0;
            let n = scene.push(
                &format!("volume-slice-{i}"),
                Rect::new(rect.x + w * i as f32, rect.y, w + 0.5, rect.h),
                None,
                Paint::None,
            );
            n.action = Some(command("volume", (i * 10).to_string()));
        }
        move_over(ui, scene, from, rect);
    }
}

/// The small window's own bar, over the foot of its picture: play or pause, the time line, back to the window as it was,
/// and close.
pub fn small_bar(
    ui: &mut Ui<'_>,
    scene: &mut Scene,
    view: &BarView<'_>,
    icons: &mut dyn FnMut(Icon, [u8; 4]) -> String,
) {
    let (width, height) = scene.size;
    let white = Rgba([255, 255, 255, 255]);
    let strip = Rect::new(0.0, height - 44.0, width, 44.0);
    let dark = box_paint(solid(Rgba([0, 0, 0, 170])), 0.0, None);
    nobody(scene, strip, None, dark);
    let group = scene.push("controls", strip, None, Paint::None);
    group.access = Some(access(Role::Toolbar, tr("Playback controls")));
    let play = view.model.button(ControlId::PlayPause);
    let buttons = [
        (
            10.0,
            "ctl:play-pause",
            play.icon,
            play.name.clone(),
            command("control", "play-pause"),
        ),
        (
            width - 88.0,
            "small-back",
            Icon::ExitFullscreen,
            tr("Back to the window as it was").to_string(),
            command("small", ""),
        ),
        (
            width - 46.0,
            "ctl:stop",
            Icon::Stop,
            tr("Close what plays").to_string(),
            command("control", "stop"),
        ),
    ];
    for (i, (x, key, icon, name, action)) in buttons.into_iter().enumerate() {
        let rect = Rect::new(x, strip.y + 4.0, 36.0, 36.0);
        let paint = Paint::Image {
            url: icons(icon, white.0),
            fill: false,
            radius: 0.0,
            placeholder: Rgba::TRANSPARENT,
        };
        let at = Rect::new(rect.x + 7.0, rect.y + 7.0, 22.0, 22.0);
        nobody(scene, at, None, paint);
        let a = access(Role::Button, &name);
        let order = 60 + i as u32;
        control(
            ui,
            scene,
            key,
            rect,
            None,
            a,
            Some(action),
            order,
            "controls",
            8.0,
        );
    }
    let track = Rect::new(56.0, strip.y + 10.0, (width - 154.0).max(20.0), 24.0);
    let line_rect = Rect::new(track.x, track.y + 9.0, track.w, 6.0);
    let gone = if view.duration > 0.0 {
        (view.position / view.duration).clamp(0.0, 1.0) as f32
    } else {
        0.0
    };
    let rest = box_paint(solid(white.with_opacity(0.35)), 3.0, None);
    nobody(scene, line_rect, None, rest);
    let done = Rect::new(line_rect.x, line_rect.y, line_rect.w * gone, 6.0);
    nobody(scene, done, None, box_paint(solid(white), 3.0, None));
    let seekable = view.model.seekable() && view.duration > 0.0;
    let mut a = access(Role::Slider, view.seek_name);
    a.value = Some(say!(
        "{format_time} of {format_time2}",
        format_time = wmp_core::video::format_time(view.position),
        format_time2 = wmp_core::video::format_time(view.duration)
    ));
    if seekable {
        let at = view.position.clamp(0.0, view.duration);
        a.range = Some(Range::new(0.0, view.duration, at));
    }
    let action = seekable.then(|| command("seek", "key"));
    control(ui, scene, "seek", track, None, a, action, 50, "seek", 8.0);
}

// ------------------------------------------------------------------ the CD screen's now playing

/// The CD screen's strip over the control bar: the cover, the track and its artist, and the readout. `cover` is the
/// picture's name among the window's pictures, when the disc has one.
pub fn now_playing(
    ui: &mut Ui<'_>,
    scene: &mut Scene,
    np: &wmp_core::cd::NowPlaying,
    cover: Option<&str>,
    look: &str,
) {
    use wmp_core::cd::say;
    let (width, height) = scene.size;
    let from = from_here(scene);
    let top = height - CONTROLS_H - NOW_H;
    let strip = Rect::new(0.0, top, width, NOW_H);
    let (ends, on) = bars(ui.theme, ui.finish);
    nobody(scene, strip, None, box_paint(bar_fill(ends), 0.0, None));
    nobody(
        scene,
        Rect::new(0.0, top, width, 1.0),
        None,
        box_paint(solid(ui.theme.border), 0.0, None),
    );
    let group = scene.push("now-playing", strip, None, Paint::None);
    group.access = Some(access(Role::Group, tr("Now playing")));
    // The cover, or a drawn disc.
    let pic = Rect::new(10.0, top + 8.0, NOW_H - 16.0, NOW_H - 16.0);
    let label = match cover {
        Some(url) => {
            nobody(
                scene,
                pic,
                None,
                Paint::Image {
                    url: url.to_string(),
                    fill: true,
                    radius: 8.0,
                    placeholder: ui.theme.card,
                },
            );
            tr(say::COVER)
        }
        None => {
            nobody(
                scene,
                pic,
                None,
                box_paint(
                    Fill::Vertical(ui.theme.accent, ui.theme.card),
                    pic.w / 2.0,
                    Some((1.0, ui.theme.border)),
                ),
            );
            let hub = pic.w / 5.0;
            nobody(
                scene,
                Rect::new(
                    pic.x + (pic.w - hub) / 2.0,
                    pic.y + (pic.h - hub) / 2.0,
                    hub,
                    hub,
                ),
                None,
                box_paint(
                    solid(ui.theme.card),
                    hub / 2.0,
                    Some((1.0, ui.theme.border)),
                ),
            );
            tr(say::NO_COVER)
        }
    };
    scene.push("cd-cover", pic, None, Paint::None).access = Some(access(Role::Image, label));
    // The readout, which a press switches between time gone and time left.
    let lcd_w = 150.0;
    let lcd = Rect::new(
        width - 10.0 - lcd_w,
        top + (NOW_H - 46.0) / 2.0,
        lcd_w,
        46.0,
    );
    // The Look choice, beside the readout.
    let look_words = say!("Look: {look}", look);
    let look_w = width_of(ui.text, &look_words, TEXT) + 24.0;
    let choice = Rect::new(
        lcd.x - 10.0 - look_w,
        top + (NOW_H - 32.0) / 2.0,
        look_w,
        32.0,
    );
    nobody(
        scene,
        choice,
        None,
        box_paint(solid(ui.theme.card), 6.0, Some((1.0, ui.theme.border))),
    );
    line(
        ui,
        scene,
        None,
        choice,
        &look_words,
        style(TEXT, ui.theme.text).centered(),
    );
    let mut a = access(Role::Button, tr(say::LOOK));
    a.value = Some(look.to_string());
    control(
        ui,
        scene,
        "cd-look",
        choice,
        None,
        a,
        Some(Action::App(APP_CD_LOOK)),
        41,
        "now-playing",
        6.0,
    );
    let words_w = (choice.x - 12.0 - (pic.right() + 12.0)).max(40.0);
    line(
        ui,
        scene,
        None,
        Rect::new(pic.right() + 12.0, top + 12.0, words_w, 26.0),
        &np.title,
        style(TEXT + 3.0, on.text).bold(),
    );
    line(
        ui,
        scene,
        None,
        Rect::new(pic.right() + 12.0, top + 40.0, words_w, 22.0),
        &np.artist,
        style(TEXT, on.text_secondary),
    );
    nobody(
        scene,
        lcd,
        None,
        box_paint(
            solid(Rgba([10, 8, 5, 255])),
            6.0,
            Some((1.0, ui.theme.border)),
        ),
    );
    line(
        ui,
        scene,
        None,
        lcd,
        &np.lcd,
        style(26.0, Rgba([255, 180, 60, 255])).centered(),
    );
    let mut a = access(Role::Button, tr(say::LCD));
    a.value = Some(np.lcd.clone());
    control(
        ui,
        scene,
        "cd-lcd",
        lcd,
        None,
        a,
        Some(Action::App(APP_CD_LCD)),
        40,
        "now-playing",
        6.0,
    );
    let mut words = access(Role::Text, &np.title);
    words.value = Some(np.artist.clone());
    scene
        .push(
            "cd-track",
            Rect::new(pic.right() + 12.0, top + 8.0, words_w, NOW_H - 16.0),
            None,
            Paint::None,
        )
        .access = Some(words);
    turn(ui, scene, from);
}

/// The CD screen's visuals: the visualizer's picture across the window, over the now-playing strip. A press, or Enter,
/// moves to the next style; the arrows change it while it has the focus.
pub fn cd_visuals(ui: &Ui<'_>, scene: &mut Scene, style: &str, paints: Vec<Paint>) {
    let (width, height) = scene.size;
    let rect = Rect::new(
        0.0,
        height - CONTROLS_H - NOW_H - VISUALS_H,
        width,
        VISUALS_H,
    );
    nobody(
        scene,
        rect,
        None,
        box_paint(solid(Rgba([5, 8, 18, 255])), 0.0, None),
    );
    for paint in paints {
        nobody(scene, rect, None, paint);
    }
    let mut a = access(Role::Image, tr("Visuals"));
    a.value = Some(style.to_string());
    control(
        ui,
        scene,
        "cd-visual",
        rect,
        None,
        a,
        Some(Action::App(APP_CD_VISUAL)),
        30,
        "cd-visual",
        0.0,
    );
}

// ------------------------------------------------------------------ over the picture

/// A short line over the picture, at the top: "Subtitles: English", "Volume 80%".
pub fn notice(ui: &mut Ui<'_>, scene: &mut Scene, words: &str, area: Rect) {
    let w = (width_of(ui.text, words, TEXT + 2.0) + 36.0).min(area.w - 20.0);
    let h = 36.0;
    let rect = Rect::new(area.x + (area.w - w) / 2.0, area.y + 14.0, w, h);
    nobody(
        scene,
        rect,
        None,
        box_paint(solid(Rgba([0, 0, 0, 190])), 8.0, None),
    );
    line(
        ui,
        scene,
        None,
        rect,
        words,
        style(TEXT + 2.0, Rgba([255, 255, 255, 255])).centered(),
    );
    let n = scene.push("notice", rect, None, Paint::None);
    n.access = Some(access(Role::Text, words));
}

/// A line in the middle of the picture: Opening, Finished, or why nothing is there.
pub fn centred(ui: &mut Ui<'_>, scene: &mut Scene, words: &str, area: Rect, size: f32) {
    let rect = Rect::new(
        area.x + 20.0,
        area.y + area.h / 2.0 - size,
        area.w - 40.0,
        size * 2.0,
    );
    line(
        ui,
        scene,
        None,
        rect,
        words,
        style(size, Rgba([235, 235, 235, 255])).centered().lines(3),
    );
    let n = scene.push("picture-status", rect, None, Paint::None);
    n.access = Some(access(Role::Text, words));
}

/// The song that plays, in the middle: its cover (its name among the pictures, and its width by its height), and under
/// it the title, who plays it and the album.
pub fn song(
    ui: &mut Ui<'_>,
    scene: &mut Scene,
    area: Rect,
    cover: Option<(&str, f32)>,
    words: [&str; 3],
) {
    let sizes = [24.0, 17.0, 14.0];
    let colours = [255, 215, 170];
    let foot = 24.0 * 1.6 + 17.0 * 1.6 + 14.0 * 1.6;
    // Room for the words comes first: a small window has no cover.
    let side = (area.h - foot - 60.0).min(area.w * 0.6).min(460.0);
    let cover = cover.filter(|_| side >= 80.0);
    let high = foot + if cover.is_some() { side + 20.0 } else { 0.0 };
    let mut y = area.y + ((area.h - high) / 2.0).max(0.0);
    if let Some((url, shape)) = cover {
        let (w, h) = if shape >= 1.0 {
            (side, side / shape)
        } else {
            (side * shape, side)
        };
        let at = Rect::new(area.x + (area.w - w) / 2.0, y + side - h, w, h);
        nobody(scene, at, None, picture(url));
        y += side + 20.0;
    }
    for (i, line_words) in words.iter().enumerate().filter(|(_, w)| !w.is_empty()) {
        let rect = Rect::new(area.x + 20.0, y, area.w - 40.0, sizes[i] * 1.6);
        let c = colours[i];
        let st = style(sizes[i], Rgba([c, c, c, 255])).centered();
        line(ui, scene, None, rect, line_words, st);
        y += sizes[i] * 1.6;
    }
    say_song(scene, area, words);
}

/// The same in a corner over the visualizer, while the controls show.
pub fn song_corner(
    ui: &mut Ui<'_>,
    scene: &mut Scene,
    area: Rect,
    cover: Option<(&str, f32)>,
    words: [&str; 3],
) {
    let from = from_here(scene);
    let (high, pad) = (84.0, 10.0);
    let beside = if cover.is_some() { high } else { pad };
    let wide = words
        .iter()
        .map(|w| width_of(ui.text, w, 17.0))
        .fold(0.0, f32::max);
    let w = (beside + wide + pad * 2.0).min(area.w * 0.6);
    let rect = Rect::new(area.x + 14.0, area.bottom() - high - 14.0, w, high);
    nobody(
        scene,
        rect,
        None,
        box_paint(solid(Rgba([0, 0, 0, 170])), 10.0, None),
    );
    if let Some((url, _)) = cover {
        let at = Rect::new(
            rect.x + pad,
            rect.y + pad,
            high - pad * 2.0,
            high - pad * 2.0,
        );
        nobody(scene, at, None, picture(url));
    }
    let mut y = rect.y + pad;
    for (i, line_words) in words.iter().enumerate().filter(|(_, w)| !w.is_empty()) {
        let at = Rect::new(
            rect.x + beside + pad / 2.0,
            y,
            (w - beside - pad).max(1.0),
            21.0,
        );
        let c = if i == 0 { 255 } else { 205 };
        let size = if i == 0 { 16.0 } else { 13.5 };
        line(
            ui,
            scene,
            None,
            at,
            line_words,
            style(size, Rgba([c, c, c, 255])),
        );
        y += 21.0;
    }
    say_song(scene, rect, words);
    turn(ui, scene, from);
}

fn picture(url: &str) -> Paint {
    Paint::Image {
        url: url.into(),
        fill: false,
        radius: 6.0,
        placeholder: Rgba::TRANSPARENT,
    }
}

fn say_song(scene: &mut Scene, rect: Rect, words: [&str; 3]) {
    let said: Vec<&str> = words.into_iter().filter(|w| !w.is_empty()).collect();
    let n = scene.push("picture-status", rect, None, Paint::None);
    n.access = Some(access(Role::Text, &said.join(", ")));
}

/// How the viewer wants subtitles that are text.
#[derive(Clone, Copy, Debug)]
pub struct TextLook {
    /// Times the usual size.
    pub scale: f32,
    pub colour: Rgba,
    /// What is behind the words. `None` is only their dark edge.
    pub back: Option<Rgba>,
    pub place: TextPlace,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextPlace {
    Low,
    Raised,
    Top,
}

/// Subtitle text on the picture, with a dark edge.
pub fn subtitle(
    ui: &mut Ui<'_>,
    scene: &mut Scene,
    words: &str,
    picture: Rect,
    slot: usize,
    look: &TextLook,
) {
    let size = (picture.h * 0.045).clamp(16.0, 44.0) * look.scale;
    let measured = ui.text.measure(
        words,
        &style(size, Rgba::TRANSPARENT).lines(3),
        picture.w * 0.86,
    );
    let (w, h) = (measured.width.max(10.0), measured.height.max(size));
    let x = picture.x + (picture.w - picture.w * 0.86) / 2.0;
    let y = match look.place {
        TextPlace::Top => picture.y + picture.h * 0.07 + slot as f32 * (h + 4.0),
        TextPlace::Raised => picture.bottom() - picture.h * 0.18 - h - slot as f32 * (h + 4.0),
        TextPlace::Low => picture.bottom() - picture.h * 0.07 - h - slot as f32 * (h + 4.0),
    };
    let rect = Rect::new(x, y, picture.w * 0.86, h);
    if let Some(back) = look.back {
        let behind = Rect::new(
            picture.x + (picture.w - w) / 2.0 - 10.0,
            y - 3.0,
            w + 20.0,
            h + 6.0,
        );
        nobody(scene, behind, None, box_paint(solid(back), 6.0, None));
    }
    for (dx, dy) in [(-1.5, 0.0), (1.5, 0.0), (0.0, -1.5), (0.0, 1.5), (1.5, 1.5)] {
        nobody(
            scene,
            rect.translated(dx, dy),
            None,
            Paint::Text {
                text: words.to_string(),
                style: style(size, Rgba([0, 0, 0, 220])).centered().lines(3),
            },
        );
    }
    nobody(
        scene,
        rect,
        None,
        Paint::Text {
            text: words.to_string(),
            style: style(size, look.colour).centered().lines(3),
        },
    );
    let n = scene.push("subtitle", rect, None, Paint::None);
    n.access = Some(access(Role::Text, words));
}

/// How a disc's own subtitle is set: its colour, its outline, where it goes and how big it is.
#[derive(Clone, Debug, Default)]
pub struct SubLook {
    /// `#rrggbb`, empty for white.
    pub color: String,
    /// `#rrggbb`, empty for a dark edge.
    pub outline: String,
    /// The text's height in the disc's picture, and that picture's height, to scale it to this one.
    pub size: i64,
    pub frame_h: i64,
    /// 1 left, 2 centre, 3 right (0 centre).
    pub halign: i64,
    /// 1 top, 2 middle, 3 bottom (0 bottom).
    pub valign: i64,
    pub bold: bool,
}

fn hex_colour(s: &str, fallback: Rgba) -> Rgba {
    let h = s.trim().trim_start_matches('#');
    if h.len() != 6 {
        return fallback;
    }
    match u32::from_str_radix(h, 16) {
        Ok(v) => Rgba([(v >> 16) as u8, (v >> 8) as u8, v as u8, 255]),
        Err(_) => fallback,
    }
}

/// A subtitle a disc styled: as [`subtitle`], in its colour with its outline, placed where it says.
pub fn styled_subtitle(
    ui: &mut Ui<'_>,
    scene: &mut Scene,
    words: &str,
    picture: Rect,
    slot: usize,
    look: &SubLook,
) {
    let scaled = if look.size > 0 && look.frame_h > 0 {
        look.size as f32 * picture.h / look.frame_h as f32
    } else {
        picture.h * 0.045
    };
    let size = scaled.clamp(12.0, 64.0);
    let align = match look.halign {
        1 => Align::Left,
        3 => Align::Right,
        _ => Align::Center,
    };
    let mut st = style(size, hex_colour(&look.color, Rgba([255, 255, 255, 255]))).lines(3);
    st.align = align;
    if look.bold {
        st = st.bold();
    }
    let mut edge = st;
    edge.color = hex_colour(&look.outline, Rgba([0, 0, 0, 220]));
    let width = picture.w * 0.86;
    let measured = ui.text.measure(words, &st, width);
    let h = measured.height.max(size);
    let x = picture.x + (picture.w - width) / 2.0;
    let y = match look.valign {
        1 => picture.y + picture.h * 0.07,
        2 => picture.y + (picture.h - h) / 2.0,
        _ => picture.bottom() - picture.h * 0.07 - h - slot as f32 * (h + 4.0),
    };
    let rect = Rect::new(x, y, width, h);
    for (dx, dy) in [
        (-1.5, 0.0),
        (1.5, 0.0),
        (0.0, -1.5),
        (0.0, 1.5),
        (1.5, 1.5),
        (-1.5, -1.5),
    ] {
        nobody(
            scene,
            rect.translated(dx, dy),
            None,
            Paint::Text {
                text: words.to_string(),
                style: edge,
            },
        );
    }
    nobody(
        scene,
        rect,
        None,
        Paint::Text {
            text: words.to_string(),
            style: st,
        },
    );
    let n = scene.push("subtitle", rect, None, Paint::None);
    n.access = Some(access(Role::Text, words));
}

// ------------------------------------------------------------------ the message box

/// A message over everything, with one button: its words and what it does. Whatever was under it is already without focus.
pub fn message(
    ui: &mut Ui<'_>,
    scene: &mut Scene,
    title: &str,
    body: &str,
    (press, does): (&str, &'static str),
    before: Option<&Scene>,
) {
    let (width, height) = scene.size;
    let from = from_here(scene);
    nobody(
        scene,
        Rect::new(0.0, 0.0, width, height),
        None,
        box_paint(solid(Rgba([0, 0, 0, 150])), 0.0, None),
    );
    // Swallows presses on what's under.
    let sheet = scene.push(
        "message-sheet",
        Rect::new(0.0, 0.0, width, height),
        None,
        Paint::None,
    );
    sheet.action = Some(Action::App("message.sheet"));
    let panel_w = (width - 40.0).clamp(240.0, 560.0);
    let inner = panel_w - 40.0;
    let body_style = style(TEXT + 1.0, ui.theme.text).lines(1000);
    let body_h = ui.text.measure(body, &body_style, inner).height;
    let title_h = if title.is_empty() {
        0.0
    } else {
        line_height(ui.text, TEXT + 4.0) + 10.0
    };
    let panel_h = (20.0 + title_h + body_h + 18.0 + 40.0 + 20.0).min(height - 20.0);
    let panel = Rect::new(
        (width - panel_w) / 2.0,
        ((height - panel_h) / 2.0).max(10.0),
        panel_w,
        panel_h,
    );
    nobody(
        scene,
        panel,
        None,
        box_paint(solid(ui.theme.card), 10.0, Some((1.0, ui.theme.border))),
    );
    let mut y = panel.y + 20.0;
    if !title.is_empty() {
        let h = line_height(ui.text, TEXT + 4.0);
        nobody(
            scene,
            Rect::new(panel.x + 20.0, y, inner, h),
            None,
            Paint::Text {
                text: title.to_string(),
                style: style(TEXT + 4.0, ui.theme.text).bold(),
            },
        );
        y += title_h;
    }
    // More words than fit are scrolled, with the wheel, Page Up and Page Down, or a controller's triggers.
    let room = Rect::new(panel.x + 20.0, y, inner, panel.bottom() - 78.0 - y);
    let scroller = (body_h > room.h + 1.0).then(|| {
        let id = NodeId::of("message-scroll");
        let offset = before
            .and_then(|b| b.scrollers.iter().find(|s| s.id == id))
            .map_or(0.0, |s| s.offset / ui.zoom);
        scene.scrollers.push(Scroller {
            id,
            parent: None,
            viewport: room,
            axis: Axis::Vertical,
            content: body_h,
            offset: offset.clamp(0.0, body_h - room.h),
            margin: ROW_H,
            reversed: false,
            covers: witty_scene::EVERYTHING,
        });
        scene.scrollers.len() - 1
    });
    let (x, y) = scroller.map_or((room.x, room.y), |_| (0.0, 0.0));
    nobody(
        scene,
        Rect::new(x, y, inner, body_h),
        scroller,
        Paint::Text {
            text: body.to_string(),
            style: body_style,
        },
    );
    let dialog = scene.push("message", panel, None, Paint::None);
    dialog.access = Some(access(
        Role::Alert,
        &if title.is_empty() {
            body.to_string()
        } else {
            format!("{title}. {body}")
        },
    ));
    let button = Rect::new(
        panel.right() - 20.0 - 96.0,
        panel.bottom() - 20.0 - 36.0,
        96.0,
        36.0,
    );
    nobody(
        scene,
        button,
        None,
        box_paint(solid(ui.theme.accent), 8.0, None),
    );
    line(
        ui,
        scene,
        None,
        button,
        press,
        style(TEXT + 1.0, ui.theme.on_accent).centered().bold(),
    );
    let id = control(
        ui,
        scene,
        "message-ok",
        button,
        None,
        access(Role::Button, press),
        Some(Action::App(does)),
        1,
        "message",
        8.0,
    );
    scene.default_focus = Some(id);
    turn(ui, scene, from);
}

/// An outline around the window and words in its middle, while files are dragged over it.
pub fn drop_here(ui: &mut Ui<'_>, scene: &mut Scene, words: &str) {
    let (w, h) = scene.size;
    let around = Rect::new(8.0, 8.0, (w - 16.0).max(0.0), (h - 16.0).max(0.0));
    let edge = Some((3.0, ui.theme.focus));
    nobody(
        scene,
        around,
        None,
        box_paint(solid(Rgba([0, 0, 0, 90])), 12.0, edge),
    );
    let width = (w - 60.0).clamp(120.0, 420.0);
    let sign = Rect::new((w - width) / 2.0, h / 2.0 - 28.0, width, 56.0);
    let border = Some((1.0, ui.theme.border));
    nobody(
        scene,
        sign,
        None,
        box_paint(solid(ui.theme.card), 10.0, border),
    );
    let words_style = style(TEXT + 2.0, ui.theme.text).centered().bold();
    line(ui, scene, None, sign, words, words_style);
    scene.push("drop-here", sign, None, Paint::None).access = Some(access(Role::Status, words));
}

/// A panel over everything with the rest dimmed: presses outside it do nothing. Its words for a screen reader are
/// `name`. What goes in it is the caller's.
pub fn panel(ui: &Ui<'_>, scene: &mut Scene, rect: Rect, name: &str) {
    let (width, height) = scene.size;
    nobody(
        scene,
        Rect::new(0.0, 0.0, width, height),
        None,
        box_paint(solid(Rgba([0, 0, 0, 150])), 0.0, None),
    );
    scene
        .push(
            "panel-cover",
            Rect::new(0.0, 0.0, width, height),
            None,
            Paint::None,
        )
        .action = Some(Action::App("sheet.cover"));
    nobody(
        scene,
        rect,
        None,
        box_paint(solid(ui.theme.card), 10.0, Some((1.0, ui.theme.border))),
    );
    scene.push("panel", rect, None, Paint::None).access = Some(access(Role::Group, name));
}

/// The key of a sheet's text field, which text typed by the shell arrives at.
pub const SHEET_FIELD: &str = "sheet-field";
/// What a sheet's buttons are called, as `Action::App` names.
pub const SHEET_OK: &str = "sheet.ok";
pub const SHEET_CANCEL: &str = "sheet.cancel";
pub const SHEET_CHOOSE: &str = "sheet.choose";
pub const SHEET_CALM: &str = "sheet.calm";
/// The op of a press on one of a sheet's choices; the item is its place in the list.
pub const SHEET_PICK: &str = "sheet-pick";

/// A button on a sheet.
pub struct SheetButton<'a> {
    pub label: &'a str,
    pub name: &'static str,
    pub primary: bool,
    pub enabled: bool,
}

/// A dialog over everything, made of what it holds: words, a text field, a list of choices (one is chosen), a
/// progress bar and buttons. The same one draws the name dialogs and the disc image dialog.
#[derive(Default)]
pub struct Sheet<'a> {
    pub title: &'a str,
    pub body: &'a str,
    /// The field's label and what it holds.
    pub field: Option<(&'a str, &'a str)>,
    /// What can be chosen, and which is.
    pub choices: &'a [(String, bool)],
    /// How far along something is, 0 to 1.
    pub progress: Option<f32>,
    pub status: &'a str,
    pub buttons: &'a [SheetButton<'a>],
}

/// Draws a sheet. Whatever was under it is already without focus.
pub fn sheet(ui: &mut Ui<'_>, scene: &mut Scene, sheet: &Sheet<'_>) {
    let (width, height) = scene.size;
    let from = from_here(scene);
    nobody(
        scene,
        Rect::new(0.0, 0.0, width, height),
        None,
        box_paint(solid(Rgba([0, 0, 0, 150])), 0.0, None),
    );
    scene
        .push(
            "sheet-cover",
            Rect::new(0.0, 0.0, width, height),
            None,
            Paint::None,
        )
        .action = Some(Action::App("sheet.cover"));
    let panel_w = (width - 40.0).clamp(260.0, 560.0);
    let inner = panel_w - 40.0;
    let row_h = 36.0;
    let body_style = style(TEXT + 1.0, ui.theme.text).lines(8);
    let status_style = style(TEXT, ui.theme.text_secondary).lines(6);
    let body_h = if sheet.body.is_empty() {
        0.0
    } else {
        ui.text.measure(sheet.body, &body_style, inner).height + 12.0
    };
    let status_h = if sheet.status.is_empty() {
        0.0
    } else {
        ui.text.measure(sheet.status, &status_style, inner).height + 10.0
    };
    let title_h = line_height(ui.text, TEXT + 4.0) + 10.0;
    let field_h = if sheet.field.is_some() {
        line_height(ui.text, TEXT) + 6.0 + row_h + 12.0
    } else {
        0.0
    };
    let choices_h = sheet.choices.len() as f32 * (row_h + 6.0);
    let progress_h = if sheet.progress.is_some() { 18.0 } else { 0.0 };
    let wanted =
        20.0 + title_h + body_h + field_h + choices_h + progress_h + status_h + 12.0 + row_h + 20.0;
    let panel_h = wanted.min(height - 20.0);
    let panel = Rect::new(
        (width - panel_w) / 2.0,
        ((height - panel_h) / 2.0).max(10.0),
        panel_w,
        panel_h,
    );
    nobody(
        scene,
        panel,
        None,
        box_paint(solid(ui.theme.card), 10.0, Some((1.0, ui.theme.border))),
    );
    let dialog = scene.push("sheet", panel, None, Paint::None);
    dialog.access = Some(access(Role::Alert, sheet.title));
    let mut y = panel.y + 20.0;
    let x = panel.x + 20.0;
    nobody(
        scene,
        Rect::new(x, y, inner, title_h),
        None,
        Paint::Text {
            text: sheet.title.to_string(),
            style: style(TEXT + 4.0, ui.theme.text).bold(),
        },
    );
    y += title_h;
    if !sheet.body.is_empty() {
        nobody(
            scene,
            Rect::new(x, y, inner, body_h - 12.0),
            None,
            Paint::Text {
                text: sheet.body.to_string(),
                style: body_style,
            },
        );
        y += body_h;
    }
    let mut first = None;
    let mut order = 1;
    if let Some((label, value)) = sheet.field {
        let lh = line_height(ui.text, TEXT);
        nobody(
            scene,
            Rect::new(x, y, inner, lh),
            None,
            Paint::Text {
                text: label.to_string(),
                style: style(TEXT, ui.theme.text_secondary),
            },
        );
        y += lh + 6.0;
        let rect = Rect::new(x, y, inner - 96.0, row_h);
        nobody(
            scene,
            rect,
            None,
            box_paint(
                solid(ui.theme.background),
                8.0,
                Some((1.0, ui.theme.border)),
            ),
        );
        line(
            ui,
            scene,
            None,
            Rect::new(rect.x + 10.0, rect.y, rect.w - 20.0, rect.h),
            value,
            style(TEXT + 1.0, ui.theme.text),
        );
        let id = control(
            ui,
            scene,
            SHEET_FIELD,
            rect,
            None,
            Access::new(Role::TextField, label).value(value),
            Some(Action::App("sheet.field")),
            order,
            "sheet-field",
            8.0,
        );
        let keys = Rect::new(rect.right() + 8.0, y, 88.0, row_h);
        crate::letters::opener(ui, scene, keys, TEXT + 1.0, order + 1, "sheet-field");
        order += 2;
        first = Some(id);
        y += row_h + 12.0;
    }
    for (i, (label, chosen)) in sheet.choices.iter().enumerate() {
        let rect = Rect::new(x, y, inner, row_h);
        let fill = if *chosen {
            ui.theme.accent.with_opacity(0.35)
        } else {
            ui.theme.background
        };
        nobody(
            scene,
            rect,
            None,
            box_paint(
                solid(fill),
                8.0,
                Some((
                    if *chosen { 2.0 } else { 1.0 },
                    if *chosen {
                        ui.theme.accent
                    } else {
                        ui.theme.border
                    },
                )),
            ),
        );
        line(
            ui,
            scene,
            None,
            Rect::new(rect.x + 10.0, rect.y, rect.w - 20.0, rect.h),
            label,
            style(TEXT + 1.0, ui.theme.text),
        );
        let mut a = Access::new(Role::Button, label.as_str());
        a.selected = *chosen;
        let id = control(
            ui,
            scene,
            &format!("sheet-choice-{i}"),
            rect,
            None,
            a,
            Some(command(SHEET_PICK, i.to_string())),
            order,
            &format!("sheet-choice-{i}"),
            8.0,
        );
        order += 1;
        if first.is_none() || *chosen {
            first = Some(id);
        }
        y += row_h + 6.0;
    }
    if let Some(p) = sheet.progress {
        let bar = Rect::new(x, y + 4.0, inner, 8.0);
        nobody(
            scene,
            bar,
            None,
            box_paint(solid(ui.theme.border), 4.0, None),
        );
        nobody(
            scene,
            Rect::new(bar.x, bar.y, (bar.w * p.clamp(0.0, 1.0)).max(0.0), bar.h),
            None,
            box_paint(solid(ui.theme.accent), 4.0, None),
        );
        let n = scene.push(
            "sheet-progress",
            Rect::new(x, y, inner, 16.0),
            None,
            Paint::None,
        );
        n.access = Some(Access::new(
            Role::Text,
            say!("Progress {it} percent", it = (p * 100.0).round() as i32),
        ));
        y += progress_h;
    }
    if !sheet.status.is_empty() {
        nobody(
            scene,
            Rect::new(x, y, inner, status_h - 10.0),
            None,
            Paint::Text {
                text: sheet.status.to_string(),
                style: status_style,
            },
        );
        let n = scene.push(
            "sheet-status",
            Rect::new(x, y, inner, status_h - 10.0),
            None,
            Paint::None,
        );
        n.access = Some(Access::new(Role::Text, sheet.status));
    }
    // The buttons, from the right.
    let mut right = panel.right() - 20.0;
    let top = panel.bottom() - 20.0 - row_h;
    for (i, b) in sheet.buttons.iter().enumerate().rev() {
        let w = (width_of(ui.text, b.label, TEXT + 1.0) + 36.0).max(96.0);
        let rect = Rect::new(right - w, top, w, row_h);
        right -= w + 10.0;
        let (fill, ink) = if b.primary {
            (ui.theme.accent, ui.theme.on_accent)
        } else {
            (ui.theme.background, ui.theme.text)
        };
        let fill = if b.enabled {
            fill
        } else {
            fill.with_opacity(0.4)
        };
        nobody(
            scene,
            rect,
            None,
            box_paint(solid(fill), 8.0, Some((1.0, ui.theme.border))),
        );
        line(
            ui,
            scene,
            None,
            rect,
            b.label,
            style(
                TEXT + 1.0,
                if b.enabled {
                    ink
                } else {
                    ink.with_opacity(0.6)
                },
            )
            .centered()
            .bold(),
        );
        let id = control(
            ui,
            scene,
            &format!("sheet-button-{i}"),
            rect,
            None,
            Access::new(Role::Button, b.label),
            b.enabled.then_some(Action::App(b.name)),
            order + i as u32,
            "sheet",
            8.0,
        );
        if b.primary && b.enabled && first.is_none() {
            first = Some(id);
        }
    }
    scene.default_focus = first.or(Some(NodeId::of("sheet-button-0")));
    turn(ui, scene, from);
}

/// Takes focus, actions and words away from what is under a message or a menu, so only what is over it can be reached.
pub fn inert(scene: &mut Scene) {
    for node in &mut scene.nodes {
        node.focus = None;
        node.action = None;
        node.access = None;
    }
    scene.default_focus = None;
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Letters;

    impl TextMeasure for Letters {
        fn measure(&mut self, text: &str, style: &TextStyle, _: f32) -> witty_scene::TextSize {
            witty_scene::TextSize {
                width: text.chars().count() as f32 * style.size * 0.5,
                height: style.size * 1.2,
                lines: 1,
            }
        }
    }

    /// The control bar and an open menu, with larger text and from either side.
    fn drawn(zoom: f32, rtl: bool) -> Scene {
        let theme = Theme::default();
        let finish = Finish::default();
        let mut scene = Scene::new("test", (1000.0, 700.0), &theme);
        let around = Zoom::begin(&mut scene, zoom);
        let mut ui = Ui {
            theme: &theme,
            finish: &finish,
            text: &mut Letters,
            rtl,
            zoom,
        };
        let menus = wmp_core::menus::menu_bar(&wmp_core::menus::MenuState::default());
        let titles = menu_bar(&mut ui, &mut scene, &menus, Some(0), 1000.0 / zoom);
        dropdown(&mut ui, &mut scene, &menus[0], 0, titles[0], None);
        let mut model = ControlBarModel::default();
        model.set_position(30.0, 60.0);
        let view = BarView {
            model: &model,
            position: 30.0,
            duration: 60.0,
            volume: 50,
            muted: false,
            seek_name: "Seek",
        };
        control_bar(&mut ui, &mut scene, &view, &mut |_, _| String::new());
        around.end(&mut scene);
        scene
    }

    fn at(scene: &Scene, key: &str) -> Rect {
        scene.node(NodeId::of(key)).expect(key).rect
    }

    #[test]
    fn larger_text_makes_the_bars_larger_and_keeps_them_in_the_window() {
        let (usual, large) = (drawn(1.0, false), drawn(1.5, false));
        assert_eq!(large.size, (1000.0, 700.0));
        assert_eq!(at(&large, "menu:0").h, at(&usual, "menu:0").h * 1.5);
        assert_eq!(at(&large, "controls").h, CONTROLS_H * 1.5);
        assert!((at(&large, "controls").bottom() - 700.0).abs() < 0.1);
        for node in large.nodes.iter().filter(|n| n.scroller.is_none()) {
            assert!(node.rect.right() <= 1004.0, "{:?}", node.rect);
        }
        let sizes = |s: &Scene| {
            s.nodes
                .iter()
                .find_map(|n| match &n.paint {
                    Paint::Text { style, .. } => Some(style.size),
                    _ => None,
                })
                .unwrap()
        };
        assert_eq!(sizes(&large), sizes(&usual) * 1.5);
    }

    #[test]
    fn a_part_grows_only_as_far_as_the_window_has_room() {
        assert_eq!(zoom_of(Part::Bars, 2.0, (2000.0, 1200.0)), 2.0);
        assert_eq!(zoom_of(Part::Bars, 2.0, (930.0, 700.0)), 1.5);
        assert_eq!(zoom_of(Part::Bars, 2.0, (300.0, 200.0)), 1.0);
        assert!(zoom_of(Part::Dialog, 2.0, (930.0, 700.0)) == 2.0);
    }

    #[test]
    fn from_the_right_everything_is_turned_but_time_and_volume() {
        let (left, right) = (drawn(1.0, false), drawn(1.0, true));
        for key in ["menu:0", "ctl:play-pause", "ctl:fullscreen", "menu-list:0"] {
            let (a, b) = (at(&left, key), at(&right, key));
            assert!((b.x - (1000.0 - a.right())).abs() < 0.1, "{key}");
        }
        assert_eq!(at(&left, "seek"), at(&right, "seek"));
        assert!(at(&right, "seek-slice-1").x > at(&right, "seek-slice-0").x);
        assert!(at(&right, "volume-slice-9").x > at(&right, "volume-slice-0").x);
        assert!(at(&right, "volume").x > 500.0, "it stays beside Mute");
    }

    #[test]
    fn controls_are_found_by_name() {
        for id in [
            ControlId::Previous,
            ControlId::PlayPause,
            ControlId::Fullscreen,
            ControlId::Visualizer,
        ] {
            assert_eq!(control_of(control_name(id)), Some(id));
        }
        assert_eq!(control_of("nothing"), None);
    }

    #[test]
    fn what_stands_on_a_bar_reads_in_every_theme() {
        for id in wmp_core::theme::Themes::ids() {
            for flat in [false, true] {
                let none = std::env::temp_dir().join("wmp-no-such-themes");
                let look = crate::look::Look::load(wmp_core::theme::Themes::new(none), id, flat);
                let (ends, on) = bars(&look.scene, &look.finish());
                for end in ends {
                    assert_eq!(end.0[3], 255, "{id}: nothing shows through");
                    for words in [on.text, on.text_secondary] {
                        let words = mixed(end, words, f32::from(words.0[3]) / 255.0);
                        let r = reads(end, words);
                        assert!(r >= 4.5, "{id}, flat {flat}: {r:.1}");
                    }
                }
            }
        }
    }
}
