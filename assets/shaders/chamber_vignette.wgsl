// Comfort-Safe Peripheral Mechanical Shutter Vignette & Directional Center-Guide Chevrons (FEAT-16)
// Runs in Core3dSystems::PostProcess strictly BEFORE `pse_limiter.wgsl` and `ui_pass`,
// ensuring all visual cues remain 100% PSE-compliant and never interfere with UI rendering.

struct VignetteVertexOutput {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
}

struct ChamberVignetteUniform {
    // Comfort-capped peripheral vignette strength (0.0..=ComfortConfig.max_vignette_strength).
    vignette_strength: f32,
    // Intensity of directional center-guide chevrons (0.0..=1.0).
    chevron_intensity: f32,
    // Normalized screen-space vector pointing back toward focal anchor (+X right, +Y up).
    guide_dir_x: f32,
    guide_dir_y: f32,
    // Slow breathing phase (<= 0.5 Hz) for calm, non-strobing chevron pulse.
    pulse_phase: f32,
    // Number of iris aperture facets (default 8.0 for clinical octagonal shutter feel).
    shutter_blades: f32,
    // Mind-Drain peripheral room tunnel-dimming factor (0.0..=0.90, FEAT-33).
    tunnel_dim: f32,
    // Mind-Drain peripheral room monochrome desaturation factor (0.0..=0.85, FEAT-33).
    tunnel_desat: f32,
    // FEAT-45 opt-in look-away enforcement peripheral cooling/tightening (0.0..=1.0).
    punishment_strength: f32,
    // FEAT-45/FEAT-52 static non-strobing spatial frost/grain intensity (0.0..=1.0).
    punishment_frost: f32,
    // FEAT-52 Painful mode cold peripheral glare & chromatic edge strain (0.0..=1.0).
    punishment_harsh_glare: f32,
    _pad1: f32,
}

@group(0) @binding(0) var scene_texture: texture_2d<f32>;
@group(0) @binding(1) var scene_sampler: sampler;
@group(0) @binding(2) var<uniform> params: ChamberVignetteUniform;

@vertex
fn vertex_fullscreen(@builtin(vertex_index) vertex_index: u32) -> VignetteVertexOutput {
    let uv = vec2<f32>(
        f32((vertex_index << 1u) & 2u),
        f32(vertex_index & 2u),
    );
    var out: VignetteVertexOutput;
    out.position = vec4<f32>(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0, 0.0, 1.0);
    out.uv = uv;
    return out;
}

