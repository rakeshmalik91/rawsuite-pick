struct Params {
    // raw sensor dimensions
    raw_width: u32,
    raw_height: u32,
    // active crop rectangle inside raw sensor
    crop_x: u32,
    crop_y: u32,
    out_width: u32,
    out_height: u32,
    _pad0: u32,
    _pad1: u32,
    // CFA color index (0=R, 1=G, 2=B) for (even,even), (odd,even), (even,odd), (odd,odd)
    cfa: vec4<u32>,
    black_level: vec4<f32>,
    inv_range: vec4<f32>,
    wb_coeffs: vec4<f32>,
    // 3x3 camera-to-sRGB matrix (rows stored in xyz)
    ccm0: vec4<f32>,
    ccm1: vec4<f32>,
    ccm2: vec4<f32>,
};

@group(0) @binding(0) var<uniform> params: Params;
@group(0) @binding(1) var<storage, read> raw_packed: array<u32>;
@group(0) @binding(2) var<storage, read_write> out_rgba: array<u32>;

fn raw_sample(x_in: i32, y_in: i32) -> f32 {
    let x = clamp(x_in, 0, i32(params.raw_width) - 1);
    let y = clamp(y_in, 0, i32(params.raw_height) - 1);
    let idx = u32(y) * params.raw_width + u32(x);
    let word = raw_packed[idx >> 1u];
    let val = select(word & 0xffffu, word >> 16u, (idx & 1u) != 0u);
    let phase = ((u32(y) & 1u) << 1u) | (u32(x) & 1u);
    let bl = params.black_level[phase];
    let ir = params.inv_range[phase];
    let c = params.cfa[phase];
    let wb = params.wb_coeffs[c];
    return max((f32(val) - bl) * ir, 0.0) * wb;
}

fn cfa_at(x: i32, y: i32) -> u32 {
    let phase = ((u32(y) & 1u) << 1u) | (u32(x) & 1u);
    return params.cfa[phase];
}

fn linear_to_srgb(v: f32) -> f32 {
    let c = clamp(v, 0.0, 1.0);
    if c <= 0.0031308 {
        return c * 12.92;
    }
    return 1.055 * pow(c, 1.0 / 2.4) - 0.055;
}

@compute @workgroup_size(16, 16)
fn main(@builtin(global_invocation_id) gid: vec3<u32>) {
    if gid.x >= params.out_width || gid.y >= params.out_height {
        return;
    }
    let rx = i32(params.crop_x + gid.x);
    let ry = i32(params.crop_y + gid.y);
    let c = cfa_at(rx, ry);
    let center = raw_sample(rx, ry);

    var r = 0.0;
    var g = 0.0;
    var b = 0.0;

    if c == 0u {
        // Red pixel
        r = center;
        g = 0.25 * (
            raw_sample(rx - 1, ry) +
            raw_sample(rx + 1, ry) +
            raw_sample(rx, ry - 1) +
            raw_sample(rx, ry + 1)
        );
        b = 0.25 * (
            raw_sample(rx - 1, ry - 1) +
            raw_sample(rx + 1, ry - 1) +
            raw_sample(rx - 1, ry + 1) +
            raw_sample(rx + 1, ry + 1)
        );
    } else if c == 2u {
        // Blue pixel
        r = 0.25 * (
            raw_sample(rx - 1, ry - 1) +
            raw_sample(rx + 1, ry - 1) +
            raw_sample(rx - 1, ry + 1) +
            raw_sample(rx + 1, ry + 1)
        );
        g = 0.25 * (
            raw_sample(rx - 1, ry) +
            raw_sample(rx + 1, ry) +
            raw_sample(rx, ry - 1) +
            raw_sample(rx, ry + 1)
        );
        b = center;
    } else {
        // Green pixel: determine whether left/right neighbor is R or B
        g = center;
        let horiz_is_r = cfa_at(rx - 1, ry) == 0u;
        let horiz = 0.5 * (raw_sample(rx - 1, ry) + raw_sample(rx + 1, ry));
        let vert = 0.5 * (raw_sample(rx, ry - 1) + raw_sample(rx, ry + 1));
        if horiz_is_r {
            r = horiz;
            b = vert;
        } else {
            r = vert;
            b = horiz;
        }
    }

    let cam = vec3<f32>(r, g, b);
    let lin_r = dot(params.ccm0.xyz, cam);
    let lin_g = dot(params.ccm1.xyz, cam);
    let lin_b = dot(params.ccm2.xyz, cam);

    let sr = u32(round(linear_to_srgb(lin_r) * 255.0)) & 0xffu;
    let sg = u32(round(linear_to_srgb(lin_g) * 255.0)) & 0xffu;
    let sb = u32(round(linear_to_srgb(lin_b) * 255.0)) & 0xffu;

    let out_idx = gid.y * params.out_width + gid.x;
    out_rgba[out_idx] = sr | (sg << 8u) | (sb << 16u) | (255u << 24u);
}
