use std::fmt;
#[cfg(not(target_arch = "wasm32"))]
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use bevy::ecs::resource::Resource;
#[cfg(not(target_arch = "wasm32"))]
use directories::BaseDirs;
use serde::{Deserialize, Serialize};
use tracing::{info, warn};

/// `window.localStorage` key storing the TOML `UserProfile` in WebAssembly desktop builds (`FEAT-47`).
pub const WEB_PROFILE_STORAGE_KEY: &str = "comply_vr_profile_toml_v1";

/// Photosensitivity protection tier enforced across all procedural shaders and video output.
#[derive(Debug, Clone, Copy, Eq, PartialEq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum PhotosensitivityTier {
    /// Zero strobing; sinusoidal pulses <= 1.0 Hz, contrast <= 35%, spiral <= 0.4 rad/s.
    #[default]
    StrictSafe,
    /// Smooth sinusoidal pulses <= 2.5 Hz (strictly below the 3-65 Hz PSE danger band).
    GentleEntrainment,
    /// Opt-in expanded accents; still forbids full-screen hard flashes in 3-60 Hz.
    ExpandedHypno,
}

impl PhotosensitivityTier {
    /// Maximum allowed sinusoidal oscillation frequency in Hz.
    pub const fn max_pulse_hz(self) -> f32 {
        match self {
            Self::StrictSafe => 1.0,
            Self::GentleEntrainment => 2.5,
            Self::ExpandedHypno => 2.9,
        }
    }

    /// Maximum allowed contrast modulation amplitude (0.0..=1.0).
    pub const fn max_contrast_amp(self) -> f32 {
        match self {
            Self::StrictSafe => 0.35,
            Self::GentleEntrainment => 0.55,
            Self::ExpandedHypno => 0.75,
        }
    }

    /// Maximum allowed angular spiral velocity in radians per second.
    pub const fn max_spiral_rad_s(self) -> f32 {
        match self {
            Self::StrictSafe => 0.40,
            Self::GentleEntrainment => 0.85,
            Self::ExpandedHypno => 1.40,
        }
    }
}

/// Core user safety invariants loaded from `[safety]` in `profile.toml`.
#[derive(Resource, Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SafetyConfig {
    pub photosensitivity_tier: PhotosensitivityTier,
    pub master_volume_cap: f32,
    pub enable_video_flash_damping: bool,
    pub safeword_hold_ms: u32,
    /// Runtime-only emergency flag set by the hardware safeword watchdog.
    #[serde(skip)]
    pub emergency_triggered: bool,
}

impl Default for SafetyConfig {
    fn default() -> Self {
        Self {
            photosensitivity_tier: PhotosensitivityTier::StrictSafe,
            master_volume_cap: 0.85,
            enable_video_flash_damping: true,
            safeword_hold_ms: 600,
            emergency_triggered: false,
        }
    }
}

impl SafetyConfig {
    pub fn sanitized(mut self) -> Self {
        self.master_volume_cap = sanitize_f32(self.master_volume_cap, 0.85, 0.05, 1.0);
        self.safeword_hold_ms = self.safeword_hold_ms.clamp(150, 2000);
        self.emergency_triggered = false;
        self
    }
}

/// Default physical posture for HMD horizon calibration.
#[derive(Debug, Clone, Copy, Eq, PartialEq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum PostureMode {
    Upright,
    #[default]
    Reclined,
}

/// Non-VR stereoscopic 3D desktop output mode for USB-C AR glasses (e.g. RayNeo `3840x1080`
/// Full-SBS) and 3D monitors/projectors without an OpenXR runtime.
#[derive(Debug, Clone, Copy, Eq, PartialEq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum StereoDesktopMode {
    /// Standard 2D flatscreen desktop window (default).
    #[default]
    Off,
    /// Full-width Side-by-Side (`3840x1080` = two native `1920x1080` eyes, e.g. RayNeo AR glasses).
    FullSbs,
    /// Half-width anamorphic Side-by-Side (`1920x1080` stretched 2x horizontally by 3D displays).
    HalfSbs,
    /// Top-Bottom / Over-Under stereoscopic output.
    TopBottom,
}

impl StereoDesktopMode {
    pub const fn is_active(self) -> bool {
        !matches!(self, Self::Off)
    }

    pub const fn next(self) -> Self {
        match self {
            Self::Off => Self::FullSbs,
            Self::FullSbs => Self::HalfSbs,
            Self::HalfSbs => Self::TopBottom,
            Self::TopBottom => Self::Off,
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Off => "Off (2D)",
            Self::FullSbs => "Full-SBS 3D",
            Self::HalfSbs => "Half-SBS 3D",
            Self::TopBottom => "Top-Bottom 3D",
        }
    }

    /// Encodes compositor shader layout flag (`0.0 = Off`, `1.0 = FullSbs`, `2.0 = HalfSbs`, `3.0 = TopBottom`).
    pub const fn as_shader_mode(self) -> f32 {
        match self {
            Self::Off => 0.0,
            Self::FullSbs => 1.0,
            Self::HalfSbs => 2.0,
            Self::TopBottom => 3.0,
        }
    }
}

/// OpenXR VR desktop companion mirror output mode (`FEAT-57`).
#[derive(Debug, Clone, Copy, Eq, PartialEq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum VrMirrorMode {
    /// Mirror the subject's left eye view to the primary desktop window (default).
    #[default]
    LeftEye,
    /// Mirror the subject's right eye view to the primary desktop window.
    RightEye,
    /// Mirror both eyes side-by-side (`Left | Right`) for stereo inspection.
    StereoBoth,
    /// Disable desktop mirror capture & presentation (zero GPU overhead + privacy).
    Off,
}

impl VrMirrorMode {
    pub const fn is_active(self) -> bool {
        !matches!(self, Self::Off)
    }

    pub const fn next(self) -> Self {
        match self {
            Self::LeftEye => Self::RightEye,
            Self::RightEye => Self::StereoBoth,
            Self::StereoBoth => Self::Off,
            Self::Off => Self::LeftEye,
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::LeftEye => "Left Eye",
            Self::RightEye => "Right Eye",
            Self::StereoBoth => "Stereo Both",
            Self::Off => "Off",
        }
    }

    /// Encodes shader mirror mode (`0.0 = Off`, `1.0 = LeftEye`, `2.0 = RightEye`, `3.0 = StereoBoth`).
    pub const fn as_shader_mode(self) -> f32 {
        match self {
            Self::Off => 0.0,
            Self::LeftEye => 1.0,
            Self::RightEye => 2.0,
            Self::StereoBoth => 3.0,
        }
    }
}

/// OpenXR VR desktop mirror crop/fit framing (`FEAT-57`).
#[derive(Debug, Clone, Copy, Eq, PartialEq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum VrMirrorFraming {
    /// Aspect-preserving center-crop around the eye's optical center filling 16:9 desktop displays.
    #[default]
    FillCrop,
    /// Aspect-preserving letterbox/pillarbox showing 100% of the rendered HMD eye FOV.
    FitFullEye,
}

impl VrMirrorFraming {
    pub const fn toggle(self) -> Self {
        match self {
            Self::FillCrop => Self::FitFullEye,
            Self::FitFullEye => Self::FillCrop,
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::FillCrop => "Fill 16:9",
            Self::FitFullEye => "Full Eye FOV",
        }
    }

    /// Encodes shader mirror framing (`0.0 = FillCrop`, `1.0 = FitFullEye`).
    pub const fn as_shader_framing(self) -> f32 {
        match self {
            Self::FillCrop => 0.0,
            Self::FitFullEye => 1.0,
        }
    }
}

/// Default lateral distance (meters) from chair centerline to each armrest center (`FEAT-41`).
pub const DEFAULT_ARMREST_HALF_WIDTH_M: f32 = 0.44;
pub const MIN_ARMREST_HALF_WIDTH_M: f32 = 0.28;
pub const MAX_ARMREST_HALF_WIDTH_M: f32 = 0.72;

/// Default top armrest cushion height (meters) relative to calibrated floor (`eye_y = 1.35 m`, `FEAT-41`).
pub const DEFAULT_ARMREST_HEIGHT_M: f32 = 0.745;
pub const MIN_ARMREST_HEIGHT_M: f32 = 0.45;
pub const MAX_ARMREST_HEIGHT_M: f32 = 1.10;

