// Opt-In Audio-Visual Entrainment (AVE) Flashing Headset / Photic Visor Overlay (FEAT-31)
// Scheduled strictly AFTER `PseLimiterPassSet` and BEFORE `UiPass` so:
//   1. External BYOM videos remain 100% protected by `pse_limiter.wgsl`.
//   2. Only controlled, brightness-capped, red-guarded, smooth-waveform photic pulses run here.
//   3. Out-of-fiction safety UI (`PausedSafeOverlay`, `EmergencySafeRoom`) is never affected.

struct PhoticVertexOutput {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
}

struct PhoticVisorUniform {
    // Effective ramped intensity ceiling (0.0 when locked/disabled/paused/safeword; <= 0.65 active).
    intensity: f32,
    // 0.0 = PeripheralRing, 1.0 = GanzfeldWash, 2.0 = DualHemisphereAlternating
    mode: f32,
    // Normalized smooth waveform value [0, 1] for Left / bilateral channel.
    left_pulse: f32,
    // Normalized smooth waveform value [0, 1] for Right channel (180 deg inverted in DualHemisphere).
    right_pulse: f32,
    // Saturated-red-guarded diffuser tint RGB.
    tint_r: f32,
    tint_g: f32,
    tint_b: f32,
    // -1.0 = Left stereo eye, +1.0 = Right stereo eye, 0.0 = Mono flatscreen.
    stereo_eye_flag: f32,
    // 0.0 = open frame, 1.0 = full light-seal blocking all vision outside the visor aperture (FEAT-59).
    occlusion_strength: f32,
    // Half-width and half-height of the interior optical viewport in NDC [-1, 1] space.
    aperture_rx: f32,
    aperture_ry: f32,
    // Anti-aliased feather width along the inner gasket border.
    edge_softness: f32,
    // 0.0 = ClinicalVisor (rounded rect), 1.0 = GasMaskRespirator (circular eyepieces) (FEAT-60).
    visor_style_index: f32,
    // Mono twin-eyepiece half-separation in NDC X (ignored in single-eye stereo mode).
    lens_separation_x: f32,
    // Circular eyepiece radius in NDC space.
    lens_radius: f32,
    // Subtle breath-synced lower eyepiece rim condensation sheen [0, 1] (max <= 0.055 alpha).
    breath_condensation: f32,
}

fn smin(a: f32, b: f32, k: f32) -> f32 {
    let h = max(k - abs(a - b), 0.0) / k;
    return min(a, b) - h * h * k * 0.25;
}

fn smax(a: f32, b: f32, k: f32) -> f32 {
    return -smin(-a, -b, k);
}

@group(0) @binding(0) var scene_texture: texture_2d<f32>;
@group(0) @binding(1) var scene_sampler: sampler;
@group(0) @binding(2) var<uniform> params: PhoticVisorUniform;

@vertex
fn vertex_fullscreen(@builtin(vertex_index) vertex_index: u32) -> PhoticVertexOutput {
    let uv = vec2<f32>(
        f32((vertex_index << 1u) & 2u),
        f32(vertex_index & 2u),
    );
    var out: PhoticVertexOutput;
    out.position = vec4<f32>(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0, 0.0, 1.0);
    out.uv = uv;
    return out;
}

