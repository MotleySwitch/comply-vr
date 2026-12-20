use std::path::PathBuf;

use bevy::prelude::Resource;
#[cfg(not(target_arch = "wasm32"))]
use clap::{Parser, ValueEnum};
use comply_director::MantraBankPreset;
use comply_dsp::{BinauralBeatPreset, NoiseBedMode};
use comply_media::{MantraTextStyle, VideoProjectionMode, VideoStereoLayout};
use comply_safety::{
    CognitiveOverloadMode, ConditioningMode, EndBehavior, ForcedFocusLockMode, FractionationMode,
    GazePunishmentIntifaceMode, GazePunishmentMode, IntifaceDriveMode, MindDrainMode,
    NodComplianceMode, PhotosensitivityTier, PostureMode, StereoDesktopMode, UnreliableRealityMode,
    VrMirrorFraming, VrMirrorMode,
};

/// CLI selector for conditioning agency mode (`passive` or `active`).
#[cfg_attr(not(target_arch = "wasm32"), derive(ValueEnum))]
#[derive(Debug, Clone, Copy, Eq, PartialEq, Hash)]
pub enum CliConditioningMode {
    Passive,
    Active,
}

impl From<CliConditioningMode> for ConditioningMode {
    fn from(value: CliConditioningMode) -> Self {
        match value {
            CliConditioningMode::Passive => Self::PassiveSurrender,
            CliConditioningMode::Active => Self::ActiveResistance,
        }
    }
}

/// CLI selector for session ending behavior (`aftercare` or `sleep-fade`).
#[cfg_attr(not(target_arch = "wasm32"), derive(ValueEnum))]
#[derive(Debug, Clone, Copy, Eq, PartialEq, Hash)]
pub enum CliEndBehavior {
    Aftercare,
    #[cfg_attr(not(target_arch = "wasm32"), value(name = "sleep-fade"))]
    SleepFade,
}

impl From<CliEndBehavior> for EndBehavior {
    fn from(value: CliEndBehavior) -> Self {
        match value {
            CliEndBehavior::Aftercare => Self::Aftercare,
            CliEndBehavior::SleepFade => Self::SleepFade,
        }
    }
}

/// CLI selector for default viewing posture (`reclined` or `upright`).
#[cfg_attr(not(target_arch = "wasm32"), derive(ValueEnum))]
#[derive(Debug, Clone, Copy, Eq, PartialEq, Hash)]
pub enum CliPostureMode {
    Reclined,
    Upright,
}

impl From<CliPostureMode> for PostureMode {
    fn from(value: CliPostureMode) -> Self {
        match value {
            CliPostureMode::Reclined => Self::Reclined,
            CliPostureMode::Upright => Self::Upright,
        }
    }
}

/// CLI selector for opt-in Dual-Stream Cognitive Overload ("Split-Mind"; `Off` by default).
#[cfg_attr(not(target_arch = "wasm32"), derive(ValueEnum))]
#[derive(Debug, Clone, Copy, Eq, PartialEq, Hash)]
pub enum CliCognitiveOverloadMode {
    Off,
    Subtle,
    Intense,
}

impl From<CliCognitiveOverloadMode> for CognitiveOverloadMode {
    fn from(value: CliCognitiveOverloadMode) -> Self {
        match value {
            CliCognitiveOverloadMode::Off => Self::Off,
            CliCognitiveOverloadMode::Subtle => Self::Subtle,
            CliCognitiveOverloadMode::Intense => Self::Intense,
        }
    }
}

/// CLI selector for opt-in Gaze Enforcement / Look-Away Punishment (`Off` by default, `FEAT-45`).
#[cfg_attr(not(target_arch = "wasm32"), derive(ValueEnum))]
#[derive(Debug, Clone, Copy, Eq, PartialEq, Hash)]
pub enum CliGazePunishmentMode {
    Off,
    Mild,
    Strict,
    Painful,
}

impl From<CliGazePunishmentMode> for GazePunishmentMode {
    fn from(value: CliGazePunishmentMode) -> Self {
        match value {
            CliGazePunishmentMode::Off => Self::Off,
            CliGazePunishmentMode::Mild => Self::Mild,
            CliGazePunishmentMode::Strict => Self::Strict,
            CliGazePunishmentMode::Painful => Self::Painful,
        }
    }
}

/// CLI selector for Intiface look-away behavior (`denial` by default vs `pulse`, `FEAT-45`).
#[cfg_attr(not(target_arch = "wasm32"), derive(ValueEnum))]
#[derive(Debug, Clone, Copy, Eq, PartialEq, Hash)]
pub enum CliGazePunishmentIntifaceMode {
    Denial,
    Pulse,
}

impl From<CliGazePunishmentIntifaceMode> for GazePunishmentIntifaceMode {
    fn from(value: CliGazePunishmentIntifaceMode) -> Self {
        match value {
            CliGazePunishmentIntifaceMode::Denial => Self::PleasureDenial,
            CliGazePunishmentIntifaceMode::Pulse => Self::AversivePulse,
        }
    }
}

/// CLI selector for opt-in Physical Nod-to-Confirm Compliance Prompts (`Off` by default).
#[cfg_attr(not(target_arch = "wasm32"), derive(ValueEnum))]
#[derive(Debug, Clone, Copy, Eq, PartialEq, Hash)]
pub enum CliNodComplianceMode {
    Off,
    Gentle,
    Strict,
}

impl From<CliNodComplianceMode> for NodComplianceMode {
    fn from(value: CliNodComplianceMode) -> Self {
        match value {
            CliNodComplianceMode::Off => Self::Off,
            CliNodComplianceMode::Gentle => Self::Gentle,
            CliNodComplianceMode::Strict => Self::Strict,
        }
    }
}

/// CLI selector for opt-in escalating Fractionation Engine (`Off` by default).
#[cfg_attr(not(target_arch = "wasm32"), derive(ValueEnum))]
#[derive(Debug, Clone, Copy, Eq, PartialEq, Hash)]
pub enum CliFractionationMode {
    Off,
    Gentle,
    Intense,
}

impl From<CliFractionationMode> for FractionationMode {
    fn from(value: CliFractionationMode) -> Self {
        match value {
            CliFractionationMode::Off => Self::Off,
            CliFractionationMode::Gentle => Self::Gentle,
            CliFractionationMode::Intense => Self::Intense,
        }
    }
}

/// CLI selector for opt-in diegetic Mind-Drain / Identity Overwrite mode (`Off` by default).
#[cfg_attr(not(target_arch = "wasm32"), derive(ValueEnum))]
#[derive(Debug, Clone, Copy, Eq, PartialEq, Hash)]
pub enum CliMindDrainMode {
    Off,
    Subtle,
    Intense,
}

impl From<CliMindDrainMode> for MindDrainMode {
    fn from(value: CliMindDrainMode) -> Self {
        match value {
            CliMindDrainMode::Off => Self::Off,
            CliMindDrainMode::Subtle => Self::Subtle,
            CliMindDrainMode::Intense => Self::Intense,
        }
    }
}

/// CLI selector for opt-in Forced Focus Lock active-conditioning gaze drill (`Off` by default).
#[cfg_attr(not(target_arch = "wasm32"), derive(ValueEnum))]
#[derive(Debug, Clone, Copy, Eq, PartialEq, Hash)]
pub enum CliFocusLockMode {
    Off,
    Gentle,
    Strict,
}

impl From<CliFocusLockMode> for ForcedFocusLockMode {
    fn from(value: CliFocusLockMode) -> Self {
        match value {
            CliFocusLockMode::Off => Self::Off,
            CliFocusLockMode::Gentle => Self::Gentle,
            CliFocusLockMode::Strict => Self::Strict,
        }
    }
}

/// CLI selector for opt-in Unreliable Reality perceptual drift mode (`Off` by default).
#[cfg_attr(not(target_arch = "wasm32"), derive(ValueEnum))]
#[derive(Debug, Clone, Copy, Eq, PartialEq, Hash)]
pub enum CliRealityDriftMode {
    Off,
    Subtle,
    Playful,
}

impl From<CliRealityDriftMode> for UnreliableRealityMode {
    fn from(value: CliRealityDriftMode) -> Self {
        match value {
            CliRealityDriftMode::Off => Self::Off,
            CliRealityDriftMode::Subtle => Self::Subtle,
            CliRealityDriftMode::Playful => Self::Playful,
        }
    }
}

