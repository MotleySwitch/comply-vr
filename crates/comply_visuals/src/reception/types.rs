use bevy::asset::Handle;
use bevy::color::Color;
use bevy::ecs::component::Component;
use bevy::ecs::resource::Resource;
use bevy::math::Vec3;
use bevy::math::primitives::Torus;
use bevy::mesh::{Mesh, Meshable};
use bevy::pbr::StandardMaterial;
use bevy::transform::components::Transform;
use bevy::ui::Interaction;
use comply_safety::PhotosensitivityTier;
use comply_xr::HandSide;

use crate::mesh_kit::{build_beveled_cuboid, merge_meshes};

/// Warm sunlit limestone backdrop color for the Reception Lounge (`FEAT-53`).
pub const INTAKE_STUDIO_CLEAR_COLOR: Color = crate::reception::RECEPTION_LOUNGE_CLEAR_COLOR;

/// Duration (seconds) given after clicking "Align Armrests to Hands" so VR users can relax both
/// hands back onto their real-world chair armrests before sampling (`FEAT-41`).
pub const ARMREST_CAPTURE_COUNTDOWN_SECS: f32 = 2.5;

/// Hold duration (seconds) for the hands-down dual-grip capture shortcut in `IntakeLobby` (`FEAT-41`).
pub const ARMREST_DUAL_GRIP_HOLD_SECS: f32 = 0.6;

/// Fine-tune step size (meters) for manual Intake Lobby armrest adjustment buttons (`FEAT-41`).
pub const ARMREST_MANUAL_STEP_M: f32 = 0.02;

/// Computes a high-contrast hover/pressed button fill color tailored for both light kiosk fields
/// (darkens cleanly so controls never wash out to white) and dark accent stamps (lightens cleanly).
pub fn compute_button_interaction_color(base: Color, interaction: Interaction) -> Color {
    let srgb = base.to_srgba();
    let luma = 0.2126 * srgb.red + 0.7152 * srgb.green + 0.0722 * srgb.blue;
    match interaction {
        Interaction::None => base,
        Interaction::Hovered => {
            if luma > 0.55 {
                Color::srgba(
                    (srgb.red - 0.06).max(0.0),
                    (srgb.green - 0.05).max(0.0),
                    (srgb.blue - 0.04).max(0.0),
                    srgb.alpha,
                )
            } else {
                Color::srgba(
                    (srgb.red + 0.08).min(1.0),
                    (srgb.green + 0.08).min(1.0),
                    (srgb.blue + 0.08).min(1.0),
                    srgb.alpha,
                )
            }
        }
        Interaction::Pressed => {
            if luma > 0.55 {
                Color::srgba(
                    (srgb.red - 0.13).max(0.0),
                    (srgb.green - 0.11).max(0.0),
                    (srgb.blue - 0.09).max(0.0),
                    srgb.alpha,
                )
            } else {
                Color::srgba(
                    (srgb.red + 0.15).min(1.0),
                    (srgb.green + 0.15).min(1.0),
                    (srgb.blue + 0.15).min(1.0),
                    srgb.alpha,
                )
            }
        }
    }
}

/// Marker for all 3D studio and UI entities belonging to `SessionState::IntakeLobby`.
#[derive(Component, Debug, Clone, Copy)]
pub struct IntakeLobbyEntity;

#[derive(Component, Debug, Clone, Copy)]
pub struct IntakeButtonBaseColor(pub Color);

/// Tracks pre-session consent acknowledgements and transient Reception check-in feedback.
#[derive(Resource, Debug, Clone, Default)]
pub struct IntakeConsentState {
    /// Required explicit acknowledgement whenever Tier 3 (`ExpandedHypno`) is selected.
    pub expanded_hypno_acknowledged: bool,
    /// Session-scoped required acknowledgement whenever `GazePunishmentMode::Painful` is selected (`FEAT-52`).
    pub painful_punishment_acknowledged: bool,
    pub status_message: Option<String>,
    /// Confirmation countdown timer (seconds) after copying CLI arguments (`FEAT-61`).
    pub copy_args_feedback_secs: f32,
    /// Pending notice injected at startup (e.g., if `--skip-intake` fell back safely into Reception) (`FEAT-61`).
    pub pending_boot_notice: Option<String>,
    /// When true, entering `IntakeLobby` opens directly on Step 6 (`ReceptionStep::SignOff`) (`FEAT-61`).
    pub pending_boot_jump_to_sign_off: bool,
}

