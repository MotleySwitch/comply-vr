use std::path::Path;

use crate::MediaKind;
use crate::video_frame::{Nv12Frame, VideoColorRange};

/// Number of perimeter edge zones sampled per video frame for ambient chamber lighting.
pub const BORDER_LIGHT_ZONE_COUNT: usize = 8;

/// Geometric screen / dome projection mode for video playback.
#[derive(Debug, Clone, Copy, Eq, PartialEq, Hash, Default)]
pub enum VideoProjectionMode {
    /// Planar 2D cinema screen at comfortable convergence distance.
    Flat,
    /// Concave curved cinema monolith screen wrapping gently into peripheral vision (default).
    #[default]
    CurvedMonolith,
    /// Closer wraparound optical visor (`1.8m` convergence) framing the viewer's gaze.
    OpticalVisor,
    /// 180° inward-facing VR hemisphere centered on the user's eye origin.
    Dome180,
    /// 360° inward-facing equirectangular sphere centered on the user's eye origin.
    Dome360,
}

impl VideoProjectionMode {
    pub const fn next(self) -> Self {
        match self {
            Self::CurvedMonolith => Self::Flat,
            Self::Flat => Self::OpticalVisor,
            Self::OpticalVisor => Self::Dome180,
            Self::Dome180 => Self::Dome360,
            Self::Dome360 => Self::CurvedMonolith,
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Flat => "Flat Cinema Screen",
            Self::CurvedMonolith => "Curved Monolith",
            Self::OpticalVisor => "Close Optical Visor",
            Self::Dome180 => "180 deg VR Hemisphere",
            Self::Dome360 => "360 deg Equirectangular Dome",
        }
    }

    pub const fn is_dome(self) -> bool {
        matches!(self, Self::Dome180 | Self::Dome360)
    }
}

/// Stereoscopic frame packing layout for GPU left/right eye UV selection.
#[derive(Debug, Clone, Copy, Eq, PartialEq, Hash, Default)]
pub enum VideoStereoLayout {
    #[default]
    Mono,
    /// Left eye in left half (`u: 0..0.5`), right eye in right half (`u: 0.5..1.0`).
    SideBySide,
    /// Left eye in top half (`v: 0..0.5`), right eye in bottom half (`v: 0.5..1.0`).
    TopBottom,
}

impl VideoStereoLayout {
    pub const fn next(self) -> Self {
        match self {
            Self::Mono => Self::SideBySide,
            Self::SideBySide => Self::TopBottom,
            Self::TopBottom => Self::Mono,
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Mono => "Mono (2D)",
            Self::SideBySide => "Stereo SBS (Left/Right)",
            Self::TopBottom => "Stereo TB (Top/Bottom)",
        }
    }

    pub const fn as_shader_flag(self) -> f32 {
        match self {
            Self::Mono => 0.0,
            Self::SideBySide => 1.0,
            Self::TopBottom => 2.0,
        }
    }

    pub const fn is_stereo(self) -> bool {
        !matches!(self, Self::Mono)
    }
}

/// Combined projection geometry and stereoscopic packing specification.
#[derive(Debug, Clone, Copy, Eq, PartialEq, Hash, Default)]
pub struct VideoProjectionSpec {
    pub projection: VideoProjectionMode,
    pub stereo: VideoStereoLayout,
    /// Swaps Left/Right eye halves (e.g., for `_RL` or `_BT` encoded videos).
    pub swap_eyes: bool,
}

impl VideoProjectionSpec {
    /// Computes the effective per-eye display aspect ratio for flat/curved screens.
    pub fn display_aspect_ratio(&self, frame_width: u32, frame_height: u32) -> f32 {
        if frame_width == 0 || frame_height == 0 {
            return 16.0 / 9.0;
        }
        let raw = frame_width as f32 / frame_height as f32;
        let adjusted = match self.stereo {
            VideoStereoLayout::Mono => raw,
            // Full-SBS (e.g. 3840x1080) has raw aspect >= 2.6 -> halve width to recover 16:9 per eye.
            // Half-SBS (e.g. 1920x1080) already stores anamorphic halves in a 16:9 container.
            VideoStereoLayout::SideBySide => {
                if raw >= 2.6 {
                    raw * 0.5
                } else {
                    raw
                }
            }
            // Full-TB (e.g. 1920x2160) has raw aspect <= 1.1 -> double aspect to recover 16:9 per eye.
            VideoStereoLayout::TopBottom => {
                if raw <= 1.1 {
                    raw * 2.0
                } else {
                    raw
                }
            }
        };
        adjusted.clamp(0.75, 2.8)
    }

