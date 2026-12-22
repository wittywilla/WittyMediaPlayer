//! The server-driven UI the player's own pages are written in. The model (documents, nodes, actions, layouts), the
//! catalogue and the validator are WittyMediaServer's, from the `witty-screens` crate, so a page made here is read by
//! the window exactly as a page a server sent. What is left here is what that crate does only inside its page
//! renderer: numbering the focus order of a tree built by hand, and the desktop device profile.

pub use witty_screens::{
    Action, Document, Focus, Layout, Meta, Node, PageInfo, Props, PropsExt, Viewport,
};

/// The version of SDUI the pages are written for: the one the window reads.
pub const VERSION: u32 = witty_screens::VERSION;

/// Action types.
pub const ACT_NAVIGATE: &str = "navigate";
/// A command the window carries out.
pub const ACT_COMMAND: &str = "command";

/// The profile of a desktop window; with a width, the breakpoint follows it and the canvas is that size.
pub fn desktop_layout(viewport: Option<Viewport>) -> Layout {
    let l = witty_screens::profile_for("desktop", "");
    match viewport {
        Some(v) => l.with_viewport(&v),
        None => l,
    }
}

fn is_group(n: &Node) -> bool {
    witty_screens::catalogue::component(&n.component).is_some_and(|c| c.focus == "group")
        || (n.component == "Stack" && n.props.text("direction") == "row")
}

/// Numbers what a person can act on, in reading order, depth first, as the server does for the pages it renders: a
/// row of a Stack or a group component makes a focus section; focus starts on the first stop that is not in the
/// dock (else the first stop).
pub fn stamp_focus(root: &mut Node) {
    #[derive(Default)]
    struct Stamp {
        order: u32,
        first: u32,
        content: u32,
    }
    fn walk(n: &mut Node, group: &str, in_hero: bool, in_dock: bool, s: &mut Stamp) {
        let in_dock = in_dock || n.component == "Dock";
        n.focus = None;
        if witty_screens::focusable(n, in_hero) {
            s.order += 1;
            n.focus = Some(Focus {
                order: s.order,
                group: group.to_string(),
                default: false,
            });
            if s.first == 0 {
                s.first = s.order;
            }
            if s.content == 0 && !in_dock {
                s.content = s.order;
            }
        }
        let g = if is_group(n) {
            n.id.clone()
        } else {
            group.to_string()
        };
        let hero = in_hero || n.component == "Hero";
        for c in &mut n.children {
            walk(c, &g, hero, in_dock, s);
        }
    }
    fn mark(n: &mut Node, order: u32) -> bool {
        if let Some(f) = n.focus.as_mut().filter(|f| f.order == order) {
            f.default = true;
            return true;
        }
        n.children.iter_mut().any(|c| mark(c, order))
    }
    let mut s = Stamp::default();
    walk(root, "", false, false, &mut s);
    let start = if s.content > 0 { s.content } else { s.first };
    if start > 0 {
        mark(root, start);
    }
}
