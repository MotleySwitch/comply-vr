// GPU NV12 -> BT.709 RGB Video Decoder Shader with Stereo Eye Selection (FEAT-11 / FEAT-12)
// Samples tightly packed Y (R8Unorm) and interleaved UV (Rg8Unorm) textures directly on the GPU.
// Supports Mono, Side-by-Side (SBS), and Top-Bottom (TB) stereo eye UV routing with seam clamping.
// Downstream output passes through Bevy tonemapping and the mandatory `pse_limiter.wgsl` post-process.

#import bevy_pbr::forward_io::VertexOutput

struct YuvVideoUniform {
    // xy = additional UV offset, zw = additional UV scale (defaults to 0, 0, 1, 1).
    uv_rect: vec4<f32>,
    // x = color_range (0.0 = Limited BT.709 [16..235/240], 1.0 = Full BT.709 [0..255])
    // y = has_frame (0.0 = idle dark slate, 1.0 = active decoded frame)
    // z = output_linear (1.0 = convert sRGB -> linear for Bevy PBR pipeline, 0.0 = raw sRGB)
    // w = brightness_scale (default 1.0)
    params: vec4<f32>,
    // x = stereo_layout (0.0 = Mono, 1.0 = Side-by-Side, 2.0 = Top-Bottom)
    // y = eye_index (0.0 = Left eye, 1.0 = Right eye)
    // z = swap_eyes (0.0 = Normal L/R or T/B, 1.0 = Swapped R/L or B/T)
    // w = rgba_mode (0.0 = NV12 Y+UV BT.709 planes, 1.0 = direct RGBA sRGB sampled via y_texture)
    stereo_params: vec4<f32>,
}

@group(#{MATERIAL_BIND_GROUP}) @binding(0) var<uniform> u: YuvVideoUniform;
@group(#{MATERIAL_BIND_GROUP}) @binding(1) var y_texture: texture_2d<f32>;
@group(#{MATERIAL_BIND_GROUP}) @binding(2) var y_sampler: sampler;
@group(#{MATERIAL_BIND_GROUP}) @binding(3) var uv_texture: texture_2d<f32>;
@group(#{MATERIAL_BIND_GROUP}) @binding(4) var uv_sampler: sampler;

fn select_stereo_uv(uv: vec2<f32>, stereo_layout: f32, eye_index: f32, swap_eyes: f32) -> vec2<f32> {
    let clamped = clamp(uv, vec2<f32>(0.0), vec2<f32>(1.0));
    let effective_eye = select(eye_index, 1.0 - eye_index, swap_eyes >= 0.5);

    if (stereo_layout < 0.5) {
        // Mono (full frame)
        return clamped;
    } else if (stereo_layout < 1.5) {
        // Side-by-Side (SBS): inset slightly to prevent bilinear filtering bleed across the eye seam.
        let half_u = clamp(clamped.x, 0.001, 0.999) * 0.5;
        return vec2<f32>(effective_eye * 0.5 + half_u, clamped.y);
    } else {
        // Top-Bottom (TB): inset slightly to prevent bilinear filtering bleed across the eye seam.
        let half_v = clamp(clamped.y, 0.001, 0.999) * 0.5;
        return vec2<f32>(clamped.x, effective_eye * 0.5 + half_v);
    }
}

fn nv12_to_bt709_srgb(y_raw: f32, uv_raw: vec2<f32>, full_range: f32) -> vec3<f32> {
    var y: f32;
    var cb: f32;
    var cr: f32;

    if (full_range >= 0.5) {
        y = clamp(y_raw, 0.0, 1.0);
        cb = uv_raw.x - (128.0 / 255.0);
        cr = uv_raw.y - (128.0 / 255.0);
    } else {
        y = clamp((y_raw - (16.0 / 255.0)) * (255.0 / 219.0), 0.0, 1.0);
        cb = (uv_raw.x - (128.0 / 255.0)) * (255.0 / 224.0);
        cr = (uv_raw.y - (128.0 / 255.0)) * (255.0 / 224.0);
    }

    // ITU-R BT.709 (Kr = 0.2126, Kb = 0.0722)
    let r = y + 1.5748 * cr;
    let g = y - 0.18732427 * cb - 0.46812427 * cr;
    let b = y + 1.8556 * cb;
    return clamp(vec3<f32>(r, g, b), vec3<f32>(0.0), vec3<f32>(1.0));
}

fn srgb_channel_to_linear(c: f32) -> f32 {
    if (c <= 0.04045) {
        return c / 12.92;
    }
    return pow((c + 0.055) / 1.055, 2.4);
}

fn srgb_to_linear(rgb: vec3<f32>) -> vec3<f32> {
    return vec3<f32>(
        srgb_channel_to_linear(rgb.r),
        srgb_channel_to_linear(rgb.g),
        srgb_channel_to_linear(rgb.b),
    );
}

@fragment
fn fragment(in: VertexOutput) -> @location(0) vec4<f32> {
    let has_frame = u.params.y;
    if (has_frame < 0.5) {
        // Calm dark slate before first decoded NV12 frame arrives (fades cleanly to #000000 on SleepFade).
        let bri = clamp(u.params.w, 0.0, 1.0);
        return vec4<f32>(vec3<f32>(0.018, 0.022, 0.028) * bri, 1.0);
    }

    let base_uv = clamp(u.uv_rect.xy + in.uv * u.uv_rect.zw, vec2<f32>(0.0), vec2<f32>(1.0));
    let sample_uv = select_stereo_uv(
        base_uv,
        u.stereo_params.x,
        u.stereo_params.y,
        u.stereo_params.z,
    );

    var srgb: vec3<f32>;
    if (u.stereo_params.w >= 0.5) {
        srgb = textureSample(y_texture, y_sampler, sample_uv).rgb;
    } else {
        let y_raw = textureSample(y_texture, y_sampler, sample_uv).r;
        let uv_raw = textureSample(uv_texture, uv_sampler, sample_uv).rg;
        srgb = nv12_to_bt709_srgb(y_raw, uv_raw, u.params.x);
    }
    let color = select(srgb, srgb_to_linear(srgb), u.params.z >= 0.5);
    let brightness = max(u.params.w, 0.0);

    return vec4<f32>(color * brightness, 1.0);
}