/// Live runtime state for real-life chair armrest alignment in `IntakeLobby` (`FEAT-41`).
#[derive(Resource, Debug, Clone, PartialEq, Default)]
pub struct ArmrestCalibrationState {
    /// Active timed countdown (`2.5s -> 0.0s`) after clicking "Align Armrests to Hands".
    pub countdown_secs: Option<f32>,
    /// Accumulator for holding both controller grips simultaneously (`0.6s`) in Intake Lobby.
    pub dual_grip_hold_secs: f32,
    /// Latches after dual-grip capture fires until at least one grip is released.
    pub dual_grip_latched: bool,
    /// Whether the lightweight 3D translucent armrest alignment preview is visible.
    pub show_preview: bool,
    /// Tracks automatic 3D armrest preview illumination while on Step 4 (`ReceptionStep::ChairFit`).
    pub auto_preview_step_active: bool,
    /// Gentle non-strobing confirmation tint timer (`0.45s -> 0.0s`) after capture succeeds.
    pub confirm_flash_secs: f32,
}

impl ArmrestCalibrationState {
    pub fn reset_for_lobby(&mut self, default_preview_visible: bool) {
        self.countdown_secs = None;
        self.dual_grip_hold_secs = 0.0;
        self.dual_grip_latched = false;
        self.show_preview = default_preview_visible;
        self.auto_preview_step_active = false;
        self.confirm_flash_secs = 0.0;
    }

    pub fn cancel_capture(&mut self) {
        self.countdown_secs = None;
        self.dual_grip_hold_secs = 0.0;
        self.dual_grip_latched = false;
        self.auto_preview_step_active = false;
        self.confirm_flash_secs = 0.0;
    }
}

/// Lightweight translucent 3D armrest ghost preview spawned in `IntakeLobby` (`FEAT-41`).
#[derive(Component, Debug, Clone)]
pub struct ArmrestGhostPreview {
    pub side: HandSide,
    pub material: Handle<StandardMaterial>,
}

/// Collapsible sections inside the Reception wizard (`FEAT-42`, `FEAT-55`).
#[derive(Debug, Clone, Copy, Eq, PartialEq, Hash)]
pub enum IntakeFormSection {
    ConditioningModules,
    AudioAndHardware,
    PhoticAddendum,
}

/// Tracks which collapsible sections are currently expanded vs. collapsed (`FEAT-42`).
#[derive(Resource, Debug, Clone, Eq, PartialEq, Default)]
pub struct IntakeFormSectionState {
    pub conditioning_modules_open: bool,
    pub audio_hardware_open: bool,
    pub photic_addendum_open: bool,
}

impl IntakeFormSectionState {
    pub fn is_open(&self, section: IntakeFormSection) -> bool {
        match section {
            IntakeFormSection::ConditioningModules => self.conditioning_modules_open,
            IntakeFormSection::AudioAndHardware => self.audio_hardware_open,
            IntakeFormSection::PhoticAddendum => self.photic_addendum_open,
        }
    }

    pub fn toggle(&mut self, section: IntakeFormSection) {
        match section {
            IntakeFormSection::ConditioningModules => {
                self.conditioning_modules_open = !self.conditioning_modules_open;
            }
            IntakeFormSection::AudioAndHardware => {
                self.audio_hardware_open = !self.audio_hardware_open;
            }
            IntakeFormSection::PhoticAddendum => {
                self.photic_addendum_open = !self.photic_addendum_open;
            }
        }
    }

    pub fn reset_defaults(&mut self) {
        *self = Self::default();
    }
}

/// Marker on the body container of a collapsible section (`Display::None` when collapsed).
#[derive(Component, Debug, Clone, Copy, Eq, PartialEq)]
pub struct IntakeCollapsibleBody(pub IntakeFormSection);

