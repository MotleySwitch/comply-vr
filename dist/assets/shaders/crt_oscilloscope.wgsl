// Clinical CRT Oscilloscope & Stereo Lissajous Visualizer
// Renders live 128-point stereo audio waveforms from `AudioTelemetry` onto a curved phosphor screen.

#import bevy_pbr::forward_io::VertexOutput

struct CrtOscilloscopeUniform {
    phosphor_color: vec4<f32>,
    accent_color: vec4<f32>,
    // x = elapsed_secs, y = clamped_contrast_amp, z = clamped_pulse_hz, w = depth_intensity
    time_and_safety: vec4<f32>,
    // x = sub_bass, y = bass, z = vocal_energy, w = highs
    audio_bands: vec4<f32>,
    // x = rms_total, y = voice_active (0/1), z = stereo_pan (-1..1), w = stereo_correlation
    audio_meta: vec4<f32>,
    // 64 vec4s packing 128 stereo pairs: xy = sample[2i] (L, R), zw = sample[2i+1] (L, R)
    waveform_lr: array<vec4<f32>, 64>,
}

@group(#{MATERIAL_BIND_GROUP}) @binding(0) var<uniform> u: CrtOscilloscopeUniform;

fn fetch_stereo_sample(index: u32) -> vec2<f32> {
    let clamped = min(index, 127u);
    let pack = u.waveform_lr[clamped >> 1u];
    if ((clamped & 1u) == 0u) {
        return pack.xy;
    } else {
        return pack.zw;
    }
}

@fragment
fn fragment(in: VertexOutput) -> @location(0) vec4<f32> {
    // Gentle CRT barrel curvature on UV coordinates.
    let raw_p = (in.uv - vec2<f32>(0.5, 0.5)) * 2.0;
    let r2 = dot(raw_p, raw_p);
    let p = raw_p * (1.0 + 0.08 * r2);

    let lum = clamp(u.phosphor_color.a, 0.0, 1.0);
    // Dark clinical CRT bezel mask outside curved screen bounds (fades to true #000000 on SleepFade).
    if (abs(p.x) > 1.0 || abs(p.y) > 1.0) {
        return vec4<f32>(vec3<f32>(0.015, 0.02, 0.025) * lum, 1.0);
    }

    let contrast_cap = clamp(u.time_and_safety.y, 0.05, 0.75);
    let bass = u.audio_bands.y;
    let vocal = u.audio_bands.z;
    let voice_active = u.audio_meta.y;

    // 1. Subtle calibrated clinical reticle grid & concentric target rings.
    let grid_x = smoothstep(0.96, 1.0, abs(cos(p.x * 3.1415926 * 4.0)));
    let grid_y = smoothstep(0.96, 1.0, abs(cos(p.y * 3.1415926 * 4.0)));
    let axis = max(exp(-abs(p.x) * 90.0), exp(-abs(p.y) * 90.0)) * 0.25;
    let reticle = clamp((max(grid_x, grid_y) * 0.14 + axis), 0.0, 0.30);

    let radius = length(p);
    let target_ring = exp(-pow((radius - (0.55 + 0.05 * bass)) / 0.012, 2.0)) * (0.20 + 0.25 * vocal);

    // 2. Horizontal stereo phosphor oscilloscope trace across X.
    let sample_f = clamp((p.x * 0.5 + 0.5) * 127.0, 0.0, 127.0);
    let idx0 = u32(floor(sample_f));
    let idx1 = min(idx0 + 1u, 127u);
    let frac = fract(sample_f);

    let s0 = fetch_stereo_sample(idx0);
    let s1 = fetch_stereo_sample(idx1);
    let lr = mix(s0, s1, frac);

    let gain = 0.62;
    let dist_l = abs(p.y - lr.x * gain);
    let dist_r = abs(p.y - lr.y * gain);
    let beam_l = exp(-dist_l * 34.0);
    let beam_r = exp(-dist_r * 34.0);

    // 3. Central stereo Lissajous figure: plots (L, R) phase orbit across 32 strided points.
    // Early-skip outer bezel pixels beyond max Lissajous reach (`0.68 + glow`) to save ~40% ALU.
    var lissa_glow = 0.0;
    if (abs(p.x) <= 0.85 && abs(p.y) <= 0.85) {
        var min_lissa_sq: f32 = 10.0;
        for (var i: u32 = 0u; i < 32u; i = i + 1u) {
            let sample_lr = fetch_stereo_sample(i * 4u);
            let lissa_pt = sample_lr * 0.68;
            let diff = p - lissa_pt;
            min_lissa_sq = min(min_lissa_sq, dot(diff, diff));
        }
        lissa_glow = exp(-sqrt(min_lissa_sq) * 24.0) * (0.55 + 0.45 * voice_active);
    }

    // 4. Subtle phosphor scanlines & soft CRT corner vignette.
    let scanline = 0.90 + 0.10 * sin(in.uv.y * 280.0 * 3.1415926);
    let vignette = 1.0 - smoothstep(0.65, 1.32, length(raw_p));

    // Combine phosphor channels cleanly within safety contrast bounds.
    let bg = vec3<f32>(0.012, 0.025, 0.028);
    let trace_rgb = u.phosphor_color.rgb * (beam_l * 0.70 + target_ring)
        + u.accent_color.rgb * (beam_r * 0.60 + lissa_glow * 0.85)
        + u.phosphor_color.rgb * reticle * 0.45;

    let intensity_scale = 0.45 + 0.70 * contrast_cap;
    let rgb = clamp((bg + trace_rgb * intensity_scale) * scanline * vignette * lum, vec3<f32>(0.0), vec3<f32>(0.90));

    return vec4<f32>(rgb, 1.0);
}