/// CLI selector for non-VR stereoscopic 3D desktop rendering mode (AR glasses / 3D displays).
#[cfg_attr(not(target_arch = "wasm32"), derive(ValueEnum))]
#[derive(Debug, Clone, Copy, Eq, PartialEq, Hash)]
pub enum CliStereoDesktopMode {
    Off,
    #[cfg_attr(not(target_arch = "wasm32"), value(name = "full-sbs"))]
    FullSbs,
    #[cfg_attr(not(target_arch = "wasm32"), value(name = "half-sbs"))]
    HalfSbs,
    #[cfg_attr(not(target_arch = "wasm32"), value(name = "top-bottom"))]
    TopBottom,
}

impl From<CliStereoDesktopMode> for StereoDesktopMode {
    fn from(value: CliStereoDesktopMode) -> Self {
        match value {
            CliStereoDesktopMode::Off => Self::Off,
            CliStereoDesktopMode::FullSbs => Self::FullSbs,
            CliStereoDesktopMode::HalfSbs => Self::HalfSbs,
            CliStereoDesktopMode::TopBottom => Self::TopBottom,
        }
    }
}

/// CLI selector for video container decoder backend (`FEAT-51`).
#[cfg_attr(not(target_arch = "wasm32"), derive(ValueEnum))]
#[derive(Debug, Clone, Copy, Eq, PartialEq, Hash)]
pub enum CliVideoBackend {
    Auto,
    Mf,
    Ffmpeg,
    #[cfg_attr(not(target_arch = "wasm32"), value(name = "ffmpeg-cli"))]
    FfmpegCli,
}

impl From<CliVideoBackend> for comply_media::VideoBackendPreference {
    fn from(value: CliVideoBackend) -> Self {
        match value {
            CliVideoBackend::Auto => Self::Auto,
            CliVideoBackend::Mf => Self::WindowsMf,
            CliVideoBackend::Ffmpeg => Self::Ffmpeg,
            CliVideoBackend::FfmpegCli => Self::FfmpegCli,
        }
    }
}

/// CLI selector for OpenXR VR desktop mirror mode (`FEAT-57`).
#[cfg_attr(not(target_arch = "wasm32"), derive(ValueEnum))]
#[derive(Debug, Clone, Copy, Eq, PartialEq, Hash)]
pub enum CliVrMirrorMode {
    Left,
    Right,
    Stereo,
    Off,
}

impl From<CliVrMirrorMode> for VrMirrorMode {
    fn from(value: CliVrMirrorMode) -> Self {
        match value {
            CliVrMirrorMode::Left => Self::LeftEye,
            CliVrMirrorMode::Right => Self::RightEye,
            CliVrMirrorMode::Stereo => Self::StereoBoth,
            CliVrMirrorMode::Off => Self::Off,
        }
    }
}

/// CLI selector for OpenXR VR desktop mirror framing (`FEAT-57`).
#[cfg_attr(not(target_arch = "wasm32"), derive(ValueEnum))]
#[derive(Debug, Clone, Copy, Eq, PartialEq, Hash)]
pub enum CliVrMirrorFraming {
    Fill,
    Fit,
}

impl From<CliVrMirrorFraming> for VrMirrorFraming {
    fn from(value: CliVrMirrorFraming) -> Self {
        match value {
            CliVrMirrorFraming::Fill => Self::FillCrop,
            CliVrMirrorFraming::Fit => Self::FitFullEye,
        }
    }
}

/// CLI selector for photosensitivity safety tier (`FEAT-61`).
#[cfg_attr(not(target_arch = "wasm32"), derive(ValueEnum))]
#[derive(Debug, Clone, Copy, Eq, PartialEq, Hash)]
pub enum CliSafetyTier {
    Strict,
    Gentle,
    Expanded,
}

impl From<CliSafetyTier> for PhotosensitivityTier {
    fn from(value: CliSafetyTier) -> Self {
        match value {
            CliSafetyTier::Strict => Self::StrictSafe,
            CliSafetyTier::Gentle => Self::GentleEntrainment,
            CliSafetyTier::Expanded => Self::ExpandedHypno,
        }
    }
}

/// CLI selector for procedural spiral flow direction (`FEAT-61`).
#[cfg_attr(not(target_arch = "wasm32"), derive(ValueEnum))]
#[derive(Debug, Clone, Copy, Eq, PartialEq, Hash)]
pub enum CliSpiralDirection {
    Inward,
    Outward,
}

impl CliSpiralDirection {
    pub const fn is_inward(self) -> bool {
        matches!(self, Self::Inward)
    }
}

/// CLI selector for local video screen/dome projection (`FEAT-61`).
#[cfg_attr(not(target_arch = "wasm32"), derive(ValueEnum))]
#[derive(Debug, Clone, Copy, Eq, PartialEq, Hash)]
pub enum CliVideoProjection {
    Flat,
    Curved,
    Visor,
    Vr180,
    Vr360,
}

impl From<CliVideoProjection> for VideoProjectionMode {
    fn from(value: CliVideoProjection) -> Self {
        match value {
            CliVideoProjection::Flat => Self::Flat,
            CliVideoProjection::Curved => Self::CurvedMonolith,
            CliVideoProjection::Visor => Self::OpticalVisor,
            CliVideoProjection::Vr180 => Self::Dome180,
            CliVideoProjection::Vr360 => Self::Dome360,
        }
    }
}

/// CLI selector for local video stereoscopic frame packing (`FEAT-61`).
#[cfg_attr(not(target_arch = "wasm32"), derive(ValueEnum))]
#[derive(Debug, Clone, Copy, Eq, PartialEq, Hash)]
pub enum CliVideoStereo {
    Mono,
    Sbs,
    Tb,
}

impl From<CliVideoStereo> for VideoStereoLayout {
    fn from(value: CliVideoStereo) -> Self {
        match value {
            CliVideoStereo::Mono => Self::Mono,
            CliVideoStereo::Sbs => Self::SideBySide,
            CliVideoStereo::Tb => Self::TopBottom,
        }
    }
}

/// Generic `on`/`off` CLI toggle (`FEAT-61`).
#[cfg_attr(not(target_arch = "wasm32"), derive(ValueEnum))]
#[derive(Debug, Clone, Copy, Eq, PartialEq, Hash)]
pub enum CliToggle {
    On,
    Off,
}

impl CliToggle {
    pub const fn as_bool(self) -> bool {
        matches!(self, Self::On)
    }
}

/// CLI selector for synthesized noise bed (`FEAT-61`).
#[cfg_attr(not(target_arch = "wasm32"), derive(ValueEnum))]
#[derive(Debug, Clone, Copy, Eq, PartialEq, Hash)]
pub enum CliNoiseBed {
    Off,
    Pink,
    Brown,
}

impl From<CliNoiseBed> for NoiseBedMode {
    fn from(value: CliNoiseBed) -> Self {
        match value {
            CliNoiseBed::Off => Self::Off,
            CliNoiseBed::Pink => Self::Pink,
            CliNoiseBed::Brown => Self::Brown,
        }
    }
}

/// CLI selector for binaural carrier beat preset (`FEAT-61`).
#[cfg_attr(not(target_arch = "wasm32"), derive(ValueEnum))]
#[derive(Debug, Clone, Copy, Eq, PartialEq, Hash)]
pub enum CliBinauralPreset {
    Off,
    Alpha,
    Theta,
}

impl From<CliBinauralPreset> for BinauralBeatPreset {
    fn from(value: CliBinauralPreset) -> Self {
        match value {
            CliBinauralPreset::Off => Self::Off,
            CliBinauralPreset::Alpha => Self::Alpha10Hz,
            CliBinauralPreset::Theta => Self::Theta5_5Hz,
        }
    }
}

/// CLI selector for curated fallback mantra bank (`FEAT-61`).
#[cfg_attr(not(target_arch = "wasm32"), derive(ValueEnum))]
#[derive(Debug, Clone, Copy, Eq, PartialEq, Hash)]
pub enum CliMantraBank {
    Off,
    #[cfg_attr(
        not(target_arch = "wasm32"),
        value(name = "deep_focus", alias = "deep-focus")
    )]
    DeepFocus,
    #[cfg_attr(
        not(target_arch = "wasm32"),
        value(name = "calm_surrender", alias = "calm-surrender")
    )]
    CalmSurrender,
    #[cfg_attr(
        not(target_arch = "wasm32"),
        value(name = "sleep_drift", alias = "sleep-drift")
    )]
    SleepDrift,
    #[cfg_attr(
        not(target_arch = "wasm32"),
        value(name = "pink_drift", alias = "pink-drift")
    )]
    PinkDrift,
    #[cfg_attr(
        not(target_arch = "wasm32"),
        value(name = "drone_protocol", alias = "drone-protocol")
    )]
    DroneProtocol,
    #[cfg_attr(
        not(target_arch = "wasm32"),
        value(name = "good_pet", alias = "good-pet")
    )]
    GoodPet,
    #[cfg_attr(
        not(target_arch = "wasm32"),
        value(name = "spa_melt", alias = "spa-melt")
    )]
    SpaMelt,
}