    /// Maps a video projection spec into the coarse [`MediaKind`] classification.
    pub const fn to_media_kind(self) -> MediaKind {
        match (self.projection, self.stereo) {
            (VideoProjectionMode::Dome180, VideoStereoLayout::TopBottom) => MediaKind::Vr180Tb,
            (VideoProjectionMode::Dome180, _) => MediaKind::Vr180Sbs,
            (VideoProjectionMode::Dome360, VideoStereoLayout::SideBySide) => MediaKind::Vr360Sbs,
            (VideoProjectionMode::Dome360, VideoStereoLayout::TopBottom) => MediaKind::Vr360Tb,
            (VideoProjectionMode::Dome360, VideoStereoLayout::Mono) => MediaKind::Vr360Mono,
            _ => MediaKind::FlatVideo,
        }
    }
}

/// Auto-detects video projection mode and stereo packing from common VR filename conventions
/// such as `_180_SBS`, `_360_TB`, `_VR180_LR`, `_360`, `_OU`, `_HSBS`, `_VISOR`, `_FLAT`.
pub fn detect_video_projection_from_path(path: &Path) -> VideoProjectionSpec {
    let stem = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();

    let tokens: Vec<&str> = stem
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|t| !t.is_empty())
        .collect();

    let mut projection: Option<VideoProjectionMode> = None;
    let mut stereo: Option<VideoStereoLayout> = None;
    let mut swap_eyes = false;

    for token in &tokens {
        match *token {
            "180" | "vr180" | "180x180" | "mkx200" | "fisheye180" | "dome180" => {
                projection = Some(VideoProjectionMode::Dome180);
            }
            "360" | "vr360" | "360x180" | "equirect" | "equirectangular" | "sphere"
            | "dome360" => {
                projection = Some(VideoProjectionMode::Dome360);
            }
            "visor" => {
                projection = Some(VideoProjectionMode::OpticalVisor);
            }
            "flat" | "2d" => {
                projection = Some(VideoProjectionMode::Flat);
            }
            "curved" | "monolith" => {
                projection = Some(VideoProjectionMode::CurvedMonolith);
            }
            "sbs" | "hsbs" | "fsbs" | "3dh" | "lr" | "sidebyside" => {
                stereo = Some(VideoStereoLayout::SideBySide);
                swap_eyes = false;
            }
            "rl" | "sbsrl" => {
                stereo = Some(VideoStereoLayout::SideBySide);
                swap_eyes = true;
            }
            "tb" | "htb" | "ftb" | "ou" | "hou" | "ab" | "3dv" | "topbottom" | "overunder" => {
                stereo = Some(VideoStereoLayout::TopBottom);
                swap_eyes = false;
            }
            "bt" | "uo" | "tbbt" => {
                stereo = Some(VideoStereoLayout::TopBottom);
                swap_eyes = true;
            }
            "mono" => {
                stereo = Some(VideoStereoLayout::Mono);
            }
            // Combined compact tokens like `180sbs`, `360tb`, `360sbs`, `180tb`.
            "180sbs" | "180lr" | "vr180sbs" => {
                projection = Some(VideoProjectionMode::Dome180);
                stereo = Some(VideoStereoLayout::SideBySide);
            }
            "180tb" | "180ou" | "vr180tb" => {
                projection = Some(VideoProjectionMode::Dome180);
                stereo = Some(VideoStereoLayout::TopBottom);
            }
            "360sbs" | "360lr" | "vr360sbs" => {
                projection = Some(VideoProjectionMode::Dome360);
                stereo = Some(VideoStereoLayout::SideBySide);
            }
            "360tb" | "360ou" | "vr360tb" => {
                projection = Some(VideoProjectionMode::Dome360);
                stereo = Some(VideoStereoLayout::TopBottom);
            }
            _ => {}
        }
    }

    let resolved_projection = projection.unwrap_or(VideoProjectionMode::CurvedMonolith);
    // Conventional VR180 files without an explicit mono tag are almost universally SBS.
    let resolved_stereo = stereo.unwrap_or(match resolved_projection {
        VideoProjectionMode::Dome180 => VideoStereoLayout::SideBySide,
        _ => VideoStereoLayout::Mono,
    });

    VideoProjectionSpec {
        projection: resolved_projection,
        stereo: resolved_stereo,
        swap_eyes,
    }
}