/// Default forward Z position (meters, negative = forward of eye origin) of the armrest tether reel (`FEAT-41`).
pub const DEFAULT_ARMREST_FORWARD_Z_M: f32 = -0.34;
pub const MIN_ARMREST_FORWARD_Z_M: f32 = -0.65;
pub const MAX_ARMREST_FORWARD_Z_M: f32 = -0.10;

/// VR ergonomic and visual comfort preferences loaded from `[comfort]` in `profile.toml`.
#[derive(Resource, Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ComfortConfig {
    pub default_posture: PostureMode,
    pub visor_distance_m: f32,
    pub enable_vignette_narrowing: bool,
    pub max_vignette_strength: f32,
    /// Enables continuous distance-proportional VR controller vibration when pulling hands
    /// against the chair's elastic wrist restraints (`FEAT-40`; zero vibration at rest).
    pub enable_elastic_restraint_haptics: bool,
    /// Stretch distance in meters beyond the rest deadzone to reach full elastic restraint tension (`0.15..=0.60`).
    pub restraint_max_stretch_m: f32,
    /// Configurable symmetric armrest half-width (meters from centerline, `0.28..=0.72`, `FEAT-41`).
    pub armrest_half_width_m: f32,
    /// Configurable armrest top cushion height (meters above calibrated floor, `0.45..=1.10`, `FEAT-41`).
    pub armrest_height_m: f32,
    /// Configurable armrest tether anchor forward Z (meters, `-0.65..=-0.10`, `FEAT-41`).
    pub armrest_forward_z_m: f32,
    pub stereo_desktop_mode: StereoDesktopMode,
    /// Inter-pupillary distance in millimeters (`52.0..=76.0`, default `63.0`).
    pub ipd_mm: f32,
    /// Vertical optical FOV in degrees for non-VR stereo AR glasses (`30.0..=110.0`, default `46.0`).
    pub stereo_fov_deg: f32,
    pub swap_stereo_eyes: bool,
    /// Inward horizontal pixel disparity per eye for duplicated SBS UI (`0.0..=24.0`, default `8.0`).
    pub stereo_ui_disparity_px: f32,
    /// OpenXR VR desktop window mirror mode (`LeftEye` by default, `FEAT-57`).
    pub vr_mirror_mode: VrMirrorMode,
    /// OpenXR VR desktop window mirror framing (`FillCrop` by default, `FEAT-57`).
    pub vr_mirror_framing: VrMirrorFraming,
}

impl Default for ComfortConfig {
    fn default() -> Self {
        Self {
            default_posture: PostureMode::Reclined,
            visor_distance_m: 2.1,
            enable_vignette_narrowing: true,
            max_vignette_strength: 0.55,
            enable_elastic_restraint_haptics: true,
            restraint_max_stretch_m: 0.35,
            armrest_half_width_m: DEFAULT_ARMREST_HALF_WIDTH_M,
            armrest_height_m: DEFAULT_ARMREST_HEIGHT_M,
            armrest_forward_z_m: DEFAULT_ARMREST_FORWARD_Z_M,
            stereo_desktop_mode: StereoDesktopMode::Off,
            ipd_mm: 63.0,
            stereo_fov_deg: 46.0,
            swap_stereo_eyes: false,
            stereo_ui_disparity_px: 8.0,
            vr_mirror_mode: VrMirrorMode::LeftEye,
            vr_mirror_framing: VrMirrorFraming::FillCrop,
        }
    }
}

impl ComfortConfig {
    pub fn sanitized(mut self) -> Self {
        self.visor_distance_m = sanitize_f32(self.visor_distance_m, 2.1, 1.2, 4.0);
        self.max_vignette_strength = sanitize_f32(self.max_vignette_strength, 0.55, 0.0, 0.85);
        self.restraint_max_stretch_m = sanitize_f32(self.restraint_max_stretch_m, 0.35, 0.15, 0.60);
        self.armrest_half_width_m = sanitize_f32(
            self.armrest_half_width_m,
            DEFAULT_ARMREST_HALF_WIDTH_M,
            MIN_ARMREST_HALF_WIDTH_M,
            MAX_ARMREST_HALF_WIDTH_M,
        );
        self.armrest_height_m = sanitize_f32(
            self.armrest_height_m,
            DEFAULT_ARMREST_HEIGHT_M,
            MIN_ARMREST_HEIGHT_M,
            MAX_ARMREST_HEIGHT_M,
        );
        self.armrest_forward_z_m = sanitize_f32(
            self.armrest_forward_z_m,
            DEFAULT_ARMREST_FORWARD_Z_M,
            MIN_ARMREST_FORWARD_Z_M,
            MAX_ARMREST_FORWARD_Z_M,
        );
        self.ipd_mm = sanitize_f32(self.ipd_mm, 63.0, 52.0, 76.0);
        self.stereo_fov_deg = sanitize_f32(self.stereo_fov_deg, 46.0, 30.0, 110.0);
        self.stereo_ui_disparity_px = sanitize_f32(self.stereo_ui_disparity_px, 8.0, 0.0, 24.0);
        self
    }

    pub fn step_armrest_half_width(&mut self, delta_m: f32) {
        if delta_m.is_finite() {
            self.armrest_half_width_m = (self.armrest_half_width_m + delta_m)
                .clamp(MIN_ARMREST_HALF_WIDTH_M, MAX_ARMREST_HALF_WIDTH_M);
        }
    }

    pub fn step_armrest_height(&mut self, delta_m: f32) {
        if delta_m.is_finite() {
            self.armrest_height_m =
                (self.armrest_height_m + delta_m).clamp(MIN_ARMREST_HEIGHT_M, MAX_ARMREST_HEIGHT_M);
        }
    }

    pub fn step_armrest_forward_z(&mut self, delta_m: f32) {
        if delta_m.is_finite() {
            self.armrest_forward_z_m = (self.armrest_forward_z_m + delta_m)
                .clamp(MIN_ARMREST_FORWARD_Z_M, MAX_ARMREST_FORWARD_Z_M);
        }
    }

    pub fn reset_armrests(&mut self) {
        self.armrest_half_width_m = DEFAULT_ARMREST_HALF_WIDTH_M;
        self.armrest_height_m = DEFAULT_ARMREST_HEIGHT_M;
        self.armrest_forward_z_m = DEFAULT_ARMREST_FORWARD_Z_M;
    }
}

/// Interaction style during active conditioning playback.
#[derive(Debug, Clone, Copy, Eq, PartialEq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ConditioningMode {
    PassiveSurrender,
    #[default]
    ActiveResistance,
}

/// Behavior when the user's media finishes naturally.
#[derive(Debug, Clone, Copy, Eq, PartialEq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum EndBehavior {
    #[default]
    Aftercare,
    SleepFade,
}

/// Opt-in consensual perceptual drift / unreliable-reality play mode (`Off` by default).
///
/// Only ever active inside `ConditioningActive`; out-of-fiction safety UI (`IntakeLobby`,
/// `PausedSafeOverlay`, `AftercareRoom`, `EmergencySafeRoom`, hardware Safeword) is strictly immune.
#[derive(Debug, Clone, Copy, Eq, PartialEq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum UnreliableRealityMode {
    #[default]
    Off,
    Subtle,
    Playful,
}

impl UnreliableRealityMode {
    pub const fn next(self) -> Self {
        match self {
            Self::Off => Self::Subtle,
            Self::Subtle => Self::Playful,
            Self::Playful => Self::Off,
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Off => "Off",
            Self::Subtle => "Subtle",
            Self::Playful => "Playful",
        }
    }

    pub const fn is_active(self) -> bool {
        !matches!(self, Self::Off)
    }
}

/// Opt-in Forced Focus Lock active-conditioning gaze drill mode (`FEAT-32`, `Off` by default).
///
/// Only ever active during `ConditioningActive`; automatically zeroed on `SleepFadeOut`,
/// `PausedSafeOverlay`, `AwakeningSequence`, `IntakeLobby`, and `EmergencyEjectEvent`.
#[derive(Debug, Clone, Copy, Eq, PartialEq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ForcedFocusLockMode {
    #[default]
    Off,
    /// Forgiving `9.0°` capture cone with gentle vignette/audio/haptic cues.
    Gentle,
    /// Tighter `5.5°` capture cone with stronger shutter narrowing and directional haptic nudges.
    Strict,
}

