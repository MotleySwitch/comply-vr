// Non-VR Stereoscopic Desktop Compositor (FEAT-23: AR Glasses / RayNeo Full-SBS, Half-SBS, Top-Bottom)
// Combines offscreen Left Eye, Right Eye, and shared UI targets onto the main display window,
// applying comfortable inward stereo UI parallax and rendering a crisp dual-eye cursor reticle.

struct SbsVertexOutput {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
}

struct SbsCompositorUniform {
    // x = mode (1.0 FullSbs, 2.0 HalfSbs, 3.0 TopBottom)
    // y = swap_eyes (0.0 normal, 1.0 swapped)
    // z = disparity_uv (inward horizontal UI shift per eye in normalized eye UV)
    // w = cursor_visible (0.0 hidden, 1.0 draw stereoscopic reticle)
    mode_params: vec4<f32>,
    // x = cursor_u (0..1), y = cursor_v (0..1), z = eye_aspect (eye_w / eye_h), w = reserved
    cursor_params: vec4<f32>,
}

@group(0) @binding(0) var left_eye_texture: texture_2d<f32>;
@group(0) @binding(1) var right_eye_texture: texture_2d<f32>;
@group(0) @binding(2) var ui_texture: texture_2d<f32>;
@group(0) @binding(3) var linear_sampler: sampler;
@group(0) @binding(4) var<uniform> u: SbsCompositorUniform;

@vertex
fn vertex_fullscreen(@builtin(vertex_index) vertex_index: u32) -> SbsVertexOutput {
    let uv = vec2<f32>(
        f32((vertex_index << 1u) & 2u),
        f32(vertex_index & 2u),
    );
    var out: SbsVertexOutput;
    out.position = vec4<f32>(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0, 0.0, 1.0);
    out.uv = uv;
    return out;
}

@fragment
fn composite_stereo(in: SbsVertexOutput) -> @location(0) vec4<f32> {
    let mode = u.mode_params.x;
    let swap_eyes = u.mode_params.y >= 0.5;
    let disparity_uv = u.mode_params.z;
    let cursor_visible = u.mode_params.w >= 0.5;

    var is_right_half = false;
    var eye_uv = in.uv;

    if (mode >= 2.5) {
        // Top-Bottom (Over-Under)
        if (in.uv.y < 0.5) {
            is_right_half = false;
            eye_uv = vec2<f32>(in.uv.x, in.uv.y * 2.0);
        } else {
            is_right_half = true;
            eye_uv = vec2<f32>(in.uv.x, (in.uv.y - 0.5) * 2.0);
        }
    } else {
        // Full-SBS or Half-SBS
        if (in.uv.x < 0.5) {
            is_right_half = false;
            eye_uv = vec2<f32>(in.uv.x * 2.0, in.uv.y);
        } else {
            is_right_half = true;
            eye_uv = vec2<f32>((in.uv.x - 0.5) * 2.0, in.uv.y);
        }
    }

    let clamped_eye_uv = clamp(eye_uv, vec2<f32>(0.0), vec2<f32>(1.0));
    let sample_right = select(is_right_half, !is_right_half, swap_eyes);

    // Sample both eye textures unconditionally for uniform control flow, then select.
    let left_col = textureSample(left_eye_texture, linear_sampler, clamped_eye_uv);
    let right_col = textureSample(right_eye_texture, linear_sampler, clamped_eye_uv);
    let eye_rgb = select(left_col.rgb, right_col.rgb, sample_right);

    // Apply inward horizontal parallax to UI so menus/HUD/mantras sit comfortably at ~2.1m depth.
    // Left eye shifts UI sample left (+disparity in UV moves content slightly right/inward),
    // Right eye shifts UI sample right (-disparity in UV moves content slightly left/inward).
    let ui_shift_x = select(-disparity_uv, disparity_uv, sample_right);
    let ui_uv = eye_uv + vec2<f32>(ui_shift_x, 0.0);
    let ui_in_bounds = ui_uv.x >= 0.0 && ui_uv.x <= 1.0 && ui_uv.y >= 0.0 && ui_uv.y <= 1.0;
    let ui_sample = textureSample(ui_texture, linear_sampler, clamp(ui_uv, vec2<f32>(0.0), vec2<f32>(1.0)));
    let ui_a = select(0.0, clamp(ui_sample.a, 0.0, 1.0), ui_in_bounds);
    let ui_premul_rgb = select(vec3<f32>(0.0), ui_sample.rgb, ui_in_bounds);

    // Porter-Duff over compositing for premultiplied UI render target onto opaque eye target.
    var final_rgb = eye_rgb * (1.0 - ui_a) + ui_premul_rgb;

    // Crisp antialiased stereoscopic cursor reticle rendered at exact UI convergence depth.
    if (cursor_visible && ui_in_bounds) {
        let cursor_pos = u.cursor_params.xy;
        let aspect = max(u.cursor_params.z, 0.25);
        let delta = vec2<f32>((ui_uv.x - cursor_pos.x) * aspect, ui_uv.y - cursor_pos.y);
        let dist = length(delta);

        let outer_ring = smoothstep(0.0115, 0.0090, dist) * smoothstep(0.0055, 0.0075, dist);
        let center_dot = smoothstep(0.0038, 0.0022, dist);
        let dark_halo = smoothstep(0.0140, 0.0110, dist) * smoothstep(0.0085, 0.0105, dist);

        final_rgb = mix(final_rgb, vec3<f32>(0.02, 0.04, 0.06), dark_halo * 0.75);
        final_rgb = mix(final_rgb, vec3<f32>(0.42, 0.94, 1.0), clamp(outer_ring * 0.92 + center_dot, 0.0, 1.0));
    }

    return vec4<f32>(final_rgb, 1.0);
}
