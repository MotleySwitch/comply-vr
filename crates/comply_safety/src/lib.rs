pub mod photic;
pub mod profile;
pub mod pse;
pub mod watchdog;

use bevy::app::{App, Plugin, PreUpdate, Startup, Update};
use bevy::ecs::message::Message;
use bevy::ecs::schedule::{IntoScheduleConfigs, SystemSet};
use bevy::ecs::system::{Res, ResMut};
use tracing::{info, warn};

pub use photic::{
    EntrainmentHeadsetConfig, EntrainmentProgram, EntrainmentUnlockState, EntrainmentVisorStyle,
    PHOTIC_HIGH_RISK_CAUTION_HZ, PHOTIC_HOLD_UNLOCK_SECS, PHOTIC_MAX_BRIGHTNESS, PHOTIC_MAX_HZ,
    PHOTIC_MAX_RED_EXCESS, PHOTIC_MEDICAL_WARNING, PHOTIC_MIN_BRIGHTNESS, PHOTIC_MIN_HZ,
    PHOTIC_RAMP_IN_SECS, PhoticDisplayMode, PhoticWaveform, apply_saturated_red_guard,
};
pub use profile::{
    CognitiveOverloadMode, ComfortConfig, ConditioningMode, DEFAULT_ARMREST_FORWARD_Z_M,
    DEFAULT_ARMREST_HALF_WIDTH_M, DEFAULT_ARMREST_HEIGHT_M, DEFAULT_INTIFACE_ENDPOINT, EndBehavior,
    ForcedFocusLockMode, FractionationMode, GazePunishmentIntifaceMode, GazePunishmentMode,
    IntifaceConfig, IntifaceConnectionState, IntifaceControlEvent, IntifaceDriveMode,
    IntifaceStatusSnapshot, MAX_ARMREST_FORWARD_Z_M, MAX_ARMREST_HALF_WIDTH_M,
    MAX_ARMREST_HEIGHT_M, MAX_SESSION_DESIGNATION_CHARS, MIN_ARMREST_FORWARD_Z_M,
    MIN_ARMREST_HALF_WIDTH_M, MIN_ARMREST_HEIGHT_M, MindDrainMode, NodComplianceMode,
    PhotosensitivityTier, PostureMode, PrivacyConfig, ProfileBootState, ProfileError,
    ProfileLoadOutcome, ProfilePath, SESSION_DESIGNATION_PRESETS, SafetyConfig, SessionDefaults,
    SessionDesignationConfig, StereoDesktopMode, UnreliableRealityMode, UserProfile,
    VrMirrorFraming, VrMirrorMode, parse_intiface_ws_endpoint, sanitize_session_designation,
};
pub use pse::{HypnoShaderParams, PSE_HISTORY_GRID_SIZE, PseLimiterProfile};
pub use watchdog::{
    AudioSafetyFadeCommand, DOUBLE_TAP_WINDOW_SECS, EMERGENCY_AUDIO_FADE_MS, SafetyWatchdogPlugin,
    SafetyWatchdogState, SafewordInputState, SafewordTriggerReason,
};

/// Deterministic ECS execution phases shared across the workspace.
///
/// `SafetyWatchdog` executes in `PreUpdate` strictly before every `Update` stage.
#[derive(SystemSet, Debug, Clone, Copy, Eq, PartialEq, Hash)]
pub enum ComplySet {
    /// Runs first in `PreUpdate`; reads raw safeword input and cannot be blocked.
    SafetyWatchdog,
    /// Reads HMD gaze, posture calibration, and controller telemetry.
    XrTelemetry,
    /// Pulls decoded video frames and `AudioTelemetry` snapshots.
    MediaSync,
    /// Advances session state, surrender/resistance math, and sidecar cues.
    DirectorLogic,
    /// Pushes clamped uniforms to WGSL materials, lights, UI, and haptics.
    VisualAndHaptics,
}

/// Immediate out-of-fiction emergency eject signal emitted by the hardware safeword watchdog.
#[derive(Message, Debug, Clone, Copy, Default)]
pub struct EmergencyEjectEvent;

/// Hard-wired safety watchdog, offline profile persistence, and photosensitivity guardrail plugin.
#[derive(Default)]
pub struct ComplySafetyPlugin;

impl Plugin for ComplySafetyPlugin {
    fn build(&self, app: &mut App) {
        app.add_message::<EmergencyEjectEvent>()
            .add_message::<IntifaceControlEvent>()
            .init_resource::<ProfilePath>()
            .init_resource::<ProfileBootState>()
            .init_resource::<SafetyConfig>()
            .init_resource::<ComfortConfig>()
            .init_resource::<SessionDefaults>()
            .init_resource::<PrivacyConfig>()
            .init_resource::<IntifaceConfig>()
            .init_resource::<IntifaceStatusSnapshot>()
            .init_resource::<EntrainmentHeadsetConfig>()
            .init_resource::<EntrainmentUnlockState>()
            .init_resource::<SessionDesignationConfig>()
            .configure_sets(PreUpdate, ComplySet::SafetyWatchdog)
            .configure_sets(
                Update,
                (
                    ComplySet::XrTelemetry,
                    ComplySet::MediaSync,
                    ComplySet::DirectorLogic,
                    ComplySet::VisualAndHaptics,
                )
                    .chain(),
            )
            .add_plugins(SafetyWatchdogPlugin)
            .add_systems(
                PreUpdate,
                photic::handle_emergency_eject_photic.after(ComplySet::SafetyWatchdog),
            )
            .add_systems(Startup, load_profile_on_boot);

        info!(target: "comply::safety", "Initialized ComplySafetyPlugin");
    }
}

pub fn load_profile_on_boot(
    profile_path: Res<ProfilePath>,
    mut safety: ResMut<SafetyConfig>,
    mut comfort: ResMut<ComfortConfig>,
    mut session_defaults: ResMut<SessionDefaults>,
    mut privacy: ResMut<PrivacyConfig>,
    mut intiface: ResMut<IntifaceConfig>,
    mut boot_state: ResMut<ProfileBootState>,
) {
    let (profile, outcome) = match profile_path.0.as_deref() {
        Some(path) => UserProfile::load_or_create(path),
        None => {
            warn!(
                target: "comply::safety",
                "Could not resolve OS config directory; using in-memory safe defaults"
            );
            (UserProfile::default(), ProfileLoadOutcome::FallbackDefault)
        }
    };

    *safety = profile.safety;
    *comfort = profile.comfort;
    *session_defaults = profile.session_defaults;
    *privacy = profile.privacy;
    *intiface = profile.intiface;
    boot_state.loaded = true;
    boot_state.outcome = Some(outcome);

    info!(
        target: "comply::safety",
        ?outcome,
        tier = ?safety.photosensitivity_tier,
        remember_recent_files = privacy.remember_recent_files,
        "Offline user profile ready"
    );
}
