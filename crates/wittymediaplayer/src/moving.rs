//! The small window has no border, so its picture is what it is moved by, and a corner of it is what makes it larger or
//! smaller, in the picture's own shape.
//!
//! What moves it is where the pointer is on the screen and not in the window, which goes along with it.

use witty_scene::Rect;

use crate::app::Player;

/// How near a corner a press takes hold of it, in points.
const CORNER: f32 = 28.0;
/// Less than this is a press and no move, in the screen's own measure.
const STILL: f64 = 4.0;
/// How wide the small window can be, in points.
const WIDE: (f64, f64) = (240.0, 1600.0);
/// What the shell makes it, in points.
const FIRST: f64 = 480.0;

/// Where a window is on the screen, in the screen's own measure, from its top left.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Place {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

/// What a press took hold of.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Grip {
    Whole,
    Corner { right: bool, bottom: bool },
}

/// The window as it was when it was taken hold of.
#[derive(Clone, Copy, Debug)]
pub struct Held {
    window: Place,
    pointer: (f64, f64),
    grip: Grip,
    moved: bool,
}

fn grip(size: (f32, f32), x: f32, y: f32) -> Grip {
    let (left, right) = (x < CORNER, x > size.0 - CORNER);
    let (top, bottom) = (y < CORNER, y > size.1 - CORNER);
    if (left || right) && (top || bottom) {
        Grip::Corner { right, bottom }
    } else {
        Grip::Whole
    }
}

/// Where the window goes when the pointer has gone this far. `shape` is its width over its height, and `wide` how
/// narrow and how wide it can be.
fn gone(from: Place, grip: Grip, by: (f64, f64), shape: f64, wide: (f64, f64)) -> Place {
    let Grip::Corner { right, bottom } = grip else {
        return Place {
            x: from.x + by.0,
            y: from.y + by.1,
            ..from
        };
    };
    let w = from.w + if right { by.0 } else { -by.0 };
    let h = from.h + if bottom { by.1 } else { -by.1 };
    // It follows whichever way the pointer went furthest.
    let w = if (w - from.w).abs() >= ((h - from.h) * shape).abs() {
        w
    } else {
        h * shape
    };
    shaped(from, w.clamp(wide.0, wide.1), shape, right, bottom)
}

/// A window as wide as this in that shape. The corner across from the one that is held stays where it is.
fn shaped(from: Place, w: f64, shape: f64, right: bool, bottom: bool) -> Place {
    let h = w / shape;
    Place {
        x: if right { from.x } else { from.x + from.w - w },
        y: if bottom { from.y } else { from.y + from.h - h },
        w,
        h,
    }
}

impl Player {
    /// The shape the small window keeps: its picture's.
    fn small_shape(&self) -> f64 {
        let shape = match self.settings.choices.shape.as_str() {
            "4:3" => Some(4.0 / 3.0),
            "16:9" => Some(16.0 / 9.0),
            "2.39:1" => Some(2.39),
            _ => self.pb.aspect(),
        };
        shape.unwrap_or(16.0 / 9.0).clamp(0.5, 3.0)
    }

    /// The screen's measure for a point: a Mac counts in points, the others in pixels.
    fn per_point(&self) -> f64 {
        match self.viewport {
            Some(v) if !cfg!(target_os = "macos") => f64::from(v.scale),
            _ => 1.0,
        }
    }

    /// The pointer has the small window by its picture, and is here in it. Whether it was let go without a move.
    pub(crate) fn window_held(&mut self, x: f32, y: f32, done: bool) -> bool {
        let Some(pointer) = self.desktop.pointer() else {
            return done;
        };
        let held = match self.held {
            Some(held) => held,
            None => {
                let Some(window) = self.desktop.place() else {
                    return done;
                };
                let size = self.viewport.map_or((0.0, 0.0), |v| v.size);
                Held {
                    window,
                    pointer,
                    grip: grip(size, x, y),
                    moved: false,
                }
            }
        };
        let by = (pointer.0 - held.pointer.0, pointer.1 - held.pointer.1);
        let moved = held.moved || by.0.abs().max(by.1.abs()) > STILL;
        if moved {
            let per = self.per_point();
            let wide = (WIDE.0 * per, WIDE.1 * per);
            let to = gone(held.window, held.grip, by, self.small_shape(), wide);
            self.desktop.set_place(to);
        }
        self.held = (!done).then_some(Held { moved, ..held });
        done && !moved
    }

