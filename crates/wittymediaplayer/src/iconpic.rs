//! The player's drawn icons (`wmp_core::icons`, shapes on a 48-unit grid) as pictures the scene can show, in the colour
//! and size they are wanted at. Made once per colour and size, and kept by name in the window's [`Pictures`].

use witty_paint::Pictures;
use wmp_core::icons::{GRID, Icon, STROKE, Shape, shapes};

/// A picture's name in [`Pictures`].
pub fn url(icon: Icon, side: u32, colour: [u8; 4]) -> String {
    format!(
        "icon:{}:{side}:{:02x}{:02x}{:02x}{:02x}",
        icon.name(),
        colour[0],
        colour[1],
        colour[2],
        colour[3]
    )
}

/// Makes the picture if it isn't there yet, and says where it is.
pub fn ensure(pictures: &mut Pictures, icon: Icon, side: u32, colour: [u8; 4]) -> String {
    let name = url(icon, side, colour);
    if !pictures.contains(&name)
        && let Some(picture) = Pictures::from_rgba(side, side, &raster(icon, side, colour))
    {
        pictures.insert(name.clone(), picture);
    }
    name
}

/// One drawn piece, as lines: where its points are, whether it closes up, is filled, and is outlined.
struct Piece {
    points: Vec<(f32, f32)>,
    closed: bool,
    fill: bool,
    stroke: bool,
}

fn arc_points(x: f32, y: f32, w: f32, h: f32, start: f32, span: f32) -> Vec<(f32, f32)> {
    let (cx, cy, rx, ry) = (x + w / 2.0, y + h / 2.0, w / 2.0, h / 2.0);
    let steps = ((span.abs() / 6.0).ceil() as usize).max(2);
    (0..=steps)
        .map(|i| {
            let a = (start + span * i as f32 / steps as f32).to_radians();
            (cx + rx * a.cos(), cy - ry * a.sin())
        })
        .collect()
}

fn pieces(icon: Icon) -> Vec<Piece> {
    shapes(icon)
        .into_iter()
        .map(|shape| match shape {
            Shape::Polygon {
                points,
                fill,
                stroke,
            } => Piece {
                points,
                closed: true,
                fill,
                stroke,
            },
            Shape::RoundRect {
                x,
                y,
                w,
                h,
                fill,
                stroke,
                ..
            } => Piece {
                points: vec![(x, y), (x + w, y), (x + w, y + h), (x, y + h)],
                closed: true,
                fill,
                stroke,
            },
            Shape::Line { x1, y1, x2, y2 } => Piece {
                points: vec![(x1, y1), (x2, y2)],
                closed: false,
                fill: false,
                stroke: true,
            },
            Shape::Arc {
                x,
                y,
                w,
                h,
                start,
                span,
            } => Piece {
                points: arc_points(x, y, w, h, start, span),
                closed: false,
                fill: false,
                stroke: true,
            },
            Shape::Ellipse {
                cx,
                cy,
                rx,
                ry,
                fill,
                stroke,
            } => Piece {
                points: arc_points(cx - rx, cy - ry, rx * 2.0, ry * 2.0, 0.0, 360.0),
                closed: true,
                fill,
                stroke,
            },
        })
        .collect()
}

fn distance_to(p: (f32, f32), a: (f32, f32), b: (f32, f32)) -> f32 {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let len2 = dx * dx + dy * dy;
    let t = if len2 == 0.0 {
        0.0
    } else {
        (((p.0 - a.0) * dx + (p.1 - a.1) * dy) / len2).clamp(0.0, 1.0)
    };
    ((p.0 - (a.0 + t * dx)).powi(2) + (p.1 - (a.1 + t * dy)).powi(2)).sqrt()
}

fn inside(p: (f32, f32), points: &[(f32, f32)]) -> bool {
    let mut odd = false;
    let mut j = points.len().wrapping_sub(1);
    for i in 0..points.len() {
        let (a, b) = (points[i], points[j]);
        if (a.1 > p.1) != (b.1 > p.1) && p.0 < (b.0 - a.0) * (p.1 - a.1) / (b.1 - a.1) + a.0 {
            odd = !odd;
        }
        j = i;
    }
    odd
}

/// How much of a point the icon covers, 0 to 1, at a scale of pixels to units.
fn coverage(pieces: &[Piece], p: (f32, f32), pixel: f32) -> f32 {
    let half = STROKE / 2.0;
    let mut best = 0.0f32;
    for piece in pieces {
        if piece.fill && piece.closed && inside(p, &piece.points) {
            return 1.0;
        }
        if piece.stroke {
            let n = piece.points.len();
            let segments = if piece.closed { n } else { n.saturating_sub(1) };
            for i in 0..segments {
                let d = distance_to(p, piece.points[i], piece.points[(i + 1) % n]);
                // A soft edge one pixel wide.
                best = best.max(((half - d) / pixel + 0.5).clamp(0.0, 1.0));
            }
        }
    }
    best
}

/// The icon as RGBA, `side` pixels square, in the colour.
pub fn raster(icon: Icon, side: u32, colour: [u8; 4]) -> Vec<u8> {
    let pieces = pieces(icon);
    let pixel = GRID / side as f32;
    let mut out = vec![0u8; (side * side * 4) as usize];
    for y in 0..side {
        for x in 0..side {
            // Four samples a pixel, so edges of fills are soft too.
            let mut sum = 0.0;
            for (sx, sy) in [(0.25, 0.25), (0.75, 0.25), (0.25, 0.75), (0.75, 0.75)] {
                sum += coverage(
                    &pieces,
                    ((x as f32 + sx) * pixel, (y as f32 + sy) * pixel),
                    pixel,
                );
            }
            let alpha = (sum / 4.0 * f32::from(colour[3])).round() as u8;
            let at = ((y * side + x) * 4) as usize;
            out[at..at + 4].copy_from_slice(&[colour[0], colour[1], colour[2], alpha]);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_icon_draws_something_and_not_everything() {
        for icon in Icon::ALL {
            let pixels = raster(icon, 48, [255, 255, 255, 255]);
            let lit = pixels.chunks(4).filter(|p| p[3] > 128).count();
            assert!(
                lit > 20 && lit < 48 * 48 - 200,
                "{icon:?} lit {lit} of 2304"
            );
        }
    }

    #[test]
    fn the_play_triangle_is_filled_in_the_middle() {
        let pixels = raster(Icon::Play, 48, [0, 0, 0, 255]);
        assert_eq!(pixels[(24 * 48 + 24) * 4 + 3], 255);
        assert_eq!(pixels[(2 * 48 + 2) * 4 + 3], 0);
    }
}
