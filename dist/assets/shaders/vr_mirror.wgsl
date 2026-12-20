// OpenXR VR Desktop Mirror Shader (FEAT-57)
// Pass 1 (`capture_eye`): Zero-redraw copy from OpenXR eye ViewTarget into persistent staging texture.
// Pass 2 (`present_mirror`): Composites Left Eye, Right Eye, or StereoBoth onto the desktop window
// with asymmetrical OpenXR optical-center alignment and FillCrop / FitFullEye framing.

struct MirrorVertexOutput {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
}

struct VrMirrorUniform {
    // x = mode (0.0 Off, 1.0 LeftEye, 2.0 RightEye, 3.0 StereoBoth)
    // y = framing (0.0 FillCrop, 1.0 FitFullEye)
    // z = eye_aspect (eye_w / eye_h)
    // w = window_aspect (win_w / win_h)
    mode_params: vec4<f32>,
    // x = left_optical_center_u, y = left_optical_center_v,
    // z = right_optical_center_u, w = right_optical_center_v
    eye_params: vec4<f32>,
    // x = left_ready (0/1), y = right_ready (0/1), z = brightness_scale (0..1), w = reserved
    state_params: vec4<f32>,
}

@group(0) @binding(0) var left_eye_texture: texture_2d<f32>;
@group(0) @binding(1) var linear_sampler: sampler;
@group(0) @binding(2) var right_eye_texture: texture_2d<f32>;
@group(0) @binding(3) var<uniform> u: VrMirrorUniform;

@vertex
fn vertex_fullscreen(@builtin(vertex_index) vertex_index: u32) -> MirrorVertexOutput {
    let uv = vec2<f32>(
        f32((vertex_index << 1u) & 2u),
        f32(vertex_index & 2u),
    );
    var out: MirrorVertexOutput;
    out.position = vec4<f32>(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0, 0.0, 1.0);
    out.uv = uv;
    return out;
}

@fragment
fn capture_eye(in: MirrorVertexOutput) -> @location(0) vec4<f32> {
    let c = textureSample(left_eye_texture, linear_sampler, in.uv);
    return vec4<f32>(c.rgb, 1.0);
}

// Maps output UV `in_uv` in [0..1]^2 into source eye UV `xy` and `z = in_bounds (0 or 1)`.
fn map_eye_uv(
    in_uv: vec2<f32>,
    src_aspect: f32,
    dst_aspect: f32,
    optical_center: vec2<f32>,
    framing_fit: f32,
) -> vec3<f32> {
    let sa = max(src_aspect, 0.05);
    let da = max(dst_aspect, 0.05);

    if (framing_fit < 0.5) {
        // FillCrop: aspect-preserving crop centered on the OpenXR optical center.
        var scale_x = 1.0;
        var scale_y = 1.0;
        if (da >= sa) {
            scale_y = sa / da;
        } else {
            scale_x = da / sa;
        }
        let half_x = scale_x * 0.5;
        let half_y = scale_y * 0.5;
        let cx = clamp(optical_center.x, half_x, 1.0 - half_x);
        let cy = clamp(optical_center.y, half_y, 1.0 - half_y);
        let mapped_u = cx + (in_uv.x - 0.5) * scale_x;
        let mapped_v = cy + (in_uv.y - 0.5) * scale_y;
        return vec3<f32>(
            clamp(mapped_u, 0.0, 1.0),
            clamp(mapped_v, 0.0, 1.0),
            1.0,
        );
    }

    // FitFullEye: aspect-preserving letterbox/pillarbox revealing 100% of HMD eye FOV.
    var rx = in_uv.x;
    var ry = in_uv.y;
    if (da >= sa) {
        rx = (in_uv.x - 0.5) * (da / sa) + 0.5;
    } else {
        ry = (in_uv.y - 0.5) * (sa / da) + 0.5;
    }
    let in_bounds = select(0.0, 1.0, rx >= 0.0 && rx <= 1.0 && ry >= 0.0 && ry <= 1.0);
    return vec3<f32>(clamp(rx, 0.0, 1.0), clamp(ry, 0.0, 1.0), in_bounds);
}

@fragment
fn present_mirror(in: MirrorVertexOutput) -> @location(0) vec4<f32> {
    let mode = u.mode_params.x;
    let framing = u.mode_params.y;
    let eye_aspect = max(u.mode_params.z, 0.05);
    let win_aspect = max(u.mode_params.w, 0.05);

    let left_center = clamp(u.eye_params.xy, vec2<f32>(0.0), vec2<f32>(1.0));
    let right_center = clamp(u.eye_params.zw, vec2<f32>(0.0), vec2<f32>(1.0));
    let left_ready = u.state_params.x >= 0.5;
    let right_ready = u.state_params.y >= 0.5;
    let brightness = clamp(u.state_params.z, 0.0, 1.0);

    let bg = vec3<f32>(0.0019, 0.0023, 0.0030);

    let is_stereo_both = mode >= 2.5;
    let stereo_is_right = in.uv.x >= 0.5;
    let half_uv = vec2<f32>(
        select(in.uv.x * 2.0, (in.uv.x - 0.5) * 2.0, stereo_is_right),
        in.uv.y,
    );

    let single_left = map_eye_uv(in.uv, eye_aspect, win_aspect, left_center, framing);
    let single_right = map_eye_uv(in.uv, eye_aspect, win_aspect, right_center, framing);
    let stereo_left = map_eye_uv(half_uv, eye_aspect, win_aspect * 0.5, left_center, framing);
    let stereo_right = map_eye_uv(half_uv, eye_aspect, win_aspect * 0.5, right_center, framing);

    let left_map = select(single_left, stereo_left, is_stereo_both);
    let right_map = select(single_right, stereo_right, is_stereo_both);

    // Unconditional texture sampling preserves uniform control flow on WebGPU/Vulkan/DX12.
    let left_col = textureSample(left_eye_texture, linear_sampler, left_map.xy);
    let right_col = textureSample(right_eye_texture, linear_sampler, right_map.xy);

    if (mode < 0.5) {
        return vec4<f32>(bg, 1.0);
    }
    if (mode < 1.5) {
        let valid = left_ready && left_map.z >= 0.5;
        return vec4<f32>(select(bg, left_col.rgb * brightness, valid), 1.0);
    }
    if (mode < 2.5) {
        let valid = right_ready && right_map.z >= 0.5;
        return vec4<f32>(select(bg, right_col.rgb * brightness, valid), 1.0);
    }

    // StereoBoth: side-by-side eyes with crisp center seam.
    if (abs(in.uv.x - 0.5) < 0.0012) {
        return vec4<f32>(bg * 0.65, 1.0);
    }
    if (!stereo_is_right) {
        let valid = left_ready && left_map.z >= 0.5;
        return vec4<f32>(select(bg, left_col.rgb * brightness, valid), 1.0);
    }
    let valid = right_ready && right_map.z >= 0.5;
    return vec4<f32>(select(bg, right_col.rgb * brightness, valid), 1.0);
}
