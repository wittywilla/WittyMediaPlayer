//! The open-source credits screen: a searchable list of everything the player is built from, and a page for each part
//! with its licence's whole text. The same look and words as WittyMediaClient's. What they hold is `wmp_credits`;
//! it is read when the screen opens and let go of when it closes.
//!
//! Both pages keep only what is in sight in the scene, and a screen more each way: scrolling past it asks for another
//! scene (`Scroller::covers`).

use witty_scene::{
    Access, Axis, Focus, NodeId, Paint, Rect, Role, Scene, Scroller, TextStyle, When,
};
use witty_shell::{Ask, Viewport};
use wmp_core::later;
use wmp_core::say;
use wmp_core::words::tr;
use wmp_credits::{Credits, Entry, kind_words, line_of, title_of};

use crate::app::Player;
use crate::chrome::{self, Ui, box_paint, solid};

/// The op of every press here; the item says which.
pub const OP: &str = "credits";
pub const SEARCH: &str = "credits/search";
pub const TITLE: &str = later!("Open-source credits");
const FIND: &str = later!("Search by name or licence");
const LIST: &str = "credits/list";
const TEXT: &str = "credits/text";

/// The open screen.
pub struct Open {
    credits: Credits,
    query: String,
    /// The entries the query finds, in order.
    shown: Vec<usize>,
    /// How far the list is scrolled, for when a part is closed.
    scrolled: f32,
    /// The search just changed: the last scene's scroll isn't this list's.
    fresh: bool,
    part: Option<Part>,
}

/// A part's page.
struct Part {
    at: usize,
    paragraphs: Vec<String>,
    /// Measuring a licence is slow, and only changes with the width and the size.
    measured: ([u32; 2], Vec<f32>),
}

impl Player {
    pub(crate) fn credits_open(&mut self) {
        match Credits::open() {
            Ok(credits) => {
                self.menu_close();
                self.say_aloud(tr(TITLE));
                self.credits = Some(Box::new(Open {
                    shown: credits.search(""),
                    credits,
                    query: String::new(),
                    scrolled: 0.0,
                    fresh: true,
                    part: None,
                }));
            }
            Err(why) => self.show_message("", &say!("The credits couldn't be read: {why}", why)),
        }
    }

    /// Back: from a part to the list, from the list to the page under it. `false` when the credits aren't open.
    pub(crate) fn credits_back(&mut self) -> bool {
        match &mut self.credits {
            Some(open) if open.part.is_some() => open.part = None,
            Some(_) => self.credits = None,
            None => return false,
        }
        true
    }

    /// The search field is on the screen.
    pub(crate) fn credits_searching(&self) -> bool {
        self.credits.as_ref().is_some_and(|c| c.part.is_none())
    }

    pub(crate) fn credits_query(&self) -> &str {
        self.credits.as_ref().map_or("", |c| c.query.as_str())
    }

    pub(crate) fn credits_search(&mut self, query: String) {
        if let Some(open) = self.credits.as_mut().filter(|c| c.part.is_none()) {
            open.shown = open.credits.search(&query);
            open.query = query;
            open.scrolled = 0.0;
            open.fresh = true;
        }
    }

    pub(crate) fn credits_command(&mut self, item: &str, ask: &mut Ask) {
        let Some(open) = &mut self.credits else {
            return;
        };
        let entry = open.part.as_ref().map(|p| p.at);
        match (item, entry) {
            ("back", _) => {
                self.credits_back();
            }
            ("source", Some(at)) => {
                if let Some(entry) = open.credits.entry(at) {
                    ask.open_link(entry.source.clone());
                }
            }
            ("copy", Some(at)) => {
                ask.copy(open.credits.text_of(at));
                self.say_aloud(tr("Copied"));
            }
            // Enter in the search goes to the first part found.
            ("search", None) => {
                if let Some(at) = open.shown.first() {
                    ask.focus(NodeId::of(&format!("credits/row/{at}")));
                }
            }
            (row, None) => {
                let at = row
                    .strip_prefix("row:")
                    .and_then(|n| n.parse::<usize>().ok())
                    .filter(|at| open.credits.entry(*at).is_some());
                if let Some(at) = at {
                    open.part = Some(Part {
                        at,
                        paragraphs: open.credits.paragraphs_of(at),
                        measured: Default::default(),
                    });
                }
            }
            _ => {}
        }
    }
}