impl ForcedFocusLockMode {
    pub const fn next(self) -> Self {
        match self {
            Self::Off => Self::Gentle,
            Self::Gentle => Self::Strict,
            Self::Strict => Self::Off,
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Off => "Off",
            Self::Gentle => "Gentle (9°)",
            Self::Strict => "Strict (5.5°)",
        }
    }

    pub const fn is_active(self) -> bool {
        !matches!(self, Self::Off)
    }

    /// Angular capture cone half-angle in degrees (`9.0°` Gentle, `5.5°` Strict).
    pub const fn capture_cone_deg(self) -> f32 {
        match self {
            Self::Off => 90.0,
            Self::Gentle => 9.0,
            Self::Strict => 5.5,
        }
    }
}

/// Opt-in diegetic "Mind-Drain / Identity Overwrite" telemetry & visual tunneling mode (`FEAT-33`, `Off` by default).
///
/// Strictly active ONLY during `ConditioningActive`; out-of-fiction Pause, Aftercare, SafeRoom,
/// and hardware Safeword are completely immune.
#[derive(Debug, Clone, Copy, Eq, PartialEq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum MindDrainMode {
    #[default]
    Off,
    /// Cognitive drain HUD meter + soft peripheral room dimming (`<= 35%` desaturation).
    Subtle,
    /// Full 5-stage overwrite progression + deep peripheral desaturation/tunneling + RAM-only designation injection.
    Intense,
}

impl MindDrainMode {
    pub const fn next(self) -> Self {
        match self {
            Self::Off => Self::Subtle,
            Self::Subtle => Self::Intense,
            Self::Intense => Self::Off,
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Off => "Off",
            Self::Subtle => "Subtle",
            Self::Intense => "Intense",
        }
    }

    pub const fn is_active(self) -> bool {
        !matches!(self, Self::Off)
    }
}

/// Opt-in escalating hypnotic Fractionation Engine mode (`FEAT-34`, `Off` by default).
///
/// Periodically surfaces briefly before plunging deeper with an escalating depth floor.
/// Automatically suppressed during `SleepFadeOut` pre-end fades and halted in `0 ms` on emergency eject.
#[derive(Debug, Clone, Copy, Eq, PartialEq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum FractionationMode {
    #[default]
    Off,
    /// ~5-minute macro cycles with gentle surfacing lift and soft drop envelopes.
    Gentle,
    /// ~3-minute macro cycles with richer surfacing contrast and deeper multi-sensory drops.
    Intense,
}

impl FractionationMode {
    pub const fn next(self) -> Self {
        match self {
            Self::Off => Self::Gentle,
            Self::Gentle => Self::Intense,
            Self::Intense => Self::Off,
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Off => "Off",
            Self::Gentle => "Gentle (~5m)",
            Self::Intense => "Intense (~3m)",
        }
    }

    pub const fn is_active(self) -> bool {
        !matches!(self, Self::Off)
    }
}

/// Opt-in Physical Nod-to-Confirm Compliance Prompts mode (`FEAT-35`, `Off` by default).
///
/// Detects real vertical HMD pitch nods (posture-agnostic across Upright & Reclined, plus `[N]`
/// desktop fallback) strictly during non-sleep `ConditioningActive`.
#[derive(Debug, Clone, Copy, Eq, PartialEq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum NodComplianceMode {
    #[default]
    Off,
    /// Forgiving `6.0°` pitch-nod threshold & calm `45–75s` prompt spacing.
    Gentle,
    /// Crisp `8.0°` pitch-nod threshold & brisk `28–50s` prompt spacing.
    Strict,
}

impl NodComplianceMode {
    pub const fn next(self) -> Self {
        match self {
            Self::Off => Self::Gentle,
            Self::Gentle => Self::Strict,
            Self::Strict => Self::Off,
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Off => "Off",
            Self::Gentle => "Gentle (6°)",
            Self::Strict => "Strict (8°)",
        }
    }

    pub const fn is_active(self) -> bool {
        !matches!(self, Self::Off)
    }

    /// Required downward pitch dip in degrees to trigger a physical nod.
    pub const fn pitch_threshold_deg(self) -> f32 {
        match self {
            Self::Off => 90.0,
            Self::Gentle => 6.0,
            Self::Strict => 8.0,
        }
    }
}

/// Opt-in Dual-Stream Cognitive Overload ("Split-Mind") mode (`FEAT-36`, `Off` by default).
///
/// Combines staggered Left/Right whispered voice-echo taps, smooth breath-trough single-word
/// imprints, and (`Intense`) low-contrast per-eye counter-rotating stereo drift + dual peripheral
/// mantra streams—strictly bounded by `pse_limiter.wgsl`, sleep silence, and `0ms` safeword cutoff.
#[derive(Debug, Clone, Copy, Eq, PartialEq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum CognitiveOverloadMode {
    #[default]
    Off,
    /// Staggered dual-tap stereo whisper panning (`<= -18 dB`) + breath-trough single-word imprints.
    Subtle,
    /// Adds low-contrast (`<= 22%`) per-eye counter-rotating stereo drift + dual peripheral mantras (`<= -16 dB`).
    Intense,
}

impl CognitiveOverloadMode {
    pub const fn next(self) -> Self {
        match self {
            Self::Off => Self::Subtle,
            Self::Subtle => Self::Intense,
            Self::Intense => Self::Off,
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Off => "Off",
            Self::Subtle => "Subtle",
            Self::Intense => "Intense",
        }
    }

    pub const fn is_active(self) -> bool {
        !matches!(self, Self::Off)
    }

    pub const fn audio_level(self) -> u8 {
        match self {
            Self::Off => 0,
            Self::Subtle => 1,
            Self::Intense => 2,
        }
    }
}

/// Opt-in Gaze Enforcement / Look-Away Punishment mode (`FEAT-45`, `Off` by default).
///
/// Strictly active ONLY during `ConditioningActive` when `luminance_scale >= 0.85`; halted in
/// `0 ms` on safeword eject, `PausedSafeOverlay`, `AwakeningSequence`, and `SleepFadeOut`.
#[derive(Debug, Clone, Copy, Eq, PartialEq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum GazePunishmentMode {
    #[default]
    Off,
    /// Bounded negative feedback capped at `60%` intensity after a `0.8s` grace window.
    Mild,
    /// Full bounded negative feedback up to `100%` intensity after a `0.8s` grace window.
    Strict,
    /// Session-scoped harsh multi-sensory aversion (dissonant 1.8-3.6 kHz audio, cold peripheral
    /// glare, staccato max-cap haptics & faster escalation; never persisted active across launches).
    Painful,
}

impl GazePunishmentMode {
    pub const fn next(self) -> Self {
        match self {
            Self::Off => Self::Mild,
            Self::Mild => Self::Strict,
            Self::Strict => Self::Painful,
            Self::Painful => Self::Off,
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Off => "Off",
            Self::Mild => "Mild (Bounded)",
            Self::Strict => "Strict (Intense)",
            Self::Painful => "Painful (Harsh Aversion)",
        }
    }

    pub const fn is_enabled(self) -> bool {
        !matches!(self, Self::Off)
    }

    pub const fn is_painful(self) -> bool {
        matches!(self, Self::Painful)
    }

    pub const fn max_punishment_level(self) -> f32 {
        match self {
            Self::Off => 0.0,
            Self::Mild => 0.60,
            Self::Strict | Self::Painful => 1.0,
        }
    }
}

/// Selectable Intiface Central look-away feedback mode when `GazePunishmentMode != Off` (`FEAT-45`).
#[derive(Debug, Clone, Copy, Eq, PartialEq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum GazePunishmentIntifaceMode {
    /// Immediately drops Intiface output to `0.0` while looking away and holds denial until steady center gaze resumes.
    #[default]
    PleasureDenial,
    /// Emits choppy start-stop correction pulses strictly clamped `<= IntifaceConfig.max_intensity_cap`.
    AversivePulse,
}

