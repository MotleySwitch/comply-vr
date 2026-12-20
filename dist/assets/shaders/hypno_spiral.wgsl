// Procedural Audio-Reactive Hypnotic Visualizer (7 Procedural Modes + CRT Oscilloscope in crt_oscilloscope.wgsl)
// Modes in `time_and_mode.y`:
//   0.0 = Logarithmic Spiral (counter-rotating dual-arm interference spiral)
//   1.0 = Classic Hypnotic Spiral (traditional Archimedean 2-arm inward/outward ribbon spiral)
//   2.0 = Optical Pinwheel (curved rotating hypnosis disc + concentric depth ripples)
//   3.0 = Concentric Depth Tunnel (octagonal geometric depth tunnel)
//   4.0 = Hypnotic Pendulum (zero-rotation smooth-pursuit swinging fob + phosphor trail)
//   5.0 = Breathing Mandala (sacred-geometry lotus synced strictly to breath_phase)
//   6.0 = Abyssal Drift (OLED-friendly low-luminance inward aurora & soft-bokeh drift)
//
// All oscillation rates, angular velocities, and contrast amplitudes are pre-clamped on CPU by
// `SafetyConfig::clamp_shader_params` and guarded downstream by `pse_limiter.wgsl`.

#import bevy_pbr::forward_io::VertexOutput

struct HypnoVisualizerUniform {
    primary_color: vec4<f32>,
    accent_color: vec4<f32>,
    // x = elapsed_secs, y = mode_index (0.0..=6.0), z = spiral_phase, w = pulse_phase
    time_and_mode: vec4<f32>,
    // x = clamped_pulse_hz, y = clamped_contrast_amp, z = clamped_spiral_rad_s, w = depth_intensity
    safety_bounds: vec4<f32>,
    // x = sub_bass, y = bass, z = vocal_energy, w = highs
    audio_bands: vec4<f32>,
    // x = rms_total, y = voice_active (0/1), z = stereo_pan (-1..1), w = long_term_energy
    audio_meta: vec4<f32>,
    // x = breath_phase_rad (0..TAU), y = flow_dir (+1.0 inward, -1.0 outward), z = aspect (w/h), w = mono_mode (0/1)
    extra_params: vec4<f32>,
}

