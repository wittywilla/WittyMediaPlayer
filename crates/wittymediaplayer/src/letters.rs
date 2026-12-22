//! Letters on the screen, for typing with a game controller or a pointer: over the text dialogs and the searches of
//! the credits and the settings, which have a button that opens them (and a controller's top button does). What is typed goes to the same
//! field the keyboard types in.

use witty_scene::{Access, Direction, NodeId, Rect, Role, Scene, TextStyle};
use wmp_core::words::tr;
use wmp_engine::pages::SETTINGS_SEARCH;

use crate::app::Player;
use crate::chrome::{self, Ui, box_paint, solid};
use crate::sheets::Dialog;

/// The op of a press on a key; the item is what it types, or one of the names below.
pub const OP: &str = "letters";
pub const OPEN: &str = "open";
const DONE: &str = "done";
const DELETE: &str = "delete";
const SHIFT: &str = "shift";
const SIGNS: &str = "signs";

/// The keys that are up.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Letters {
    upper: bool,
    signs: bool,
}

const LETTERS: [&str; 4] = ["1234567890", "qwertyuiop", "asdfghjkl'", "zxcvbnm,.-"];
const MARKS: [&str; 4] = ["1234567890", "!?&()[]{}+", "%#@$;:/\\_=", "éèüöäåñçø\""];

/// The rows of keys: what each says, and what its press is.
fn rows(letters: Letters) -> Vec<Vec<(String, String)>> {
    let table = if letters.signs { MARKS } else { LETTERS };
    let mut rows: Vec<Vec<(String, String)>> = table
        .iter()
        .map(|row| {
            row.chars()
                .map(|c| {
                    let c = if letters.upper {
                        c.to_uppercase().to_string()
                    } else {
                        c.to_string()
                    };
                    (c.clone(), c)
                })
                .collect()
        })
        .collect();
    let named = |words: &str, name: &str| (words.to_owned(), name.to_owned());
    rows.push(vec![
        named(if letters.upper { "abc" } else { "ABC" }, SHIFT),
        named(
            if letters.signs {
                tr("Letters")
            } else {
                tr("Signs")
            },
            SIGNS,
        ),
        named(tr("Space"), " "),
        named(tr("Delete"), DELETE),
        named(tr("Done"), DONE),
    ]);
    rows
}

fn key_of(row: usize, column: usize) -> String {
    format!("letter-{row}-{column}")
}

/// The button beside a field that brings the letters up.
pub fn opener(ui: &mut Ui<'_>, scene: &mut Scene, rect: Rect, size: f32, order: u32, group: &str) {
    let border = Some((1.0, ui.theme.border));
    let paint = box_paint(solid(ui.theme.card), 10.0, border);
    chrome::nobody(scene, rect, None, paint);
    let style = TextStyle::new(size, ui.theme.text).centered();
    chrome::line(ui, scene, None, rect, tr("Letters"), style);
    chrome::control(
        ui,
        scene,
        "letters-open",
        rect,
        None,
        Access::new(Role::Button, tr("Letters on the screen")),
        Some(chrome::command(OP, OPEN)),
        order,
        group,
        10.0,
    );
}

impl Player {
    /// A field that text can go to is on the screen.
    fn field_there(&self) -> bool {
        match &self.dialog {
            Some(dialog) => matches!(dialog, Dialog::Text { .. }),
            None => self.credits_searching() || self.settings_searching(),
        }
    }

    /// Brings the letters up, when there is a field to type in.
    pub(crate) fn letters_open(&mut self) -> bool {
        let there = self.field_there();
        if there {
            self.letters = Some(Letters::default());
            self.focus_want = Some(NodeId::of(&key_of(1, 0)));
        }
        there
    }

    /// Puts them away. `false` when they weren't up.
    pub(crate) fn letters_close(&mut self) -> bool {
        let up = self.letters.take().is_some();
        if up {
            let field = if self.dialog.is_some() {
                chrome::SHEET_FIELD
            } else if self.credits.is_some() {
                crate::credits::SEARCH
            } else {
                SETTINGS_SEARCH
            };
            self.focus_want = Some(NodeId::of(field));
        }
        up
    }

    /// What the field holds.
    fn field_text(&self) -> String {
        match &self.dialog {
            Some(Dialog::Text { value, .. }) => value.clone(),
            _ if self.credits.is_some() => self.credits_query().to_owned(),
            _ => self.pages.find.words.clone(),
        }
    }

    /// Puts text in the field, wherever it was typed. `false` when there is no field.
    pub(crate) fn field_type(&mut self, words: &str) -> bool {
        let there = self.field_there();
        if there {
            let text = self.field_text() + words;
            self.field_set(text);
        }
        there
    }

    /// Takes the field's last character away.
    pub(crate) fn field_erase(&mut self) -> bool {
        let there = self.field_there();
        if there {
            let mut text = self.field_text();
            text.pop();
            self.field_set(text);
        }
        there
    }

