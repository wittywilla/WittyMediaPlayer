// Menus and subtitles over the picture, already premultiplied. Uses the vertex stage of quad.wgsl
// (concatenate the two files to make one module).
@group(0) @binding(1) var tex: texture_2d<f32>;
@group(0) @binding(4) var samp: sampler;

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    return textureSample(tex, samp, in.uv);
}