impl From<CliMantraBank> for MantraBankPreset {
    fn from(value: CliMantraBank) -> Self {
        match value {
            CliMantraBank::Off => Self::Off,
            CliMantraBank::DeepFocus => Self::DeepFocus,
            CliMantraBank::CalmSurrender => Self::CalmSurrender,
            CliMantraBank::SleepDrift => Self::SleepDrift,
            CliMantraBank::PinkDrift => Self::PinkDrift,
            CliMantraBank::DroneProtocol => Self::DroneProtocol,
            CliMantraBank::GoodPet => Self::GoodPet,
            CliMantraBank::SpaMelt => Self::SpaMelt,
        }
    }
}

/// CLI selector for mantra text display style (`FEAT-61`).
#[cfg_attr(not(target_arch = "wasm32"), derive(ValueEnum))]
#[derive(Debug, Clone, Copy, Eq, PartialEq, Hash)]
pub enum CliMantraStyle {
    Teleprompter,
    Drift,
    Pulse,
}

impl From<CliMantraStyle> for MantraTextStyle {
    fn from(value: CliMantraStyle) -> Self {
        match value {
            CliMantraStyle::Teleprompter => Self::Teleprompter,
            CliMantraStyle::Drift => Self::SoftDrift,
            CliMantraStyle::Pulse => Self::RhythmicPulse,
        }
    }
}

/// CLI selector for Intiface drive source (`FEAT-61`).
#[cfg_attr(not(target_arch = "wasm32"), derive(ValueEnum))]
#[derive(Debug, Clone, Copy, Eq, PartialEq, Hash)]
pub enum CliIntifaceDrive {
    #[cfg_attr(
        not(target_arch = "wasm32"),
        value(name = "audio_breath", alias = "audio-breath")
    )]
    AudioBreath,
    #[cfg_attr(
        not(target_arch = "wasm32"),
        value(name = "sub_bass", alias = "sub-bass")
    )]
    SubBass,
    #[cfg_attr(
        not(target_arch = "wasm32"),
        value(name = "breathing_wave", alias = "breathing-wave")
    )]
    BreathingWave,
    #[cfg_attr(
        not(target_arch = "wasm32"),
        value(name = "sidecar_only", alias = "sidecar-only")
    )]
    SidecarOnly,
}

impl From<CliIntifaceDrive> for IntifaceDriveMode {
    fn from(value: CliIntifaceDrive) -> Self {
        match value {
            CliIntifaceDrive::AudioBreath => Self::AudioAndBreath,
            CliIntifaceDrive::SubBass => Self::SubBassEnvelope,
            CliIntifaceDrive::BreathingWave => Self::BreathingWave,
            CliIntifaceDrive::SidecarOnly => Self::SidecarOnly,
        }
    }
}

/// Command-line & Web URL query launch configuration for COMPLY // VR.
#[cfg_attr(not(target_arch = "wasm32"), derive(Parser))]
#[derive(Resource, Debug, Clone, PartialEq, Default)]
#[cfg_attr(
    not(target_arch = "wasm32"),
    command(
        name = "comply-vr",
        version,
        about = "COMPLY // VR — Bring-Your-Own-Media VR hypnosis & meditation experience"
    )
)]
pub struct LaunchConfig {
    /// Force flatscreen desktop simulator mode instead of OpenXR.
    #[cfg_attr(not(target_arch = "wasm32"), arg(long))]
    pub desktop: bool,

    /// Non-VR stereoscopic 3D desktop output mode (e.g. full-sbs for 3840x1080 RayNeo AR glasses).
    #[cfg_attr(not(target_arch = "wasm32"), arg(long = "stereo-desktop", value_enum))]
    pub stereo_desktop: Option<CliStereoDesktopMode>,

    /// Shorthand for `--stereo-desktop full-sbs` (3840x1080 Full Side-by-Side AR glasses mode).
    #[cfg_attr(not(target_arch = "wasm32"), arg(long))]
    pub sbs: bool,

    /// Target display monitor index for borderless fullscreen launch (e.g. `--monitor 1` for AR glasses).
    #[cfg_attr(not(target_arch = "wasm32"), arg(long, value_name = "INDEX"))]
    pub monitor: Option<usize>,

    /// Launch in borderless fullscreen on the current display (ignored if `--monitor` is specified).
    #[cfg_attr(not(target_arch = "wasm32"), arg(long))]
    pub fullscreen: bool,

    /// Optional custom path to `profile.toml` for isolated user profiles or testing.
    #[cfg_attr(not(target_arch = "wasm32"), arg(long, value_name = "PATH"))]
    pub profile: Option<PathBuf>,

    /// Inter-pupillary distance override in millimeters (52..=76, default 63.0).
    #[cfg_attr(not(target_arch = "wasm32"), arg(long = "ipd-mm", value_name = "MM"))]
    pub ipd_mm: Option<f32>,