@fragment
fn apply_photic_visor(in: PhoticVertexOutput) -> @location(0) vec4<f32> {
    let scene = textureSample(scene_texture, scene_sampler, in.uv);
    let intensity = clamp(params.intensity, 0.0, 0.65);
    let occlusion = clamp(params.occlusion_strength, 0.0, 1.0);
    if (intensity <= 0.0005 && occlusion <= 0.0005) {
        return scene;
    }

    let p = vec2<f32>((in.uv.x - 0.5) * 2.0, (0.5 - in.uv.y) * 2.0);
    let r = length(p);
    let angle = select(0.0, atan2(p.y, p.x), r > 1e-5);

    var sdf = 0.0;
    let is_gas_mask = params.visor_style_index >= 0.5;
    if (!is_gas_mask) {
        // Rounded-goggle SDF matching the interior optical viewport of the Clinical Visor (FEAT-59).
        let rx = max(params.aperture_rx, 0.20);
        let ry = max(params.aperture_ry, 0.20);
        let corner_r = min(rx, ry) * 0.28;
        let half_box = vec2<f32>(rx, ry) - vec2<f32>(corner_r);
        let q = abs(p) - half_box;
        sdf = length(max(q, vec2<f32>(0.0))) + min(max(q.x, q.y), 0.0) - corner_r;
    } else if (abs(params.stereo_eye_flag) > 0.5) {
        // Stereo VR Gas Mask: per-eye circular eyepiece with subtle medial nasal-bridge cutout (FEAT-60).
        let eye_sign = sign(params.stereo_eye_flag);
        let eye_center = vec2<f32>(eye_sign * 0.04, 0.02);
        let rad = clamp(params.lens_radius, 0.35, 0.80);
        let lens_sdf = length(p - eye_center) - rad;
        let nose_center = vec2<f32>(-eye_sign * 0.72, -0.52);
        let nose_sdf = 0.38 - length(p - nose_center);
        sdf = smax(lens_sdf, nose_sdf, 0.08);
    } else {
        // Mono Desktop / Web / SBS Gas Mask: iconic twin figure-8 binocular eyepieces (FEAT-60).
        let sep = clamp(params.lens_separation_x, 0.18, 0.55);
        let rad = clamp(params.lens_radius, 0.35, 0.75);
        let d_left = length(p - vec2<f32>(-sep, 0.02)) - rad;
        let d_right = length(p - vec2<f32>(sep, 0.02)) - rad;
        sdf = smin(d_left, d_right, 0.05);
    }

    let soft = max(params.edge_softness, 0.005);
    let outside_mask = smoothstep(-soft * 0.35, soft, sdf);
    let inside_mask = 1.0 - outside_mask;
    let aperture_gate = mix(1.0, inside_mask, occlusion);

    let tint = vec3<f32>(
        clamp(params.tint_r, 0.0, 1.0),
        clamp(params.tint_g, 0.0, 1.0),
        clamp(params.tint_b, 0.0, 1.0),
    );

    var pulse = clamp(params.left_pulse, 0.0, 1.0);
    var spatial_mask = 0.0;

    if (params.mode < 0.5) {
        // Mode 0: Peripheral Ring — keeps center clear for video/spiral; anchors ring inside aperture rim when sealed.
        let open_ring = smoothstep(0.54, 0.92, r);
        let ring_inner = select(-0.28, -0.18, is_gas_mask);
        let ring_outer = select(-0.04, -0.03, is_gas_mask);
        let sealed_ring = smoothstep(ring_inner, ring_outer, sdf) * inside_mask;
        let ring = mix(open_ring, sealed_ring, occlusion);
        let lens_scallop = 0.86 + 0.14 * cos(angle * 8.0);
        spatial_mask = ring * lens_scallop;
    } else if (params.mode < 1.5) {
        // Mode 1: Ganzfeld Wash — soft translucent full-field frosted diffuser glow inside viewport.
        let dome_falloff = 1.0 - 0.20 * smoothstep(0.75, 1.35, r);
        spatial_mask = 0.88 * dome_falloff * aperture_gate;
    } else {
        // Mode 2: Dual-Hemisphere Alternating — 180 deg out-of-phase L/R eye stimulation inside viewport.
        if (params.stereo_eye_flag < -0.5) {
            pulse = clamp(params.left_pulse, 0.0, 1.0);
            spatial_mask = (0.45 + 0.55 * smoothstep(0.42, 0.95, r)) * aperture_gate;
        } else if (params.stereo_eye_flag > 0.5) {
            pulse = clamp(params.right_pulse, 0.0, 1.0);
            spatial_mask = (0.45 + 0.55 * smoothstep(0.42, 0.95, r)) * aperture_gate;
        } else {
            // Mono flatscreen fallback: softly feathered left vs right visual hemifields.
            let right_weight = smoothstep(-0.22, 0.22, p.x);
            pulse = mix(clamp(params.left_pulse, 0.0, 1.0), clamp(params.right_pulse, 0.0, 1.0), right_weight);
            spatial_mask = (0.38 + 0.62 * smoothstep(0.36, 0.95, r)) * aperture_gate;
        }
    }

    var base_rgb = mix(scene.rgb, vec3<f32>(0.0), outside_mask * occlusion);
    if (is_gas_mask && occlusion > 0.001 && params.breath_condensation > 0.001) {
        // Subtle breath-synced lower eyepiece rim condensation sheen (confined strictly to outer edge).
        let fog_rim = smoothstep(-0.14, -0.01, sdf) * inside_mask * smoothstep(0.35, -0.55, p.y);
        let fog_alpha = clamp(params.breath_condensation, 0.0, 1.0) * fog_rim * occlusion * 0.055;
        base_rgb = mix(base_rgb, vec3<f32>(0.78, 0.86, 0.92), fog_alpha);
    }
    let glow = clamp(intensity * pulse * spatial_mask, 0.0, 0.65);
    // Screen-like soft additive blend keeps dark scenes luminous without clipping harsh white.
    let blended = base_rgb + tint * glow * (1.0 - base_rgb * 0.35);
    let out_rgb = clamp(blended, vec3<f32>(0.0), vec3<f32>(0.94));
    return vec4<f32>(out_rgb, scene.a);
}
