// RawSuite: Pick GPU Image Inspection Shader (WGSL)
//
// Renders a zoomed/panned image quad inside egui's gamma-space render pass with real-time:
// - Linear-space EV exposure trim
// - Highlight & shadow clipping zebra/warnings
// - Sobel edge focus peaking overlay
// - Alpha checkerboard backdrop for transparent PNGs

struct Uniforms {
    // (scale_x, scale_y, offset_x, offset_y) in NDC space relative to viewport
    uv_scale: vec2<f32>,
    uv_offset: vec2<f32>,
    tex_size: vec2<f32>,
    exposure_ev: f32,
    flags: u32, // bit 0: clipping overlay, bit 1: focus peaking, bit 2: checkerboard
    pad: vec4<f32>,
};

@group(0) @binding(0)
var<uniform> u: Uniforms;

@group(1) @binding(0)
var img_tex: texture_2d<f32>;

@group(1) @binding(1)
var img_sampler: sampler;

struct VertexOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) screen_uv: vec2<f32>,
};

@vertex
fn vs_main(@builtin(vertex_index) vid: u32) -> VertexOut {
    // Fullscreen triangle strip / two-triangle quad in NDC (-1..1).
    var positions = array<vec2<f32>, 6>(
        vec2<f32>(-1.0,  1.0),
        vec2<f32>( 1.0,  1.0),
        vec2<f32>(-1.0, -1.0),
        vec2<f32>( 1.0,  1.0),
        vec2<f32>( 1.0, -1.0),
        vec2<f32>(-1.0, -1.0),
    );
    var uvs = array<vec2<f32>, 6>(
        vec2<f32>(0.0, 0.0),
        vec2<f32>(1.0, 0.0),
        vec2<f32>(0.0, 1.0),
        vec2<f32>(1.0, 0.0),
        vec2<f32>(1.0, 1.0),
        vec2<f32>(0.0, 1.0),
    );

    let p = positions[vid];
    let base_uv = uvs[vid];
    var out: VertexOut;
    out.pos = vec4<f32>(p, 0.0, 1.0);
    out.uv = (base_uv - u.uv_offset) / u.uv_scale;
    out.screen_uv = base_uv;
    return out;
}

fn srgb_to_linear(c: vec3<f32>) -> vec3<f32> {
    let low = c / 12.92;
    let high = pow((c + vec3<f32>(0.055)) / 1.055, vec3<f32>(2.4));
    return select(high, low, c <= vec3<f32>(0.04045));
}

fn linear_to_srgb(c: vec3<f32>) -> vec3<f32> {
    let clamped = clamp(c, vec3<f32>(0.0), vec3<f32>(1.0));
    let low = clamped * 12.92;
    let high = 1.055 * pow(clamped, vec3<f32>(1.0 / 2.4)) - vec3<f32>(0.055);
    return select(high, low, clamped <= vec3<f32>(0.0031308));
}

fn luma(c: vec3<f32>) -> f32 {
    return dot(c, vec3<f32>(0.299, 0.587, 0.114));
}

@fragment
fn fs_main(in: VertexOut) -> @location(0) vec4<f32> {
    // Discard/darken outside the image quad bounds cleanly.
    if (in.uv.x < 0.0 || in.uv.x > 1.0 || in.uv.y < 0.0 || in.uv.y > 1.0) {
        return vec4<f32>(0.055, 0.067, 0.090, 1.0);
    }

    let tex_sample = textureSampleLevel(img_tex, img_sampler, in.uv, 0.0);
    var rgb = tex_sample.rgb;
    let alpha = tex_sample.a;

    // Optional checkerboard background for transparent images.
    if ((u.flags & 4u) != 0u && alpha < 0.999) {
        let px = floor(in.uv * u.tex_size / 16.0);
        let checker = ((i32(px.x) + i32(px.y)) & 1) == 0;
        let bg = select(vec3<f32>(0.16, 0.18, 0.22), vec3<f32>(0.23, 0.26, 0.31), checker);
        rgb = mix(bg, rgb, alpha);
    }

    // Apply exposure compensation in linear light when non-zero.
    if (abs(u.exposure_ev) > 0.001) {
        let lin = srgb_to_linear(rgb);
        let gained = lin * exp2(u.exposure_ev);
        rgb = linear_to_srgb(gained);
    }

    // Highlight & shadow clipping indicator.
    if ((u.flags & 1u) != 0u) {
        let max_ch = max(rgb.r, max(rgb.g, rgb.b));
        let min_ch = min(rgb.r, min(rgb.g, rgb.b));
        if (max_ch >= 0.992) {
            rgb = mix(rgb, vec3<f32>(1.0, 0.18, 0.18), 0.72);
        } else if (min_ch <= 0.008) {
            rgb = mix(rgb, vec3<f32>(0.15, 0.45, 1.0), 0.72);
        }
    }

    // GPU Sobel edge-energy focus peaking overlay.
    if ((u.flags & 2u) != 0u) {
        let texel = vec2<f32>(1.0 / max(u.tex_size.x, 1.0), 1.0 / max(u.tex_size.y, 1.0));
        let tl = luma(textureSampleLevel(img_tex, img_sampler, in.uv + vec2<f32>(-texel.x, -texel.y), 0.0).rgb);
        let tc = luma(textureSampleLevel(img_tex, img_sampler, in.uv + vec2<f32>( 0.0,     -texel.y), 0.0).rgb);
        let tr = luma(textureSampleLevel(img_tex, img_sampler, in.uv + vec2<f32>( texel.x, -texel.y), 0.0).rgb);
        let ml = luma(textureSampleLevel(img_tex, img_sampler, in.uv + vec2<f32>(-texel.x,  0.0),     0.0).rgb);
        let mr = luma(textureSampleLevel(img_tex, img_sampler, in.uv + vec2<f32>( texel.x,  0.0),     0.0).rgb);
        let bl = luma(textureSampleLevel(img_tex, img_sampler, in.uv + vec2<f32>(-texel.x,  texel.y), 0.0).rgb);
        let bc = luma(textureSampleLevel(img_tex, img_sampler, in.uv + vec2<f32>( 0.0,      texel.y), 0.0).rgb);
        let br = luma(textureSampleLevel(img_tex, img_sampler, in.uv + vec2<f32>( texel.x,  texel.y), 0.0).rgb);

        let gx = -tl - 2.0 * ml - bl + tr + 2.0 * mr + br;
        let gy = -tl - 2.0 * tc - tr + bl + 2.0 * bc + br;
        let edge = sqrt(gx * gx + gy * gy);
        if (edge > 0.24) {
            let strength = clamp((edge - 0.24) * 2.4, 0.35, 0.95);
            rgb = mix(rgb, vec3<f32>(0.10, 0.98, 0.65), strength);
        }
    }

    return vec4<f32>(rgb, 1.0);
}