impl GazePunishmentIntifaceMode {
    pub const fn next(self) -> Self {
        match self {
            Self::PleasureDenial => Self::AversivePulse,
            Self::AversivePulse => Self::PleasureDenial,
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::PleasureDenial => "Pleasure Denial",
            Self::AversivePulse => "Aversive Pulses",
        }
    }
}

/// Maximum printable ASCII character length for a strictly RAM-only session designation (`FEAT-33`).
pub const MAX_SESSION_DESIGNATION_CHARS: usize = 24;

/// Curated chamber-matched session designation presets (cycled in Intake Lobby, strictly RAM-only).
pub const SESSION_DESIGNATION_PRESETS: &[&str] = &[
    "",
    "SUBJECT",
    "GOOD DOLL",
    "UNIT 04",
    "PATIENT 09",
    "RESIDENT 04",
    "GOOD PUP",
    "BLANK",
    "COMPLIANT",
];

/// Sanitizes an optional custom session designation to `<= 24` printable ASCII uppercase characters.
pub fn sanitize_session_designation(raw: &str) -> String {
    raw.trim()
        .chars()
        .filter(|c| c.is_ascii_graphic() || *c == ' ')
        .take(MAX_SESSION_DESIGNATION_CHARS)
        .collect::<String>()
        .trim()
        .to_ascii_uppercase()
}

/// Strictly **RAM-only** session persona / designation override (`FEAT-33`).
///
/// **NEVER serialized to `profile.toml`, sidecars, or disk logs.** Resets to empty (`Auto` chamber
/// default) on every fresh launch.
#[derive(Resource, Debug, Clone, Default, PartialEq, Eq)]
pub struct SessionDesignationConfig {
    /// Empty string means "Auto" (resolve chamber-matched designation); otherwise custom/preset text (`<= 24` chars).
    pub designation: String,
    preset_index: usize,
}

impl SessionDesignationConfig {
    /// Cycles through `Auto` + curated presets (`SUBJECT`, `GOOD DOLL`, `UNIT 04`, `BLANK`, `COMPLIANT`).
    pub fn cycle_preset(&mut self) {
        self.preset_index = (self.preset_index + 1) % SESSION_DESIGNATION_PRESETS.len();
        self.designation = SESSION_DESIGNATION_PRESETS[self.preset_index].to_string();
    }

    /// Sets a custom RAM-only designation after printable-ASCII + 24-char sanitization.
    pub fn set_custom(&mut self, raw: &str) {
        self.preset_index = 0;
        self.designation = sanitize_session_designation(raw);
    }

    /// Returns the UI label for Intake Lobby (`Auto` when empty).
    pub fn ui_label(&self) -> String {
        let clean = sanitize_session_designation(&self.designation);
        if clean.is_empty() {
            "Auto (Chamber)".to_string()
        } else {
            clean
        }
    }

    /// Resolves the active session designation for `env_id` (`Auto` chooses a chamber-matched persona).
    pub fn effective_for_environment(&self, env_id: &str) -> String {
        let clean = sanitize_session_designation(&self.designation);
        if !clean.is_empty() {
            return clean;
        }
        match env_id {
            "dollhouse_salon" => "GOOD DOLL".to_string(),
            "drone_hive" => "UNIT 04".to_string(),
            "medical_suite" => "PATIENT 09".to_string(),
            "padded_cell" => "RESIDENT 04".to_string(),
            "kennel_cage" => "GOOD PUP".to_string(),
            "massage_parlor" => "VALUED GUEST".to_string(),
            "monolith_void" => "BLANK".to_string(),
            _ => "SUBJECT".to_string(),
        }
    }
}

/// Default session preferences loaded from `[session_defaults]` in `profile.toml`.
#[derive(Resource, Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SessionDefaults {
    pub environment: String,
    pub conditioning_mode: ConditioningMode,
    pub end_behavior: EndBehavior,
    pub enable_ambient_chamber_sfx: bool,
    pub ambient_sfx_gain: f32,
    pub enable_controller_haptics: bool,
    pub haptic_gain: f32,
    /// Preferred audio-only procedural visualizer variant slug (e.g. `classic_spiral`, `logarithmic_spiral`).
    pub visualizer_mode: String,
    /// Preferred audio-only visualizer color palette slug (e.g. `clinical_cyan`, `classic_monochrome`).
    pub visualizer_palette: String,
    /// Direction of spiral / radial flow (`true` = inward draw, `false` = outward expansion).
    pub spiral_inward: bool,
    /// Opt-in unreliable-reality perceptual drift (`Off` by default; strictly in-fiction only).
    pub unreliable_reality: UnreliableRealityMode,
    /// Opt-in Forced Focus Lock gaze-tracked conditioning ring (`Off` by default; strictly in-fiction only).
    pub focus_lock: ForcedFocusLockMode,
    /// Opt-in diegetic Mind-Drain / Identity Overwrite telemetry & peripheral tunneling (`Off` by default).
    pub mind_drain: MindDrainMode,
    /// Opt-in escalating Fractionation Engine ("Surfacing -> Deep Flood" macro cycles; `Off` by default).
    pub fractionation: FractionationMode,
    /// Opt-in Physical Nod-to-Confirm Compliance Prompts (`Off` by default; strictly in-fiction only).
    pub nod_compliance: NodComplianceMode,
    /// Opt-in Dual-Stream Cognitive Overload ("Split-Mind"; `Off` by default; strictly in-fiction only).
    pub cognitive_overload: CognitiveOverloadMode,
    /// Opt-in Gaze Enforcement / Look-Away Punishment feedback (`Off` by default; `FEAT-45`).
    pub gaze_punishment: GazePunishmentMode,
    /// Independent opt-in toggle to pause primary BYOM playback if looking away > 1.5s (`false` by default; `FEAT-45`).
    pub pause_media_on_look_away: bool,
    /// Selectable Intiface Central look-away mode (`PleasureDenial` by default vs `AversivePulse`; `FEAT-45`).
    pub gaze_punishment_intiface_mode: GazePunishmentIntifaceMode,
}

impl Default for SessionDefaults {
    fn default() -> Self {
        Self {
            environment: "clinical_chamber".to_string(),
            conditioning_mode: ConditioningMode::ActiveResistance,
            end_behavior: EndBehavior::Aftercare,
            enable_ambient_chamber_sfx: true,
            ambient_sfx_gain: 0.25,
            enable_controller_haptics: true,
            haptic_gain: 0.60,
            visualizer_mode: "logarithmic_spiral".to_string(),
            visualizer_palette: "clinical_cyan".to_string(),
            spiral_inward: true,
            unreliable_reality: UnreliableRealityMode::Off,
            focus_lock: ForcedFocusLockMode::Off,
            mind_drain: MindDrainMode::Off,
            fractionation: FractionationMode::Off,
            nod_compliance: NodComplianceMode::Off,
            cognitive_overload: CognitiveOverloadMode::Off,
            gaze_punishment: GazePunishmentMode::Off,
            pause_media_on_look_away: false,
            gaze_punishment_intiface_mode: GazePunishmentIntifaceMode::PleasureDenial,
        }
    }
}

impl SessionDefaults {
    pub fn sanitized(mut self) -> Self {
        if self.environment.trim().is_empty() {
            self.environment = "clinical_chamber".to_string();
        }
        if self.visualizer_mode.trim().is_empty() {
            self.visualizer_mode = "logarithmic_spiral".to_string();
        }
        if self.visualizer_palette.trim().is_empty() {
            self.visualizer_palette = "clinical_cyan".to_string();
        }
        self.ambient_sfx_gain = sanitize_f32(self.ambient_sfx_gain, 0.25, 0.0, 1.0);
        self.haptic_gain = sanitize_f32(self.haptic_gain, 0.60, 0.0, 1.0);
        self
    }
}

/// Privacy preferences loaded from `[privacy]` in `profile.toml`.
#[derive(Resource, Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct PrivacyConfig {
    /// Disabled by default so media paths are never persisted unless explicitly opted in.
    pub remember_recent_files: bool,
}