    /// Elastic wrist-restraint full-stretch distance in meters (0.15..=0.60, default 0.35).
    #[cfg_attr(
        not(target_arch = "wasm32"),
        arg(long = "restraint-stretch-m", value_name = "METERS")
    )]
    pub restraint_stretch_m: Option<f32>,

    /// Symmetric chair armrest half-width in meters from centerline (0.28..=0.72, default 0.44).
    #[cfg_attr(
        not(target_arch = "wasm32"),
        arg(long = "armrest-half-width", value_name = "METERS")
    )]
    pub armrest_half_width: Option<f32>,

    /// Chair armrest top cushion height in meters above calibrated floor (0.45..=1.10, default 0.745).
    #[cfg_attr(
        not(target_arch = "wasm32"),
        arg(long = "armrest-height", value_name = "METERS")
    )]
    pub armrest_height: Option<f32>,

    /// Chair armrest tether anchor forward Z in meters (-0.65..=-0.10, default -0.34).
    #[cfg_attr(
        not(target_arch = "wasm32"),
        arg(
            long = "armrest-depth",
            value_name = "METERS",
            allow_hyphen_values = true
        )
    )]
    pub armrest_depth: Option<f32>,

    /// Swap Left and Right stereo eyes in the SBS/TB desktop compositor.
    #[cfg_attr(not(target_arch = "wasm32"), arg(long = "swap-eyes"))]
    pub swap_eyes: bool,

    /// Optional local audio or video file to preload at startup.
    #[cfg_attr(not(target_arch = "wasm32"), arg(long, value_name = "PATH"))]
    pub media: Option<PathBuf>,

    /// Launch ready for media-free Open-Ended Mode (`FEAT-46`), clearing any preloaded/remembered media file.
    #[cfg_attr(
        not(target_arch = "wasm32"),
        arg(long = "no-media", default_value_t = false)
    )]
    pub no_media: bool,

    /// Optional environment preset override (e.g. clinical_chamber, retro_crt_lab, monolith_void, dollhouse_salon, drone_hive, medical_suite, padded_cell, kennel_cage, massage_parlor).
    #[cfg_attr(not(target_arch = "wasm32"), arg(long = "env", value_name = "NAME"))]
    pub environment: Option<String>,

    /// Optional audio-only visualizer variant override (e.g. classic_spiral, pinwheel, pendulum, lotus, abyssal_drift, crt).
    #[cfg_attr(
        not(target_arch = "wasm32"),
        arg(long = "visualizer", value_name = "NAME")
    )]
    pub visualizer: Option<String>,

    /// Optional visualizer color palette override (e.g. clinical_cyan, deep_indigo, warm_amber, soft_emerald, bubblegum_glow, cyber_hive, surgical_mint, warm_collar_amber, warm_lotus_amber).
    #[cfg_attr(
        not(target_arch = "wasm32"),
        arg(long = "palette", value_name = "NAME")
    )]
    pub palette: Option<String>,

    /// Optional conditioning mode override (`passive` or `active`).
    #[cfg_attr(not(target_arch = "wasm32"), arg(long = "mode", value_enum))]
    pub mode: Option<CliConditioningMode>,

    /// Optional session end behavior override (`aftercare` or `sleep-fade`).
    #[cfg_attr(not(target_arch = "wasm32"), arg(long = "end-behavior", value_enum))]
    pub end_behavior: Option<CliEndBehavior>,

    /// Optional default viewing posture override (`reclined` or `upright`).
    #[cfg_attr(not(target_arch = "wasm32"), arg(long = "posture", value_enum))]
    pub posture: Option<CliPostureMode>,

    /// Skip the Lock-In cinematic sequence automatically when starting a session.
    #[cfg_attr(not(target_arch = "wasm32"), arg(long = "skip-lock-in"))]
    pub skip_lock_in: bool,

    /// Opt-in Unreliable Reality perceptual drift mode during conditioning (off, subtle, playful; default off).
    #[cfg_attr(not(target_arch = "wasm32"), arg(long = "reality-drift", value_enum))]
    pub reality_drift: Option<CliRealityDriftMode>,

    /// Opt-in Forced Focus Lock gaze-tracked target ring mode (off, gentle, strict; default off).
    #[cfg_attr(not(target_arch = "wasm32"), arg(long = "focus-lock", value_enum))]
    pub focus_lock: Option<CliFocusLockMode>,

    /// Opt-in diegetic Mind-Drain / Identity Overwrite telemetry & peripheral tunneling (off, subtle, intense; default off).
    #[cfg_attr(not(target_arch = "wasm32"), arg(long = "mind-drain", value_enum))]
    pub mind_drain: Option<CliMindDrainMode>,

    /// Opt-in escalating Fractionation Engine macro cycles (off, gentle, intense; default off).
    #[cfg_attr(not(target_arch = "wasm32"), arg(long = "fractionation", value_enum))]
    pub fractionation: Option<CliFractionationMode>,

    /// Opt-in Physical Nod-to-Confirm compliance prompts (off, gentle, strict; default off).
    #[cfg_attr(not(target_arch = "wasm32"), arg(long = "nod-prompts", value_enum))]
    pub nod_prompts: Option<CliNodComplianceMode>,

    /// Opt-in Dual-Stream Cognitive Overload ("Split-Mind"; off, subtle, intense; default off).
    #[cfg_attr(
        not(target_arch = "wasm32"),
        arg(long = "cognitive-overload", value_enum)
    )]
    pub cognitive_overload: Option<CliCognitiveOverloadMode>,

    /// Opt-in Gaze Enforcement / Look-Away Punishment mode (off, mild, strict; default off).
    #[cfg_attr(not(target_arch = "wasm32"), arg(long = "gaze-punishment", value_enum))]
    pub gaze_punishment: Option<CliGazePunishmentMode>,

    /// Pause primary media playback when looking away > 1.5s (independent toggle; default false).
    #[cfg_attr(
        not(target_arch = "wasm32"),
        arg(long = "pause-on-look-away", default_value_t = false)
    )]
    pub pause_on_look_away: bool,

    /// Intiface look-away mode when gaze enforcement is active (`denial` or `pulse`; default `denial`).
    #[cfg_attr(
        not(target_arch = "wasm32"),
        arg(long = "gaze-punishment-intiface", value_enum)
    )]
    pub gaze_punishment_intiface: Option<CliGazePunishmentIntifaceMode>,

    /// Enable Intiface Central local external haptics (Buttplug v3 WebSocket) on startup.
    #[cfg_attr(not(target_arch = "wasm32"), arg(long))]
    pub intiface: bool,

    /// Custom Intiface Central WebSocket endpoint (default ws://127.0.0.1:12345).
    #[cfg_attr(
        not(target_arch = "wasm32"),
        arg(long = "intiface-url", value_name = "WS_URL")
    )]
    pub intiface_url: Option<String>,

    /// Preferred local video decoder backend (`auto`, `mf`, `ffmpeg`, `ffmpeg-cli`; default `auto`, FEAT-51).
    #[cfg_attr(not(target_arch = "wasm32"), arg(long = "video-backend", value_enum))]
    pub video_backend: Option<CliVideoBackend>,

    /// OpenXR VR desktop companion mirror mode (`left`, `right`, `stereo`, `off`; default `left`, FEAT-57).
    #[cfg_attr(not(target_arch = "wasm32"), arg(long = "vr-mirror", value_enum))]
    pub vr_mirror: Option<CliVrMirrorMode>,

    /// Shorthand for `--vr-mirror off` (disables OpenXR VR desktop window mirror, FEAT-57).
    #[cfg_attr(
        not(target_arch = "wasm32"),
        arg(long = "no-vr-mirror", default_value_t = false)
    )]
    pub no_vr_mirror: bool,

    /// OpenXR VR desktop mirror framing (`fill` 16:9 center-crop or `fit` full eye FOV; default `fill`, FEAT-57).
    #[cfg_attr(
        not(target_arch = "wasm32"),
        arg(long = "vr-mirror-framing", value_enum)
    )]
    pub vr_mirror_framing: Option<CliVrMirrorFraming>,

    /// Automatically skip Reception check-in after boot calibration and launch into Lock-In (`FEAT-61`).
    #[cfg_attr(
        not(target_arch = "wasm32"),
        arg(
            long = "skip-intake",
            visible_alias = "auto-start",
            default_value_t = false
        )
    )]
    pub skip_intake: bool,

    /// Photosensitivity safety tier (`strict`, `gentle`, `expanded`, `FEAT-61`).
    #[cfg_attr(not(target_arch = "wasm32"), arg(long = "safety-tier", value_enum))]
    pub safety_tier: Option<CliSafetyTier>,

    /// Explicit informed consent confirmation for Tier 3 Expanded Hypno when using `--skip-intake` (`FEAT-61`).
    #[cfg_attr(
        not(target_arch = "wasm32"),
        arg(long = "confirm-tier3", default_value_t = false)
    )]
    pub confirm_tier3: bool,

    /// Explicit informed consent confirmation for Painful look-away aversion when using `--skip-intake` (`FEAT-61`).
    #[cfg_attr(
        not(target_arch = "wasm32"),
        arg(long = "confirm-painful", default_value_t = false)
    )]
    pub confirm_painful: bool,

    /// Procedural visualizer spiral flow direction (`inward` or `outward`, `FEAT-61`).
    #[cfg_attr(
        not(target_arch = "wasm32"),
        arg(long = "spiral-direction", value_enum)
    )]
    pub spiral_direction: Option<CliSpiralDirection>,

    /// Override screen/dome projection for attached video (`flat`, `curved`, `visor`, `vr180`, `vr360`, `FEAT-61`).
    #[cfg_attr(
        not(target_arch = "wasm32"),
        arg(long = "video-projection", value_enum)
    )]
    pub video_projection: Option<CliVideoProjection>,

    /// Override stereoscopic layout for attached video (`mono`, `sbs`, `tb`, `FEAT-61`).
    #[cfg_attr(not(target_arch = "wasm32"), arg(long = "video-stereo", value_enum))]
    pub video_stereo: Option<CliVideoStereo>,

    /// Spatial chamber ambient hum (`on` or `off`, `FEAT-61`).
    #[cfg_attr(not(target_arch = "wasm32"), arg(long = "chamber-hum", value_enum))]
    pub chamber_hum: Option<CliToggle>,

    /// Synthesized ambient noise bed (`off`, `pink`, `brown`, `FEAT-61`).
    #[cfg_attr(not(target_arch = "wasm32"), arg(long = "noise-bed", value_enum))]
    pub noise_bed: Option<CliNoiseBed>,

    /// Binaural carrier beat preset (`off`, `alpha`, `theta`, `FEAT-61`).
    #[cfg_attr(not(target_arch = "wasm32"), arg(long = "binaural", value_enum))]
    pub binaural: Option<CliBinauralPreset>,

    /// Relative synthesized ambient bed gain (`0.0..=1.0`, `FEAT-61`).
    #[cfg_attr(
        not(target_arch = "wasm32"),
        arg(long = "synth-gain", value_name = "GAIN")
    )]
    pub synth_gain: Option<f32>,

    /// Fallback curated mantra bank preset (`FEAT-61`).
    #[cfg_attr(not(target_arch = "wasm32"), arg(long = "mantra-bank", value_enum))]
    pub mantra_bank: Option<CliMantraBank>,

    /// Mantra caption visual presentation style (`teleprompter`, `drift`, `pulse`, `FEAT-61`).
    #[cfg_attr(not(target_arch = "wasm32"), arg(long = "mantra-style", value_enum))]
    pub mantra_style: Option<CliMantraStyle>,

    /// Opt-in local microphone breath-pacer sync (`on` or `off`, `FEAT-61`).
    #[cfg_attr(not(target_arch = "wasm32"), arg(long = "mic-breath", value_enum))]
    pub mic_breath: Option<CliToggle>,

    /// Intiface Central haptic drive source (`audio_breath`, `sub_bass`, `breathing_wave`, `sidecar_only`, `FEAT-61`).
    #[cfg_attr(not(target_arch = "wasm32"), arg(long = "intiface-drive", value_enum))]
    pub intiface_drive: Option<CliIntifaceDrive>,

    /// Intiface Central max intensity ceiling (`0.05..=1.0`, `FEAT-61`).
    #[cfg_attr(
        not(target_arch = "wasm32"),
        arg(long = "intiface-cap", value_name = "CAP")
    )]
    pub intiface_cap: Option<f32>,

    /// Elastic wrist-restraint pull controller haptics (`on` or `off`, `FEAT-61`).
    #[cfg_attr(not(target_arch = "wasm32"), arg(long = "elastic-haptics", value_enum))]
    pub elastic_haptics: Option<CliToggle>,

    /// Ephemeral RAM-only subject designation override for Mind-Drain / Drone Hive HUDs (`FEAT-61`).
    #[cfg_attr(
        not(target_arch = "wasm32"),
        arg(long = "designation", value_name = "TEXT")
    )]
    pub designation: Option<String>,
}