@fragment
fn apply_chamber_vignette(in: VignetteVertexOutput) -> @location(0) vec4<f32> {
    let scene = textureSample(scene_texture, scene_sampler, in.uv);
    let strength = clamp(params.vignette_strength, 0.0, 0.97);
    let chev_amp = clamp(params.chevron_intensity, 0.0, 1.0);
    let tunnel_dim = clamp(params.tunnel_dim, 0.0, 0.90);
    let tunnel_desat = clamp(params.tunnel_desat, 0.0, 0.85);
    let punish = clamp(params.punishment_strength, 0.0, 1.0);
    let frost_amp = clamp(params.punishment_frost, 0.0, 1.0);
    let harsh = clamp(params.punishment_harsh_glare, 0.0, 1.0);

    if (strength <= 0.001 && chev_amp <= 0.001 && tunnel_dim <= 0.001 && tunnel_desat <= 0.001 && punish <= 0.001 && harsh <= 0.001) {
        return scene;
    }

    // Centered viewport coordinates with +Y pointing upward.
    let p = vec2<f32>((in.uv.x - 0.5) * 2.0, (0.5 - in.uv.y) * 2.0);
    let r = length(p);

    let shutter_tint = vec3<f32>(0.012, 0.018, 0.028);
    var out_rgb = scene.rgb;

    // Subtle octagonal mechanical shutter iris shaping (skipped when strength == 0).
    if (strength > 0.001) {
        let blades = max(params.shutter_blades, 4.0);
        let angle = select(0.0, atan2(p.y, p.x), r > 1e-5);
        let sector = 6.2831853 / blades;
        let half_sector = sector * 0.5;
        let local_a = abs(((angle % sector) + sector) % sector - half_sector);
        let poly_r = r * cos(local_a) / max(cos(half_sector), 0.25);
        let aperture_r = mix(r, poly_r, 0.22);

        // Smooth feathering preserves 100% center clarity while narrowing the outer periphery.
        let inner_clear = mix(1.05, 0.44, strength);
        let outer_edge = inner_clear + 0.58;
        let vignette_mask = smoothstep(inner_clear, outer_edge, aperture_r);
        let darken = vignette_mask * strength;
        out_rgb = mix(out_rgb, shutter_tint, darken);
    }

    // Progressive Mind-Drain peripheral room desaturation & radial tunnel dimming (FEAT-33).
    // Strictly preserves central focal clarity (r < 0.48 untouched) while isolating the focal screen.
    if (tunnel_dim > 0.001 || tunnel_desat > 0.001) {
        let tunnel_mask = smoothstep(0.48, 1.15, r);
        let luma = dot(out_rgb, vec3<f32>(0.2126, 0.7152, 0.0722));
        let cool_mono = vec3<f32>(luma * 0.94, luma * 0.98, luma * 1.04);
        out_rgb = mix(out_rgb, cool_mono, tunnel_mask * tunnel_desat);
        out_rgb = mix(out_rgb, shutter_tint, tunnel_mask * tunnel_dim * 0.65);
    }

    // Opt-in FEAT-45/FEAT-52 look-away peripheral cooling, glare & static non-strobing frost grain.
    // Strictly preserves central focal brightness while straining outer periphery.
    if (punish > 0.001 || harsh > 0.001) {
        let edge_mask = smoothstep(0.36, 1.05, r);
        let harsh_mask = smoothstep(0.34, 0.92, r);
        if (harsh > 0.001) {
            let shift = p * (0.006 * harsh * harsh_mask);
            let uv_r = clamp(in.uv + shift, vec2<f32>(0.0), vec2<f32>(1.0));
            let uv_b = clamp(in.uv - shift, vec2<f32>(0.0), vec2<f32>(1.0));
            let r_split = textureSampleLevel(scene_texture, scene_sampler, uv_r, 0.0).r;
            let b_split = textureSampleLevel(scene_texture, scene_sampler, uv_b, 0.0).b;
            out_rgb.r = mix(out_rgb.r, r_split, harsh_mask * harsh * 0.75);
            out_rgb.b = mix(out_rgb.b, b_split, harsh_mask * harsh * 0.75);
        }

        let luma = dot(out_rgb, vec3<f32>(0.2126, 0.7152, 0.0722));
        let cool_slate = vec3<f32>(luma * 0.68, luma * 0.78, luma * 0.94);
        out_rgb = mix(out_rgb, cool_slate, edge_mask * punish * 0.55);

        if (harsh > 0.001) {
            let cold_glare = vec3<f32>(0.74, 0.80, 0.88);
            out_rgb = mix(out_rgb, cold_glare, harsh_mask * harsh * 0.34);
        }

        let grain_cell = floor(in.uv * 420.0);
        let grain = fract(sin(dot(grain_cell, vec2<f32>(12.9898, 78.233))) * 43758.5453) - 0.5;
        let grain_gain = mix(0.08, 0.14, harsh);
        let frost = grain * frost_amp * edge_mask * grain_gain;
        out_rgb = clamp(out_rgb + vec3<f32>(frost * 0.85, frost * 0.95, frost * 1.05), vec3<f32>(0.0), vec3<f32>(1.0));
    }

    // Soft directional center-guide chevrons pointing back toward the focal anchor.
    let g_raw = vec2<f32>(params.guide_dir_x, params.guide_dir_y);
    let g_len = length(g_raw);
    if (chev_amp > 0.01 && g_len > 0.1) {
        let g_dir = g_raw / g_len;
        let g_perp = vec2<f32>(-g_dir.y, g_dir.x);

        let along = dot(p, g_dir);
        let across = abs(dot(p, g_perp));

        // Two sleek nested chevrons along the side pointing toward center.
        let chev1 = abs((along - 0.62) + across * 0.72);
        let chev2 = abs((along - 0.74) + across * 0.72);
        let width_mask = smoothstep(0.24, 0.08, across);
        let stroke1 = smoothstep(0.032, 0.008, chev1) * width_mask;
        let stroke2 = smoothstep(0.032, 0.008, chev2) * width_mask * 0.7;

        let breath = 0.72 + 0.28 * sin(params.pulse_phase);
        let chevron_glow = clamp((stroke1 + stroke2) * chev_amp * breath * 0.55, 0.0, 0.65);
        let chevron_color = vec3<f32>(0.18, 0.78, 0.96);

        out_rgb = clamp(out_rgb + chevron_color * chevron_glow, vec3<f32>(0.0), vec3<f32>(1.0));
    }

    return vec4<f32>(out_rgb, scene.a);
}
