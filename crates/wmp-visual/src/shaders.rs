// SPDX-License-Identifier: GPL-3.0-or-later
//! Puts WittyVisualizer's GLSL together (as its `shaders.ts` does for the web and its CMake file
//! does for Qt) and turns it into WGSL with naga, so the same effect files run on wgpu.
//!
//! The GLSL is Vulkan-flavoured: one bind group, the frame's numbers at binding 0, the audio
//! picture at 1, the effect's last picture or the first of two at 2, the second at 3, the guard's
//! memory at 4, and one sampler at 5. Textures are read with an explicit level, so an effect may
//! sample inside any branch.

use crate::effects::Effect;
use naga::ShaderStage;
use naga::back::wgsl;
use naga::front::glsl;
use naga::valid::{Capabilities, ValidationFlags, Validator};

const FRAME: &str = include_str!("../shaders/frame.glsl");
const LIB: &str = include_str!("../shaders/lib.glsl");
const PASSES: &str = include_str!("../shaders/passes.glsl");

/// Bindings of the one bind group every pass uses.
pub const BIND_FRAME: u32 = 0;
pub const BIND_AUDIO: u32 = 1;
pub const BIND_TEX_A: u32 = 2;
pub const BIND_TEX_B: u32 = 3;
pub const BIND_GUARD: u32 = 4;
pub const BIND_SAMPLER: u32 = 5;

/// Floats in the frame block: eleven vec4s.
pub const UNIFORM_FLOATS: usize = 44;

#[derive(Debug, thiserror::Error)]
pub enum ShaderError {
    #[error("shader section {0} is missing")]
    NoSection(String),
    #[error("{what}: {message}")]
    Compile { what: String, message: String },
}

const HEADER: &str = "#version 450
#define WV_UBO layout(std140, set = 0, binding = 0)
#define WV_SAMPLER(n) layout(set = 0, binding = n) uniform sampler2D
#define WV_IN(n) layout(location = n) in
#define WV_OUT(n) layout(location = n) out
#define WV_VOUT(n) layout(location = n) out
#define WV_VERTEX_ID int(gl_VertexIndex)
#define WV_TEX(t, uv) textureLod(sampler2D(t, wv_smp), uv, 0.0)
layout(set = 0, binding = 5) uniform sampler wv_smp;
";

fn section(name: &str) -> Result<String, ShaderError> {
    section_of(PASSES, name)
}

/// The lines after `//@ name` up to the next `//@ ` mark, whatever the file's line endings.
fn section_of(text: &str, name: &str) -> Result<String, ShaderError> {
    let mut lines = text.lines();
    lines
        .by_ref()
        .find(|l| l.trim_end() == format!("//@ {name}"))
        .ok_or_else(|| ShaderError::NoSection(name.into()))?;
    let mut out = String::new();
    for l in lines.take_while(|l| !l.starts_with("//@ ")) {
        out.push_str(l);
        out.push('\n');
    }
    Ok(out)
}

/// Turns the combined samplers into a texture and the shared sampler, and reads with a level.
fn split_samplers(src: &str) -> String {
    let mut s = src.to_string();
    for (n, name) in [
        (1, "iAudio"),
        (2, "iPrev"),
        (2, "iA"),
        (3, "iB"),
        (4, "iGuard"),
    ] {
        s = s.replace(
            &format!("WV_SAMPLER({n}) {name};"),
            &format!("layout(set = 0, binding = {n}) uniform texture2D {name};"),
        );
        s = s.replace(&format!("texture({name},"), &format!("WV_TEX({name},"));
    }
    s
}

fn lf(s: &str) -> String {
    s.replace("\r\n", "\n")
}

pub fn fullscreen_vert() -> Result<String, ShaderError> {
    Ok(split_samplers(&format!(
        "{HEADER}{}{}",
        lf(FRAME),
        section("fullscreen-vert")?
    )))
}

pub fn guard_frag() -> Result<String, ShaderError> {
    Ok(split_samplers(&format!(
        "{HEADER}{}{}{}",
        lf(FRAME),
        section("composite")?,
        section("guard-frag")?
    )))
}

pub fn present_frag() -> Result<String, ShaderError> {
    Ok(split_samplers(&format!(
        "{HEADER}{}{}{}",
        lf(FRAME),
        section("composite")?,
        section("present-frag")?
    )))
}

pub fn quad_frag() -> Result<String, ShaderError> {
    Ok(split_samplers(&format!(
        "{HEADER}{}",
        section("quad-frag")?
    )))
}

/// An effect's fragment shader, from its own source.
pub fn effect_frag(source: &str, feedback: bool) -> Result<String, ShaderError> {
    let flags = if feedback {
        "#define WV_FEEDBACK 1\n"
    } else {
        ""
    };
    Ok(split_samplers(&format!(
        "{HEADER}{flags}{}{}{}{}\n{}",
        lf(FRAME),
        lf(LIB),
        section("effect-head")?,
        lf(source),
        section("effect-tail")?
    )))
}