#[cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]
fn percent_decode(raw: &str) -> String {
    let bytes = raw.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'+' => {
                out.push(b' ');
                i += 1;
            }
            b'%' if i + 2 < bytes.len() => {
                if let Ok(hex) = std::str::from_utf8(&bytes[i + 1..i + 3])
                    && let Ok(val) = u8::from_str_radix(hex, 16)
                {
                    out.push(val);
                    i += 3;
                    continue;
                }
                out.push(bytes[i]);
                i += 1;
            }
            b => {
                out.push(b);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]
fn parse_query_bool(val: &str) -> bool {
    matches!(
        val.trim().to_ascii_lowercase().as_str(),
        "" | "1" | "true" | "yes" | "on"
    )
}

/// Parses URL query parameters (e.g. `?env=clinical_chamber&no_media=1&gaze_punishment=mild`)
/// into [`LaunchConfig`] for WebAssembly desktop launches (`FEAT-47`).
#[cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]
pub fn parse_launch_config_from_query_string(query: &str) -> LaunchConfig {
    let mut cfg = LaunchConfig {
        desktop: true,
        ..LaunchConfig::default()
    };

    let trimmed = query.trim().strip_prefix('?').unwrap_or(query.trim());
    if trimmed.is_empty() {
        return cfg;
    }

    for pair in trimmed.split('&') {
        if pair.is_empty() {
            continue;
        }
        let (k_raw, v_raw) = pair.split_once('=').unwrap_or((pair, ""));
        let key = percent_decode(k_raw).to_ascii_lowercase();
        let val = percent_decode(v_raw);
        let val_lc = val.trim().to_ascii_lowercase();

        match key.as_str() {
            "env" => cfg.environment = Some(val),
            "visualizer" => cfg.visualizer = Some(val),
            "palette" => cfg.palette = Some(val),
            "no_media" | "no-media" => cfg.no_media = parse_query_bool(&val),
            "skip_lock_in" | "skip-lock-in" => cfg.skip_lock_in = parse_query_bool(&val),
            "sbs" => cfg.sbs = parse_query_bool(&val),
            "swap_eyes" | "swap-eyes" => cfg.swap_eyes = parse_query_bool(&val),
            "pause_on_look_away" | "pause-on-look-away" => {
                cfg.pause_on_look_away = parse_query_bool(&val);
            }
            "ipd_mm" | "ipd-mm" => {
                if let Ok(v) = val.parse::<f32>() {
                    cfg.ipd_mm = Some(v);
                }
            }
            "stereo_desktop" | "stereo-desktop" => {
                cfg.stereo_desktop = match val_lc.as_str() {
                    "off" => Some(CliStereoDesktopMode::Off),
                    "full-sbs" | "full_sbs" => Some(CliStereoDesktopMode::FullSbs),
                    "half-sbs" | "half_sbs" => Some(CliStereoDesktopMode::HalfSbs),
                    "top-bottom" | "top_bottom" => Some(CliStereoDesktopMode::TopBottom),
                    _ => cfg.stereo_desktop,
                };
            }
            "mode" => {
                cfg.mode = match val_lc.as_str() {
                    "passive" | "passive_surrender" => Some(CliConditioningMode::Passive),
                    "active" | "active_resistance" => Some(CliConditioningMode::Active),
                    _ => cfg.mode,
                };
            }
            "end_behavior" | "end-behavior" => {
                cfg.end_behavior = match val_lc.as_str() {
                    "aftercare" => Some(CliEndBehavior::Aftercare),
                    "sleep-fade" | "sleep_fade" => Some(CliEndBehavior::SleepFade),
                    _ => cfg.end_behavior,
                };
            }
            "posture" => {
                cfg.posture = match val_lc.as_str() {
                    "reclined" => Some(CliPostureMode::Reclined),
                    "upright" => Some(CliPostureMode::Upright),
                    _ => cfg.posture,
                };
            }
            "reality_drift" | "reality-drift" => {
                cfg.reality_drift = match val_lc.as_str() {
                    "off" => Some(CliRealityDriftMode::Off),
                    "subtle" => Some(CliRealityDriftMode::Subtle),
                    "playful" => Some(CliRealityDriftMode::Playful),
                    _ => cfg.reality_drift,
                };
            }
            "focus_lock" | "focus-lock" => {
                cfg.focus_lock = match val_lc.as_str() {
                    "off" => Some(CliFocusLockMode::Off),
                    "gentle" => Some(CliFocusLockMode::Gentle),
                    "strict" => Some(CliFocusLockMode::Strict),
                    _ => cfg.focus_lock,
                };
            }
            "mind_drain" | "mind-drain" => {
                cfg.mind_drain = match val_lc.as_str() {
                    "off" => Some(CliMindDrainMode::Off),
                    "subtle" => Some(CliMindDrainMode::Subtle),
                    "intense" => Some(CliMindDrainMode::Intense),
                    _ => cfg.mind_drain,
                };
            }
            "fractionation" => {
                cfg.fractionation = match val_lc.as_str() {
                    "off" => Some(CliFractionationMode::Off),
                    "gentle" => Some(CliFractionationMode::Gentle),
                    "intense" => Some(CliFractionationMode::Intense),
                    _ => cfg.fractionation,
                };
            }
            "nod_prompts" | "nod-prompts" => {
                cfg.nod_prompts = match val_lc.as_str() {
                    "off" => Some(CliNodComplianceMode::Off),
                    "gentle" => Some(CliNodComplianceMode::Gentle),
                    "strict" => Some(CliNodComplianceMode::Strict),
                    _ => cfg.nod_prompts,
                };
            }
            "cognitive_overload" | "cognitive-overload" => {
                cfg.cognitive_overload = match val_lc.as_str() {
                    "off" => Some(CliCognitiveOverloadMode::Off),
                    "subtle" => Some(CliCognitiveOverloadMode::Subtle),
                    "intense" => Some(CliCognitiveOverloadMode::Intense),
                    _ => cfg.cognitive_overload,
                };
            }
            "gaze_punishment" | "gaze-punishment" => {
                cfg.gaze_punishment = match val_lc.as_str() {
                    "off" => Some(CliGazePunishmentMode::Off),
                    "mild" => Some(CliGazePunishmentMode::Mild),
                    "strict" => Some(CliGazePunishmentMode::Strict),
                    "painful" => Some(CliGazePunishmentMode::Painful),
                    _ => cfg.gaze_punishment,
                };
            }
            "gaze_punishment_intiface" | "gaze-punishment-intiface" => {
                cfg.gaze_punishment_intiface = match val_lc.as_str() {
                    "denial" | "pleasure_denial" => Some(CliGazePunishmentIntifaceMode::Denial),
                    "pulse" | "aversive_pulse" => Some(CliGazePunishmentIntifaceMode::Pulse),
                    _ => cfg.gaze_punishment_intiface,
                };
            }
            "intiface" => cfg.intiface = parse_query_bool(&val),
            "intiface_url" | "intiface-url" => cfg.intiface_url = Some(val),
            "skip_intake" | "skip-intake" => cfg.skip_intake = parse_query_bool(&val),
            "confirm_tier3" | "confirm-tier3" => cfg.confirm_tier3 = parse_query_bool(&val),
            "confirm_painful" | "confirm-painful" => cfg.confirm_painful = parse_query_bool(&val),
            "restraint_stretch_m" | "restraint-stretch-m" => {
                if let Ok(v) = val.parse::<f32>() {
                    cfg.restraint_stretch_m = Some(v);
                }
            }
            "armrest_half_width" | "armrest-half-width" => {
                if let Ok(v) = val.parse::<f32>() {
                    cfg.armrest_half_width = Some(v);
                }
            }
            "armrest_height" | "armrest-height" => {
                if let Ok(v) = val.parse::<f32>() {
                    cfg.armrest_height = Some(v);
                }
            }
            "armrest_depth" | "armrest-depth" => {
                if let Ok(v) = val.parse::<f32>() {
                    cfg.armrest_depth = Some(v);
                }
            }
            "safety_tier" | "safety-tier" => {
                cfg.safety_tier = match val_lc.as_str() {
                    "strict" | "strict_safe" => Some(CliSafetyTier::Strict),
                    "gentle" | "gentle_entrainment" => Some(CliSafetyTier::Gentle),
                    "expanded" | "expanded_hypno" => Some(CliSafetyTier::Expanded),
                    _ => cfg.safety_tier,
                };
            }
            "spiral_direction" | "spiral-direction" => {
                cfg.spiral_direction = match val_lc.as_str() {
                    "inward" => Some(CliSpiralDirection::Inward),
                    "outward" => Some(CliSpiralDirection::Outward),
                    _ => cfg.spiral_direction,
                };
            }
            "video_projection" | "video-projection" => {
                cfg.video_projection = match val_lc.as_str() {
                    "flat" => Some(CliVideoProjection::Flat),
                    "curved" => Some(CliVideoProjection::Curved),
                    "visor" => Some(CliVideoProjection::Visor),
                    "vr180" => Some(CliVideoProjection::Vr180),
                    "vr360" => Some(CliVideoProjection::Vr360),
                    _ => cfg.video_projection,
                };
            }
            "video_stereo" | "video-stereo" => {
                cfg.video_stereo = match val_lc.as_str() {
                    "mono" => Some(CliVideoStereo::Mono),
                    "sbs" => Some(CliVideoStereo::Sbs),
                    "tb" => Some(CliVideoStereo::Tb),
                    _ => cfg.video_stereo,
                };
            }
            "chamber_hum" | "chamber-hum" => {
                cfg.chamber_hum = match val_lc.as_str() {
                    "on" | "1" | "true" => Some(CliToggle::On),
                    "off" | "0" | "false" => Some(CliToggle::Off),
                    _ => cfg.chamber_hum,
                };
            }
            "noise_bed" | "noise-bed" => {
                cfg.noise_bed = match val_lc.as_str() {
                    "off" => Some(CliNoiseBed::Off),
                    "pink" => Some(CliNoiseBed::Pink),
                    "brown" => Some(CliNoiseBed::Brown),
                    _ => cfg.noise_bed,
                };
            }
            "binaural" => {
                cfg.binaural = match val_lc.as_str() {
                    "off" => Some(CliBinauralPreset::Off),
                    "alpha" => Some(CliBinauralPreset::Alpha),
                    "theta" => Some(CliBinauralPreset::Theta),
                    _ => cfg.binaural,
                };
            }
            "synth_gain" | "synth-gain" => {
                if let Ok(v) = val.parse::<f32>() {
                    cfg.synth_gain = Some(v);
                }
            }
            "mantra_bank" | "mantra-bank" => {
                cfg.mantra_bank = match val_lc.as_str() {
                    "off" => Some(CliMantraBank::Off),
                    "deep_focus" | "deep-focus" => Some(CliMantraBank::DeepFocus),
                    "calm_surrender" | "calm-surrender" => Some(CliMantraBank::CalmSurrender),
                    "sleep_drift" | "sleep-drift" => Some(CliMantraBank::SleepDrift),
                    "pink_drift" | "pink-drift" => Some(CliMantraBank::PinkDrift),
                    "drone_protocol" | "drone-protocol" => Some(CliMantraBank::DroneProtocol),
                    "good_pet" | "good-pet" => Some(CliMantraBank::GoodPet),
                    "spa_melt" | "spa-melt" => Some(CliMantraBank::SpaMelt),
                    _ => cfg.mantra_bank,
                };
            }
            "mantra_style" | "mantra-style" => {
                cfg.mantra_style = match val_lc.as_str() {
                    "teleprompter" => Some(CliMantraStyle::Teleprompter),
                    "drift" | "soft_drift" => Some(CliMantraStyle::Drift),
                    "pulse" | "rhythmic_pulse" => Some(CliMantraStyle::Pulse),
                    _ => cfg.mantra_style,
                };
            }
            "mic_breath" | "mic-breath" => {
                cfg.mic_breath = match val_lc.as_str() {
                    "on" | "1" | "true" => Some(CliToggle::On),
                    "off" | "0" | "false" => Some(CliToggle::Off),
                    _ => cfg.mic_breath,
                };
            }
            "intiface_drive" | "intiface-drive" => {
                cfg.intiface_drive = match val_lc.as_str() {
                    "audio_breath" | "audio-breath" => Some(CliIntifaceDrive::AudioBreath),
                    "sub_bass" | "sub-bass" => Some(CliIntifaceDrive::SubBass),
                    "breathing_wave" | "breathing-wave" => Some(CliIntifaceDrive::BreathingWave),
                    "sidecar_only" | "sidecar-only" => Some(CliIntifaceDrive::SidecarOnly),
                    _ => cfg.intiface_drive,
                };
            }
            "intiface_cap" | "intiface-cap" => {
                if let Ok(v) = val.parse::<f32>() {
                    cfg.intiface_cap = Some(v);
                }
            }
            "elastic_haptics" | "elastic-haptics" => {
                cfg.elastic_haptics = match val_lc.as_str() {
                    "on" | "1" | "true" => Some(CliToggle::On),
                    "off" | "0" | "false" => Some(CliToggle::Off),
                    _ => cfg.elastic_haptics,
                };
            }
            "designation" => cfg.designation = Some(val),
            _ => {}
        }
    }

    cfg
}

impl LaunchConfig {
    /// Resolves explicit CLI stereo desktop mode override, if provided.
    pub fn resolved_stereo_mode(&self) -> Option<StereoDesktopMode> {
        if let Some(mode) = self.stereo_desktop {
            Some(mode.into())
        } else if self.sbs {
            Some(StereoDesktopMode::FullSbs)
        } else {
            None
        }
    }

    /// Returns `true` whenever desktop simulator mode should be forced (either `--desktop` or any SBS flag).
    pub fn should_force_desktop(&self) -> bool {
        self.desktop || self.resolved_stereo_mode().is_some_and(|m| m.is_active())
    }

    /// Resolves explicit OpenXR VR desktop mirror mode override (`--no-vr-mirror` wins over `--vr-mirror`).
    pub fn resolved_vr_mirror_mode(&self) -> Option<VrMirrorMode> {
        if self.no_vr_mirror {
            Some(VrMirrorMode::Off)
        } else {
            self.vr_mirror.map(Into::into)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_defaults() {
        let cfg = LaunchConfig::try_parse_from(["comply-vr"]).expect("default parse");
        assert!(!cfg.desktop);
        assert!(!cfg.sbs);
        assert_eq!(cfg.stereo_desktop, None);
        assert_eq!(cfg.resolved_stereo_mode(), None);
        assert_eq!(cfg.monitor, None);
        assert_eq!(cfg.ipd_mm, None);
        assert_eq!(cfg.restraint_stretch_m, None);
        assert_eq!(cfg.armrest_half_width, None);
        assert_eq!(cfg.armrest_height, None);
        assert_eq!(cfg.armrest_depth, None);
        assert!(!cfg.swap_eyes);
        assert_eq!(cfg.media, None);
        assert!(!cfg.no_media);
        assert_eq!(cfg.environment, None);
        assert_eq!(cfg.visualizer, None);
        assert_eq!(cfg.reality_drift, None);
        assert_eq!(cfg.focus_lock, None);
        assert_eq!(cfg.mind_drain, None);
        assert_eq!(cfg.fractionation, None);
        assert_eq!(cfg.nod_prompts, None);
        assert_eq!(cfg.cognitive_overload, None);
        assert_eq!(cfg.gaze_punishment, None);
        assert!(!cfg.pause_on_look_away);
        assert_eq!(cfg.gaze_punishment_intiface, None);
        assert!(!cfg.intiface);
        assert_eq!(cfg.intiface_url, None);
        assert_eq!(cfg.video_backend, None);
        assert_eq!(cfg.vr_mirror, None);
        assert!(!cfg.no_vr_mirror);
        assert_eq!(cfg.vr_mirror_framing, None);
        assert_eq!(cfg.resolved_vr_mirror_mode(), None);
    }

    #[test]
    fn parses_all_flags() {
        let cfg = LaunchConfig::try_parse_from([
            "comply-vr",
            "--desktop",
            "--sbs",
            "--monitor",
            "1",
            "--ipd-mm",
            "65.5",
            "--restraint-stretch-m",
            "0.42",
            "--armrest-half-width",
            "0.52",
            "--armrest-height",
            "0.80",
            "--armrest-depth",
            "-0.40",
            "--swap-eyes",
            "--media",
            "sessions/intro.mp3",
            "--no-media",
            "--env",
            "clinical_chamber",
            "--visualizer",
            "classic_spiral",
            "--reality-drift",
            "playful",
            "--focus-lock",
            "strict",
            "--mind-drain",
            "intense",
            "--fractionation",
            "gentle",
            "--nod-prompts",
            "strict",
            "--cognitive-overload",
            "intense",
            "--gaze-punishment",
            "strict",
            "--pause-on-look-away",
            "--gaze-punishment-intiface",
            "pulse",
            "--intiface",
            "--intiface-url",
            "ws://127.0.0.1:54321",
            "--video-backend",
            "mf",
        ])
        .expect("flag parse");

        assert!(cfg.desktop);
        assert!(cfg.sbs);
        assert_eq!(cfg.resolved_stereo_mode(), Some(StereoDesktopMode::FullSbs));
        assert!(cfg.should_force_desktop());
        assert_eq!(cfg.monitor, Some(1));
        assert_eq!(cfg.ipd_mm, Some(65.5));
        assert_eq!(cfg.restraint_stretch_m, Some(0.42));
        assert_eq!(cfg.armrest_half_width, Some(0.52));
        assert_eq!(cfg.armrest_height, Some(0.80));
        assert_eq!(cfg.armrest_depth, Some(-0.40));
        assert!(cfg.swap_eyes);
        assert_eq!(cfg.media, Some(PathBuf::from("sessions/intro.mp3")));
        assert!(cfg.no_media);
        assert_eq!(cfg.environment.as_deref(), Some("clinical_chamber"));
        assert_eq!(cfg.visualizer.as_deref(), Some("classic_spiral"));
        assert_eq!(cfg.reality_drift, Some(CliRealityDriftMode::Playful));
        assert_eq!(cfg.focus_lock, Some(CliFocusLockMode::Strict));
        assert_eq!(cfg.mind_drain, Some(CliMindDrainMode::Intense));
        assert_eq!(cfg.fractionation, Some(CliFractionationMode::Gentle));
        assert_eq!(cfg.nod_prompts, Some(CliNodComplianceMode::Strict));
        assert_eq!(
            cfg.cognitive_overload,
            Some(CliCognitiveOverloadMode::Intense)
        );
        assert_eq!(cfg.gaze_punishment, Some(CliGazePunishmentMode::Strict));
        assert!(cfg.pause_on_look_away);
        assert_eq!(
            cfg.gaze_punishment_intiface,
            Some(CliGazePunishmentIntifaceMode::Pulse)
        );
        assert!(cfg.intiface);
        assert_eq!(cfg.intiface_url.as_deref(), Some("ws://127.0.0.1:54321"));
        assert_eq!(cfg.video_backend, Some(CliVideoBackend::Mf));
        assert_eq!(
            comply_media::VideoBackendPreference::from(CliVideoBackend::Mf),
            comply_media::VideoBackendPreference::WindowsMf
        );

        let half = LaunchConfig::try_parse_from(["comply-vr", "--stereo-desktop", "half-sbs"])
            .expect("half-sbs parse");
        assert_eq!(
            half.resolved_stereo_mode(),
            Some(StereoDesktopMode::HalfSbs)
        );
        assert!(half.should_force_desktop());

        for (arg, expected) in [
            ("auto", comply_media::VideoBackendPreference::Auto),
            ("mf", comply_media::VideoBackendPreference::WindowsMf),
            ("ffmpeg", comply_media::VideoBackendPreference::Ffmpeg),
            (
                "ffmpeg-cli",
                comply_media::VideoBackendPreference::FfmpegCli,
            ),
        ] {
            let parsed = LaunchConfig::try_parse_from(["comply-vr", "--video-backend", arg])
                .expect("video-backend parse");
            let pref: comply_media::VideoBackendPreference =
                parsed.video_backend.expect("video_backend").into();
            assert_eq!(pref, expected);
        }

        let painful_cli =
            LaunchConfig::try_parse_from(["comply-vr", "--gaze-punishment", "painful"])
                .expect("painful CLI parse");
        assert_eq!(
            painful_cli.gaze_punishment,
            Some(CliGazePunishmentMode::Painful)
        );

        let mirror_stereo = LaunchConfig::try_parse_from([
            "comply-vr",
            "--vr-mirror",
            "stereo",
            "--vr-mirror-framing",
            "fit",
        ])
        .expect("vr-mirror CLI parse");
        assert_eq!(
            mirror_stereo.resolved_vr_mirror_mode(),
            Some(VrMirrorMode::StereoBoth)
        );
        assert_eq!(
            mirror_stereo.vr_mirror_framing.map(VrMirrorFraming::from),
            Some(VrMirrorFraming::FitFullEye)
        );

        let no_mirror =
            LaunchConfig::try_parse_from(["comply-vr", "--vr-mirror", "right", "--no-vr-mirror"])
                .expect("no-vr-mirror CLI parse");
        assert!(no_mirror.no_vr_mirror);
        assert_eq!(no_mirror.resolved_vr_mirror_mode(), Some(VrMirrorMode::Off));
    }

    #[test]
    fn parses_web_query_string_parameters() {
        let cfg = parse_launch_config_from_query_string(
            "?env=padded_cell&visualizer=lotus&palette=surgical_mint&no_media=1&gaze_punishment=painful&pause_on_look_away=1&mode=passive&end_behavior=aftercare&skip_lock_in=1&sbs=1&ipd_mm=64.5",
        );
        assert!(cfg.desktop);
        assert_eq!(cfg.environment.as_deref(), Some("padded_cell"));
        assert_eq!(cfg.visualizer.as_deref(), Some("lotus"));
        assert_eq!(cfg.palette.as_deref(), Some("surgical_mint"));
        assert!(cfg.no_media);
        assert_eq!(cfg.gaze_punishment, Some(CliGazePunishmentMode::Painful));
        assert!(cfg.pause_on_look_away);
        assert_eq!(cfg.mode, Some(CliConditioningMode::Passive));
        assert_eq!(cfg.end_behavior, Some(CliEndBehavior::Aftercare));
        assert!(cfg.skip_lock_in);
        assert!(cfg.sbs);
        assert_eq!(cfg.ipd_mm, Some(64.5));
    }

    #[test]
    fn exported_cli_args_and_web_query_round_trip_through_parser() {
        use comply_safety::PhotosensitivityTier;
        use comply_visuals::{CliExportSnapshot, format_session_cli_args};

        let snap = CliExportSnapshot {
            is_desktop: false,
            stereo_desktop_mode: StereoDesktopMode::HalfSbs,
            swap_stereo_eyes: true,
            vr_mirror_mode: VrMirrorMode::StereoBoth,
            vr_mirror_framing: VrMirrorFraming::FitFullEye,
            ipd_mm: 65.5,
            restraint_max_stretch_m: 0.42,
            armrest_half_width_m: 0.52,
            armrest_height_m: 0.80,
            armrest_forward_z_m: -0.40,
            selected_file: Some(PathBuf::from(r"D:\Sessions Folder\deep loop.mp4")),
            selected_is_video: true,
            video_projection: VideoProjectionMode::Dome180,
            video_stereo: VideoStereoLayout::SideBySide,
            environment: "drone_hive".to_string(),
            visualizer_mode: "breathing_mandala".to_string(),
            visualizer_palette: "cyber_hive".to_string(),
            spiral_inward: false,
            conditioning_mode: ConditioningMode::PassiveSurrender,
            end_behavior: EndBehavior::SleepFade,
            posture: PostureMode::Upright,
            unreliable_reality: UnreliableRealityMode::Playful,
            focus_lock: ForcedFocusLockMode::Strict,
            mind_drain: MindDrainMode::Intense,
            fractionation: FractionationMode::Intense,
            nod_compliance: NodComplianceMode::Gentle,
            cognitive_overload: CognitiveOverloadMode::Intense,
            gaze_punishment: GazePunishmentMode::Painful,
            pause_media_on_look_away: true,
            gaze_punishment_intiface_mode: GazePunishmentIntifaceMode::AversivePulse,
            chamber_hum_enabled: false,
            noise_bed: NoiseBedMode::Brown,
            binaural_preset: BinauralBeatPreset::Theta5_5Hz,
            synth_gain: 0.35,
            mantra_preset: MantraBankPreset::DroneProtocol,
            mantra_style: MantraTextStyle::RhythmicPulse,
            mic_breath_enabled: true,
            intiface_enabled: true,
            intiface_endpoint: "ws://127.0.0.1:54321".to_string(),
            intiface_drive_mode: IntifaceDriveMode::BreathingWave,
            intiface_max_intensity: 0.65,
            elastic_restraint_haptics: false,
            session_designation: Some("DRONE 07".to_string()),
            photosensitivity_tier: PhotosensitivityTier::ExpandedHypno,
            expanded_hypno_acknowledged: true,
            painful_punishment_acknowledged: true,
            photic_headset_active: true,
        };

        let export = format_session_cli_args(&snap);
        assert!(export.included_skip_intake);
        assert!(export.excluded_ram_only_photic);

        let mut argv = vec!["comply-vr".to_string()];
        argv.extend(export.tokens.clone());
        let parsed = LaunchConfig::try_parse_from(argv).expect("exported CLI tokens must parse");

        assert!(parsed.skip_intake);
        assert_eq!(
            parsed.resolved_stereo_mode(),
            Some(StereoDesktopMode::HalfSbs)
        );
        assert!(parsed.swap_eyes);
        assert_eq!(parsed.ipd_mm, Some(65.5));
        assert_eq!(parsed.restraint_stretch_m, Some(0.42));
        assert_eq!(parsed.armrest_half_width, Some(0.52));
        assert_eq!(parsed.armrest_height, Some(0.8));
        assert_eq!(parsed.armrest_depth, Some(-0.4));
        assert_eq!(
            parsed.media,
            Some(PathBuf::from(r"D:\Sessions Folder\deep loop.mp4"))
        );
        assert_eq!(
            parsed.video_projection.map(VideoProjectionMode::from),
            Some(VideoProjectionMode::Dome180)
        );
        assert_eq!(
            parsed.video_stereo.map(VideoStereoLayout::from),
            Some(VideoStereoLayout::SideBySide)
        );
        assert_eq!(parsed.environment.as_deref(), Some("drone_hive"));
        assert_eq!(parsed.visualizer.as_deref(), Some("breathing_mandala"));
        assert_eq!(parsed.palette.as_deref(), Some("cyber_hive"));
        assert!(!parsed.spiral_direction.expect("spiral dir").is_inward());
        assert_eq!(
            parsed.mode.map(ConditioningMode::from),
            Some(ConditioningMode::PassiveSurrender)
        );
        assert_eq!(
            parsed.end_behavior.map(EndBehavior::from),
            Some(EndBehavior::SleepFade)
        );
        assert_eq!(
            parsed.posture.map(PostureMode::from),
            Some(PostureMode::Upright)
        );
        assert_eq!(
            parsed.reality_drift.map(UnreliableRealityMode::from),
            Some(UnreliableRealityMode::Playful)
        );
        assert_eq!(
            parsed.focus_lock.map(ForcedFocusLockMode::from),
            Some(ForcedFocusLockMode::Strict)
        );
        assert_eq!(
            parsed.mind_drain.map(MindDrainMode::from),
            Some(MindDrainMode::Intense)
        );
        assert_eq!(
            parsed.fractionation.map(FractionationMode::from),
            Some(FractionationMode::Intense)
        );
        assert_eq!(
            parsed.nod_prompts.map(NodComplianceMode::from),
            Some(NodComplianceMode::Gentle)
        );
        assert_eq!(
            parsed.cognitive_overload.map(CognitiveOverloadMode::from),
            Some(CognitiveOverloadMode::Intense)
        );
        assert_eq!(
            parsed.gaze_punishment.map(GazePunishmentMode::from),
            Some(GazePunishmentMode::Painful)
        );
        assert!(parsed.pause_on_look_away);
        assert_eq!(
            parsed
                .gaze_punishment_intiface
                .map(GazePunishmentIntifaceMode::from),
            Some(GazePunishmentIntifaceMode::AversivePulse)
        );
        assert!(!parsed.chamber_hum.expect("hum").as_bool());
        assert_eq!(
            parsed.noise_bed.map(NoiseBedMode::from),
            Some(NoiseBedMode::Brown)
        );
        assert_eq!(
            parsed.binaural.map(BinauralBeatPreset::from),
            Some(BinauralBeatPreset::Theta5_5Hz)
        );
        assert_eq!(parsed.synth_gain, Some(0.35));
        assert_eq!(
            parsed.mantra_bank.map(MantraBankPreset::from),
            Some(MantraBankPreset::DroneProtocol)
        );
        assert_eq!(
            parsed.mantra_style.map(MantraTextStyle::from),
            Some(MantraTextStyle::RhythmicPulse)
        );
        assert!(parsed.mic_breath.expect("mic").as_bool());
        assert!(parsed.intiface);
        assert_eq!(parsed.intiface_url.as_deref(), Some("ws://127.0.0.1:54321"));
        assert_eq!(
            parsed.intiface_drive.map(IntifaceDriveMode::from),
            Some(IntifaceDriveMode::BreathingWave)
        );
        assert_eq!(parsed.intiface_cap, Some(0.65));
        assert!(!parsed.elastic_haptics.expect("elastic").as_bool());
        assert_eq!(parsed.designation.as_deref(), Some("DRONE 07"));
        assert_eq!(
            parsed.safety_tier.map(PhotosensitivityTier::from),
            Some(PhotosensitivityTier::ExpandedHypno)
        );
        assert!(parsed.confirm_tier3);
        assert!(parsed.confirm_painful);

        let web_parsed = parse_launch_config_from_query_string(&export.query_string);
        assert!(web_parsed.skip_intake);
        assert_eq!(web_parsed.environment.as_deref(), Some("drone_hive"));
        assert_eq!(web_parsed.designation.as_deref(), Some("DRONE 07"));
        assert!(web_parsed.confirm_tier3);
        assert!(web_parsed.confirm_painful);
    }

    #[test]
    fn massage_parlor_cli_and_web_query_roundtrip() {
        use comply_visuals::{CliExportSnapshot, format_session_cli_args};

        let mut snap = CliExportSnapshot::default();
        snap.selected_file = None;
        snap.environment = "massage_parlor".to_string();
        snap.visualizer_palette = "warm_lotus_amber".to_string();
        snap.mantra_preset = MantraBankPreset::SpaMelt;

        let export = format_session_cli_args(&snap);
        let mut argv = vec!["comply-vr".to_string()];
        argv.extend(export.tokens);
        let parsed = LaunchConfig::try_parse_from(argv).expect("parse massage parlor args");
        assert!(parsed.skip_intake);
        assert!(parsed.no_media);
        assert_eq!(parsed.environment.as_deref(), Some("massage_parlor"));
        assert_eq!(parsed.palette.as_deref(), Some("warm_lotus_amber"));
        assert_eq!(
            parsed.mantra_bank.map(MantraBankPreset::from),
            Some(MantraBankPreset::SpaMelt)
        );

        let web_parsed = parse_launch_config_from_query_string(&export.query_string);
        assert_eq!(web_parsed.environment.as_deref(), Some("massage_parlor"));
        assert_eq!(web_parsed.palette.as_deref(), Some("warm_lotus_amber"));
        assert_eq!(
            web_parsed.mantra_bank.map(MantraBankPreset::from),
            Some(MantraBankPreset::SpaMelt)
        );
    }
}
