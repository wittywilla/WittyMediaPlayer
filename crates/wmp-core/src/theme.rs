//! The look of the window: the project's fifteen themes, a theme's finish (gloss, glass, bevel) and
//! its backdrop scene, as plain data a renderer can draw. The colours come from the same theme files
//! WittyMediaServer uses. Importing a theme ZIP is in [`crate::theme_import`], the drawn icons in
//! [`crate::icons`].

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::color::{Rgba, css_color};

/// The shared design tokens (`resources/tokens.json` of the old tree), as JSON text.
pub const TOKENS_JSON: &str = include_str!("../themes/tokens.json");

/// The fifteen built-in themes, in the order they are offered: the server's.
pub const BUILTIN_IDS: [&str; 15] = [
    "default",
    "midnight",
    "cinema",
    "evergreen",
    "oled",
    "light",
    "paper",
    "contrast",
    "aeroday",
    "aeroaurora",
    "aeromeadow",
    "aerosunset",
    "cable",
    "satellite",
    "teletext",
];

/// The theme file of a built-in theme.
pub fn builtin_json(id: &str) -> Option<&'static str> {
    Some(match id {
        "default" => include_str!("../themes/default.json"),
        "midnight" => include_str!("../themes/midnight.json"),
        "cinema" => include_str!("../themes/cinema.json"),
        "evergreen" => include_str!("../themes/evergreen.json"),
        "oled" => include_str!("../themes/oled.json"),
        "light" => include_str!("../themes/light.json"),
        "paper" => include_str!("../themes/paper.json"),
        "contrast" => include_str!("../themes/contrast.json"),
        "aeroday" => include_str!("../themes/aeroday.json"),
        "aeroaurora" => include_str!("../themes/aeroaurora.json"),
        "aeromeadow" => include_str!("../themes/aeromeadow.json"),
        "aerosunset" => include_str!("../themes/aerosunset.json"),
        "cable" => include_str!("../themes/cable.json"),
        "satellite" => include_str!("../themes/satellite.json"),
        "teletext" => include_str!("../themes/teletext.json"),
        _ => return None,
    })
}

pub fn is_builtin(id: &str) -> bool {
    BUILTIN_IDS.contains(&id)
}

/// The theme an id from an earlier version of the player is now: the closest of the fifteen.
/// Any other id is returned as it is.
pub fn migrate(id: &str) -> String {
    match id {
        "dark" => "default",
        "dark-blue" => "midnight",
        "dark-teal" | "dark-green" => "evergreen",
        "dark-gold" | "dark-orange" | "dark-red" => "cinema",
        "dark-pink" | "dark-purple" => "default",
        other => other,
    }
    .to_string()
}

/// How much of a finish a theme has.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Amount {
    #[default]
    None,
    Subtle,
    Full,
}

impl Amount {
    pub fn parse(s: &str) -> Option<Amount> {
        match s {
            "none" => Some(Amount::None),
            "subtle" => Some(Amount::Subtle),
            "full" => Some(Amount::Full),
            _ => None,
        }
    }

    pub fn as_str(&self) -> &'static str {
        match self {
            Amount::None => "none",
            Amount::Subtle => "subtle",
            Amount::Full => "full",
        }
    }
}

/// How a theme is finished: gloss on buttons, glass on panels, a bevel on bars. The server draws these
/// per experience; the player has no experiences, so a theme carries its own look: its `look` block
/// when it has one, else what its `finish` block and id say.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Finish {
    pub glass: Amount,
    pub gloss: Amount,
    pub bevel: Amount,
    pub glass_hi: Rgba,
    pub glass_lo: Rgba,
    pub glass_edge: Rgba,
    pub gloss_stops: Vec<Rgba>,
}

/// The four stops of a gloss: the top, the body, the horizon where the highlight ends, and the foot.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GlossGradient {
    pub top: Rgba,
    pub body: Rgba,
    pub horizon: Rgba,
    pub foot: Rgba,
}

impl Finish {
    pub fn any(&self) -> bool {
        self.glass != Amount::None || self.gloss != Amount::None || self.bevel != Amount::None
    }

