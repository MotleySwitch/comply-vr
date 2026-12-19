// Mandatory Photosensitivity Epilepsy (PSE) Temporal Luminance Limiter
// Two-pass fullscreen post-process operating on a 16x16 regional luminance history grid:
//   Pass 1 (`downsample_and_update_history`): 4x4 sub-grid downsample per cell + temporal clamp.
//   Pass 2 (`apply_pse_limiter`): bilinearly samples damped regional luminance & scales output.

struct PseVertexOutput {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
}

struct PseLimiterUniform {
    /// Maximum allowed relative luminance delta for this frame (`max_delta_per_sec * dt`).
    max_delta_per_frame: f32,
    /// Exponential moving average smoothing factor (`1 - exp(-dt / tau)`).
    ema_alpha: f32,
    /// `> 0.5` bypasses temporal damping (e.g. static EmergencySafeRoom).
    bypass: f32,
    /// Active safety tier contrast ceiling (`0.0..=1.0`).
    max_contrast_swing: f32,
}

@group(0) @binding(0) var scene_texture: texture_2d<f32>;
@group(0) @binding(1) var scene_sampler: sampler;
@group(0) @binding(2) var history_texture: texture_2d<f32>;
@group(0) @binding(3) var<uniform> params: PseLimiterUniform;

/// Self-contained fullscreen triangle vertex shader (no external #import required).
@vertex
fn vertex_fullscreen(@builtin(vertex_index) vertex_index: u32) -> PseVertexOutput {
    let uv = vec2<f32>(
        f32((vertex_index << 1u) & 2u),
        f32(vertex_index & 2u),
    );
    var out: PseVertexOutput;
    out.position = vec4<f32>(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0, 0.0, 1.0);
    out.uv = uv;
    return out;
}

fn relative_luminance(rgb: vec3<f32>) -> f32 {
    return dot(clamp(rgb, vec3<f32>(0.0), vec3<f32>(1.0)), vec3<f32>(0.2126, 0.7152, 0.0722));
}

/// Pass 1: Renders into a 16x16 `Rgba16Float` history target.
/// Output channels:
///   R = temporally damped safe regional luminance
///   G = 1.0 (marks history initialized)
///   B = raw current-frame regional luminance
///   A = 1.0
@fragment
fn downsample_and_update_history(in: PseVertexOutput) -> @location(0) vec4<f32> {
    let cell_size = 1.0 / 16.0;
    let cell_origin = floor(in.uv * 16.0) * cell_size;

    // 4x4 bilinear tap grid inside this 1/16 x 1/16 viewport cell.
    var luma_sum: f32 = 0.0;
    for (var y: u32 = 0u; y < 4u; y = y + 1u) {
        for (var x: u32 = 0u; x < 4u; x = x + 1u) {
            let offset = vec2<f32>((f32(x) + 0.5) * 0.25, (f32(y) + 0.5) * 0.25) * cell_size;
            let sample_uv = clamp(cell_origin + offset, vec2<f32>(0.001), vec2<f32>(0.999));
            let rgb = textureSample(scene_texture, scene_sampler, sample_uv).rgb;
            luma_sum = luma_sum + relative_luminance(rgb);
        }
    }
    let curr_luma = clamp(luma_sum / 16.0, 0.0, 1.0);

    let prev = textureSample(history_texture, scene_sampler, in.uv);
    let initialized = prev.g > 0.5;

    var damped_luma: f32 = curr_luma;
    if (initialized && params.bypass < 0.5) {
        let prev_luma = clamp(prev.r, 0.0, 1.0);
        let raw_delta = curr_luma - prev_luma;
        let max_step = max(params.max_delta_per_frame, 0.0005);
        let clamped_delta = clamp(raw_delta, -max_step, max_step);

        let ema_luma = mix(prev_luma, curr_luma, clamp(params.ema_alpha, 0.001, 1.0));
        let ema_delta = ema_luma - prev_luma;

        // Pick whichever change has smaller magnitude for guaranteed strobe attenuation.
        let safe_delta = select(ema_delta, clamped_delta, abs(clamped_delta) < abs(ema_delta));
        damped_luma = clamp(prev_luma + safe_delta, 0.0, 1.0);
    }

    return vec4<f32>(damped_luma, 1.0, curr_luma, 1.0);
}

/// Pass 2: Fullscreen post-process applying temporally damped regional luminance to the scene.
@fragment
fn apply_pse_limiter(in: PseVertexOutput) -> @location(0) vec4<f32> {
    let color = textureSample(scene_texture, scene_sampler, in.uv);
    if (params.bypass > 0.5) {
        return color;
    }

    let hist = textureSample(history_texture, scene_sampler, in.uv);
    let damped_luma = clamp(hist.r, 0.0, 1.0);
    let raw_luma = clamp(hist.b, 0.0, 1.0);
    let diff = damped_luma - raw_luma;

    if (abs(diff) <= 0.001) {
        return color;
    }

    var out_rgb = color.rgb;
    if (diff < 0.0) {
        // Attenuate bright flash multiplicatively to preserve hue ratios cleanly.
        let scale = clamp(damped_luma / max(raw_luma, 0.001), 0.0, 1.0);
        out_rgb = color.rgb * scale;
    } else {
        // Gently cushion sudden dark drop-outs to prevent black-to-white square flashing.
        out_rgb = clamp(color.rgb + vec3<f32>(diff), vec3<f32>(0.0), vec3<f32>(1.0));
    }

    return vec4<f32>(out_rgb, color.a);
}
