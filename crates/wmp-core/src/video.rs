//! Small helpers of the picture: time text, fitting a picture in an area, and the colour matrix that
//! turns decoded YUV into RGB (used by `shaders/video.wgsl`).

use crate::theme::Rect;

/// `0:00`, `1:05`, `1:02:05`. Negative and not-a-number times are 0:00.
pub fn format_time(seconds: f64) -> String {
    let seconds = if seconds.is_nan() || seconds < 0.0 {
        0.0
    } else {
        seconds
    };
    let s = seconds as i64;
    let (h, m, r) = (s / 3600, (s % 3600) / 60, s % 60);
    if h > 0 {
        format!("{h}:{m:02}:{r:02}")
    } else {
        format!("{m}:{r:02}")
    }
}

/// The largest rectangle of this shape (width over height) that fits in `area`, centred.
pub fn fit(aspect: f64, area: Rect) -> Rect {
    if aspect <= 0.0 || area.is_empty() {
        return area;
    }
    let (mut w, mut h) = (area.w, area.w / aspect);
    if h > area.h {
        h = area.h;
        w = h * aspect;
    }
    Rect::new(
        area.x + (area.w - w) / 2.0,
        area.y + (area.h - h) / 2.0,
        w,
        h,
    )
}

/// Which colour system a picture says it uses.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum ColorSpace {
    #[default]
    Unspecified,
    Bt709,
    /// BT.470BG and SMPTE 170M: standard definition.
    Bt601,
    Bt2020,
}

/// What the colour matrix needs to know of a decoded frame.
#[derive(Clone, Copy, Debug, Default)]
pub struct FrameColor {
    pub height: u32,
    pub space: ColorSpace,
    /// Full (JPEG) range rather than limited (MPEG) range, or a `yuvj` pixel format.
    pub full_range: bool,
}

/// A 4x4 matrix, row by row.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Mat4(pub [[f32; 4]; 4]);

impl Mat4 {
    pub const IDENTITY: Mat4 = Mat4([
        [1.0, 0.0, 0.0, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
        [0.0, 0.0, 0.0, 1.0],
    ]);

    /// Row `r`, column `c`.
    pub fn at(&self, r: usize, c: usize) -> f32 {
        self.0[r][c]
    }

    pub fn map(&self, v: [f32; 4]) -> [f32; 4] {
        let mut out = [0.0; 4];
        for (r, o) in out.iter_mut().enumerate() {
            *o = (0..4).map(|c| self.0[r][c] * v[c]).sum();
        }
        out
    }

    /// Column by column, as WGSL's `mat4x4<f32>` and most GPU uniforms want it.
    pub fn to_column_major(&self) -> [f32; 16] {
        let mut o = [0.0; 16];
        for c in 0..4 {
            for r in 0..4 {
                o[c * 4 + r] = self.0[r][c];
            }
        }
        o
    }
}

/// Y'CbCr to RGB for this picture. An unmarked picture under 720 lines is standard definition: BT.601.
pub fn color_matrix(f: FrameColor) -> Mat4 {
    let (kr, kb) = match f.space {
        ColorSpace::Bt601 => (0.299, 0.114),
        ColorSpace::Bt2020 => (0.2627, 0.0593),
        ColorSpace::Bt709 => (0.2126, 0.0722),
        ColorSpace::Unspecified => {
            if f.height < 720 {
                (0.299, 0.114)
            } else {
                (0.2126, 0.0722)
            }
        }
    };
    let kg = 1.0 - kr - kb;
    let full = f.full_range;
    let y_scale = if full { 1.0 } else { 255.0 / 219.0 };
    let c_scale = if full { 1.0 } else { 255.0 / 224.0 };
    let y_off = if full { 0.0 } else { 16.0 / 255.0 };
    let c_off = 128.0 / 255.0;
    let rv = c_scale * 2.0 * (1.0 - kr);
    let bu = c_scale * 2.0 * (1.0 - kb);
    let gu = -c_scale * 2.0 * (1.0 - kb) * kb / kg;
    let gv = -c_scale * 2.0 * (1.0 - kr) * kr / kg;
    let f = |x: f64| x as f32;
    Mat4([
        [f(y_scale), 0.0, f(rv), f(-y_scale * y_off - rv * c_off)],
        [
            f(y_scale),
            f(gu),
            f(gv),
            f(-y_scale * y_off - (gu + gv) * c_off),
        ],
        [f(y_scale), f(bu), 0.0, f(-y_scale * y_off - bu * c_off)],
        [0.0, 0.0, 0.0, 1.0],
    ])
}

/// The uniform block both video shaders read: `mvp`, `yuv2rgb` (column major) and `params`
/// (x: chroma in one plane pair, y: HDR picture to map down).
pub fn uniform_block(mvp: Mat4, yuv2rgb: Mat4, chroma_interleaved: bool, hdr: bool) -> [f32; 36] {
    let mut o = [0.0; 36];
    o[..16].copy_from_slice(&mvp.to_column_major());
    o[16..32].copy_from_slice(&yuv2rgb.to_column_major());
    o[32] = if chroma_interleaved { 1.0 } else { 0.0 };
    o[33] = if hdr { 1.0 } else { 0.0 };
    o
}

#[cfg(test)]
mod tests {
    use super::*;