    /// The gloss as a vertical gradient with stops at 0, 0.48, 0.5 and 1, when the theme has one.
    pub fn gloss_gradient(&self) -> Option<GlossGradient> {
        if self.gloss == Amount::None || self.gloss_stops.len() < 2 {
            return None;
        }
        let g = &self.gloss_stops;
        Some(GlossGradient {
            top: g[0],
            body: g[1],
            horizon: g[g.len().min(3) - 1],
            foot: g[g.len() - 1],
        })
    }

    /// What is drawn when the viewer asks for a flat look: nothing.
    pub fn when_flat(flat: bool, finish: &Finish) -> Finish {
        if flat {
            Finish::default()
        } else {
            finish.clone()
        }
    }
}

/// One layer of a theme's backdrop.
#[derive(Clone, Debug, PartialEq)]
pub enum SceneLayer {
    /// A linear gradient across the whole area; `angle` is CSS's (180 is top to bottom).
    Gradient {
        angle: f64,
        stops: Vec<GradientStop>,
    },
    /// A soft ellipse centred at `x`,`y` (percent of the area), `w` and `h` percent of its size.
    Radial {
        x: f64,
        y: f64,
        w: f64,
        h: f64,
        color: Rgba,
        fade: f64,
    },
    /// A circle or a hill. `size` is a percent of the area's width.
    Shape {
        kind: ShapeKind,
        x: f64,
        y: f64,
        size: Option<f64>,
        color: Rgba,
        stops: Vec<GradientStop>,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShapeKind {
    Circle,
    Hill,
    Other,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GradientStop {
    /// 0.0 to 1.0.
    pub at: f64,
    pub color: Rgba,
}

#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

impl Rect {
    pub fn new(x: f64, y: f64, w: f64, h: f64) -> Self {
        Rect { x, y, w, h }
    }
    pub fn center(&self) -> (f64, f64) {
        (self.x + self.w / 2.0, self.y + self.h / 2.0)
    }
    pub fn right(&self) -> f64 {
        self.x + self.w
    }
    pub fn bottom(&self) -> f64 {
        self.y + self.h
    }
    pub fn is_empty(&self) -> bool {
        self.w <= 0.0 || self.h <= 0.0
    }
}

/// The two ends of a CSS-angled gradient across a rectangle: where the line through the centre starts
/// and ends so the corners get the first and last stops.
pub fn gradient_line(angle_degrees: f64, r: Rect) -> ((f64, f64), (f64, f64)) {
    let a = angle_degrees.to_radians();
    let (cx, cy) = r.center();
    let len = (r.w * a.sin()).abs() + (r.h * a.cos()).abs();
    let (dx, dy) = (a.sin() * len / 2.0, -a.cos() * len / 2.0);
    ((cx - dx, cy - dy), (cx + dx, cy + dy))
}

/// Where a scene circle goes: centre and radius.
pub fn circle_geometry(r: Rect, x: f64, y: f64, size: f64) -> ((f64, f64), f64) {
    (
        (r.x + r.w * x / 100.0, r.y + r.h * y / 100.0),
        r.w * size / 100.0 / 2.0,
    )
}

/// A scene hill: a curve from `left` to `right` along the bottom edge, bulging up to `peak_y` (the
/// curve's control point, so the visible crest is halfway to it), shaded from `gradient_top` down.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HillGeometry {
    pub left: f64,
    pub right: f64,
    pub base_y: f64,
    pub control_x: f64,
    pub control_y: f64,
    pub gradient_top: f64,
}

pub fn hill_geometry(r: Rect, x: f64, size: f64) -> HillGeometry {
    let cx = r.x + r.w * x / 100.0;
    let w = r.w * size / 100.0 * 1.6;
    let h = r.h * 0.22;
    HillGeometry {
        left: cx - w / 2.0,
        right: cx + w / 2.0,
        base_y: r.bottom(),
        control_x: cx,
        control_y: r.bottom() - h * 2.0,
        gradient_top: r.bottom() - h,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ColorScheme {
    Light,
    Dark,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Theme {
    pub id: String,
    pub name: String,
    pub description: String,
    /// `dark` or `light`, as the theme file says.
    pub scheme: String,
    /// The theme's own typeface, first of its body fonts.
    pub font: String,
    pub imported: bool,
    pub finish: Finish,
    /// The theme's backdrop: gradient, radial and shape layers.
    pub scene: Vec<SceneLayer>,
    pub radius: i32,
    pub radius_button: i32,
    pub radius_card: i32,
    pub radius_dialog: i32,
    pub bg: Rgba,
    pub bg2: Rgba,
    pub bg3: Rgba,
    pub bg4: Rgba,
    pub fg: Rgba,
    pub fg2: Rgba,
    pub fg3: Rgba,
    pub accent: Rgba,
    pub accent_hover: Rgba,
    pub accent_fg: Rgba,
    pub accent_text: Rgba,
    pub danger: Rgba,
    pub ok: Rgba,
    pub warn: Rgba,
    pub control_line: Rgba,
    pub focus: Rgba,
    /// Every colour of the theme file's `colors`, by its name (`border`, `hover`, `scrim` ...), with the
    /// alpha it was written with.
    pub palette: BTreeMap<String, Rgba>,
    /// The theme file's `shape` block: radii and focus ring sizes, in pixels.
    pub shape: BTreeMap<String, f64>,
}

impl Theme {
    /// Windows draws the title bar from the colour scheme, so a dark theme asks for a dark one.
    pub fn color_scheme(&self) -> ColorScheme {
        if self.bg.luminance() < 0.18 {
            ColorScheme::Dark
        } else {
            ColorScheme::Light
        }
    }

    /// The finish to draw: none when the viewer chose a flat look.
    pub fn finish_for(&self, flat: bool) -> Finish {
        Finish::when_flat(flat, &self.finish)
    }

    /// The backdrop to draw: none when the viewer chose a flat look.
    pub fn scene_for(&self, flat: bool) -> &[SceneLayer] {
        if flat { &[] } else { &self.scene }
    }

    /// A named colour of the palette.
    pub fn color(&self, name: &str) -> Option<Rgba> {
        self.palette.get(name).copied()
    }

    /// The colours a bevel draws with: a light edge on the top and left, a dark one on the bottom and
    /// right, and its width in pixels. `None` when there is no bevel.
    pub fn bevel(&self, flat: bool) -> Option<Bevel> {
        let f = self.finish_for(flat);
        if f.bevel == Amount::None {
            return None;
        }
        let full = f.bevel == Amount::Full;
        Some(Bevel {
            width: if full { 2 } else { 1 },
            light: lighter(self.bg2, if full { 150 } else { 125 }),
            dark: darker(self.bg4, if full { 160 } else { 125 }),
        })
    }

    /// The colour of an icon: the theme's text colour, or its faintest when the control can't be used.
    pub fn icon_color(&self, enabled: bool) -> Rgba {
        if enabled { self.fg } else { self.fg3 }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Bevel {
    pub width: u32,
    pub light: Rgba,
    pub dark: Rgba,
}

// Qt's QColor::lighter and darker: scale the value in HSV, spilling into saturation.
fn to_hsv(c: Rgba) -> (i32, i32, i32) {
    let (r, g, b) = (c.r as f64 / 255.0, c.g as f64 / 255.0, c.b as f64 / 255.0);
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let d = max - min;
    let v = max;
    let s = if max == 0.0 { 0.0 } else { d / max };
    let mut h = if d == 0.0 {
        0.0
    } else if max == r {
        60.0 * (((g - b) / d) % 6.0)
    } else if max == g {
        60.0 * ((b - r) / d + 2.0)
    } else {
        60.0 * ((r - g) / d + 4.0)
    };
    if h < 0.0 {
        h += 360.0;
    }
    (
        h.round() as i32 % 360,
        (s * 255.0).round() as i32,
        (v * 255.0).round() as i32,
    )
}

fn from_hsv(h: i32, s: i32, v: i32, a: u8) -> Rgba {
    let (s, v) = (s as f64 / 255.0, v as f64 / 255.0);
    let c = v * s;
    let hp = (h as f64 % 360.0) / 60.0;
    let x = c * (1.0 - (hp % 2.0 - 1.0).abs());
    let (r, g, b) = match hp as i32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    let m = v - c;
    let q = |f: f64| ((f + m) * 255.0).round().clamp(0.0, 255.0) as u8;
    Rgba::new(q(r), q(g), q(b), a)
}

pub fn lighter(c: Rgba, factor: i32) -> Rgba {
    if factor <= 0 {
        return c;
    }
    if factor < 100 {
        return darker(c, 10000 / factor);
    }
    let (h, mut s, mut v) = to_hsv(c);
    v = factor * v / 100;
    if v > 255 {
        s = (s - (v - 255)).max(0);
        v = 255;
    }
    from_hsv(h, s, v, c.a)
}

pub fn darker(c: Rgba, factor: i32) -> Rgba {
    if factor <= 0 {
        return c;
    }
    if factor < 100 {
        return lighter(c, 10000 / factor);
    }
    let (h, s, v) = to_hsv(c);
    from_hsv(h, s, v * 100 / factor, c.a)
}

// ------------------------------------------------------------------ reading a theme file

/// A JSON number that is a whole number, as an int; else the default.
pub(crate) fn json_int(v: Option<&Value>, default: i32) -> i32 {
    match v.and_then(Value::as_f64) {
        Some(f) if f.fract() == 0.0 && f.abs() < 2e9 => f as i32,
        _ => default,
    }
}

fn json_str<'a>(o: &'a Value, key: &str) -> Option<&'a str> {
    o.get(key).and_then(Value::as_str)
}

/// Theme files write translucent colours as #rrggbbaa; only the opaque part is used for the named ones.
fn hex_color(colors: &Value, key: &str, fallback: Rgba) -> Rgba {
    let Some(v) = json_str(colors, key) else {
        return fallback;
    };
    if v.len() != 7 && v.len() != 9 {
        return fallback;
    }
    match css_color(&v[..7]) {
        Some(c) => c,
        None => fallback,
    }
}

/// What the finishes of a theme are. A `look` block in theme.json says so outright (none, subtle, full
/// for glass, gloss and bevel); otherwise a theme with a `finish` block (the Aero themes) is glass and
/// gloss with a light bevel, and the two classic ones are bevelled bars.
fn finish_of(id: &str, o: &Value) -> Finish {
    let mut f = Finish {
        glass_hi: Rgba::new(255, 255, 255, 200),
        glass_lo: Rgba::new(255, 255, 255, 110),
        glass_edge: Rgba::WHITE,
        ..Finish::default()
    };
    let fin = o.get("finish").filter(|v| v.is_object());
    if let Some(fin) = fin {
        let glass = fin.get("glass").unwrap_or(&Value::Null);
        if let Some(c) = json_str(glass, "hi").and_then(css_color) {
            f.glass_hi = c;
        }
        if let Some(c) = json_str(glass, "lo").and_then(css_color) {
            f.glass_lo = c;
        }
        if let Some(c) = json_str(glass, "edge").and_then(css_color) {
            f.glass_edge = c;
        }
        if let Some(a) = fin.get("gloss").and_then(Value::as_array) {
            f.gloss_stops = a
                .iter()
                .filter_map(|v| v.as_str().and_then(css_color))
                .collect();
        }
    }
    if fin.is_some_and(|m| m.as_object().is_some_and(|m| !m.is_empty())) {
        f.glass = Amount::Full;
        f.gloss = if f.gloss_stops.len() >= 2 {
            Amount::Full
        } else {
            Amount::None
        };
        f.bevel = Amount::Subtle;
    }
    match id {
        "satellite" => f.bevel = Amount::Full,
        "cable" => f.bevel = Amount::Subtle,
        _ => {}
    }
    if let Some(look) = o.get("look") {
        for (key, slot) in [
            ("glass", &mut f.glass),
            ("gloss", &mut f.gloss),
            ("bevel", &mut f.bevel),
        ] {
            if let Some(a) = json_str(look, key).and_then(Amount::parse) {
                *slot = a;
            }
        }
    }
    f
}

fn stops_of(v: Option<&Value>) -> Vec<GradientStop> {
    v.and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .map(|s| GradientStop {
                    at: (s.get("at").and_then(Value::as_f64).unwrap_or(0.0) / 100.0)
                        .clamp(0.0, 1.0),
                    color: json_str(s, "color")
                        .and_then(css_color)
                        .unwrap_or(Rgba::TRANSPARENT),
                })
                .collect()
        })
        .unwrap_or_default()
}

fn scene_of(o: &Value) -> Vec<SceneLayer> {
    let Some(layers) = o
        .get("scene")
        .and_then(|s| s.get("layers"))
        .and_then(Value::as_array)
    else {
        return Vec::new();
    };
    let num = |l: &Value, k: &str, d: f64| l.get(k).and_then(Value::as_f64).unwrap_or(d);
    layers
        .iter()
        .filter_map(|l| match json_str(l, "type").unwrap_or("") {
            "gradient" => Some(SceneLayer::Gradient {
                angle: num(l, "angle", 180.0),
                stops: stops_of(l.get("stops")),
            }),
            "radial" => Some(SceneLayer::Radial {
                x: num(l, "x", 0.0),
                y: num(l, "y", 0.0),
                w: num(l, "w", 50.0),
                h: num(l, "h", 50.0),
                color: json_str(l, "color")
                    .and_then(css_color)
                    .unwrap_or(Rgba::new(255, 255, 255, 80)),
                fade: num(l, "fade", 100.0),
            }),
            "shape" => Some(SceneLayer::Shape {
                kind: match json_str(l, "kind").unwrap_or("") {
                    "circle" => ShapeKind::Circle,
                    "hill" => ShapeKind::Hill,
                    _ => ShapeKind::Other,
                },
                x: num(l, "x", 0.0),
                y: num(l, "y", 0.0),
                size: l.get("size").and_then(Value::as_f64),
                color: json_str(l, "color")
                    .and_then(css_color)
                    .unwrap_or(Rgba::new(255, 255, 255, 60)),
                stops: stops_of(l.get("stops")),
            }),
            _ => None,
        })
        .collect()
}

impl Theme {
    /// A theme from its theme.json.
    pub fn from_json(id: &str, o: &Value, imported: bool) -> Theme {
        let c = o.get("colors").cloned().unwrap_or(Value::Null);
        let accent = hex_color(&c, "accent", Rgba::hex(0xe4e6eb));
        let radius = json_int(o.get("radius"), 10);
        let shape_v = o.get("shape").cloned().unwrap_or(Value::Null);
        let mut palette = BTreeMap::new();
        if let Some(m) = c.as_object() {
            for (k, v) in m {
                if let Some(col) = v.as_str().and_then(css_color) {
                    palette.insert(k.clone(), col);
                }
            }
        }
        let mut shape = BTreeMap::new();
        if let Some(m) = shape_v.as_object() {
            for (k, v) in m {
                if let Some(n) = v.as_f64() {
                    shape.insert(k.clone(), n);
                }
            }
        }
        let font = o
            .get("type")
            .and_then(|t| t.get("body"))
            .and_then(Value::as_array)
            .and_then(|a| a.first())
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        Theme {
            id: id.to_string(),
            name: json_str(o, "name").unwrap_or(id).to_string(),
            description: json_str(o, "description").unwrap_or("").to_string(),
            scheme: json_str(o, "scheme").unwrap_or("dark").to_string(),
            font,
            imported,
            finish: finish_of(id, o),
            scene: scene_of(o),
            radius,
            radius_button: json_int(shape_v.get("button"), radius),
            radius_card: json_int(shape_v.get("card"), radius),
            radius_dialog: json_int(shape_v.get("dialog"), radius * 2),
            bg: hex_color(&c, "bg", Rgba::hex(0x101114)),
            bg2: hex_color(&c, "bg2", Rgba::hex(0x17191e)),
            bg3: hex_color(&c, "bg3", Rgba::hex(0x20232a)),
            bg4: hex_color(&c, "bg4", Rgba::hex(0x2b2f38)),
            fg: hex_color(&c, "fg", Rgba::hex(0xececf1)),
            fg2: hex_color(&c, "fg2", Rgba::hex(0xa8adb9)),
            fg3: hex_color(&c, "fg3", Rgba::hex(0x858a99)),
            accent,
            accent_hover: hex_color(&c, "accentHover", accent),
            accent_fg: hex_color(&c, "accentFg", Rgba::hex(0x111214)),
            accent_text: hex_color(&c, "accentText", accent),
            danger: hex_color(&c, "danger", Rgba::hex(0xff5c6c)),
            ok: hex_color(&c, "ok", Rgba::hex(0x3ad29f)),
            warn: hex_color(&c, "warn", Rgba::hex(0xe0a030)),
            control_line: hex_color(&c, "controlLine", Rgba::hex(0x6f7480)),
            focus: hex_color(&c, "focus", accent),
            palette,
            shape,
        }
    }
}

// ------------------------------------------------------------------ where themes live

/// The folder the player keeps its settings in: `%APPDATA%\WittyMediaPlayer` on Windows, the XDG config
/// folder (`~/.config`) elsewhere, which is where the old player's settings file was, and where the
/// uninstaller looks. `WMP_SETTINGS_DIR` overrides it, for tests and scripted runs.
pub fn settings_dir() -> PathBuf {
    if let Some(d) = std::env::var_os("WMP_SETTINGS_DIR").filter(|d| !d.is_empty()) {
        return PathBuf::from(d);
    }
    #[cfg(windows)]
    let base = dirs::config_dir();
    #[cfg(not(windows))]
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .filter(|d| !d.is_empty())
        .map(PathBuf::from)
        .or_else(|| dirs::home_dir().map(|h| h.join(".config")));
    base.unwrap_or_else(std::env::temp_dir)
        .join("WittyMediaPlayer")
}

/// The built-in themes and the ones the viewer imported, which live in a folder of their own, beside the
/// settings file (where the uninstaller looks).
#[derive(Clone, Debug)]
pub struct Themes {
    import_dir: PathBuf,
}

impl Themes {
    pub fn new(import_dir: impl Into<PathBuf>) -> Themes {
        Themes {
            import_dir: import_dir.into(),
        }
    }

    /// Imported themes in `<settings folder>/themes`.
    pub fn at_default_location() -> Themes {
        Themes::new(settings_dir().join("themes"))
    }

    pub fn import_dir(&self) -> &Path {
        &self.import_dir
    }

    /// The fifteen built-in themes, in the order they are offered.
    pub fn ids() -> &'static [&'static str] {
        &BUILTIN_IDS
    }

    /// Themes the viewer imported, by name.
    pub fn imported_ids(&self) -> Vec<String> {
        let mut out = Vec::new();
        if let Ok(rd) = std::fs::read_dir(&self.import_dir) {
            for e in rd.flatten() {
                let Ok(name) = e.file_name().into_string() else {
                    continue;
                };
                if e.path().is_dir() && e.path().join("theme.json").is_file() && !is_builtin(&name)
                {
                    out.push(name);
                }
            }
        }
        out.sort();
        out
    }

    /// Imported themes first, then the built-in ones.
    pub fn all_ids(&self) -> Vec<String> {
        let mut v = self.imported_ids();
        v.extend(BUILTIN_IDS.iter().map(|s| s.to_string()));
        v
    }

    /// A theme by id: an old id moves to the closest of the fifteen, and an imported one that has gone
    /// is the house look.
    pub fn load(&self, requested: &str) -> Theme {
        let id = migrate(requested);
        if let Some(text) = builtin_json(&id) {
            let o: Value = serde_json::from_str(text).unwrap_or(Value::Null);
            return Theme::from_json(&id, &o, false);
        }
        // The id names a folder: nothing that climbs out of the themes folder.
        let safe = !id.is_empty() && !id.contains(['/', '\\', ':']) && !id.contains("..");
        if safe
            && let Ok(text) = std::fs::read_to_string(self.import_dir.join(&id).join("theme.json"))
            && let Ok(o @ Value::Object(_)) = serde_json::from_str::<Value>(&text)
            && o.as_object().is_some_and(|m| !m.is_empty())
        {
            return Theme::from_json(&id, &o, true);
        }
        self.load("default")
    }

    /// Removes an imported theme's folder. False for a built-in theme or one that isn't there.
    pub fn remove_imported(&self, id: &str) -> bool {
        if !self.imported_ids().iter().any(|i| i == id) {
            return false;
        }
        std::fs::remove_dir_all(self.import_dir.join(id)).is_ok()
    }
}
