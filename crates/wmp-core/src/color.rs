//! Colours as the theme files and CSS write them, and how two read against each other.

/// An 8-bit colour with alpha. Straight (not premultiplied) alpha.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Hash)]
pub struct Rgba {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: u8,
}

impl Rgba {
    pub const TRANSPARENT: Rgba = Rgba::new(0, 0, 0, 0);
    pub const WHITE: Rgba = Rgba::rgb(255, 255, 255);
    pub const BLACK: Rgba = Rgba::rgb(0, 0, 0);

    pub const fn new(r: u8, g: u8, b: u8, a: u8) -> Self {
        Rgba { r, g, b, a }
    }

    pub const fn rgb(r: u8, g: u8, b: u8) -> Self {
        Rgba { r, g, b, a: 255 }
    }

    /// From 0xRRGGBB.
    pub const fn hex(rgb: u32) -> Self {
        Rgba::rgb((rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8)
    }

    pub fn is_opaque(&self) -> bool {
        self.a == 255
    }

    pub fn with_alpha(self, a: u8) -> Self {
        Rgba { a, ..self }
    }

    /// `#rrggbb`, alpha left out.
    pub fn to_hex(&self) -> String {
        format!("#{:02x}{:02x}{:02x}", self.r, self.g, self.b)
    }

    /// 0.0 to 1.0 per channel, for a GPU uniform.
    pub fn to_f32(&self) -> [f32; 4] {
        [
            self.r as f32 / 255.0,
            self.g as f32 / 255.0,
            self.b as f32 / 255.0,
            self.a as f32 / 255.0,
        ]
    }

    /// Relative luminance (WCAG), ignoring alpha.
    pub fn luminance(&self) -> f64 {
        0.2126 * channel(self.r) + 0.7152 * channel(self.g) + 0.0722 * channel(self.b)
    }
}

fn channel(v: u8) -> f64 {
    let v = v as f64 / 255.0;
    if v <= 0.03928 {
        v / 12.92
    } else {
        ((v + 0.055) / 1.055).powf(2.4)
    }
}

/// How two colours read against each other: 1 to 21.
pub fn contrast_ratio(a: Rgba, b: Rgba) -> f64 {
    let (mut x, mut y) = (a.luminance(), b.luminance());
    if x < y {
        std::mem::swap(&mut x, &mut y);
    }
    (x + 0.05) / (y + 0.05)
}

fn parse_f64(s: &str) -> f64 {
    s.trim().parse::<f64>().unwrap_or(0.0)
}

/// Colours as CSS writes them: `#rgb`, `#rgba`, `#rrggbb`, `#rrggbbaa`, `rgb()` and `rgba()`.
/// `None` when it is none of those.
pub fn css_color(text: &str) -> Option<Rgba> {
    let v = text.trim().to_lowercase();
    if let Some(hex) = v.strip_prefix('#') {
        let full: String = if hex.len() == 3 || hex.len() == 4 {
            hex.chars().flat_map(|c| [c, c]).collect()
        } else {
            hex.to_string()
        };
        if !full.chars().all(|c| c.is_ascii_hexdigit()) {
            return None;
        }
        return match full.len() {
            6 => Some(Rgba::hex(u32::from_str_radix(&full, 16).ok()?)),
            8 => {
                let n = u32::from_str_radix(&full, 16).ok()?;
                Some(Rgba::new(
                    (n >> 24) as u8,
                    (n >> 16) as u8,
                    (n >> 8) as u8,
                    n as u8,
                ))
            }
            _ => None,
        };
    }
    if v.starts_with("rgb") {
        let open = v.find('(')?;
        let close = v.rfind(')')?;
        if close < open {
            return None;
        }
        let parts: Vec<&str> = v[open + 1..close]
            .split(|c: char| c.is_whitespace() || c == ',' || c == '/')
            .filter(|s| !s.is_empty())
            .collect();
        if parts.len() < 3 {
            return None;
        }
        let num = |s: &str| match s.strip_suffix('%') {
            Some(p) => parse_f64(p) * 2.55,
            None => parse_f64(s),
        };
        let alpha = match parts.get(3) {
            Some(a) => match a.strip_suffix('%') {
                Some(p) => parse_f64(p) / 100.0,
                None => parse_f64(a),
            },
            None => 1.0,
        };
        let c = |x: f64| x.trunc().clamp(0.0, 255.0) as u8;
        return Some(Rgba::new(
            c(num(parts[0])),
            c(num(parts[1])),
            c(num(parts[2])),
            (alpha * 255.0 + 0.5).trunc().clamp(0.0, 255.0) as u8,
        ));
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn css_colours_read() {
        assert_eq!(css_color("#fff"), Some(Rgba::WHITE));
        assert_eq!(css_color("#1a0f1e"), Some(Rgba::hex(0x1a0f1e)));
        assert_eq!(
            css_color("#e8eaf01a"),
            Some(Rgba::new(0xe8, 0xea, 0xf0, 0x1a))
        );
        assert_eq!(
            css_color("rgba(255,255,255,.35)"),
            Some(Rgba::new(255, 255, 255, 89))
        );
        assert_eq!(
            css_color("rgb(10 20 30 / 50%)"),
            Some(Rgba::new(10, 20, 30, 128))
        );
        assert_eq!(css_color("hotpink"), None);
        assert_eq!(css_color("#12345"), None);
        assert_eq!(css_color("#12345z"), None);
    }

    #[test]
    fn contrast_is_one_to_twenty_one() {
        assert!((contrast_ratio(Rgba::BLACK, Rgba::WHITE) - 21.0).abs() < 0.01);
        assert!((contrast_ratio(Rgba::WHITE, Rgba::WHITE) - 1.0).abs() < 1e-9);
    }
}