/// Default Intiface Central local Buttplug v3 WebSocket endpoint.
pub const DEFAULT_INTIFACE_ENDPOINT: &str = "ws://127.0.0.1:12345";

/// Continuous haptic modulation source for connected Intiface Central devices.
#[derive(Debug, Clone, Copy, Eq, PartialEq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum IntifaceDriveMode {
    /// Blends smooth sub-bass/RMS audio envelope with the breathing & surrender wave (default).
    #[default]
    AudioAndBreath,
    /// Tracks only audio sub-bass and low-frequency RMS energy.
    SubBassEnvelope,
    /// Smooth sinusoidal tide synchronized solely to breathing phase & surrender depth.
    BreathingWave,
    /// Fires only on explicit `.comply.toml` sidecar cues, Lock-In latches, and Active Resistance events.
    SidecarOnly,
}

impl IntifaceDriveMode {
    pub const fn next(self) -> Self {
        match self {
            Self::AudioAndBreath => Self::SubBassEnvelope,
            Self::SubBassEnvelope => Self::BreathingWave,
            Self::BreathingWave => Self::SidecarOnly,
            Self::SidecarOnly => Self::AudioAndBreath,
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::AudioAndBreath => "Audio + Breath",
            Self::SubBassEnvelope => "Sub-Bass Only",
            Self::BreathingWave => "Breath Wave",
            Self::SidecarOnly => "Sidecar / Cues Only",
        }
    }
}

/// Opt-in Intiface Central (Buttplug v3 WebSocket) external haptics settings loaded from `[intiface]`.
///
/// Off by default (`enabled = false`) and restricted to loopback endpoints unless
/// `allow_non_loopback = true` is explicitly opted into.
#[derive(Resource, Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct IntifaceConfig {
    pub enabled: bool,
    pub endpoint: String,
    pub allow_non_loopback: bool,
    /// Hard upper ceiling (`0.05..=1.0`, default `0.75`) applied to every external haptic output.
    pub max_intensity_cap: f32,
    /// Maximum intensity rise per second (`0.25..=5.0`, default `1.5`) preventing jarring spikes.
    pub max_slew_rate_per_sec: f32,
    pub drive_mode: IntifaceDriveMode,
    pub enable_linear_actuators: bool,
}

impl Default for IntifaceConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            endpoint: DEFAULT_INTIFACE_ENDPOINT.to_string(),
            allow_non_loopback: false,
            max_intensity_cap: 0.75,
            max_slew_rate_per_sec: 1.5,
            drive_mode: IntifaceDriveMode::AudioAndBreath,
            enable_linear_actuators: true,
        }
    }
}

impl IntifaceConfig {
    pub fn sanitized(mut self) -> Self {
        let trimmed = self.endpoint.trim();
        if trimmed.is_empty() {
            self.endpoint = DEFAULT_INTIFACE_ENDPOINT.to_string();
        } else {
            self.endpoint = trimmed.to_string();
        }
        self.max_intensity_cap = sanitize_f32(self.max_intensity_cap, 0.75, 0.05, 1.0);
        self.max_slew_rate_per_sec = sanitize_f32(self.max_slew_rate_per_sec, 1.5, 0.25, 5.0);
        self
    }

    pub fn step_cap(&mut self, delta: f32) {
        let base = if self.max_intensity_cap.is_finite() {
            self.max_intensity_cap
        } else {
            0.75
        };
        let d = if delta.is_finite() { delta } else { 0.0 };
        self.max_intensity_cap = (base + d).clamp(0.05, 1.0);
    }

    /// Parses and validates a `ws://host:port/path` endpoint, enforcing loopback-only hosts
    /// (`127.0.0.1`, `localhost`, `[::1]`) unless `allow_non_loopback` is true.
    pub fn parse_endpoint(&self) -> Result<(String, u16, String), String> {
        parse_intiface_ws_endpoint(&self.endpoint, self.allow_non_loopback)
    }
}

/// Validates and parses an Intiface Central `ws://` WebSocket URL into `(host, port, path)`.
pub fn parse_intiface_ws_endpoint(
    raw_url: &str,
    allow_non_loopback: bool,
) -> Result<(String, u16, String), String> {
    let url = raw_url.trim();
    let rest = url.strip_prefix("ws://").ok_or_else(|| {
        "Intiface endpoint must start with ws:// (e.g. ws://127.0.0.1:12345)".to_string()
    })?;
    let (authority, path) = match rest.find('/') {
        Some(idx) => (&rest[..idx], rest[idx..].to_string()),
        None => (rest, "/".to_string()),
    };
    if authority.is_empty() {
        return Err("Intiface endpoint is missing a host".to_string());
    }

    let (host, port) = if let Some(after_bracket) = authority.strip_prefix('[') {
        let close = after_bracket
            .find(']')
            .ok_or_else(|| "Malformed IPv6 host in Intiface endpoint".to_string())?;
        let ipv6_host = &after_bracket[..close];
        let tail = &after_bracket[close + 1..];
        let port = if let Some(port_str) = tail.strip_prefix(':') {
            port_str
                .parse::<u16>()
                .map_err(|_| format!("Invalid port in Intiface endpoint: {port_str}"))?
        } else if tail.is_empty() {
            12345
        } else {
            return Err("Malformed IPv6 authority in Intiface endpoint".to_string());
        };
        (ipv6_host.to_string(), port)
    } else if let Some((h, port_str)) = authority.rsplit_once(':') {
        let port = port_str
            .parse::<u16>()
            .map_err(|_| format!("Invalid port in Intiface endpoint: {port_str}"))?;
        (h.to_string(), port)
    } else {
        (authority.to_string(), 12345)
    };

    if host.is_empty() {
        return Err("Intiface endpoint host cannot be empty".to_string());
    }

    let is_loopback = host.eq_ignore_ascii_case("localhost")
        || host
            .parse::<std::net::IpAddr>()
            .is_ok_and(|ip| ip.is_loopback());
    if !allow_non_loopback && !is_loopback {
        return Err(format!(
            "Non-loopback Intiface host '{host}' blocked for offline privacy (use 127.0.0.1 or set allow_non_loopback = true)"
        ));
    }

    Ok((host, port, path))
}

/// Live connection state of the background Intiface Central client (RAM-only).
#[derive(Debug, Clone, Copy, Eq, PartialEq, Hash, Default)]
pub enum IntifaceConnectionState {
    #[default]
    Disabled,
    Disconnected,
    Connecting,
    Connected,
    Error,
}

/// RAM-only status snapshot published by `comply_haptics` for UI readouts (never persisted).
#[derive(Resource, Debug, Clone, Default, PartialEq, Eq)]
pub struct IntifaceStatusSnapshot {
    pub state: IntifaceConnectionState,
    pub server_name: Option<String>,
    pub connected_device_count: usize,
    pub device_summary: String,
    pub scanning: bool,
    pub muted_for_session: bool,
    pub last_error: Option<String>,
}

/// User-triggered Intiface control requests emitted by UI buttons and consumed by `comply_haptics`.
#[derive(bevy::ecs::message::Message, Debug, Clone, Copy, Eq, PartialEq)]
pub enum IntifaceControlEvent {
    StartScan,
    TestPulse,
    ToggleSessionMute,
}

/// Complete offline user profile serialized to `profile.toml`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct UserProfile {
    pub safety: SafetyConfig,
    pub comfort: ComfortConfig,
    pub session_defaults: SessionDefaults,
    pub privacy: PrivacyConfig,
    pub intiface: IntifaceConfig,
}

/// Errors encountered while reading or writing `profile.toml`.
#[derive(Debug)]
pub enum ProfileError {
    Io(io::Error),
    Deserialize(toml::de::Error),
    Serialize(toml::ser::Error),
}

impl fmt::Display for ProfileError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(err) => write!(f, "profile I/O error: {err}"),
            Self::Deserialize(err) => write!(f, "profile TOML parse error: {err}"),
            Self::Serialize(err) => write!(f, "profile TOML serialize error: {err}"),
        }
    }
}

impl std::error::Error for ProfileError {}

impl From<io::Error> for ProfileError {
    fn from(value: io::Error) -> Self {
        Self::Io(value)
    }
}