@group(#{MATERIAL_BIND_GROUP}) @binding(0) var<uniform> u: HypnoVisualizerUniform;

fn sd_segment(p: vec2<f32>, a: vec2<f32>, b: vec2<f32>) -> f32 {
    let pa = p - a;
    let ba = b - a;
    let h = clamp(dot(pa, ba) / max(dot(ba, ba), 0.0001), 0.0, 1.0);
    return length(pa - ba * h);
}

fn hash21(p_in: vec2<f32>) -> f32 {
    var p = fract(p_in * vec2<f32>(123.34, 456.21));
    p = p + dot(p, p + 45.32);
    return fract(p.x * p.y);
}

@fragment
fn fragment(in: VertexOutput) -> @location(0) vec4<f32> {
    // Aspect-corrected coordinates so circles, spirals, and pendulum arcs stay true to geometry.
    let raw_uv = (in.uv - vec2<f32>(0.5, 0.5)) * 2.0;
    let aspect = max(u.extra_params.z, 0.5);
    let p = vec2<f32>(raw_uv.x * aspect, raw_uv.y);
    let r = length(p);
    let angle = select(0.0, atan2(p.y, p.x), r > 1e-5);
    let lum = clamp(u.primary_color.a, 0.0, 1.0);

    // Analytic derivative width computed in uniform control flow for VR-clean anti-aliasing.
    let aa = clamp(length(fwidth(p)), 0.002, 0.035);

    let mode = u.time_and_mode.y;
    let spiral_phase = u.time_and_mode.z;
    let pulse_phase = u.time_and_mode.w;

    let contrast_cap = clamp(u.safety_bounds.y, 0.05, 0.75);
    let depth_intensity = clamp(u.safety_bounds.w, 0.0, 1.0);

    let sub_bass = clamp(u.audio_bands.x, 0.0, 1.0);
    let bass = clamp(u.audio_bands.y, 0.0, 1.0);
    let vocal = clamp(u.audio_bands.z, 0.0, 1.0);
    let highs = clamp(u.audio_bands.w, 0.0, 1.0);
    let voice_active = clamp(u.audio_meta.y, 0.0, 1.0);
    let stereo_pan = clamp(u.audio_meta.z, -1.0, 1.0);

    let breath_phase_rad = u.extra_params.x;
    let flow_dir = select(-1.0, 1.0, u.extra_params.y >= 0.0);
    let mono_mode = clamp(u.extra_params.w, 0.0, 1.0);

    // Gentle sinusoidal waves strictly bounded by clamped pulse_phase / breath_phase.
    let pulse_wave = 0.5 + 0.5 * sin(pulse_phase);
    let breath_wave = 0.5 - 0.5 * cos(breath_phase_rad);

    // Chromatic blend modulated softly by angle, stereo pan, and highs (neutralized in monochrome).
    let color_mix = clamp(
        0.5 + 0.35 * sin(angle * 2.0 - spiral_phase * 0.5 + stereo_pan * 1.2) + 0.15 * highs,
        0.0,
        1.0,
    );
    let base_tint = mix(u.primary_color.rgb, u.accent_color.rgb, color_mix * (1.0 - 0.75 * mono_mode));

    // Soft elliptical vignette blending the focal surface naturally into the dark chamber.
    let edge_fade = 1.0 - smoothstep(0.78, 1.02, length(raw_uv));

    var rgb = vec3<f32>(0.0);

    if (mode < 0.5) {
        // =====================================================================
        // Mode 0: Counter-Rotating Logarithmic Spiral (Original Signature Mode)
        // =====================================================================
        let log_r = log(max(r, 0.015));
        let arms_a = 4.0;
        let arms_b = 6.0;
        let twist = 5.2 + 1.2 * depth_intensity + 0.8 * bass;

        let spiral_a = sin(arms_a * angle + log_r * twist * flow_dir - spiral_phase * 2.4 * flow_dir);
        let spiral_b = sin(arms_b * angle - log_r * (twist * 0.65) * flow_dir + spiral_phase * 1.5 * flow_dir);
        let combined = 0.62 * spiral_a + 0.38 * spiral_b;

        let bass_swell = 0.18 * sub_bass + 0.22 * bass;
        let pattern = 0.22 + contrast_cap * (0.45 + bass_swell) * (0.5 + 0.5 * combined);

        // Voice-reactive central focal aperture core + breathing pacer ring.
        let core_radius = 0.14 + 0.08 * vocal + 0.03 * pulse_wave;
        let core_ring = exp(-pow((r - core_radius) / 0.035, 2.0));
        let core_glow = exp(-r * (4.2 - 1.2 * vocal)) * (0.30 + 0.55 * vocal + 0.18 * voice_active);
        let aperture_energy = clamp(core_ring * (0.35 + 0.65 * vocal) + core_glow, 0.0, 1.0);

        let pacer_radius = 0.52 + 0.06 * pulse_wave + 0.04 * sub_bass;
        let pacer_ring = exp(-pow((r - pacer_radius) / 0.022, 2.0)) * (0.20 + 0.25 * sub_bass);

        rgb = base_tint * pattern;
        rgb = rgb + mix(u.primary_color.rgb, vec3<f32>(0.95, 0.98, 1.0), 0.45)
            * (aperture_energy * (0.35 + 0.55 * contrast_cap));
        rgb = rgb + u.accent_color.rgb * (pacer_ring * (0.40 + 0.40 * contrast_cap));
    } else if (mode < 1.5) {
        // =====================================================================
        // Mode 1: Classic Hypnotic Spiral (Traditional Archimedean 2-Arm Ribbon)
        // =====================================================================
        let arms = 2.0;
        let tightness = 15.5 + 5.0 * depth_intensity + 2.0 * sub_bass;
        // Positive `flow_dir` draws spiral contours smoothly inward as `spiral_phase` advances.
        let spiral_arg = arms * angle + r * tightness + spiral_phase * 2.8 * flow_dir;
        let wave = sin(spiral_arg);

        // Analytic anti-aliased edge softness (prevents center moire & VR pixel shimmer).
        let center_soften = 1.0 - smoothstep(0.02, 0.16, r);
        let tier_softness = mix(0.42, 0.14, clamp((contrast_cap - 0.30) / 0.45, 0.0, 1.0));
        let edge_w = clamp(tier_softness + aa * tightness * 0.90 + 0.48 * center_soften, 0.12, 0.96);
        let band = smoothstep(-edge_w, edge_w, wave);

        // PSE-bounded two-tone contrast between deep ribbon trough and luminous ribbon crest.
        let dark_lvl = 0.05 + (1.0 - contrast_cap) * 0.10;
        let bright_lvl = dark_lvl + contrast_cap * (0.82 + 0.14 * bass);

        let dark_ribbon = mix(u.accent_color.rgb * 0.35, vec3<f32>(0.04, 0.04, 0.05), 0.55 + 0.45 * mono_mode);
        let light_ribbon = mix(
            mix(u.primary_color.rgb, vec3<f32>(0.96, 0.97, 1.0), 0.22),
            vec3<f32>(0.94, 0.95, 0.96),
            mono_mode,
        );

        let spiral_rgb = mix(dark_ribbon * dark_lvl, light_ribbon * bright_lvl, band);

        // Calm central pinhole focal target with subtle vocal-reactive iris halo.
        let pupil_mask = smoothstep(0.035, 0.085, r);
        let iris_ring = exp(-pow((r - (0.075 + 0.025 * vocal + 0.012 * breath_wave)) / 0.024, 2.0));
        let iris_glow = iris_ring * (0.24 + 0.48 * vocal + 0.16 * voice_active) * (0.45 + 0.55 * contrast_cap);

        rgb = spiral_rgb * (0.22 + 0.78 * pupil_mask) + light_ribbon * iris_glow;
    } else if (mode < 2.5) {
        // =====================================================================
        // Mode 2: Optical Pinwheel (Curved Mechanical Hypno-Disc + Depth Ripples)
        // =====================================================================
        let spokes = 8.0;
        let curve = 6.8 + 3.2 * depth_intensity + 1.4 * sub_bass;
        let spoke_arg = spokes * angle + r * curve + spiral_phase * 2.2 * flow_dir;
        let spoke_aa = clamp(0.24 + aa * (curve + spokes / max(r, 0.12)) * 0.55, 0.20, 0.95);
        let spoke_band = smoothstep(-spoke_aa, spoke_aa, sin(spoke_arg));

        let ripple_arg = r * 17.0 + spiral_phase * 3.1 * flow_dir - 1.2 * bass;
        let ripple = 0.5 + 0.5 * sin(ripple_arg);
        let ripple_mod = mix(0.68, 1.0, ripple);

        let radial_fade = smoothstep(0.04, 0.22, r);
        let base_val = 0.09 + contrast_cap * (0.68 + 0.22 * bass) * spoke_band * ripple_mod * radial_fade;

        let pinwheel_color = mix(u.accent_color.rgb * 0.28, base_tint, spoke_band);
        // Warm vocal-reactive central iris jewel.
        let iris_core = exp(-r * (6.2 - 1.5 * vocal)) * (0.34 + 0.56 * vocal + 0.18 * voice_active);
        let iris_ring = exp(-pow((r - (0.12 + 0.04 * breath_wave)) / 0.025, 2.0)) * (0.25 + 0.35 * vocal);

        rgb = pinwheel_color * base_val
            + mix(u.primary_color.rgb, vec3<f32>(0.96, 0.98, 1.0), 0.40) * ((iris_core + iris_ring) * (0.35 + 0.50 * contrast_cap));
    } else if (mode < 3.5) {
        // =====================================================================
        // Mode 3: Concentric Geometric Depth Tunnel
        // =====================================================================
        let oct_mod = 1.0 + 0.08 * cos(angle * 8.0 + spiral_phase * 0.6);
        let depth_coord = (1.15 / max(r * oct_mod, 0.06)) - (spiral_phase * 1.8 + 0.25 * bass) * flow_dir;
        let ring_wave = 0.5 + 0.5 * sin(depth_coord * 6.2831853);
        let spoke_wave = 0.5 + 0.5 * cos(angle * 8.0 - spiral_phase * 0.8 * flow_dir);

        let depth_fade = smoothstep(0.05, 0.45, r);
        let tunnel_signal = mix(ring_wave, ring_wave * (0.65 + 0.35 * spoke_wave), 0.5 + 0.3 * depth_intensity);
        let pattern = 0.14 + contrast_cap * (0.50 + 0.30 * bass) * tunnel_signal * depth_fade;

        let core_radius = 0.14 + 0.08 * vocal + 0.03 * pulse_wave;
        let core_ring = exp(-pow((r - core_radius) / 0.035, 2.0));
        let core_glow = exp(-r * (4.2 - 1.2 * vocal)) * (0.30 + 0.55 * vocal + 0.18 * voice_active);
        let aperture_energy = clamp(core_ring * (0.35 + 0.65 * vocal) + core_glow, 0.0, 1.0);

        rgb = base_tint * pattern
            + mix(u.primary_color.rgb, vec3<f32>(0.95, 0.98, 1.0), 0.45) * (aperture_energy * (0.35 + 0.55 * contrast_cap));
    } else if (mode < 4.5) {
        // =====================================================================
        // Mode 4: Hypnotic Pendulum (Zero-Rotation Smooth-Pursuit Arc + Trail)
        // =====================================================================
        let pivot = vec2<f32>(0.0, 1.38);
        let arm_len = 1.48;
        let max_swing = 0.46 + 0.06 * depth_intensity;
        let swing_sin = sin(pulse_phase);
        let theta = max_swing * swing_sin;
        let bob = pivot + vec2<f32>(sin(theta), -cos(theta)) * arm_len;

        // Subtle curved arc rail + extrema breath ticks (zero full-field flashes).
        let to_pivot = p - pivot;
        let arc_r = length(to_pivot);
        let arc_ang = atan2(to_pivot.x, -to_pivot.y);
        let in_arc = 1.0 - smoothstep(max_swing - 0.02, max_swing + 0.10, abs(arc_ang));
        let arc_line = exp(-pow((arc_r - arm_len) / max(0.014, aa * 1.4), 2.0)) * in_arc * 0.24;

        // Gentle warm accent markers at left & right swing turning points.
        let left_turn = pivot + vec2<f32>(sin(-max_swing), -cos(-max_swing)) * arm_len;
        let right_turn = pivot + vec2<f32>(sin(max_swing), -cos(max_swing)) * arm_len;
        let extrema_pulse = pow(abs(swing_sin), 4.0);
        let turn_glow = (exp(-length(p - left_turn) * 8.5) + exp(-length(p - right_turn) * 8.5))
            * (0.14 + 0.26 * extrema_pulse);

        // Delicate pendulum chain / rod from pivot to bob.
        let rod_d = sd_segment(p, pivot, bob);
        let rod_mask = 1.0 - smoothstep(0.005, 0.005 + aa * 1.5, rod_d);

        // Silky 6-tap phosphor motion trail behind the swinging fob.
        var trail_energy: f32 = 0.0;
        for (var k: i32 = 1; k <= 6; k = k + 1) {
            let kf = f32(k);
            let t_ang = max_swing * sin(pulse_phase - kf * 0.095);
            let t_pos = pivot + vec2<f32>(sin(t_ang), -cos(t_ang)) * arm_len;
            let falloff = exp(-kf * 0.42);
            trail_energy = trail_energy + exp(-length(p - t_pos) * (8.5 + kf * 1.1)) * falloff * 0.28;
        }

        // Main focal pendulum fob / watch medallion + vocal halo.
        let d_bob = length(p - bob);
        let fob_r = 0.115 + 0.018 * sub_bass + 0.015 * vocal;
        let fob_disc = 1.0 - smoothstep(fob_r - aa * 1.5, fob_r + aa * 1.5, d_bob);
        let fob_rim = exp(-pow((d_bob - fob_r) / max(0.016, aa * 1.5), 2.0));
        let fob_inner = exp(-pow((d_bob - fob_r * 0.52) / max(0.014, aa * 1.4), 2.0)) * 0.65;
        let fob_halo = exp(-d_bob * (4.4 - 1.0 * vocal)) * (0.30 + 0.48 * vocal + 0.16 * voice_active);

        // Soft ambient breathing gradient behind the pendulum.
        let bg_glow = exp(-r * 1.7) * (0.06 + 0.05 * breath_wave);

        let bright_col = mix(u.primary_color.rgb, vec3<f32>(0.97, 0.96, 0.92), 0.35 + 0.45 * mono_mode);
        let contrast_scale = 0.48 + 0.65 * contrast_cap;
        rgb = u.accent_color.rgb * (bg_glow + arc_line + turn_glow + trail_energy * contrast_scale);
        rgb = rgb + bright_col * (rod_mask * 0.32 + (fob_disc * 0.38 + fob_rim * 0.72 + fob_inner * 0.35 + fob_halo * 0.55) * contrast_scale);
    } else if (mode < 5.5) {
        // =====================================================================
        // Mode 5: Breathing Mandala (Sacred-Geometry Lotus Synced to Breath)
        // =====================================================================
        let slow_spin = spiral_phase * 0.24 * flow_dir;
        let bloom = 0.32 + 0.34 * breath_wave + 0.07 * sub_bass;

        // Three concentric harmonic petal layers (6, 12, and 18 petals).
        let p1_r = bloom * (0.72 + 0.24 * cos(6.0 * (angle + slow_spin)));
        let p2_r = (bloom * 1.24) * (0.78 + 0.19 * cos(12.0 * (angle - slow_spin * 0.7)));
        let p3_r = (bloom * 1.62) * (0.85 + 0.12 * cos(18.0 * (angle + slow_spin * 0.45)));

        let ring1 = exp(-pow((r - p1_r) / max(0.024, aa * 1.8), 2.0));
        let ring2 = exp(-pow((r - p2_r) / max(0.022, aa * 1.8), 2.0));
        let ring3 = exp(-pow((r - p3_r) / max(0.026, aa * 2.0), 2.0));

        // Soft translucent petal interior fills.
        let fill1 = (1.0 - smoothstep(p1_r - 0.04, p1_r + 0.02, r)) * 0.24;
        let fill2 = (1.0 - smoothstep(p2_r - 0.04, p2_r + 0.02, r)) * 0.14;

        // High-frequency shimmer delicately tracing outer petal rims.
        let shimmer = 0.78 + 0.22 * highs * (0.5 + 0.5 * sin(angle * 18.0 + spiral_phase * 2.0));
        let petal_energy = clamp(ring1 * 0.85 + ring2 * 0.65 * shimmer + ring3 * 0.42 * shimmer, 0.0, 1.15);

        // Warm grounding focal center responding to voice.
        let core_glow = exp(-r * (5.2 - 1.3 * vocal)) * (0.28 + 0.52 * vocal + 0.16 * voice_active);
        let contrast_scale = 0.38 + 0.68 * contrast_cap;

        rgb = u.accent_color.rgb * ((fill1 + fill2) * contrast_scale + ring3 * 0.25 * contrast_scale);
        rgb = rgb + base_tint * (petal_energy * 0.62 * contrast_scale);
        rgb = rgb + mix(u.primary_color.rgb, vec3<f32>(0.97, 0.98, 1.0), 0.42) * (core_glow * contrast_scale);
    } else {
        // =====================================================================
        // Mode 6: Abyssal Drift (OLED-Friendly Low-Luminance Aurora & Starfield)
        // =====================================================================
        // Tranquil dark central event horizon.
        let horizon_mask = smoothstep(0.10, 0.34, r);
        let horizon_rim = exp(-pow((r - (0.20 + 0.04 * breath_wave + 0.03 * sub_bass)) / 0.045, 2.0));

        // Misty concentric aurora bands drifting gently inward (or outward).
        let aurora_wave = 0.5 + 0.5 * sin(r * 9.5 + spiral_phase * 1.1 * flow_dir + 0.55 * sin(angle * 3.0 - spiral_phase * 0.3));
        let aurora_mist = aurora_wave * horizon_mask * exp(-r * 1.15) * (0.16 + 0.26 * contrast_cap + 0.12 * sub_bass);

        // Three soft-bokeh radial star/dust shells drifting smoothly toward the horizon.
        var star_glow: f32 = 0.0;
        for (var layer: i32 = 0; layer < 3; layer = layer + 1) {
            let lf = f32(layer);
            let radial_speed = (0.45 + 0.22 * lf) * spiral_phase * flow_dir;
            let ring_coord = r * (5.5 + 2.5 * lf) + radial_speed;
            let ring_id = floor(ring_coord);
            let ring_f = fract(ring_coord) - 0.5;

            let sectors = 12.0 + 6.0 * lf;
            let ang_shift = (angle + 3.14159265 + stereo_pan * 0.25 + lf * 0.4) / 6.2831853 * sectors;
            let sec_id = floor(ang_shift);
            let sec_f = fract(ang_shift) - 0.5;

            let rnd = hash21(vec2<f32>(sec_id + lf * 31.7, ring_id + lf * 17.3));
            let jitter = vec2<f32>(rnd - 0.5, fract(rnd * 13.7) - 0.5) * 0.45;
            let d_cell = length(vec2<f32>(sec_f, ring_f) - jitter);
            let twinkle = 0.55 + 0.45 * sin(u.time_and_mode.x * 1.2 + rnd * 6.2831853);
            let dot_b = exp(-d_cell * d_cell * (32.0 - 8.0 * highs)) * twinkle * step(0.45, rnd);
            star_glow = star_glow + dot_b * (0.28 + 0.16 * highs) * horizon_mask;
        }

        let vocal_halo = horizon_rim * (0.22 + 0.44 * vocal + 0.14 * voice_active) * (0.40 + 0.55 * contrast_cap);

        rgb = u.accent_color.rgb * (aurora_mist * 0.72)
            + base_tint * (aurora_mist * 0.55 + vocal_halo)
            + mix(u.primary_color.rgb, vec3<f32>(0.92, 0.96, 1.0), 0.55) * (star_glow * (0.35 + 0.45 * contrast_cap));
        // Keep Abyssal Drift intentionally deep and OLED-friendly.
        rgb = rgb * 0.78;
    }

    // Keep final emissive level comfortable, prevent VR glare, and reach true #000000 on SleepFadeOut.
    rgb = clamp(rgb * edge_fade * lum, vec3<f32>(0.0), vec3<f32>(0.92));

    return vec4<f32>(rgb, 1.0);
}
