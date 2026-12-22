// Turns decoded pictures into colour on the graphics card, where it costs almost nothing: that is
// what keeps playback smooth on small machines. Uses the vertex stage of quad.wgsl (concatenate the
// two files to make one module).
@group(0) @binding(1) var tex_y: texture_2d<f32>;
@group(0) @binding(2) var tex_u: texture_2d<f32>;
@group(0) @binding(3) var tex_v: texture_2d<f32>;
@group(0) @binding(4) var samp: sampler;

// HDR10 to an ordinary screen: PQ to light, a gentle roll-off, BT.2020 to sRGB.
fn pq_to_light(v: vec3<f32>) -> vec3<f32> {
    let m1 = 0.1593017578125;
    let m2 = 78.84375;
    let c1 = 0.8359375;
    let c2 = 18.8515625;
    let c3 = 18.6875;
    let p = pow(max(v, vec3<f32>(0.0)), vec3<f32>(1.0 / m2));
    return pow(max(p - c1, vec3<f32>(0.0)) / (c2 - c3 * p), vec3<f32>(1.0 / m1));
}

fn map_down(pq: vec3<f32>) -> vec3<f32> {
    let light = pq_to_light(pq) * 100.0; // 1.0 = SDR white at 100 nits
    // GLSL's mat3(a, b, c, ...) fills columns in order, as WGSL's mat3x3 does.
    let bt2020_to_709 = mat3x3<f32>(
        vec3<f32>(1.6605, -0.1246, -0.0182),
        vec3<f32>(-0.5876, 1.1329, -0.1006),
        vec3<f32>(-0.0728, -0.0083, 1.1187));
    var c = max(bt2020_to_709 * light, vec3<f32>(0.0));
    c = c / (1.0 + c / 4.0); // Reinhard, with room for highlights
    return pow(c, vec3<f32>(1.0 / 2.2));
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    let y = textureSample(tex_y, samp, in.uv).r;
    var uv: vec2<f32>;
    if (u.params.x > 0.5) {
        uv = textureSample(tex_u, samp, in.uv).rg;
    } else {
        uv = vec2<f32>(textureSample(tex_u, samp, in.uv).r, textureSample(tex_v, samp, in.uv).r);
    }
    var rgb = (u.yuv2rgb * vec4<f32>(y, uv, 1.0)).rgb;
    if (u.params.y > 0.5) {
        rgb = map_down(clamp(rgb, vec3<f32>(0.0), vec3<f32>(1.0)));
    }
    return vec4<f32>(rgb, 1.0);
}