impl From<toml::de::Error> for ProfileError {
    fn from(value: toml::de::Error) -> Self {
        Self::Deserialize(value)
    }
}

impl From<toml::ser::Error> for ProfileError {
    fn from(value: toml::ser::Error) -> Self {
        Self::Serialize(value)
    }
}

/// Outcome of loading `profile.toml` during boot.
#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub enum ProfileLoadOutcome {
    LoadedExisting,
    CreatedDefault,
    FallbackDefault,
}

/// Target path for reading and saving `profile.toml`.
#[derive(Resource, Debug, Clone, PartialEq, Eq)]
pub struct ProfilePath(pub Option<PathBuf>);

impl Default for ProfilePath {
    fn default() -> Self {
        Self(UserProfile::default_profile_path())
    }
}

/// Tracks whether the offline profile has finished loading during `BootCalibration`.
#[derive(Resource, Debug, Clone, Copy, Default, Eq, PartialEq)]
pub struct ProfileBootState {
    pub loaded: bool,
    pub outcome: Option<ProfileLoadOutcome>,
}

impl UserProfile {
    pub fn sanitized(self) -> Self {
        Self {
            safety: self.safety.sanitized(),
            comfort: self.comfort.sanitized(),
            session_defaults: self.session_defaults.sanitized(),
            privacy: self.privacy,
            intiface: self.intiface.sanitized(),
        }
    }

    /// Parses a `UserProfile` from TOML text and sanitizes all numeric/enum invariants.
    ///
    /// Never silently auto-arms `GazePunishmentMode::Painful` across cold launches.
    pub fn from_toml_str(raw: &str) -> Result<Self, ProfileError> {
        let parsed: Self = toml::from_str(raw)?;
        let mut sanitized = parsed.sanitized();
        if sanitized.session_defaults.gaze_punishment == GazePunishmentMode::Painful {
            sanitized.session_defaults.gaze_punishment = GazePunishmentMode::Off;
        }
        Ok(sanitized)
    }

    /// Serializes a sanitized copy of this `UserProfile` into pretty TOML text.
    ///
    /// Downgrades session-scoped `GazePunishmentMode::Painful` so disk storage never auto-arms harsh aversion.
    pub fn to_toml_string(&self) -> Result<String, ProfileError> {
        let mut clean = self.clone().sanitized();
        if clean.session_defaults.gaze_punishment == GazePunishmentMode::Painful {
            clean.session_defaults.gaze_punishment = GazePunishmentMode::Off;
        }
        Ok(toml::to_string_pretty(&clean)?)
    }

