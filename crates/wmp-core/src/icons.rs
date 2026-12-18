//! The small drawn icon set, as shapes on a 48-unit grid a renderer draws at any size, so a screen at
//! 300% gets as sharp a picture as one at 100%. Strokes are 4 units wide with round caps and joins.

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Icon {
    Play,
    Pause,
    Visualizer,
    Stop,
    Prev,
    Next,
    Volume,
    Mute,
    Fullscreen,
    ExitFullscreen,
    Audio,
    Subtitles,
    Menu,
    Title,
    Open,
    Disc,
}

impl Icon {
    pub const ALL: [Icon; 16] = [
        Icon::Play,
        Icon::Pause,
        Icon::Visualizer,
        Icon::Stop,
        Icon::Prev,
        Icon::Next,
        Icon::Volume,
        Icon::Mute,
        Icon::Fullscreen,
        Icon::ExitFullscreen,
        Icon::Audio,
        Icon::Subtitles,
        Icon::Menu,
        Icon::Title,
        Icon::Open,
        Icon::Disc,
    ];

    /// The name the old player used: play pause prev next volume mute fullscreen exitfullscreen audio
    /// subtitles menu title stop open disc visualizer.
    pub fn name(&self) -> &'static str {
        match self {
            Icon::Play => "play",
            Icon::Pause => "pause",
            Icon::Visualizer => "visualizer",
            Icon::Stop => "stop",
            Icon::Prev => "prev",
            Icon::Next => "next",
            Icon::Volume => "volume",
            Icon::Mute => "mute",
            Icon::Fullscreen => "fullscreen",
            Icon::ExitFullscreen => "exitfullscreen",
            Icon::Audio => "audio",
            Icon::Subtitles => "subtitles",
            Icon::Menu => "menu",
            Icon::Title => "title",
            Icon::Open => "open",
            Icon::Disc => "disc",
        }
    }

    pub fn from_name(name: &str) -> Option<Icon> {
        Icon::ALL.into_iter().find(|i| i.name() == name)
    }
}

/// The grid icons are drawn on.
pub const GRID: f32 = 48.0;
pub const STROKE: f32 = 4.0;
/// Sizes an icon is drawn at in a raster cache: enough for 300%.
pub const SIZES: [u32; 4] = [24, 48, 72, 96];

/// One piece of an icon. `fill` shapes are filled in the icon colour; `stroke` shapes are outlined with
/// [`STROKE`] units; a shape can be both.
#[derive(Clone, Debug, PartialEq)]
pub enum Shape {
    Polygon {
        points: Vec<(f32, f32)>,
        fill: bool,
        stroke: bool,
    },
    RoundRect {
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        r: f32,
        fill: bool,
        stroke: bool,
    },
    Line {
        x1: f32,
        y1: f32,
        x2: f32,
        y2: f32,
    },
    /// Degrees, counter-clockwise from three o'clock, as Qt counts them.
    Arc {
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        start: f32,
        span: f32,
    },
    Ellipse {
        cx: f32,
        cy: f32,
        rx: f32,
        ry: f32,
        fill: bool,
        stroke: bool,
    },
}

fn poly(points: &[(f32, f32)]) -> Shape {
    Shape::Polygon {
        points: points.to_vec(),
        fill: true,
        stroke: true,
    }
}

fn line(x1: f32, y1: f32, x2: f32, y2: f32) -> Shape {
    Shape::Line { x1, y1, x2, y2 }
}

fn outline_rect(x: f32, y: f32, w: f32, h: f32, r: f32) -> Shape {
    Shape::RoundRect {
        x,
        y,
        w,
        h,
        r,
        fill: false,
        stroke: true,
    }
}

fn solid_rect(x: f32, y: f32, w: f32, h: f32, r: f32, stroke: bool) -> Shape {
    Shape::RoundRect {
        x,
        y,
        w,
        h,
        r,
        fill: true,
        stroke,
    }
}