/// Marker for scrollable column containers inside the Reception kiosk UI.
#[derive(Component, Debug, Clone, Copy, Eq, PartialEq)]
pub enum IntakeScrollPane {
    Media,
    Settings,
}

/// Interactive controls across the Reception Check-In kiosk (`FEAT-54`, `FEAT-55`).
#[derive(Component, Debug, Clone, Copy, Eq, PartialEq, Hash)]
pub enum IntakeButtonAction {
    WizardBack,
    WizardNext,
    WizardJumpStep(usize),
    WizardSelectOpenEnded,
    WizardSelectLocalMedia,
    WizardSelectModulesTab(usize),
    SelectEnvironment(usize),
    ScrollSettingsUp,
    ScrollSettingsDown,
    OpenNativeFilePicker,
    AttachSidecarFile,
    BrowserUp,
    BrowserDrives,
    BrowserPrevPage,
    BrowserNextPage,
    BrowserRow(usize),
    ClearSelectedMedia,
    CycleVideoProjection,
    CycleVideoStereo,
    CycleVisualizer,
    CycleVisualizerPalette,
    ToggleVisualizerDirection,
    CycleEnvironment,
    MatchChamberTheme,
    ToggleConditioningMode,
    CycleUnreliableReality,
    CycleFocusLock,
    CycleGazePunishment,
    TogglePainfulPunishmentAck,
    TogglePauseMediaOnLookAway,
    ToggleGazePunishmentIntiface,
    CycleNodCompliance,
    CycleMindDrain,
    CycleSessionDesignation,
    CycleFractionation,
    CycleCognitiveOverload,
    ToggleEndBehavior,
    CyclePhotosensitivityTier,
    ToggleExpandedHypnoAck,
    TogglePostureMode,
    CalibratePosture,
    AlignArmrestsToHands,
    ToggleArmrestPreview,
    ArmrestWidthDown,
    ArmrestWidthUp,
    ArmrestHeightDown,
    ArmrestHeightUp,
    ArmrestDepthDown,
    ArmrestDepthUp,
    ResetArmrests,
    ToggleChamberHum,
    CycleNoiseBed,
    CycleBinauralBeat,
    SynthGainDown,
    SynthGainUp,
    CycleMantraBank,
    CycleMantraStyle,
    ToggleMicBreathSync,
    CycleStereoDesktopMode,
    CycleVrMirrorMode,
    ToggleVrMirrorFraming,
    ToggleElasticRestraintHaptics,
    ToggleIntiface,
    IntifaceScan,
    IntifaceTestPulse,
    CycleIntifaceDriveMode,
    IntifaceCapDown,
    IntifaceCapUp,
    TogglePhoticWaiverAck,
    HoldPhoticUnlock,
    TogglePhoticEnabled,
    CyclePhoticProgram,
    CyclePhoticDisplayMode,
    CyclePhoticVisorStyle,
    CyclePhoticWaveform,
    TogglePhoticBinauralLock,
    TogglePhoticPeripheralBlock,
    PhoticBrightnessDown,
    PhoticBrightnessUp,
    PhoticHzDown,
    PhoticHzUp,
    ToggleSectionConditioningModules,
    ToggleSectionAudioHardware,
    ToggleSectionPhoticAddendum,
    RecenterClipboard,
    CopyCliArguments,
    ConfirmConsentAndStart,
}