/// The size of the letters: the client's, from the window's height and the viewer's own text size.
fn base(viewport: &Viewport) -> f32 {
    (viewport.size.1 / 45.0).clamp(16.0, 30.0) * viewport.comfort.text_scale
}

/// Where the last scene was scrolled to, when it was this one.
fn offset_of(before: Option<&Scene>, id: &str, scroller: &str) -> Option<f32> {
    let before = before.filter(|b| b.id == NodeId::of(id))?;
    let of = NodeId::of(scroller);
    before
        .scrollers
        .iter()
        .find(|s| s.id == of)
        .map(|s| s.offset)
}

/// The rows to draw of a list that scrolls, and the offsets the scene is good for: those in sight, and a screen of
/// them on each side.
fn window(offset: f32, view_h: f32, pitch: f32, count: usize) -> (usize, usize, (f32, f32)) {
    let first = ((offset - view_h) / pitch).floor().max(0.0) as usize;
    let last = (((offset + view_h * 2.0) / pitch).ceil() as usize).min(count);
    let from = if first == 0 {
        0.0
    } else {
        first as f32 * pitch
    };
    let to = if last >= count {
        f32::INFINITY
    } else {
        last as f32 * pitch - view_h
    };
    (first.min(count), last, (from, to))
}

/// The page both share: its title, its Back button at the foot, and the room between.
struct Sheet {
    size: f32,
    x: f32,
    width: f32,
    /// Where the next thing goes.
    y: f32,
    foot: f32,
}

impl Sheet {
    fn new(ui: &mut Ui<'_>, viewport: &Viewport, top: f32, title: &str) -> (Scene, Sheet) {
        let size = base(viewport);
        let (w, h) = viewport.size;
        let width = (size * 34.0).min(w - size * 2.0).max(120.0);
        let mut scene = Scene::new(title, viewport.size, ui.theme);
        scene.ring = None;
        let mut sheet = Sheet {
            size,
            x: (w - width) / 2.0,
            width,
            y: top + size,
            foot: h - viewport.insets.bottom - size * 3.6,
        };
        let style = TextStyle::new(size * 1.4, ui.theme.text).bold().lines(3);
        let mut access = Access::new(Role::Heading, title);
        access.level = 1;
        sheet.words(ui, &mut scene, "credits/title", title, style, access);
        let back = Rect::new(sheet.x, sheet.foot, width, size * 2.6);
        button(
            ui,
            &mut scene,
            size,
            ("credits/back", tr("Back"), tr("Back")),
            back,
            (1_000_000, "credits/bar"),
        );
        (scene, sheet)
    }

    /// Words across the page, as high as they need.
    fn words(
        &mut self,
        ui: &mut Ui<'_>,
        scene: &mut Scene,
        key: &str,
        words: &str,
        style: TextStyle,
        access: Access,
    ) {
        let height = ui.text.measure(words, &style, self.width).height;
        let rect = Rect::new(self.x, self.y, self.width, height);
        let paint = Paint::Text {
            text: words.into(),
            style,
        };
        scene.push(key, rect, None, paint).access = Some(access);
        self.y += height + self.size * 0.4;
    }

    fn region(&self) -> Rect {
        let h = self.foot - self.size * 0.6 - self.y;
        Rect::new(self.x, self.y, self.width, h.max(self.size * 2.6))
    }
}