/// The 8 perimeter zones around the decoded video frame used to drive ambient chamber lights.
#[derive(Debug, Clone, Copy, Eq, PartialEq, Hash)]
#[repr(usize)]
pub enum BorderLightZone {
    TopLeft = 0,
    TopCenter = 1,
    TopRight = 2,
    RightCenter = 3,
    BottomRight = 4,
    BottomCenter = 5,
    BottomLeft = 6,
    LeftCenter = 7,
}

impl BorderLightZone {
    pub const ALL: [Self; BORDER_LIGHT_ZONE_COUNT] = [
        Self::TopLeft,
        Self::TopCenter,
        Self::TopRight,
        Self::RightCenter,
        Self::BottomRight,
        Self::BottomCenter,
        Self::BottomLeft,
        Self::LeftCenter,
    ];

    pub const fn index(self) -> usize {
        self as usize
    }
}

/// Sampled 8-zone sRGB border colors extracted from a decoded [`Nv12Frame`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct VideoBorderPalette {
    pub zones_srgb: [[f32; 3]; BORDER_LIGHT_ZONE_COUNT],
    pub dominant_srgb: [f32; 3],
}

impl Default for VideoBorderPalette {
    fn default() -> Self {
        Self {
            zones_srgb: [[0.06, 0.10, 0.14]; BORDER_LIGHT_ZONE_COUNT],
            dominant_srgb: [0.06, 0.10, 0.14],
        }
    }
}

impl VideoBorderPalette {
    pub const fn zone(&self, zone: BorderLightZone) -> [f32; 3] {
        self.zones_srgb[zone.index()]
    }
}

#[inline]
fn nv12_pixel_to_bt709_srgb(
    frame: &Nv12Frame,
    x: usize,
    y: usize,
) -> [f32; 3] {
    let w = frame.width as usize;
    let h = frame.height as usize;
    let px = x.min(w.saturating_sub(1));
    let py = y.min(h.saturating_sub(1));

    let y_raw = frame.y_plane.get(py * w + px).copied().unwrap_or(16) as f32 / 255.0;
    let uv_w = (w / 2).max(1);
    let uv_idx = (py / 2) * (uv_w * 2) + (px / 2) * 2;
    let u_raw = frame.uv_plane.get(uv_idx).copied().unwrap_or(128) as f32 / 255.0;
    let v_raw = frame.uv_plane.get(uv_idx + 1).copied().unwrap_or(128) as f32 / 255.0;

    let (yv, cb, cr) = match frame.color_range {
        VideoColorRange::LimitedBt709 => (
            ((y_raw - 16.0 / 255.0) * (255.0 / 219.0)).clamp(0.0, 1.0),
            (u_raw - 128.0 / 255.0) * (255.0 / 224.0),
            (v_raw - 128.0 / 255.0) * (255.0 / 224.0),
        ),
        VideoColorRange::FullBt709 => (
            y_raw.clamp(0.0, 1.0),
            u_raw - 128.0 / 255.0,
            v_raw - 128.0 / 255.0,
        ),
    };

    let r = (yv + 1.5748 * cr).clamp(0.0, 1.0);
    let g = (yv - 0.18732427 * cb - 0.46812427 * cr).clamp(0.0, 1.0);
    let b = (yv + 1.8556 * cb).clamp(0.0, 1.0);
    [r, g, b]
}