    /// Resolves `~/.config/comply-vr/profile.toml` (Linux), `%APPDATA%\comply-vr\profile.toml`
    /// (Windows), or `localStorage` key on `wasm32`.
    pub fn default_profile_path() -> Option<PathBuf> {
        #[cfg(not(target_arch = "wasm32"))]
        {
            BaseDirs::new().map(|dirs| dirs.config_dir().join("comply-vr").join("profile.toml"))
        }
        #[cfg(target_arch = "wasm32")]
        {
            Some(PathBuf::from(WEB_PROFILE_STORAGE_KEY))
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub fn load_from_path(path: &Path) -> Result<Self, ProfileError> {
        let raw = fs::read_to_string(path)?;
        Self::from_toml_str(&raw)
    }

    #[cfg(target_arch = "wasm32")]
    pub fn load_from_path(path: &Path) -> Result<Self, ProfileError> {
        let key = path.to_str().unwrap_or(WEB_PROFILE_STORAGE_KEY);
        let storage = web_local_storage().ok_or_else(|| {
            ProfileError::Io(io::Error::other("browser localStorage unavailable"))
        })?;
        let raw = storage
            .get_item(key)
            .map_err(|_| ProfileError::Io(io::Error::other("localStorage.getItem failed")))?
            .ok_or_else(|| ProfileError::Io(io::Error::from(io::ErrorKind::NotFound)))?;
        Self::from_toml_str(&raw)
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub fn save_to_path(&self, path: &Path) -> Result<(), ProfileError> {
        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
        {
            fs::create_dir_all(parent)?;
        }
        let serialized = self.to_toml_string()?;
        // Atomic write via sibling temp file + rename to prevent profile truncation on crash.
        let mut tmp_name = path
            .file_name()
            .map(|n| n.to_os_string())
            .unwrap_or_else(|| std::ffi::OsString::from("profile.toml"));
        tmp_name.push(".tmp");
        let tmp_path = path.with_file_name(tmp_name);
        fs::write(&tmp_path, serialized)?;
        if fs::rename(&tmp_path, path).is_err() {
            // Fallback on platforms where rename over existing target fails without removal.
            let _ = fs::remove_file(path);
            if let Err(err2) = fs::rename(&tmp_path, path) {
                let _ = fs::remove_file(&tmp_path);
                return Err(ProfileError::Io(err2));
            }
        }
        Ok(())
    }

    #[cfg(target_arch = "wasm32")]
    pub fn save_to_path(&self, path: &Path) -> Result<(), ProfileError> {
        let key = path.to_str().unwrap_or(WEB_PROFILE_STORAGE_KEY);
        let serialized = self.to_toml_string()?;
        let storage = web_local_storage().ok_or_else(|| {
            ProfileError::Io(io::Error::other("browser localStorage unavailable"))
        })?;
        storage
            .set_item(key, &serialized)
            .map_err(|_| ProfileError::Io(io::Error::other("localStorage.setItem failed")))?;
        Ok(())
    }

    /// Loads an existing profile, generates a safe default file if absent, or falls back to
    /// in-memory safe defaults if the existing file is malformed (without overwriting it).
    #[cfg(not(target_arch = "wasm32"))]
    pub fn load_or_create(path: &Path) -> (Self, ProfileLoadOutcome) {
        if !path.exists() {
            let defaults = Self::default();
            match defaults.save_to_path(path) {
                Ok(()) => {
                    info!(target: "comply::safety", path = %path.display(), "Created default profile.toml");
                    return (defaults, ProfileLoadOutcome::CreatedDefault);
                }
                Err(err) => {
                    warn!(
                        target: "comply::safety",
                        path = %path.display(),
                        error = %err,
                        "Could not create default profile.toml; using in-memory safe defaults"
                    );
                    return (defaults, ProfileLoadOutcome::FallbackDefault);
                }
            }
        }

        match Self::load_from_path(path) {
            Ok(profile) => {
                info!(target: "comply::safety", path = %path.display(), "Loaded profile.toml");
                (profile, ProfileLoadOutcome::LoadedExisting)
            }
            Err(err) => {
                warn!(
                    target: "comply::safety",
                    path = %path.display(),
                    error = %err,
                    "Failed to load profile.toml; falling back to safe defaults"
                );
                (Self::default(), ProfileLoadOutcome::FallbackDefault)
            }
        }
    }

    #[cfg(target_arch = "wasm32")]
    pub fn load_or_create(path: &Path) -> (Self, ProfileLoadOutcome) {
        match Self::load_from_path(path) {
            Ok(profile) => {
                info!(target: "comply::safety", key = %path.display(), "Loaded browser localStorage profile");
                (profile, ProfileLoadOutcome::LoadedExisting)
            }
            Err(ProfileError::Io(err)) if err.kind() == io::ErrorKind::NotFound => {
                let defaults = Self::default();
                match defaults.save_to_path(path) {
                    Ok(()) => {
                        info!(target: "comply::safety", key = %path.display(), "Initialized default browser localStorage profile");
                        (defaults, ProfileLoadOutcome::CreatedDefault)
                    }
                    Err(save_err) => {
                        warn!(target: "comply::safety", error = %save_err, "Failed saving default localStorage profile; using in-memory defaults");
                        (defaults, ProfileLoadOutcome::FallbackDefault)
                    }
                }
            }
            Err(err) => {
                warn!(
                    target: "comply::safety",
                    key = %path.display(),
                    error = %err,
                    "Failed to load localStorage profile; falling back to safe defaults"
                );
                (Self::default(), ProfileLoadOutcome::FallbackDefault)
            }
        }
    }
}

#[cfg(target_arch = "wasm32")]
fn web_local_storage() -> Option<web_sys::Storage> {
    web_sys::window().and_then(|w| w.local_storage().ok().flatten())
}

fn sanitize_f32(value: f32, default: f32, min: f32, max: f32) -> f32 {
    if value.is_finite() {
        value.clamp(min, max)
    } else {
        default
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn defaults_enforce_safety_and_privacy_invariants() {
        let profile = UserProfile::default();
        assert_eq!(
            profile.safety.photosensitivity_tier,
            PhotosensitivityTier::StrictSafe
        );
        assert!(profile.safety.enable_video_flash_damping);
        assert!(!profile.safety.emergency_triggered);
        assert!(!profile.privacy.remember_recent_files);
        assert_eq!(profile.comfort.default_posture, PostureMode::Reclined);
        assert_eq!(profile.session_defaults.environment, "clinical_chamber");
        assert_eq!(
            profile.session_defaults.unreliable_reality,
            UnreliableRealityMode::Off
        );
    }

    #[test]
    fn round_trip_toml_serialization_matches_spec_schema() {
        let spec_toml = r#"
[safety]
photosensitivity_tier = "gentle_entrainment"
master_volume_cap = 0.75
enable_video_flash_damping = true
safeword_hold_ms = 500

[comfort]
default_posture = "upright"
visor_distance_m = 2.4
enable_vignette_narrowing = true
max_vignette_strength = 0.45

[session_defaults]
environment = "retro_crt_lab"
conditioning_mode = "passive_surrender"
end_behavior = "sleep_fade"
enable_ambient_chamber_sfx = false
ambient_sfx_gain = 0.15
enable_controller_haptics = true
haptic_gain = 0.40

[privacy]
remember_recent_files = true
"#;

        let parsed: UserProfile = toml::from_str(spec_toml).expect("parse spec TOML");
        let dir = tempdir().expect("tempdir");
        let path = dir.path().join("profile.toml");

        parsed.save_to_path(&path).expect("save profile");
        let reloaded = UserProfile::load_from_path(&path).expect("reload profile");

        assert_eq!(parsed, reloaded);
        assert_eq!(
            reloaded.safety.photosensitivity_tier,
            PhotosensitivityTier::GentleEntrainment
        );
        assert_eq!(reloaded.comfort.default_posture, PostureMode::Upright);
        assert_eq!(
            reloaded.session_defaults.conditioning_mode,
            ConditioningMode::PassiveSurrender
        );
        assert_eq!(
            reloaded.session_defaults.end_behavior,
            EndBehavior::SleepFade
        );
        assert!(reloaded.privacy.remember_recent_files);
    }

    #[test]
    fn missing_file_creates_and_returns_safe_defaults() {
        let dir = tempdir().expect("tempdir");
        let path = dir.path().join("nested").join("profile.toml");
        assert!(!path.exists());

        let (profile, outcome) = UserProfile::load_or_create(&path);
        assert_eq!(outcome, ProfileLoadOutcome::CreatedDefault);
        assert_eq!(profile, UserProfile::default());
        assert!(path.exists());

        let (reloaded, second_outcome) = UserProfile::load_or_create(&path);
        assert_eq!(second_outcome, ProfileLoadOutcome::LoadedExisting);
        assert_eq!(reloaded, UserProfile::default());
    }

    #[test]
    fn malformed_file_falls_back_to_safe_defaults_without_overwriting() {
        let dir = tempdir().expect("tempdir");
        let path = dir.path().join("profile.toml");
        let corrupt = "this is = [not valid toml";
        fs::write(&path, corrupt).expect("write corrupt file");

        let (profile, outcome) = UserProfile::load_or_create(&path);
        assert_eq!(outcome, ProfileLoadOutcome::FallbackDefault);
        assert_eq!(profile, UserProfile::default());
        assert_eq!(fs::read_to_string(&path).expect("read back"), corrupt);
    }

    #[test]
    fn partial_toml_fills_missing_fields_with_safe_defaults() {
        let partial = r#"
[comfort]
visor_distance_m = 1.9
"#;
        let parsed: UserProfile = toml::from_str(partial).expect("parse partial");
        assert_eq!(parsed.comfort.visor_distance_m, 1.9);
        assert_eq!(
            parsed.safety.photosensitivity_tier,
            PhotosensitivityTier::StrictSafe
        );
        assert!(!parsed.privacy.remember_recent_files);
    }

    #[test]
    fn sanitization_clamps_extreme_values() {
        let mut profile = UserProfile::default();
        profile.safety.master_volume_cap = 9.0;
        profile.safety.safeword_hold_ms = 50_000;
        profile.safety.emergency_triggered = true;
        profile.comfort.visor_distance_m = 0.1;
        profile.comfort.max_vignette_strength = 5.0;
        profile.comfort.armrest_half_width_m = 9.0;
        profile.comfort.armrest_height_m = -2.0;
        profile.comfort.armrest_forward_z_m = f32::NAN;
        profile.session_defaults.environment = "   ".into();
        profile.session_defaults.visualizer_mode = "   ".into();
        profile.session_defaults.visualizer_palette = "".into();
        profile.session_defaults.ambient_sfx_gain = f32::NAN;
        profile.session_defaults.haptic_gain = -2.0;

        let clean = profile.sanitized();
        assert_eq!(clean.safety.master_volume_cap, 1.0);
        assert_eq!(clean.safety.safeword_hold_ms, 2000);
        assert!(!clean.safety.emergency_triggered);
        assert_eq!(clean.comfort.visor_distance_m, 1.2);
        assert_eq!(clean.comfort.max_vignette_strength, 0.85);
        assert_eq!(clean.comfort.armrest_half_width_m, MAX_ARMREST_HALF_WIDTH_M);
        assert_eq!(clean.comfort.armrest_height_m, MIN_ARMREST_HEIGHT_M);
        assert_eq!(
            clean.comfort.armrest_forward_z_m,
            DEFAULT_ARMREST_FORWARD_Z_M
        );
        assert_eq!(clean.session_defaults.environment, "clinical_chamber");
        assert_eq!(clean.session_defaults.visualizer_mode, "logarithmic_spiral");
        assert_eq!(clean.session_defaults.visualizer_palette, "clinical_cyan");
        assert!(clean.session_defaults.spiral_inward);
        assert_eq!(clean.session_defaults.ambient_sfx_gain, 0.25);
        assert_eq!(clean.session_defaults.haptic_gain, 0.0);
    }

    #[test]
    fn intiface_defaults_toml_roundtrip_and_loopback_validation() {
        let defaults = UserProfile::default();
        assert!(!defaults.intiface.enabled);
        assert_eq!(defaults.intiface.endpoint, DEFAULT_INTIFACE_ENDPOINT);
        assert!(!defaults.intiface.allow_non_loopback);
        assert!((defaults.intiface.max_intensity_cap - 0.75).abs() < 1e-6);
        assert_eq!(
            defaults.intiface.drive_mode,
            IntifaceDriveMode::AudioAndBreath
        );
        assert!(defaults.intiface.enable_linear_actuators);

        let (host, port, path) = parse_intiface_ws_endpoint("ws://127.0.0.1:12345", false)
            .expect("loopback IPv4 allowed");
        assert_eq!(host, "127.0.0.1");
        assert_eq!(port, 12345);
        assert_eq!(path, "/");

        assert!(parse_intiface_ws_endpoint("ws://localhost:12345/buttplug", false).is_ok());
        assert!(parse_intiface_ws_endpoint("ws://[::1]:12345", false).is_ok());
        assert!(parse_intiface_ws_endpoint("ws://[0:0:0:0:0:0:0:1]:12345", false).is_ok());
        assert!(parse_intiface_ws_endpoint("ws://127.attacker.com:12345", false).is_err());
        assert!(parse_intiface_ws_endpoint("ws://192.168.1.42:12345", false).is_err());
        assert!(parse_intiface_ws_endpoint("ws://192.168.1.42:12345", true).is_ok());
        assert!(parse_intiface_ws_endpoint("wss://127.0.0.1:12345", false).is_err());

        let raw_toml = r#"
[intiface]
enabled = true
endpoint = "ws://localhost:12345"
allow_non_loopback = false
max_intensity_cap = 9.0
max_slew_rate_per_sec = -1.0
drive_mode = "breathing_wave"
enable_linear_actuators = false
"#;
        let loaded: UserProfile = toml::from_str(raw_toml).expect("parse intiface toml");
        let clean = loaded.sanitized();
        assert!(clean.intiface.enabled);
        assert_eq!(clean.intiface.max_intensity_cap, 1.0);
        assert_eq!(clean.intiface.max_slew_rate_per_sec, 0.25);
        assert_eq!(clean.intiface.drive_mode, IntifaceDriveMode::BreathingWave);
        assert!(!clean.intiface.enable_linear_actuators);
    }

    #[test]
    fn mind_drain_defaults_and_ram_only_designation_never_serialize_to_profile() {
        let profile = UserProfile::default();
        assert_eq!(profile.session_defaults.mind_drain, MindDrainMode::Off);
        assert_eq!(
            profile.session_defaults.fractionation,
            FractionationMode::Off
        );
        assert_eq!(
            profile.session_defaults.nod_compliance,
            NodComplianceMode::Off
        );
        assert_eq!(
            profile.session_defaults.cognitive_overload,
            CognitiveOverloadMode::Off
        );
        let serialized = toml::to_string_pretty(&profile).expect("serialize profile");
        assert!(serialized.contains("mind_drain = \"off\""));
        assert!(serialized.contains("fractionation = \"off\""));
        assert!(serialized.contains("nod_compliance = \"off\""));
        assert!(serialized.contains("cognitive_overload = \"off\""));
        assert!(
            !serialized.contains("designation"),
            "SessionDesignationConfig must NEVER be serialized into profile.toml"
        );

        let mut desig = SessionDesignationConfig::default();
        assert_eq!(
            desig.effective_for_environment("clinical_chamber"),
            "SUBJECT"
        );
        assert_eq!(
            desig.effective_for_environment("dollhouse_salon"),
            "GOOD DOLL"
        );
        assert_eq!(desig.effective_for_environment("drone_hive"), "UNIT 04");
        assert_eq!(
            desig.effective_for_environment("medical_suite"),
            "PATIENT 09"
        );
        assert_eq!(
            desig.effective_for_environment("padded_cell"),
            "RESIDENT 04"
        );
        assert_eq!(desig.effective_for_environment("kennel_cage"), "GOOD PUP");
        assert_eq!(
            desig.effective_for_environment("massage_parlor"),
            "VALUED GUEST"
        );

        desig.set_custom("  unit\t77-alpha-very-long-designation-12345  ");
        assert!(desig.designation.len() <= MAX_SESSION_DESIGNATION_CHARS);
        assert!(!desig.designation.contains('\t'));
        assert!(desig.designation.starts_with("UNIT"));
    }

    #[test]
    fn gaze_punishment_defaults_and_toml_roundtrip() {
        let defaults = UserProfile::default();
        assert_eq!(
            defaults.session_defaults.gaze_punishment,
            GazePunishmentMode::Off
        );
        assert!(!defaults.session_defaults.pause_media_on_look_away);
        assert_eq!(
            defaults.session_defaults.gaze_punishment_intiface_mode,
            GazePunishmentIntifaceMode::PleasureDenial
        );

        // Legacy profile without FEAT-45 keys loads with safe defaults.
        let legacy_toml = r#"
[session_defaults]
environment = "clinical_chamber"
"#;
        let legacy: UserProfile = toml::from_str(legacy_toml).expect("parse legacy toml");
        assert_eq!(
            legacy.session_defaults.gaze_punishment,
            GazePunishmentMode::Off
        );
        assert!(!legacy.session_defaults.pause_media_on_look_away);
        assert_eq!(
            legacy.session_defaults.gaze_punishment_intiface_mode,
            GazePunishmentIntifaceMode::PleasureDenial
        );

        let custom_toml = r#"
[session_defaults]
gaze_punishment = "strict"
pause_media_on_look_away = true
gaze_punishment_intiface_mode = "aversive_pulse"
"#;
        let parsed: UserProfile = toml::from_str(custom_toml).expect("parse custom FEAT-45 toml");
        assert_eq!(
            parsed.session_defaults.gaze_punishment,
            GazePunishmentMode::Strict
        );
        assert!(parsed.session_defaults.pause_media_on_look_away);
        assert_eq!(
            parsed.session_defaults.gaze_punishment_intiface_mode,
            GazePunishmentIntifaceMode::AversivePulse
        );

        let reserialized = toml::to_string_pretty(&parsed).expect("serialize FEAT-45 profile");
        let reparsed: UserProfile = toml::from_str(&reserialized).expect("reparse FEAT-45 profile");
        assert_eq!(parsed.session_defaults, reparsed.session_defaults);

        // FEAT-52: Cycle order and strict non-persistence of session-scoped Painful mode.
        assert_eq!(GazePunishmentMode::Off.next(), GazePunishmentMode::Mild);
        assert_eq!(GazePunishmentMode::Mild.next(), GazePunishmentMode::Strict);
        assert_eq!(
            GazePunishmentMode::Strict.next(),
            GazePunishmentMode::Painful
        );
        assert_eq!(GazePunishmentMode::Painful.next(), GazePunishmentMode::Off);
        assert!(GazePunishmentMode::Painful.is_enabled());
        assert!(GazePunishmentMode::Painful.is_painful());

        let mut painful_profile = UserProfile::default();
        painful_profile.session_defaults.gaze_punishment = GazePunishmentMode::Painful;
        let saved = painful_profile
            .to_toml_string()
            .expect("serialize profile with painful downgrade");
        assert!(!saved.contains("painful"));
        let loaded_from_raw =
            UserProfile::from_toml_str("[session_defaults]\ngaze_punishment = \"painful\"\n")
                .expect("load profile with painful downgraded");
        assert_eq!(
            loaded_from_raw.session_defaults.gaze_punishment,
            GazePunishmentMode::Off
        );
    }

    #[test]
    fn vr_mirror_defaults_and_toml_roundtrip() {
        let defaults = ComfortConfig::default();
        assert_eq!(defaults.vr_mirror_mode, VrMirrorMode::LeftEye);
        assert_eq!(defaults.vr_mirror_framing, VrMirrorFraming::FillCrop);
        assert!(VrMirrorMode::LeftEye.is_active());
        assert!(!VrMirrorMode::Off.is_active());

        assert_eq!(VrMirrorMode::LeftEye.next(), VrMirrorMode::RightEye);
        assert_eq!(VrMirrorMode::RightEye.next(), VrMirrorMode::StereoBoth);
        assert_eq!(VrMirrorMode::StereoBoth.next(), VrMirrorMode::Off);
        assert_eq!(VrMirrorMode::Off.next(), VrMirrorMode::LeftEye);

        assert_eq!(
            VrMirrorFraming::FillCrop.toggle(),
            VrMirrorFraming::FitFullEye
        );
        assert_eq!(
            VrMirrorFraming::FitFullEye.toggle(),
            VrMirrorFraming::FillCrop
        );

        // Legacy profile without FEAT-57 keys loads with safe defaults.
        let legacy: UserProfile =
            toml::from_str("[comfort]\nipd_mm = 64.0\n").expect("parse legacy comfort toml");
        assert_eq!(legacy.comfort.vr_mirror_mode, VrMirrorMode::LeftEye);
        assert_eq!(legacy.comfort.vr_mirror_framing, VrMirrorFraming::FillCrop);

        let mut custom = UserProfile::default();
        custom.comfort.vr_mirror_mode = VrMirrorMode::StereoBoth;
        custom.comfort.vr_mirror_framing = VrMirrorFraming::FitFullEye;
        let serialized = custom.to_toml_string().expect("serialize FEAT-57 profile");
        assert!(serialized.contains("vr_mirror_mode = \"stereo_both\""));
        assert!(serialized.contains("vr_mirror_framing = \"fit_full_eye\""));
        let reparsed = UserProfile::from_toml_str(&serialized).expect("reparse FEAT-57 profile");
        assert_eq!(reparsed.comfort.vr_mirror_mode, VrMirrorMode::StereoBoth);
        assert_eq!(
            reparsed.comfort.vr_mirror_framing,
            VrMirrorFraming::FitFullEye
        );
    }
}