/// The shapes of an icon, in drawing order.
pub fn shapes(icon: Icon) -> Vec<Shape> {
    match icon {
        Icon::Play => vec![poly(&[(15.0, 9.0), (38.0, 24.0), (15.0, 39.0)])],
        Icon::Pause => vec![
            solid_rect(12.0, 9.0, 8.0, 30.0, 2.0, true),
            solid_rect(28.0, 9.0, 8.0, 30.0, 2.0, true),
        ],
        // Bars, filled with no outline.
        Icon::Visualizer => vec![
            solid_rect(8.0, 26.0, 6.0, 14.0, 1.0, false),
            solid_rect(17.0, 10.0, 6.0, 30.0, 1.0, false),
            solid_rect(26.0, 20.0, 6.0, 20.0, 1.0, false),
            solid_rect(35.0, 6.0, 6.0, 34.0, 1.0, false),
        ],
        Icon::Stop => vec![solid_rect(12.0, 12.0, 24.0, 24.0, 3.0, true)],
        Icon::Prev => vec![
            poly(&[(36.0, 10.0), (18.0, 24.0), (36.0, 38.0)]),
            line(12.0, 10.0, 12.0, 38.0),
        ],
        Icon::Next => vec![
            poly(&[(12.0, 10.0), (30.0, 24.0), (12.0, 38.0)]),
            line(36.0, 10.0, 36.0, 38.0),
        ],
        Icon::Volume | Icon::Mute => {
            let mut v = vec![poly(&[
                (7.0, 19.0),
                (15.0, 19.0),
                (25.0, 10.0),
                (25.0, 38.0),
                (15.0, 29.0),
                (7.0, 29.0),
            ])];
            if icon == Icon::Volume {
                v.push(Shape::Arc {
                    x: 20.0,
                    y: 15.0,
                    w: 14.0,
                    h: 18.0,
                    start: -60.0,
                    span: 120.0,
                });
                v.push(Shape::Arc {
                    x: 20.0,
                    y: 8.0,
                    w: 22.0,
                    h: 32.0,
                    start: -60.0,
                    span: 120.0,
                });
            } else {
                v.push(line(32.0, 18.0, 42.0, 30.0));
                v.push(line(42.0, 18.0, 32.0, 30.0));
            }
            v
        }
        Icon::Fullscreen | Icon::ExitFullscreen => {
            let inward = icon == Icon::ExitFullscreen;
            let mut v = Vec::new();
            for (x, y, dx, dy) in [
                (9.0, 9.0, 1.0, 1.0),
                (39.0, 9.0, -1.0, 1.0),
                (9.0, 39.0, 1.0, -1.0),
                (39.0, 39.0, -1.0, -1.0),
            ] {
                let s: f32 = if inward { -1.0 } else { 1.0 };
                let (ax, ay) = if inward {
                    (x + dx * 10.0, y + dy * 10.0)
                } else {
                    (x, y)
                };
                v.push(line(ax, ay, ax + s * dx * 10.0, ay));
                v.push(line(ax, ay, ax, ay + s * dy * 10.0));
            }
            v
        }
        Icon::Audio => vec![
            line(18.0, 34.0, 18.0, 10.0),
            line(18.0, 10.0, 38.0, 7.0),
            line(38.0, 7.0, 38.0, 31.0),
            Shape::Ellipse {
                cx: 13.0,
                cy: 35.0,
                rx: 5.0,
                ry: 4.5,
                fill: true,
                stroke: true,
            },
            Shape::Ellipse {
                cx: 33.0,
                cy: 32.0,
                rx: 5.0,
                ry: 4.5,
                fill: true,
                stroke: true,
            },
        ],
        Icon::Subtitles => vec![
            outline_rect(6.0, 11.0, 36.0, 26.0, 4.0),
            line(13.0, 25.0, 22.0, 25.0),
            line(26.0, 25.0, 35.0, 25.0),
            line(13.0, 31.0, 28.0, 31.0),
        ],
        Icon::Menu => vec![
            line(9.0, 13.0, 39.0, 13.0),
            line(9.0, 24.0, 39.0, 24.0),
            line(9.0, 35.0, 39.0, 35.0),
        ],
        Icon::Title => vec![
            outline_rect(7.0, 9.0, 34.0, 30.0, 4.0),
            line(7.0, 18.0, 41.0, 18.0),
            line(16.0, 9.0, 16.0, 18.0),
            line(27.0, 9.0, 27.0, 18.0),
        ],
        Icon::Open => vec![Shape::Polygon {
            points: vec![
                (6.0, 12.0),
                (19.0, 12.0),
                (23.0, 17.0),
                (42.0, 17.0),
                (42.0, 38.0),
                (6.0, 38.0),
            ],
            fill: false,
            stroke: true,
        }],
        Icon::Disc => vec![
            Shape::Ellipse {
                cx: 24.0,
                cy: 24.0,
                rx: 18.0,
                ry: 18.0,
                fill: false,
                stroke: true,
            },
            Shape::Ellipse {
                cx: 24.0,
                cy: 24.0,
                rx: 4.0,
                ry: 4.0,
                fill: true,
                stroke: true,
            },
        ],
    }
}

/// The picture of a control that can't be used is drawn in the theme's faintest text colour. Which
/// colour an icon takes for a theme and state is [`crate::theme::Theme::icon_color`].
pub fn disabled_differs(theme: &crate::theme::Theme) -> bool {
    theme.icon_color(true) != theme.icon_color(false)
}