/// Lightweight 8-zone border-color sampler parameterized over pixel lookup (`NV12` or `RGBA`).
fn sample_border_palette_with<F>(
    width: u32,
    height: u32,
    stereo: VideoStereoLayout,
    pixel_rgb: F,
) -> VideoBorderPalette
where
    F: Fn(usize, usize) -> [f32; 3],
{
    if width < 2 || height < 2 {
        return VideoBorderPalette::default();
    }

    let eye_w = match stereo {
        VideoStereoLayout::SideBySide => (width / 2).max(2) as usize,
        _ => width as usize,
    };
    let eye_h = match stereo {
        VideoStereoLayout::TopBottom => (height / 2).max(2) as usize,
        _ => height as usize,
    };

    // Normalized `(u_min, u_max, v_min, v_max)` boxes for the 8 perimeter strips.
    const ZONE_BOXES: [(f32, f32, f32, f32); BORDER_LIGHT_ZONE_COUNT] = [
        (0.02, 0.33, 0.02, 0.16), // TopLeft
        (0.34, 0.66, 0.02, 0.16), // TopCenter
        (0.67, 0.98, 0.02, 0.16), // TopRight
        (0.84, 0.98, 0.25, 0.75), // RightCenter
        (0.67, 0.98, 0.84, 0.98), // BottomRight
        (0.34, 0.66, 0.84, 0.98), // BottomCenter
        (0.02, 0.33, 0.84, 0.98), // BottomLeft
        (0.02, 0.16, 0.25, 0.75), // LeftCenter
    ];

    const GRID_X: usize = 4;
    const GRID_Y: usize = 4;
    const SAMPLES_PER_ZONE: f32 = (GRID_X * GRID_Y) as f32;

    let mut zones_srgb = [[0.0_f32; 3]; BORDER_LIGHT_ZONE_COUNT];
    let mut dom = [0.0_f32; 3];

    for (idx, &(u0, u1, v0, v1)) in ZONE_BOXES.iter().enumerate() {
        let mut acc = [0.0_f32; 3];
        for gy in 0..GRID_Y {
            let ty = (gy as f32 + 0.5) / GRID_Y as f32;
            let v = v0 + (v1 - v0) * ty;
            let py = ((v * (eye_h - 1) as f32).round() as usize).min(eye_h - 1);

            for gx in 0..GRID_X {
                let tx = (gx as f32 + 0.5) / GRID_X as f32;
                let u = u0 + (u1 - u0) * tx;
                let px = ((u * (eye_w - 1) as f32).round() as usize).min(eye_w - 1);

                let rgb = pixel_rgb(px, py);
                acc[0] += rgb[0];
                acc[1] += rgb[1];
                acc[2] += rgb[2];
            }
        }
        zones_srgb[idx] = [
            acc[0] / SAMPLES_PER_ZONE,
            acc[1] / SAMPLES_PER_ZONE,
            acc[2] / SAMPLES_PER_ZONE,
        ];
        dom[0] += zones_srgb[idx][0];
        dom[1] += zones_srgb[idx][1];
        dom[2] += zones_srgb[idx][2];
    }

    let inv_zones = 1.0 / BORDER_LIGHT_ZONE_COUNT as f32;
    VideoBorderPalette {
        zones_srgb,
        dominant_srgb: [dom[0] * inv_zones, dom[1] * inv_zones, dom[2] * inv_zones],
    }
}

/// Lightweight 8-zone border-color sampler operating directly on packed NV12 planes (`< 10 us` at 4K).
///
/// For stereo layouts (`SideBySide` / `TopBottom`), sampling is scoped to the primary eye region
/// so border colors mirror the actual outer frame edges rather than the center stereo seam.
pub fn sample_nv12_border_palette(
    frame: &Nv12Frame,
    stereo: VideoStereoLayout,
) -> VideoBorderPalette {
    sample_border_palette_with(frame.width, frame.height, stereo, |px, py| {
        nv12_pixel_to_bt709_srgb(frame, px, py)
    })
}