/// A button of the credits: its key, its words and what it is called for a screen reader. The item of its press is what
/// is after the slash.
fn button(
    ui: &mut Ui<'_>,
    scene: &mut Scene,
    size: f32,
    (key, words, spoken): (&str, &str, &str),
    rect: Rect,
    (order, group): (u32, &str),
) {
    let border = Some((1.0, ui.theme.border));
    let paint = box_paint(solid(ui.theme.card), size * 0.8, border);
    chrome::nobody(scene, rect, None, paint);
    let style = TextStyle::new(size, ui.theme.text).centered();
    chrome::line(ui, scene, None, rect, words, style);
    let item = key.rsplit('/').next().unwrap_or(key);
    chrome::control(
        ui,
        scene,
        key,
        rect,
        None,
        Access::new(Role::Button, spoken),
        Some(chrome::command(OP, item)),
        order,
        group,
        size * 0.8,
    );
}

impl Open {
    pub fn scene(
        &mut self,
        ui: &mut Ui<'_>,
        viewport: &Viewport,
        top: f32,
        before: Option<&Scene>,
    ) -> Scene {
        if let Some(part) = &mut self.part
            && let Some(entry) = self.credits.entry(part.at)
        {
            return detail(ui, viewport, top, before, entry, part);
        }
        self.list(ui, viewport, top, before)
    }

    fn list(
        &mut self,
        ui: &mut Ui<'_>,
        viewport: &Viewport,
        top: f32,
        before: Option<&Scene>,
    ) -> Scene {
        if !std::mem::take(&mut self.fresh)
            && let Some(offset) = offset_of(before, tr(TITLE), LIST)
        {
            self.scrolled = offset;
        }
        let (mut scene, mut page) = Sheet::new(ui, viewport, top, tr(TITLE));
        let size = page.size;
        let quiet = TextStyle::new(size * 0.9, ui.theme.text_secondary).lines(3);
        let intro = tr(
            "Everything this app is built from, and the licence each part is under. Open a part to read its licence.",
        );
        let access = Access::new(Role::Text, intro);
        page.words(ui, &mut scene, "credits/intro", intro, quiet, access);

        // The search, and the letters for who has no keyboard.
        let keys_w = size * 7.0;
        let field = Rect::new(page.x, page.y, page.width - keys_w - size * 0.5, size * 2.6);
        let border = Some((1.0, ui.theme.border));
        let paint = box_paint(solid(ui.theme.background), 10.0, border);
        chrome::nobody(&mut scene, field, None, paint);
        let (words, ink) = if self.query.is_empty() {
            (tr(FIND), ui.theme.text_secondary)
        } else {
            (self.query.as_str(), ui.theme.text)
        };
        let inside = Rect::new(field.x + size * 0.8, field.y, field.w - size * 1.6, field.h);
        let style = TextStyle::new(size, ink);
        chrome::line(ui, &mut scene, None, inside, words, style);
        chrome::control(
            ui,
            &mut scene,
            SEARCH,
            field,
            None,
            Access::new(Role::SearchField, tr(FIND)).value(self.query.as_str()),
            Some(chrome::command(OP, "search")),
            1000,
            "credits/search",
            10.0,
        );
        let keys = Rect::new(field.right() + size * 0.5, field.y, keys_w, field.h);
        crate::letters::opener(ui, &mut scene, keys, size, 1001, "credits/search");
        page.y += field.h + size * 0.5;

        let count = self.shown.len();
        let said = match (self.query.trim(), count) {
            ("", all) => say!("{all} parts", all),
            (query, 0) => say!("No part matches “{query}”.", query),
            (_, found) => say!(
                "{found} of {credits} parts",
                found,
                credits = self.credits.len()
            ),
        };
        let access = Access::new(Role::Status, said.clone());
        page.words(ui, &mut scene, "credits/count", &said, quiet, access);

        let region = page.region();
        let (pad, row_h) = (size * 0.7, size * 3.4);
        let pitch = row_h + size * 0.4;
        let content = (count as f32 * pitch - size * 0.4).max(0.0);
        let offset = self.scrolled.clamp(0.0, (content - region.h).max(0.0));
        let (first, last, covers) = window(offset, region.h, pitch, count);
        scene
            .scrollers
            .push(scroller(LIST, region, content, offset, size, covers));
        let name_style = TextStyle::new(size, ui.theme.text).bold();
        let line_style = TextStyle::new(size * 0.85, ui.theme.text_secondary);
        for (row, at) in self.shown.iter().enumerate().take(last).skip(first) {
            let Some(entry) = self.credits.entry(*at) else {
                continue;
            };
            let rect = Rect::new(0.0, row as f32 * pitch, region.w, row_h);
            let border = Some((1.0, ui.theme.border));
            let paint = box_paint(solid(ui.theme.card), size * 0.8, border);
            chrome::nobody(&mut scene, rect, Some(0), paint);
            let inner = region.w - pad * 2.0;
            for (words, style, y, h) in [
                (entry.name.clone(), name_style, 0.0, 1.3),
                (line_of(entry), line_style, size * 1.5, 1.1),
            ] {
                let at = Rect::new(pad, rect.y + pad * 0.8 + y, inner, size * h);
                let paint = Paint::Text { text: words, style };
                chrome::nobody(&mut scene, at, Some(0), paint);
            }
            let spoken = format!("{}, {}", title_of(entry), entry.licence);
            let mut access = Access::new(Role::Button, spoken);
            access.place = Some((row + 1, count));
            let key = format!("credits/row/{at}");
            chrome::control(
                ui,
                &mut scene,
                &key,
                rect,
                Some(0),
                access,
                Some(chrome::command(OP, format!("row:{at}"))),
                2000 + row as u32,
                &key,
                size * 0.8,
            );
        }
        scene.default_focus = Some(NodeId::of(SEARCH));
        scene
    }
}