    fn field_set(&mut self, text: String) {
        match &mut self.dialog {
            Some(Dialog::Text { value, note, .. }) => {
                *value = text;
                note.clear();
            }
            Some(_) => {}
            None if self.credits.is_some() => self.credits_search(text),
            None => self.settings_search(text),
        }
    }

    pub(crate) fn letters_command(&mut self, item: &str) {
        match item {
            OPEN => {
                self.letters_open();
            }
            DONE => {
                self.letters_close();
            }
            DELETE => {
                self.field_erase();
            }
            SHIFT | SIGNS => {
                if let Some(l) = &mut self.letters {
                    if item == SHIFT {
                        l.upper = !l.upper;
                    } else {
                        l.signs = !l.signs;
                    }
                }
            }
            typed => {
                self.field_type(typed);
            }
        }
    }

    /// The letters, over everything but a message.
    pub(crate) fn letters_scene(&mut self, ui: &mut Ui<'_>, scene: &mut Scene) {
        // What they were for may have closed.
        if !self.field_there() {
            self.letters = None;
        }
        let Some(letters) = self.letters else { return };
        chrome::inert(scene);
        let rows = rows(letters);
        let (width, height) = scene.size;
        let panel_w = (width - 24.0).clamp(240.0, 640.0);
        let gap = 6.0;
        let inner = panel_w - 32.0;
        let field_h = 40.0;
        let room = height - 24.0 - 32.0 - field_h - gap * (rows.len() + 1) as f32;
        let key_h = (room / rows.len() as f32).clamp(22.0, 46.0);
        let panel_h = 32.0 + field_h + (key_h + gap) * rows.len() as f32 + gap;
        let panel = Rect::new(
            (width - panel_w) / 2.0,
            ((height - panel_h) / 2.0).max(8.0),
            panel_w,
            panel_h,
        );
        chrome::panel(ui, scene, panel, tr("Letters on the screen"));
        let x = panel.x + 16.0;
        let mut y = panel.y + 16.0;
        let text = self.field_text();
        let field = Rect::new(x, y, inner, field_h);
        let border = Some((1.0, ui.theme.border));
        let paint = box_paint(solid(ui.theme.background), 8.0, border);
        chrome::nobody(scene, field, None, paint);
        let inside = Rect::new(x + 10.0, y, inner - 20.0, field_h);
        let style = TextStyle::new(chrome::TEXT + 2.0, ui.theme.text);
        chrome::line(ui, scene, None, inside, &text, style);
        scene
            .push("letters-text", field, None, witty_scene::Paint::None)
            .access = Some(Access::new(Role::Status, tr("Typed")).value(text));
        y += field_h + gap;
        for (r, row) in rows.iter().enumerate() {
            let each = (inner - gap * (row.len() - 1) as f32) / row.len() as f32;
            for (c, (words, item)) in row.iter().enumerate() {
                let rect = Rect::new(x + c as f32 * (each + gap), y, each, key_h);
                let paint = box_paint(solid(ui.theme.background), 6.0, border);
                chrome::nobody(scene, rect, None, paint);
                let style = TextStyle::new(chrome::TEXT + 2.0, ui.theme.text).centered();
                chrome::line(ui, scene, None, rect, words, style);
                chrome::control(
                    ui,
                    scene,
                    &key_of(r, c),
                    rect,
                    None,
                    Access::new(Role::Button, words.as_str()),
                    Some(chrome::command(OP, item.as_str())),
                    (r * 20 + c) as u32 + 1,
                    &format!("letters-{r}"),
                    6.0,
                );
            }
            y += key_h + gap;
        }
        scene.default_focus = Some(NodeId::of(&key_of(1, 0)));
    }
}

/// Where focus goes among the keys: up and down stay in the column, as near as the rows allow.
pub fn next(from: NodeId, direction: Direction) -> Option<NodeId> {
    let rows = rows(Letters::default());
    let (r, c) = rows.iter().enumerate().find_map(|(r, row)| {
        (0..row.len())
            .find(|c| NodeId::of(&key_of(r, *c)) == from)
            .map(|c| (r, c))
    })?;
    let to = match direction {
        Direction::Up => r.checked_sub(1)?,
        Direction::Down => r + 1,
        _ => return None,
    };
    let (here, there) = (rows[r].len(), rows.get(to)?.len());
    Some(NodeId::of(&key_of(to, (c * there / here).min(there - 1))))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn up_and_down_stay_in_the_column() {
        let at = |r, c| NodeId::of(&key_of(r, c));
        assert_eq!(next(at(1, 7), Direction::Down), Some(at(2, 7)));
        assert_eq!(next(at(3, 9), Direction::Down), Some(at(4, 4)));
        assert_eq!(next(at(4, 4), Direction::Up), Some(at(3, 8)));
        assert_eq!(next(at(0, 0), Direction::Up), None);
        assert_eq!(next(at(4, 0), Direction::Down), None);
        assert_eq!(next(at(1, 1), Direction::Left), None, "the shell's");
    }

    #[test]
    fn every_row_of_letters_is_as_long_as_the_others() {
        for table in [LETTERS, MARKS] {
            assert!(table.iter().all(|row| row.chars().count() == 10));
        }
    }
}