/// Dynamic text readout tags updated every frame inside `IntakeLobby`.
#[derive(Component, Debug, Clone, Copy, Eq, PartialEq, Hash)]
pub enum IntakeLabel {
    MastheadDesignationBadge,
    SelectedFile,
    AttachedSidecar,
    CurrentDirectory,
    PageIndicator,
    BrowserRowText(usize),
    VideoProjectionValue,
    VideoStereoValue,
    VisualizerValue,
    VisualizerPaletteValue,
    VisualizerDirectionValue,
    EnvironmentValue,
    ConditioningModeValue,
    UnreliableRealityValue,
    FocusLockValue,
    GazePunishmentValue,
    PainfulPunishmentAckText,
    PauseOnLookAwayValue,
    GazePunishmentIntifaceValue,
    NodComplianceValue,
    MindDrainValue,
    SessionDesignationValue,
    FractionationValue,
    CognitiveOverloadValue,
    EndBehaviorValue,
    SafetyTierValue,
    SafetyTierNotice,
    ExpandedAckText,
    PostureModeValue,
    CalibrationStatus,
    ArmrestAlignButton,
    ArmrestPreviewToggle,
    ArmrestSummaryValue,
    ChamberHumValue,
    NoiseBedValue,
    BinauralBeatValue,
    SynthGainValue,
    MantraBankValue,
    MantraStyleValue,
    MicBreathSyncValue,
    StereoDesktopModeValue,
    VrMirrorModeValue,
    VrMirrorFramingValue,
    ElasticRestraintHapticsValue,
    IntifaceToggleValue,
    IntifaceDriveValue,
    IntifaceCapValue,
    IntifaceStatusValue,
    PhoticWaiverAckText,
    PhoticUnlockButtonText,
    PhoticToggleValue,
    PhoticProgramValue,
    PhoticModeValue,
    PhoticVisorStyleValue,
    PhoticWaveformValue,
    PhoticBinauralLockValue,
    PhoticPeripheralBlockValue,
    PhoticBrightnessValue,
    PhoticHzValue,
    PhoticCautionNotice,
    SectionModulesHeader,
    SectionHardwareHeader,
    SectionPhoticHeader,
    ChecklistMediaStatus,
    ChecklistSafetyStatus,
    SafewordSummary,
    CopyCliArgumentsLabel,
    StartButtonLabel,
    StatusLine,
    WizardWelcomeSummary,
    WizardStepPill(usize),
    WizardBackLabel,
    WizardNextLabel,
    WizardModulesTabProtocols,
    WizardModulesTabHardware,
    StepModulesPainfulNote,
    DossierMediaSummary,
    DossierChamberSummary,
    DossierFitSummary,
    DossierProtocolsSummary,
    DossierPainfulCapHint,
}

pub fn environment_display_name(id: &str) -> &'static str {
    comply_director::resolve_environment_descriptor(id).display_name
}

pub fn next_environment_id(current: &str) -> &'static str {
    comply_director::next_builtin_environment_id(current)
}

pub fn photosensitivity_tier_label(tier: PhotosensitivityTier) -> &'static str {
    match tier {
        PhotosensitivityTier::StrictSafe => "Tier 1: Strict Safe (Default)",
        PhotosensitivityTier::GentleEntrainment => "Tier 2: Gentle Entrainment",
        PhotosensitivityTier::ExpandedHypno => "Tier 3: Expanded Hypno (Opt-In)",
    }
}

pub fn photosensitivity_tier_notice(tier: PhotosensitivityTier) -> &'static str {
    match tier {
        PhotosensitivityTier::StrictSafe => {
            "Zero strobing; slow <= 1.0 Hz waves, <= 35% contrast, strict 16x16 flash damping."
        }
        PhotosensitivityTier::GentleEntrainment => {
            "Smooth sinusoidal entrainment <= 2.5 Hz (strictly below 3-65 Hz PSE danger band)."
        }
        PhotosensitivityTier::ExpandedHypno => {
            "PSE WARNING: Faster rhythmic accents up to 2.9 Hz / 75% contrast. Do NOT use if photosensitive. Acknowledge below to proceed."
        }
    }
}

pub(crate) fn build_armrest_ghost_mesh() -> Mesh {
    merge_meshes(&[
        // Translucent forearm/wrist pad silhouette matching `spawn_detailed_conditioning_chair`.
        (
            build_beveled_cuboid(Vec3::new(0.14, 0.04, 0.72), 0.014),
            Transform::from_xyz(0.0, -0.02, 0.20),
        ),
        // Tether reel ring pinpointing the exact wrist anchor eyelet `(±half_width_m, top_y + 0.033, anchor_z)`.
        (
            Torus::new(0.014, 0.036)
                .mesh()
                .minor_resolution(8)
                .major_resolution(16)
                .into(),
            Transform::from_xyz(0.0, 0.030, 0.0),
        ),
    ])
}
