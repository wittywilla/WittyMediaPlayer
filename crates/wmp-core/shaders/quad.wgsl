// A quad with a picture on it. The vertex stage is shared by the video and the overlay.
struct Uniforms {
    mvp: mat4x4<f32>,
    yuv2rgb: mat4x4<f32>,
    params: vec4<f32>, // x: chroma in one texture, y: HDR picture to map down
};
@group(0) @binding(0) var<uniform> u: Uniforms;

struct VsOut {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@vertex
fn vs_main(@location(0) position: vec2<f32>, @location(1) uv: vec2<f32>) -> VsOut {
    var o: VsOut;
    o.uv = uv;
    o.position = u.mvp * vec4<f32>(position, 0.0, 1.0);
    return o;
}