    // Was: tests/tst_core.cpp:timeFormat
    #[test]
    fn time_format() {
        assert_eq!(format_time(0.0), "0:00");
        assert_eq!(format_time(65.9), "1:05");
        assert_eq!(format_time(3725.0), "1:02:05");
        assert_eq!(format_time(-3.0), "0:00");
        assert_eq!(format_time(f64::NAN), "0:00");
    }

    // Was: tests/tst_core.cpp:fitKeepsShape
    #[test]
    fn fit_keeps_shape() {
        let r = fit(16.0 / 9.0, Rect::new(0.0, 0.0, 1000.0, 1000.0));
        assert_eq!(r.w as i32, 1000);
        assert_eq!(r.h as i32, 562);
        assert_eq!(r.y as i32, 218);
        let r = fit(4.0 / 3.0, Rect::new(0.0, 0.0, 1920.0, 1080.0));
        assert_eq!(r.h as i32, 1080);
        assert_eq!(r.w as i32, 1440);
        assert_eq!(r.x as i32, 240);
    }

    // Was: tests/tst_core.cpp:colorMatrixForSD
    #[test]
    fn color_matrix_for_sd() {
        let mut f = FrameColor {
            height: 480,
            ..Default::default()
        };
        // An unmarked DVD picture: BT.601's red uses more V than BT.709's.
        let sd = color_matrix(f).at(0, 2);
        f.height = 1080;
        let hd = color_matrix(f).at(0, 2);
        assert!(sd < hd);
        assert!((sd - 1.596).abs() < 0.01);
        assert!((hd - 1.793).abs() < 0.01);
    }

    // Was: tests/tst_core.cpp:colorMatrixRangeBlackAndWhite
    #[test]
    fn color_matrix_range_black_and_white() {
        let mut f = FrameColor {
            height: 1080,
            ..Default::default()
        };
        let m = color_matrix(f);
        let black = m.map([16.0 / 255.0, 128.0 / 255.0, 128.0 / 255.0, 1.0]);
        let white = m.map([235.0 / 255.0, 128.0 / 255.0, 128.0 / 255.0, 1.0]);
        for i in 0..3 {
            assert!(black[i].abs() < 0.01, "video black should be black");
            assert!((white[i] - 1.0).abs() < 0.01, "video white should be white");
        }
        f.full_range = true;
        let m = color_matrix(f);
        assert!((m.map([1.0, 128.0 / 255.0, 128.0 / 255.0, 1.0])[1] - 1.0).abs() < 0.01);
    }
}