fn scroller(
    id: &str,
    viewport: Rect,
    content: f32,
    offset: f32,
    size: f32,
    covers: (f32, f32),
) -> Scroller {
    Scroller {
        id: NodeId::of(id),
        parent: None,
        viewport,
        axis: Axis::Vertical,
        content,
        offset,
        margin: size * 0.5,
        reversed: false,
        covers,
    }
}

fn detail(
    ui: &mut Ui<'_>,
    viewport: &Viewport,
    top: f32,
    before: Option<&Scene>,
    entry: &Entry,
    part: &mut Part,
) -> Scene {
    let title = title_of(entry);
    let scrolled = offset_of(before, &title, TEXT).unwrap_or(0.0);
    let (mut scene, mut page) = Sheet::new(ui, viewport, top, &title);
    let size = page.size;
    let mut facts = say!(
        "{kind_words} · Licence: {licence}",
        kind_words = kind_words(entry.kind),
        licence = entry.licence
    );
    if !entry.note.is_empty() {
        facts.push('\n');
        facts.push_str(&entry.note);
    }
    let quiet = TextStyle::new(size * 0.9, ui.theme.text_secondary).lines(6);
    let access = Access::new(Role::Text, facts.clone());
    page.words(ui, &mut scene, "credits/facts", &facts, quiet, access);
    let style = TextStyle::new(size * 0.85, ui.theme.accent).lines(3);
    let access = Access::new(Role::Text, say!("Source: {source}", source = entry.source));
    page.words(
        ui,
        &mut scene,
        "credits/address",
        &entry.source,
        style,
        access,
    );
    page.y += size * 0.2;

    let mut buttons = Vec::new();
    if witty_shell::system::can_open() {
        let spoken = say!("Open the source page of {name}", name = entry.name);
        buttons.push(("credits/source", tr("Open source page"), spoken));
    }
    if witty_shell::system::can_copy() {
        let spoken = say!("Copy the licence text of {name}", name = entry.name);
        buttons.push(("credits/copy", tr("Copy licence text"), spoken));
    }
    let gap = size * 0.5;
    let count = buttons.len().max(1) as f32;
    let each = (page.width - gap * (count - 1.0)) / count;
    for (i, (key, words, spoken)) in buttons.iter().enumerate() {
        let x = page.x + i as f32 * (each + gap);
        let rect = Rect::new(x, page.y, each, size * 2.6);
        let place = (1000 + i as u32, "credits/buttons");
        button(ui, &mut scene, size, (key, words, spoken), rect, place);
    }
    if !buttons.is_empty() {
        page.y += size * 3.2;
    }

    // The text.
    let region = page.region();
    let pad = size * 0.7;
    let inner = region.w - pad * 2.0;
    let style = TextStyle::new(size * 0.9, ui.theme.text).lines(100_000);
    let key = [inner.to_bits(), size.to_bits()];
    if part.measured.0 != key {
        let height = |p: &String| ui.text.measure(p, &style, inner).height;
        part.measured = (key, part.paragraphs.iter().map(height).collect());
    }
    let heights = &part.measured.1;
    let mut tops = Vec::with_capacity(heights.len());
    let mut at = pad;
    for height in heights {
        tops.push(at);
        at += height + size * 0.6;
    }
    let content = at + pad - size * 0.6;
    let offset = scrolled.clamp(0.0, (content - region.h).max(0.0));
    let first = tops
        .partition_point(|top| *top < offset - region.h)
        .saturating_sub(1);
    let last = tops.partition_point(|top| *top < offset + region.h * 2.0);
    let from = if first == 0 { 0.0 } else { tops[first] };
    let to = tops.get(last).map_or(f32::INFINITY, |top| top - region.h);
    scene
        .scrollers
        .push(scroller(TEXT, region, content, offset, size, (from, to)));
    let card = Rect::new(0.0, 0.0, region.w, content.max(region.h));
    let border = Some((1.0, ui.theme.border));
    let paint = box_paint(solid(ui.theme.card), size * 0.8, border);
    chrome::nobody(&mut scene, card, Some(0), paint);
    for i in first..last {
        let key = format!("{TEXT}/{i}");
        let words = &part.paragraphs[i];
        let rect = Rect::new(pad, tops[i], inner, heights[i]);
        let around = Rect::new(rect.x - 6.0, rect.y - 4.0, rect.w + 12.0, rect.h + 8.0);
        let ring = box_paint(
            solid(witty_scene::Rgba::TRANSPARENT),
            6.0,
            Some((2.0, ui.theme.focus)),
        );
        chrome::shown(
            &mut scene,
            around,
            Some(0),
            ring,
            When::Focused(NodeId::of(&key)),
        );
        let paint = Paint::Text {
            text: words.clone(),
            style,
        };
        let node = scene.push(&key, rect, Some(0), paint);
        // Each paragraph is somewhere to go to with the keys, a controller or a screen reader, which scrolls it.
        node.focus = Some(Focus {
            order: 2000 + i as u32,
            group: Some(key),
        });
        node.access = Some(Access::new(Role::Text, words.clone()));
    }
    let start = buttons.first().map_or("credits/back", |b| b.0);
    scene.default_focus = Some(NodeId::of(start));
    scene
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_window_of_rows_covers_what_is_in_sight_with_a_screen_each_side() {
        // 1000 rows of 10, a view of 100.
        assert_eq!(window(0.0, 100.0, 10.0, 1000), (0, 20, (0.0, 100.0)));
        let (first, last, (from, to)) = window(5_000.0, 100.0, 10.0, 1000);
        assert_eq!((first, last), (490, 520));
        assert!(from <= 4_900.0 && to >= 5_000.0, "{from} {to}");
        // The end is open, and few rows are all there.
        assert_eq!(window(9_900.0, 100.0, 10.0, 1000).2.1, f32::INFINITY);
        assert_eq!(window(0.0, 100.0, 10.0, 3), (0, 3, (0.0, f32::INFINITY)));
    }
}