/// The vertex shader of an effect that draws quads.
pub fn quad_vert(source: &str) -> Result<String, ShaderError> {
    Ok(split_samplers(&format!(
        "{HEADER}#define WV_QUAD 1\n{}{}{}\n{}",
        lf(FRAME),
        lf(LIB),
        lf(source),
        section("quad-vert")?
    )))
}

/// GLSL to validated WGSL. `what` names it in errors.
pub fn to_wgsl(what: &str, glsl_source: &str, stage: ShaderStage) -> Result<String, ShaderError> {
    let fail = |message: String| ShaderError::Compile {
        what: what.into(),
        message,
    };
    let module = glsl::Frontend::default()
        .parse(&glsl::Options::from(stage), glsl_source)
        .map_err(|e| fail(format!("{e:?}")))?;
    let info = Validator::new(ValidationFlags::all(), Capabilities::all())
        .validate(&module)
        .map_err(|e| fail(format!("{e:?}")))?;
    wgsl::write_string(&module, &info, wgsl::WriterFlags::empty())
        .map_err(|e| fail(format!("{e:?}")))
}

/// Everything an effect needs, as WGSL: its fragment shader, and its vertex shader if it draws quads.
pub struct EffectWgsl {
    pub frag: String,
    pub quad_vert: Option<String>,
}

pub fn effect_to_wgsl(
    id: &str,
    source: &str,
    feedback: bool,
    quads: bool,
) -> Result<EffectWgsl, ShaderError> {
    let frag = to_wgsl(
        &format!("{id}.frag"),
        &effect_frag(source, feedback)?,
        ShaderStage::Fragment,
    )?;
    let quad_vert = if quads {
        Some(to_wgsl(
            &format!("{id}.quad.vert"),
            &quad_vert(source)?,
            ShaderStage::Vertex,
        )?)
    } else {
        None
    };
    Ok(EffectWgsl { frag, quad_vert })
}

/// The passes every effect shares: full-screen vertex, quad fragment, guard, present.
pub struct CommonWgsl {
    pub fullscreen_vert: String,
    pub quad_frag: String,
    pub guard_frag: String,
    pub present_frag: String,
}

pub fn common_to_wgsl() -> Result<CommonWgsl, ShaderError> {
    Ok(CommonWgsl {
        fullscreen_vert: to_wgsl("fullscreen.vert", &fullscreen_vert()?, ShaderStage::Vertex)?,
        quad_frag: to_wgsl("quad.frag", &quad_frag()?, ShaderStage::Fragment)?,
        guard_frag: to_wgsl("guard.frag", &guard_frag()?, ShaderStage::Fragment)?,
        present_frag: to_wgsl("present.frag", &present_frag()?, ShaderStage::Fragment)?,
    })
}

/// Checks that every built-in effect and every shared pass compiles and validates, with no
/// graphics card. Returns the first error.
pub fn validate_all() -> Result<(), ShaderError> {
    common_to_wgsl()?;
    for e in crate::effects::builtin_effects() {
        compile(e)?;
    }
    Ok(())
}

pub fn compile(e: &Effect) -> Result<EffectWgsl, ShaderError> {
    effect_to_wgsl(&e.info.id, e.source, e.info.feedback, e.info.quads > 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    // Was: WittyVisualizer's build baking every effect for every graphics API (CMake, qt_add_shaders)
    #[test]
    fn every_effect_compiles() {
        let common = common_to_wgsl().unwrap_or_else(|e| panic!("{e}"));
        assert!(common.guard_frag.contains("fn main"));
        let mut failures = vec![];
        for e in crate::effects::builtin_effects() {
            if let Err(err) = compile(e) {
                failures.push(format!("{}: {err}", e.info.id));
            }
        }
        assert!(failures.is_empty(), "{}", failures.join("\n"));
    }

    // Was: a Windows checkout's CRLF line endings hid every section from the parser.
    #[test]
    fn sections_are_found_whatever_the_line_endings() {
        let lf = "//@ a\none\ntwo\n//@ b\nthree\n";
        let crlf = lf.replace('\n', "\r\n");
        for text in [lf, crlf.as_str()] {
            assert_eq!(section_of(text, "a").unwrap(), "one\ntwo\n");
            assert_eq!(section_of(text, "b").unwrap(), "three\n");
            assert!(matches!(
                section_of(text, "c"),
                Err(ShaderError::NoSection(_))
            ));
        }
    }

    #[test]
    fn a_broken_effect_is_an_error_and_not_a_panic() {
        let err = effect_to_wgsl(
            "bad",
            "vec4 effect(vec2 uv) { return nonsense; }",
            false,
            false,
        );
        assert!(err.is_err());
    }
}