/// Lightweight 8-zone border-color sampler operating on packed 8-bit `RGBA` buffers
/// (used by browser `16x16` offscreen canvas readbacks for Web video playback in `FEAT-49`).
pub fn sample_rgba_border_palette(
    rgba: &[u8],
    width: u32,
    height: u32,
    stereo: VideoStereoLayout,
) -> VideoBorderPalette {
    let required = (width as usize)
        .saturating_mul(height as usize)
        .saturating_mul(4);
    if width < 2 || height < 2 || rgba.len() < required {
        return VideoBorderPalette::default();
    }
    let w = width as usize;
    sample_border_palette_with(width, height, stereo, |px, py| {
        let base = (py * w + px) * 4;
        [
            rgba[base] as f32 / 255.0,
            rgba[base + 1] as f32 / 255.0,
            rgba[base + 2] as f32 / 255.0,
        ]
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_projection_and_stereo_conventions_from_filenames() {
        let sbs180 = detect_video_projection_from_path(Path::new("deep_trance_180_SBS.mp4"));
        assert_eq!(sbs180.projection, VideoProjectionMode::Dome180);
        assert_eq!(sbs180.stereo, VideoStereoLayout::SideBySide);
        assert!(!sbs180.swap_eyes);
        assert_eq!(sbs180.to_media_kind(), MediaKind::Vr180Sbs);

        let tb360 = detect_video_projection_from_path(Path::new("chamber-session_360_TB.mkv"));
        assert_eq!(tb360.projection, VideoProjectionMode::Dome360);
        assert_eq!(tb360.stereo, VideoStereoLayout::TopBottom);
        assert!(!tb360.swap_eyes);
        assert_eq!(tb360.to_media_kind(), MediaKind::Vr360Tb);

        let mono360 = detect_video_projection_from_path(Path::new("nebula_360.webm"));
        assert_eq!(mono360.projection, VideoProjectionMode::Dome360);
        assert_eq!(mono360.stereo, VideoStereoLayout::Mono);
        assert_eq!(mono360.to_media_kind(), MediaKind::Vr360Mono);

        let swapped = detect_video_projection_from_path(Path::new("clip_VR180_RL.mp4"));
        assert_eq!(swapped.projection, VideoProjectionMode::Dome180);
        assert_eq!(swapped.stereo, VideoStereoLayout::SideBySide);
        assert!(swapped.swap_eyes);

        let visor = detect_video_projection_from_path(Path::new("hypno_visor_loop.mov"));
        assert_eq!(visor.projection, VideoProjectionMode::OpticalVisor);
        assert_eq!(visor.stereo, VideoStereoLayout::Mono);

        let default_flat = detect_video_projection_from_path(Path::new("relaxing_spiral.mp4"));
        assert_eq!(default_flat.projection, VideoProjectionMode::CurvedMonolith);
        assert_eq!(default_flat.stereo, VideoStereoLayout::Mono);
        assert_eq!(default_flat.to_media_kind(), MediaKind::FlatVideo);
    }

    #[test]
    fn computes_correct_aspect_ratios_for_mono_full_sbs_half_sbs_and_tb() {
        let mono = VideoProjectionSpec {
            projection: VideoProjectionMode::Flat,
            stereo: VideoStereoLayout::Mono,
            swap_eyes: false,
        };
        assert!((mono.display_aspect_ratio(1920, 1080) - (16.0 / 9.0)).abs() < 0.01);
        assert!((mono.display_aspect_ratio(2560, 1080) - (2560.0 / 1080.0)).abs() < 0.01);

        let sbs = VideoProjectionSpec {
            projection: VideoProjectionMode::Flat,
            stereo: VideoStereoLayout::SideBySide,
            swap_eyes: false,
        };
        // Full-SBS 3840x1080 -> 16:9 per eye
        assert!((sbs.display_aspect_ratio(3840, 1080) - (16.0 / 9.0)).abs() < 0.01);
        // Half-SBS 1920x1080 -> 16:9 per eye
        assert!((sbs.display_aspect_ratio(1920, 1080) - (16.0 / 9.0)).abs() < 0.01);

        let tb = VideoProjectionSpec {
            projection: VideoProjectionMode::Flat,
            stereo: VideoStereoLayout::TopBottom,
            swap_eyes: false,
        };
        // Full-TB 1920x2160 -> 16:9 per eye
        assert!((tb.display_aspect_ratio(1920, 2160) - (16.0 / 9.0)).abs() < 0.01);
    }

    #[test]
    fn samples_8zone_border_colors_accurately_including_sbs_eye_scope() {
        // Construct a 64x32 NV12 frame where left half (x < 32) is pure Red and right half (x >= 32) is pure Blue.
        let red_frame = Nv12Frame::solid_rgb_bt709(
            64,
            32,
            [255, 0, 0],
            VideoColorRange::LimitedBt709,
            0.0,
            1,
        );
        let blue_frame = Nv12Frame::solid_rgb_bt709(
            64,
            32,
            [0, 0, 255],
            VideoColorRange::LimitedBt709,
            0.0,
            1,
        );

        let mut split = red_frame.clone();
        for y in 0..32usize {
            for x in 32..64usize {
                split.y_plane[y * 64 + x] = blue_frame.y_plane[y * 64 + x];
            }
        }
        for y in 0..16usize {
            for x in 16..32usize {
                let idx = y * 64 + x * 2;
                split.uv_plane[idx] = blue_frame.uv_plane[idx];
                split.uv_plane[idx + 1] = blue_frame.uv_plane[idx + 1];
            }
        }

        // In Mono mode: LeftCenter is Red, RightCenter is Blue.
        let mono_palette = sample_nv12_border_palette(&split, VideoStereoLayout::Mono);
        let left_c = mono_palette.zone(BorderLightZone::LeftCenter);
        let right_c = mono_palette.zone(BorderLightZone::RightCenter);
        assert!(left_c[0] > 0.9 && left_c[2] < 0.1, "expected red left zone, got {left_c:?}");
        assert!(right_c[2] > 0.9 && right_c[0] < 0.1, "expected blue right zone, got {right_c:?}");

        // In SideBySide mode: sampling scopes strictly to primary left eye (x < 32), so BOTH edges are Red!
        let sbs_palette = sample_nv12_border_palette(&split, VideoStereoLayout::SideBySide);
        let sbs_right = sbs_palette.zone(BorderLightZone::RightCenter);
        assert!(
            sbs_right[0] > 0.9 && sbs_right[2] < 0.1,
            "SBS border sampler should stay within primary eye half, got {sbs_right:?}"
        );
    }

    #[test]
    fn samples_8zone_rgba_border_colors_including_sbs_and_tb_eye_scope() {
        // 16x16 RGBA frame: left top quadrant Red, right top Blue, bottom Green.
        let mut rgba = vec![0u8; 16 * 16 * 4];
        for y in 0..16usize {
            for x in 0..16usize {
                let idx = (y * 16 + x) * 4;
                let pixel = if y >= 8 {
                    [0, 255, 0, 255]
                } else if x < 8 {
                    [255, 0, 0, 255]
                } else {
                    [0, 0, 255, 255]
                };
                rgba[idx..idx + 4].copy_from_slice(&pixel);
            }
        }

        let mono = sample_rgba_border_palette(&rgba, 16, 16, VideoStereoLayout::Mono);
        assert!(mono.zone(BorderLightZone::TopLeft)[0] > 0.9);
        assert!(mono.zone(BorderLightZone::TopRight)[2] > 0.9);
        assert!(mono.zone(BorderLightZone::BottomCenter)[1] > 0.9);

        // SBS crops horizontally to left half -> TopRight must read Red instead of Blue.
        let sbs = sample_rgba_border_palette(&rgba, 16, 16, VideoStereoLayout::SideBySide);
        assert!(sbs.zone(BorderLightZone::TopRight)[0] > 0.9);

        // TB crops vertically to top half -> BottomCenter must stay within top half (Red/Blue mix, 0 Green).
        let tb = sample_rgba_border_palette(&rgba, 16, 16, VideoStereoLayout::TopBottom);
        assert!(tb.zone(BorderLightZone::BottomCenter)[1] < 0.1);
    }
}