    /// Gives the small window its picture's shape, once the shell has made it small. Its lower right corner stays.
    pub(crate) fn small_fit(&mut self) {
        if !self.small || self.small_fits || self.held.is_some() {
            return;
        }
        let Some(window) = self.desktop.place() else {
            self.small_fits = true;
            return;
        };
        let per = self.per_point();
        if (window.w / per - FIRST).abs() > 40.0 {
            return; // it isn't small yet
        }
        self.small_fits = true;
        let shape = self.small_shape();
        if (window.w / window.h - shape).abs() > 0.02 {
            self.desktop
                .set_place(shaped(window, window.w, shape, false, false));
        }
    }

    /// The corners the small window is held by, for the drawing: two short lines in each of the upper ones.
    pub(crate) fn corners(&self, size: (f32, f32)) -> Vec<Rect> {
        if !self.small || self.desktop.place().is_none() {
            return Vec::new();
        }
        let (long, thick, off) = (14.0, 3.0, 6.0);
        let far = size.0 - off;
        vec![
            Rect::new(off, off, long, thick),
            Rect::new(off, off, thick, long),
            Rect::new(far - long, off, long, thick),
            Rect::new(far - thick, off, thick, long),
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const AT: Place = Place {
        x: 100.0,
        y: 200.0,
        w: 480.0,
        h: 270.0,
    };
    const ANY: (f64, f64) = (240.0, 1600.0);

    #[test]
    fn a_corner_makes_it_larger_and_the_rest_moves_it() {
        let size = (480.0, 270.0);
        assert_eq!(grip(size, 200.0, 5.0), Grip::Whole);
        assert_eq!(grip(size, 200.0, 100.0), Grip::Whole);
        let corner = |right, bottom| Grip::Corner { right, bottom };
        assert_eq!(grip(size, 3.0, 3.0), corner(false, false));
        assert_eq!(grip(size, 478.0, 268.0), corner(true, true));
    }

    #[test]
    fn it_goes_where_the_pointer_goes() {
        let to = gone(AT, Grip::Whole, (-30.0, 12.0), 16.0 / 9.0, ANY);
        assert_eq!((to.x, to.y, to.w, to.h), (70.0, 212.0, 480.0, 270.0));
    }

    #[test]
    fn it_keeps_its_shape_and_the_corner_across_from_the_one_held() {
        let shape = 16.0 / 9.0;
        for (right, bottom) in [(false, false), (false, true), (true, false), (true, true)] {
            let out = (
                if right { 160.0 } else { -160.0 },
                if bottom { 10.0 } else { -10.0 },
            );
            let to = gone(AT, Grip::Corner { right, bottom }, out, shape, ANY);
            assert_eq!(to.w, 640.0);
            assert!((to.w / to.h - shape).abs() < 1e-9);
            let across = |p: Place| {
                (
                    if right { p.x } else { p.x + p.w },
                    if bottom { p.y } else { p.y + p.h },
                )
            };
            let (a, b) = (across(AT), across(to));
            assert!((a.0 - b.0).abs() < 1e-9 && (a.1 - b.1).abs() < 1e-9);
        }
    }

    #[test]
    fn it_is_never_too_small_to_find_or_wider_than_it_may_be() {
        let grip = Grip::Corner {
            right: true,
            bottom: true,
        };
        let to = |by| gone(AT, grip, (by, 0.0), 16.0 / 9.0, ANY).w;
        assert_eq!(to(-5000.0), 240.0);
        assert_eq!(to(9000.0), 1600.0);
    }
}
