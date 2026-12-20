pub mod cognitive_overload;
pub mod elastic_restraint;
pub mod environment;
pub mod focus_lock;
pub mod fractionation;
pub mod gaze_capture;
pub mod gaze_punishment;
pub mod mind_drain;
pub mod nod_compliance;
pub mod pacing;
pub mod resistance;
pub mod sidecar_director;
pub mod state;
pub mod unreliable_reality;

use bevy::app::{App, Plugin, PreUpdate, Update};
use bevy::ecs::message::{Message, MessageReader, MessageWriter};
use bevy::ecs::resource::Resource;
use bevy::ecs::schedule::IntoScheduleConfigs;
use bevy::ecs::system::{Res, ResMut};
use bevy::state::app::AppExtStates;
use bevy::state::condition::in_state;
use bevy::state::state::{NextState, OnEnter, State};
use bevy::time::Time;
use tracing::{info, warn};

pub use cognitive_overload::{
    COGNITIVE_OVERLOAD_DEFAULT_IMPRINT_SECS, COGNITIVE_OVERLOAD_MAX_DUAL_MANTRA_ALPHA,
    COGNITIVE_OVERLOAD_MAX_IMPRINT_SECS, COGNITIVE_OVERLOAD_MAX_STEREO_ALPHA,
    COGNITIVE_OVERLOAD_MIN_IMPRINT_SECS, CognitiveOverloadState,
};
use comply_dsp::MicBreathSyncConfig;
use comply_media::{MediaClock, MediaPlaybackEndedEvent, MediaTransportCommand, STOP_FADE_OUT_MS};
pub use comply_safety::ComplySet;
use comply_safety::{
    EmergencyEjectEvent, EndBehavior, ProfileBootState, SafetyConfig, SafewordInputState,
    SessionDefaults,
};
pub use elastic_restraint::{
    ELASTIC_STRETCH_SFX_COOLDOWN_SECS, ElasticHandState, ElasticRestraintState,
};
pub use environment::{
    ActiveEnvironment, BUILTIN_ENVIRONMENTS, CLINICAL_CHAMBER_TRIANGLE_BUDGET,
    DOLLHOUSE_SALON_TRIANGLE_BUDGET, DRONE_HIVE_TRIANGLE_BUDGET, ENV_CLINICAL_CHAMBER,
    ENV_DOLLHOUSE_SALON, ENV_DRONE_HIVE, ENV_KENNEL_CAGE, ENV_MASSAGE_PARLOR, ENV_MEDICAL_SUITE,
    ENV_MONOLITH_VOID, ENV_PADDED_CELL, ENV_RETRO_CRT_LAB, EnvironmentDescriptor,
    KENNEL_CAGE_TRIANGLE_BUDGET, MASSAGE_PARLOR_TRIANGLE_BUDGET, MEDICAL_SUITE_TRIANGLE_BUDGET,
    MONOLITH_VOID_TRIANGLE_BUDGET, PADDED_CELL_TRIANGLE_BUDGET, RETRO_CRT_LAB_TRIANGLE_BUDGET,
    next_builtin_environment_id, resolve_environment_descriptor,
};
pub use focus_lock::{
    FOCUS_LOCK_CENTER_REST_SECS, FOCUS_LOCK_MAX_ANGULAR_SPEED_DEG_S,
    FOCUS_LOCK_MAX_DEPTH_RATE_BONUS, FOCUS_LOCK_MAX_PITCH_DEG, FOCUS_LOCK_MAX_YAW_DEG,
    FOCUS_LOCK_SWEEP_SECS, FocusLockMilestoneEvent, ForcedFocusLockState,
};
pub use fractionation::{
    FRACTIONATION_DEPTH_FLOOR_STEP, FRACTIONATION_MAX_DEPTH_FLOOR, FRACTIONATION_MAX_INWARD_PULL_M,
    FRACTIONATION_MAX_OUTWARD_PULL_M, FractionationDropEvent, FractionationPhase,
    FractionationState,
};
pub use gaze_capture::{GazeCaptureState, GazeZone};
pub use gaze_punishment::{
    GAZE_PUNISHMENT_GRACE_SECS, GAZE_PUNISHMENT_MEDIA_PAUSE_SECS, GAZE_PUNISHMENT_MUFFLE_CLOSED_HZ,
    GAZE_PUNISHMENT_MUFFLE_OPEN_HZ, GAZE_PUNISHMENT_OFF_AXIS_DEG,
    GAZE_PUNISHMENT_PAINFUL_COMFORT_DUCK_MIN_GAIN, GAZE_PUNISHMENT_PAINFUL_GRACE_SECS,
    GAZE_PUNISHMENT_PAINFUL_MEDIA_PAUSE_SECS, GAZE_PUNISHMENT_PAINFUL_MUFFLE_CLOSED_HZ,
    GAZE_PUNISHMENT_PAINFUL_OFF_AXIS_DEG, GAZE_PUNISHMENT_PAINFUL_RAMP_END_SECS,
    GAZE_PUNISHMENT_PAINFUL_RELIEF_DECAY_SECS, GAZE_PUNISHMENT_RAMP_END_SECS,
    GAZE_PUNISHMENT_RELIEF_DECAY_SECS, GazePunishmentState, chamber_admonishment_banner,
    chamber_admonishment_banner_for_mode,
};
pub use mind_drain::{MindDrainStage, MindDrainState};
pub use nod_compliance::{
    NOD_CONFIRM_DEPTH_SURGE, NOD_MAX_DIP_DURATION_SECS, NOD_YAW_SHAKE_REJECT_DEG,
    NodComplianceState, NodConfirmSource, NodConfirmedEvent, NodManualConfirmEvent,
};
pub use pacing::{
    ConditioningPhase, ConditioningState, FALLBACK_ARC_DURATION_SECS, GAZE_DEADZONE_DEG,
    GAZE_LOOK_AWAY_DEG, OPEN_ENDED_PEAK_PROGRESS_CAP, PacingConfig, PhaseTargets, SessionMediaMode,
    evaluate_phase_targets,
};
pub use resistance::{
    ActiveResistanceState, ArmrestReleasePressedEvent, DEFAULT_LEFT_WRIST_ANCHOR,
    DEFAULT_RIGHT_WRIST_ANCHOR, OVERRIDE_BANNER_DURATION_SECS, OverrideDeniedEvent,
    RestraintPullTensionEvent, STRAIN_SFX_COOLDOWN_SECS,
};
pub use sidecar_director::{
    ActiveSidecarState, CueHapticTriggerEvent, DEFAULT_TEXT_HOLD_SECS, MantraBankPreset,
    SIDECAR_MAX_AMBIENT_HUM_GAIN, SIDECAR_MAX_VISOR_DISTANCE_M, SIDECAR_MIN_VISOR_DISTANCE_M,
    SIDECAR_SEEK_JUMP_THRESHOLD_SECS, UserMantraBank, min_visual_cue_dwell_secs,
};
pub use state::{RequestSessionTransition, SessionState};
pub use unreliable_reality::{PhantomLatchEvent, UnreliableRealityState, format_mm_ss};

/// Default theatrical Lock-In sequence duration (`10s–25s` per spec, skippable).
pub const DEFAULT_LOCK_IN_DURATION_SECS: f32 = 12.0;

/// Default Awakening sequence duration before entering `AftercareRoom`.
pub const DEFAULT_AWAKENING_DURATION_SECS: f32 = 6.0;

/// Default final-media pre-fade window (seconds) when `EndBehavior::SleepFade` is active.
pub const DEFAULT_SLEEP_PRE_END_FADE_SECS: f32 = 30.0;

/// Default post-media fade duration (seconds) to `#000000` OLED black in `SleepFadeOut`.
pub const DEFAULT_SLEEP_POST_MEDIA_FADE_SECS: f32 = 15.0;

/// Unified luminance threshold below which all opt-in active conditioning modes & tactile cues
/// suppress cleanly during `EndBehavior::SleepFade` pre-end dimming.
pub const SLEEP_FADE_SUPPRESS_LUMINANCE: f32 = 0.85;

/// Configurable parameters for `SessionState::LockInSequence`.
#[derive(Resource, Debug, Clone, Copy)]
pub struct LockInConfig {
    pub duration_secs: f32,
    pub skippable: bool,
}

impl Default for LockInConfig {
    fn default() -> Self {
        Self {
            duration_secs: DEFAULT_LOCK_IN_DURATION_SECS,
            skippable: true,
        }
    }
}

/// Configurable duration for `SessionState::AwakeningSequence`.
#[derive(Resource, Debug, Clone, Copy)]
pub struct AwakeningConfig {
    pub duration_secs: f32,
}

impl Default for AwakeningConfig {
    fn default() -> Self {
        Self {
            duration_secs: DEFAULT_AWAKENING_DURATION_SECS,
        }
    }
}

/// Configurable fade timings for `SessionState::SleepFadeOut`.
#[derive(Resource, Debug, Clone, Copy)]
pub struct SleepFadeConfig {
    /// Window before media ends during which SleepFade gently begins dimming (`0.0 -> 0.5`).
    pub pre_end_fade_secs: f32,
    /// Post-media fade duration completing dimming to `#000000` OLED black & low-power idle.
    pub post_media_fade_secs: f32,
}

impl Default for SleepFadeConfig {
    fn default() -> Self {
        Self {
            pre_end_fade_secs: DEFAULT_SLEEP_PRE_END_FADE_SECS,
            post_media_fade_secs: DEFAULT_SLEEP_POST_MEDIA_FADE_SECS,
        }
    }
}

/// Event requesting an immediate skip of a skippable lifecycle sequence (e.g. `LockInSequence`).
#[derive(Message, Debug, Clone, Copy, Default)]
pub struct SkipSequenceEvent;

/// CLI opt-in resource telling boot calibration to bypass `IntakeLobby` directly into `LockInSequence` (`FEAT-61`).
#[derive(Resource, Debug, Default, Clone, Copy, Eq, PartialEq)]
pub struct SkipIntakeOnBoot(pub bool);

/// Diegetic theater stage shown on the overhead visor display during `LockInSequence`.
#[derive(Debug, Clone, Copy, Eq, PartialEq, Hash, Default)]
pub enum LockInStage {
    #[default]
    SubjectDetected,
    EngagingRestraints,
    CalibratingFocus,
    NeuralLockEngaged,
}

impl LockInStage {
    pub fn from_progress(t: f32) -> Self {
        if t < 0.25 {
            Self::SubjectDetected
        } else if t < 0.55 {
            Self::EngagingRestraints
        } else if t < 0.85 {
            Self::CalibratingFocus
        } else {
            Self::NeuralLockEngaged
        }
    }

    pub const fn status_text(self) -> &'static str {
        match self {
            Self::SubjectDetected => "SUBJECT DETECTED",
            Self::EngagingRestraints => "ENGAGING RESTRAINTS",
            Self::CalibratingFocus => "CALIBRATING FOCUS",
            Self::NeuralLockEngaged => "NEURAL LOCK ENGAGED",
        }
    }
}

/// Live normalized progress and visual fade scalars across lifecycle sequences.
#[derive(Resource, Debug, Clone, Copy)]
pub struct LifecycleProgress {
    /// `0.0` (open lobby) -> `1.0` (latched & visor sealed).
    pub lock_in_progress: f32,
    pub lock_in_stage: LockInStage,
    /// `0.0` (locked) -> `1.0` (restraints released & morning light full).
    pub awakening_progress: f32,
    /// `0.0` (normal brightness) -> `1.0` (pure `#000000` OLED black).
    pub sleep_fade_progress: f32,
    /// `true` once `SleepFadeOut` reaches pure black and enters low-GPU-workload idle.
    pub sleep_low_power_idle: bool,
    /// Overall session luminance multiplier (`1.0` normal -> `0.0` OLED black in SleepFadeOut).
    pub luminance_scale: f32,
    /// Overall shader animation speed multiplier (`1.0` normal -> `0.0` motionless in SleepFadeOut).
    pub shader_velocity_scale: f32,
}

impl Default for LifecycleProgress {
    fn default() -> Self {
        Self {
            lock_in_progress: 0.0,
            lock_in_stage: LockInStage::SubjectDetected,
            awakening_progress: 0.0,
            sleep_fade_progress: 0.0,
            sleep_low_power_idle: false,
            luminance_scale: 1.0,
            shader_velocity_scale: 1.0,
        }
    }
}

#[derive(Resource, Debug, Default, Clone, Copy)]
struct SequenceElapsed {
    lock_in: f32,
    awakening: f32,
    sleep_post: f32,
    sleep_entry_progress: f32,
}

/// Session state machine, pacing, lifecycle sequence timers, and cue director plugin.
#[derive(Default)]
pub struct ComplyDirectorPlugin;

impl Plugin for ComplyDirectorPlugin {
    fn build(&self, app: &mut App) {
        app.init_state::<SessionState>()
            .init_resource::<LockInConfig>()
            .init_resource::<AwakeningConfig>()
            .init_resource::<SleepFadeConfig>()
            .init_resource::<SkipIntakeOnBoot>()
            .init_resource::<PacingConfig>()
            .init_resource::<SessionMediaMode>()
            .init_resource::<ConditioningState>()
            .init_resource::<GazeCaptureState>()
            .init_resource::<GazePunishmentState>()
            .init_resource::<ForcedFocusLockState>()
            .init_resource::<FractionationState>()
            .init_resource::<MindDrainState>()
            .init_resource::<NodComplianceState>()
            .init_resource::<CognitiveOverloadState>()
            .init_resource::<ElasticRestraintState>()
            .init_resource::<ActiveResistanceState>()
            .init_resource::<UserMantraBank>()
            .init_resource::<ActiveSidecarState>()
            .init_resource::<ActiveEnvironment>()
            .init_resource::<UnreliableRealityState>()
            .init_resource::<LifecycleProgress>()
            .init_resource::<SequenceElapsed>()
            .add_message::<RequestSessionTransition>()
            .add_message::<SkipSequenceEvent>()
            .add_message::<ArmrestReleasePressedEvent>()
            .add_message::<OverrideDeniedEvent>()
            .add_message::<RestraintPullTensionEvent>()
            .add_message::<CueHapticTriggerEvent>()
            .add_message::<PhantomLatchEvent>()
            .add_message::<FocusLockMilestoneEvent>()
            .add_message::<FractionationDropEvent>()
            .add_message::<NodConfirmedEvent>()
            .add_message::<NodManualConfirmEvent>()
            .add_systems(
                PreUpdate,
                (
                    handle_emergency_eject,
                    sidecar_director::handle_emergency_eject_sidecar,
                    resistance::handle_emergency_eject_resistance,
                    gaze_capture::handle_emergency_eject_gaze_capture,
                    gaze_punishment::handle_emergency_eject_gaze_punishment,
                    unreliable_reality::handle_emergency_eject_unreliable_reality,
                    focus_lock::handle_emergency_eject_focus_lock,
                    fractionation::handle_emergency_eject_fractionation,
                    mind_drain::handle_emergency_eject_mind_drain,
                    nod_compliance::handle_emergency_eject_nod_compliance,
                    cognitive_overload::handle_emergency_eject_cognitive_overload,
                    elastic_restraint::handle_emergency_eject_elastic_restraint,
                )
                    .after(ComplySet::SafetyWatchdog),
            )
            .add_systems(
                OnEnter(SessionState::LockInSequence),
                (
                    on_enter_lock_in,
                    pacing::reset_conditioning_state,
                    gaze_capture::reset_gaze_capture_state,
                    gaze_punishment::reset_gaze_punishment_state,
                    elastic_restraint::reset_elastic_restraint_state,
                    resistance::reset_active_resistance_state,
                    sidecar_director::reset_sidecar_state,
                    unreliable_reality::reset_unreliable_reality_state,
                    focus_lock::reset_focus_lock_state,
                    fractionation::reset_fractionation_state,
                    mind_drain::reset_mind_drain_state,
                    nod_compliance::reset_nod_compliance_state,
                    cognitive_overload::reset_cognitive_overload_state,
                ),
            )
            .add_systems(
                OnEnter(SessionState::PausedSafeOverlay),
                (
                    pause_media_on_pause_overlay,
                    sidecar_director::suspend_sidecar_state,
                    elastic_restraint::suspend_elastic_restraint_state,
                    resistance::suspend_active_resistance_state,
                    gaze_capture::reset_gaze_capture_state,
                    gaze_punishment::suspend_gaze_punishment_state,
                    unreliable_reality::suspend_unreliable_reality_to_ground_truth,
                    focus_lock::suspend_focus_lock_state,
                    fractionation::suspend_fractionation_state,
                    mind_drain::suspend_mind_drain_state,
                    nod_compliance::suspend_nod_compliance_state,
                    cognitive_overload::suspend_cognitive_overload_state,
                ),
            )
            .add_systems(
                OnEnter(SessionState::EmergencySafeRoom),
                (
                    sidecar_director::reset_sidecar_state,
                    elastic_restraint::reset_elastic_restraint_state,
                    resistance::reset_active_resistance_state,
                    gaze_capture::reset_gaze_capture_state,
                    gaze_punishment::reset_gaze_punishment_state,
                    unreliable_reality::suspend_unreliable_reality_to_ground_truth,
                    focus_lock::suspend_focus_lock_state,
                    fractionation::suspend_fractionation_state,
                    mind_drain::suspend_mind_drain_state,
                    nod_compliance::suspend_nod_compliance_state,
                    cognitive_overload::suspend_cognitive_overload_state,
                ),
            )
            .add_systems(
                OnEnter(SessionState::ConditioningActive),
                (
                    resume_media_on_conditioning,
                    elastic_restraint::capture_elastic_restraint_rest_positions,
                    resistance::capture_wrist_restraint_anchors,
                ),
            )
            .add_systems(
                OnEnter(SessionState::AwakeningSequence),
                (
                    on_enter_awakening,
                    sidecar_director::suspend_sidecar_state,
                    elastic_restraint::suspend_elastic_restraint_state,
                    resistance::suspend_active_resistance_state,
                    gaze_capture::reset_gaze_capture_state,
                    gaze_punishment::suspend_gaze_punishment_state,
                    unreliable_reality::suspend_unreliable_reality_to_ground_truth,
                    focus_lock::suspend_focus_lock_state,
                    fractionation::suspend_fractionation_state,
                    mind_drain::suspend_mind_drain_state,
                    nod_compliance::suspend_nod_compliance_state,
                    cognitive_overload::suspend_cognitive_overload_state,
                ),
            )
            .add_systems(
                OnEnter(SessionState::SleepFadeOut),
                (
                    on_enter_sleep_fade,
                    sidecar_director::suspend_sidecar_state,
                    elastic_restraint::suspend_elastic_restraint_state,
                    resistance::suspend_active_resistance_state,
                    gaze_capture::reset_gaze_capture_state,
                    gaze_punishment::suspend_gaze_punishment_state,
                    unreliable_reality::suspend_unreliable_reality_to_ground_truth,
                    focus_lock::suspend_focus_lock_state,
                    fractionation::suspend_fractionation_state,
                    mind_drain::suspend_mind_drain_state,
                    nod_compliance::suspend_nod_compliance_state,
                    cognitive_overload::suspend_cognitive_overload_state,
                ),
            )
            .add_systems(
                OnEnter(SessionState::IntakeLobby),
                (
                    on_enter_intake_lobby,
                    pacing::reset_conditioning_state,
                    gaze_capture::reset_gaze_capture_state,
                    gaze_punishment::reset_gaze_punishment_state,
                    elastic_restraint::reset_elastic_restraint_state,
                    resistance::reset_active_resistance_state,
                    sidecar_director::reset_sidecar_state,
                    unreliable_reality::reset_unreliable_reality_state,
                    focus_lock::reset_focus_lock_state,
                    fractionation::reset_fractionation_state,
                    mind_drain::reset_mind_drain_state,
                    nod_compliance::reset_nod_compliance_state,
                    cognitive_overload::reset_cognitive_overload_state,
                ),
            )
            .add_systems(
                Update,
                (
                    (
                        environment::sync_active_environment,
                        sync_mic_breath_session_gate,
                        advance_boot_when_ready.run_if(in_state(SessionState::BootCalibration)),
                        advance_lock_in_sequence.run_if(in_state(SessionState::LockInSequence)),
                        update_sleep_pre_end_fade
                            .run_if(in_state(SessionState::ConditioningActive)),
                        focus_lock::update_forced_focus_lock,
                        fractionation::update_fractionation_engine,
                        nod_compliance::update_nod_compliance,
                        pacing::update_conditioning_pacing
                            .run_if(in_state(SessionState::ConditioningActive)),
                        cognitive_overload::update_cognitive_overload,
                    )
                        .chain(),
                    (
                        sidecar_director::update_sidecar_director
                            .run_if(in_state(SessionState::ConditioningActive)),
                        gaze_capture::update_gaze_capture,
                        gaze_punishment::update_gaze_punishment,
                        mind_drain::update_mind_drain,
                        elastic_restraint::update_elastic_restraint_state,
                        resistance::update_active_resistance,
                        unreliable_reality::update_unreliable_reality,
                        handle_media_ended.run_if(in_state(SessionState::ConditioningActive)),
                        advance_awakening_sequence
                            .run_if(in_state(SessionState::AwakeningSequence)),
                        advance_sleep_fade_out.run_if(in_state(SessionState::SleepFadeOut)),
                        handle_meta_pause_toggle,
                        apply_session_transitions,
                    )
                        .chain(),
                )
                    .chain()
                    .in_set(ComplySet::DirectorLogic),
            );

        info!(target: "comply::director", "Initialized ComplyDirectorPlugin");
    }
}

fn sync_mic_breath_session_gate(
    state: Res<State<SessionState>>,
    safety: Res<SafetyConfig>,
    mut mic_cfg: Option<ResMut<MicBreathSyncConfig>>,
) {
    let desired = *state.get() == SessionState::ConditioningActive && !safety.emergency_triggered;
    if mic_cfg
        .as_deref()
        .is_some_and(|c| c.session_active != desired)
        && let Some(cfg) = mic_cfg.as_deref_mut()
    {
        cfg.session_active = desired;
    }
}

fn on_enter_lock_in(
    mut elapsed: ResMut<SequenceElapsed>,
    mut progress: ResMut<LifecycleProgress>,
    mut transport: Option<MessageWriter<MediaTransportCommand>>,
) {
    elapsed.lock_in = 0.0;
    progress.lock_in_progress = 0.0;
    progress.lock_in_stage = LockInStage::SubjectDetected;
    progress.awakening_progress = 0.0;
    progress.sleep_fade_progress = 0.0;
    progress.sleep_low_power_idle = false;
    progress.luminance_scale = 1.0;
    progress.shader_velocity_scale = 1.0;

    // Hold pre-buffered media cleanly until LockInSequence finishes and enters ConditioningActive.
    if let Some(writer) = transport.as_mut() {
        writer.write(MediaTransportCommand::Pause);
    }
}

fn on_enter_awakening(
    mut elapsed: ResMut<SequenceElapsed>,
    mut progress: ResMut<LifecycleProgress>,
    mut transport: Option<MessageWriter<MediaTransportCommand>>,
) {
    elapsed.awakening = 0.0;
    progress.awakening_progress = 0.0;
    progress.luminance_scale = 1.0;
    progress.shader_velocity_scale = 1.0;
    if let Some(writer) = transport.as_mut() {
        writer.write(MediaTransportCommand::Stop {
            fade_ms: STOP_FADE_OUT_MS,
        });
    }
}

fn on_enter_sleep_fade(
    mut elapsed: ResMut<SequenceElapsed>,
    mut progress: ResMut<LifecycleProgress>,
    mut transport: Option<MessageWriter<MediaTransportCommand>>,
) {
    elapsed.sleep_post = 0.0;
    elapsed.sleep_entry_progress = progress.sleep_fade_progress.clamp(0.0, 0.95);
    progress.sleep_low_power_idle = false;
    if let Some(writer) = transport.as_mut() {
        writer.write(MediaTransportCommand::Stop {
            fade_ms: STOP_FADE_OUT_MS,
        });
    }
}

fn on_enter_intake_lobby(
    mut progress: ResMut<LifecycleProgress>,
    mut media_mode: ResMut<SessionMediaMode>,
    mut transport: Option<MessageWriter<MediaTransportCommand>>,
) {
    *progress = LifecycleProgress::default();
    *media_mode = SessionMediaMode::AttachedMedia;
    if let Some(writer) = transport.as_mut() {
        writer.write(MediaTransportCommand::Stop {
            fade_ms: STOP_FADE_OUT_MS,
        });
    }
}

fn pause_media_on_pause_overlay(mut transport: Option<MessageWriter<MediaTransportCommand>>) {
    if let Some(writer) = transport.as_mut() {
        writer.write(MediaTransportCommand::Pause);
    }
}

fn resume_media_on_conditioning(
    safety: Res<SafetyConfig>,
    media_mode: Res<SessionMediaMode>,
    mut progress: ResMut<LifecycleProgress>,
    mut transport: Option<MessageWriter<MediaTransportCommand>>,
) {
    progress.lock_in_progress = 1.0;
    progress.lock_in_stage = LockInStage::NeuralLockEngaged;
    if !safety.emergency_triggered
        && !media_mode.is_open_ended()
        && let Some(writer) = transport.as_mut()
    {
        writer.write(MediaTransportCommand::Play);
    }
}

fn advance_lock_in_sequence(
    time: Option<Res<Time>>,
    config: Res<LockInConfig>,
    mut elapsed: ResMut<SequenceElapsed>,
    mut progress: ResMut<LifecycleProgress>,
    mut skip_events: MessageReader<SkipSequenceEvent>,
    mut requests: MessageWriter<RequestSessionTransition>,
) {
    let skipped = config.skippable && skip_events.read().next().is_some();
    if skipped {
        elapsed.lock_in = config.duration_secs;
        progress.lock_in_progress = 1.0;
        progress.lock_in_stage = LockInStage::NeuralLockEngaged;
        info!(target: "comply::director", "LockInSequence skipped by user");
        requests.write(RequestSessionTransition::to(
            SessionState::ConditioningActive,
        ));
        return;
    }

    let dt = time.map(|t| t.delta_secs()).unwrap_or(0.0).max(0.0);
    elapsed.lock_in += dt;
    let duration = config.duration_secs.max(0.001);
    let t = (elapsed.lock_in / duration).clamp(0.0, 1.0);
    progress.lock_in_progress = t;
    progress.lock_in_stage = LockInStage::from_progress(t);

    if elapsed.lock_in >= config.duration_secs.max(0.0) {
        requests.write(RequestSessionTransition::to(
            SessionState::ConditioningActive,
        ));
    }
}

/// Gently begins SleepFade dimming during the final `pre_end_fade_secs` of media when
/// `EndBehavior::SleepFade` is selected and media duration is known.
fn update_sleep_pre_end_fade(
    defaults: Res<SessionDefaults>,
    media_mode: Res<SessionMediaMode>,
    sleep_cfg: Res<SleepFadeConfig>,
    clock: Option<Res<MediaClock>>,
    mut progress: ResMut<LifecycleProgress>,
) {
    if defaults.end_behavior != EndBehavior::SleepFade || media_mode.is_open_ended() {
        progress.sleep_fade_progress = 0.0;
        progress.luminance_scale = 1.0;
        progress.shader_velocity_scale = 1.0;
        return;
    }

    let Some(clock) = clock else {
        return;
    };
    let Some(dur) = clock.duration_secs() else {
        return;
    };
    let window = sleep_cfg.pre_end_fade_secs.max(1.0) as f64;
    if dur <= 1.0 {
        return;
    }
    let remaining = (dur - clock.position_secs()).max(0.0);
    if remaining < window {
        let local_t = (1.0 - (remaining / window)) as f32;
        // Ease halfway to dim (0.0 -> 0.5) before media finishes; SleepFadeOut finishes 0.5 -> 1.0.
        let t = (local_t * 0.5).clamp(0.0, 0.5);
        progress.sleep_fade_progress = t;
        let inv = 1.0 - t;
        progress.luminance_scale = inv * inv;
        progress.shader_velocity_scale = inv;
    } else if progress.sleep_fade_progress > 0.0
        || progress.luminance_scale < 0.999
        || progress.shader_velocity_scale < 0.999
    {
        // Backward seek or loop out of the pre-end fade window restores full clarity cleanly.
        progress.sleep_fade_progress = 0.0;
        progress.luminance_scale = 1.0;
        progress.shader_velocity_scale = 1.0;
    }
}

fn advance_awakening_sequence(
    time: Option<Res<Time>>,
    config: Res<AwakeningConfig>,
    mut elapsed: ResMut<SequenceElapsed>,
    mut progress: ResMut<LifecycleProgress>,
    mut requests: MessageWriter<RequestSessionTransition>,
) {
    let dt = time.map(|t| t.delta_secs()).unwrap_or(0.0).max(0.0);
    elapsed.awakening += dt;
    let duration = config.duration_secs.max(0.001);
    let t = (elapsed.awakening / duration).clamp(0.0, 1.0);
    progress.awakening_progress = t;

    if elapsed.awakening >= config.duration_secs.max(0.0) {
        requests.write(RequestSessionTransition::to(SessionState::AftercareRoom));
    }
}

fn advance_sleep_fade_out(
    time: Option<Res<Time>>,
    config: Res<SleepFadeConfig>,
    mut elapsed: ResMut<SequenceElapsed>,
    mut progress: ResMut<LifecycleProgress>,
) {
    let dt = time.map(|t| t.delta_secs()).unwrap_or(0.0).max(0.0);
    elapsed.sleep_post += dt;
    let duration = config.post_media_fade_secs.max(0.001);
    let post_t = (elapsed.sleep_post / duration).clamp(0.0, 1.0);

    let start = elapsed.sleep_entry_progress;
    let t = (start + (1.0 - start) * post_t).clamp(0.0, 1.0);
    progress.sleep_fade_progress = t;

    let inv = 1.0 - t;
    progress.luminance_scale = inv * inv;
    progress.shader_velocity_scale = inv;

    if t >= 0.999 {
        progress.sleep_fade_progress = 1.0;
        progress.luminance_scale = 0.0;
        progress.shader_velocity_scale = 0.0;
        if !progress.sleep_low_power_idle {
            progress.sleep_low_power_idle = true;
            info!(
                target: "comply::director",
                "SleepFadeOut reached #000000 OLED black; entering low-power idle"
            );
        }
    }
}

fn handle_media_ended(
    ended: Option<MessageReader<MediaPlaybackEndedEvent>>,
    defaults: Res<SessionDefaults>,
    mut requests: MessageWriter<RequestSessionTransition>,
) {
    let Some(mut reader) = ended else {
        return;
    };
    if reader.read().next().is_some() {
        let target = match defaults.end_behavior {
            EndBehavior::Aftercare => SessionState::AwakeningSequence,
            EndBehavior::SleepFade => SessionState::SleepFadeOut,
        };
        requests.write(RequestSessionTransition::to(target));
    }
}

fn handle_emergency_eject(
    mut eject_events: MessageReader<EmergencyEjectEvent>,
    current: Res<State<SessionState>>,
    mut next_state: ResMut<NextState<SessionState>>,
    mut safety: ResMut<SafetyConfig>,
    mut progress: ResMut<LifecycleProgress>,
) {
    let mut triggered = false;
    for _ in eject_events.read() {
        triggered = true;
    }

    if triggered {
        safety.emergency_triggered = true;
        progress.luminance_scale = 1.0;
        progress.shader_velocity_scale = 1.0;
        progress.sleep_low_power_idle = false;
        if *current.get() != SessionState::EmergencySafeRoom {
            info!(
                target: "comply::director",
                from = ?current.get(),
                "Emergency eject received; forcing immediate transition to EmergencySafeRoom"
            );
            next_state.set(SessionState::EmergencySafeRoom);
        }
    }
}

fn advance_boot_when_ready(
    boot_state: Res<ProfileBootState>,
    skip_intake: Option<Res<SkipIntakeOnBoot>>,
    mut requests: MessageWriter<RequestSessionTransition>,
) {
    if boot_state.loaded {
        let target = if skip_intake.as_deref().is_some_and(|s| s.0) {
            SessionState::LockInSequence
        } else {
            SessionState::IntakeLobby
        };
        requests.write(RequestSessionTransition::to(target));
    }
}

fn handle_meta_pause_toggle(
    safeword_input: Res<SafewordInputState>,
    safety: Res<SafetyConfig>,
    current: Res<State<SessionState>>,
    mut requests: MessageWriter<RequestSessionTransition>,
) {
    if safety.emergency_triggered || !safeword_input.pause_toggled {
        return;
    }

    match *current.get() {
        SessionState::ConditioningActive => {
            requests.write(RequestSessionTransition::to(
                SessionState::PausedSafeOverlay,
            ));
        }
        SessionState::PausedSafeOverlay => {
            requests.write(RequestSessionTransition::to(
                SessionState::ConditioningActive,
            ));
        }
        SessionState::SleepFadeOut => {
            // Pressing Space/Menu while sleeping gently returns to IntakeLobby.
            requests.write(RequestSessionTransition::to(SessionState::IntakeLobby));
        }
        _ => {}
    }
}

fn apply_session_transitions(
    mut requests: MessageReader<RequestSessionTransition>,
    current: Res<State<SessionState>>,
    mut next_state: ResMut<NextState<SessionState>>,
    mut safety: ResMut<SafetyConfig>,
) {
    let from = *current.get();

    for req in requests.read() {
        let target = req.target;

        if from == target {
            continue;
        }

        // While emergency_triggered is active, block all transitions except grounding back to IntakeLobby.
        if safety.emergency_triggered
            && !(from == SessionState::EmergencySafeRoom && target == SessionState::IntakeLobby)
        {
            warn!(
                target: "comply::director",
                ?from,
                ?target,
                "Blocked session transition while emergency eject is active"
            );
            continue;
        }

        if !from.can_transition_to(target) {
            warn!(
                target: "comply::director",
                ?from,
                ?target,
                "Rejected invalid session state transition"
            );
            continue;
        }

        if from == SessionState::EmergencySafeRoom && target == SessionState::IntakeLobby {
            safety.emergency_triggered = false;
        }

        info!(
            target: "comply::director",
            ?from,
            to = ?target,
            "Transitioning session state"
        );
        next_state.set(target);
        // Apply at most one validated transition per frame.
        break;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::state::app::StatesPlugin;
    use bevy::time::{TimePlugin, TimeUpdateStrategy};
    use comply_safety::{ComplySafetyPlugin, ProfilePath};
    use std::time::Duration;

    fn test_app() -> App {
        let mut app = App::new();
        app.insert_resource(ProfilePath(None))
            .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_millis(
                100,
            )))
            .add_message::<MediaPlaybackEndedEvent>()
            .add_plugins((
                TimePlugin,
                StatesPlugin,
                ComplySafetyPlugin,
                ComplyDirectorPlugin,
            ));
        app
    }

    #[test]
    fn boots_from_boot_calibration_into_intake_lobby() {
        let mut app = test_app();

        app.update();
        assert_eq!(
            *app.world().resource::<State<SessionState>>().get(),
            SessionState::BootCalibration
        );

        app.update();
        assert_eq!(
            *app.world().resource::<State<SessionState>>().get(),
            SessionState::IntakeLobby
        );
    }

    #[test]
    fn rejects_invalid_transition_and_allows_valid_sequence() {
        let mut app = test_app();
        app.update();
        app.update();
        assert_eq!(
            *app.world().resource::<State<SessionState>>().get(),
            SessionState::IntakeLobby
        );

        app.world_mut().write_message(RequestSessionTransition::to(
            SessionState::ConditioningActive,
        ));
        app.update();
        app.update();
        assert_eq!(
            *app.world().resource::<State<SessionState>>().get(),
            SessionState::IntakeLobby
        );

        app.world_mut()
            .write_message(RequestSessionTransition::to(SessionState::LockInSequence));
        app.update();
        app.update();
        assert_eq!(
            *app.world().resource::<State<SessionState>>().get(),
            SessionState::LockInSequence
        );

        app.world_mut().write_message(RequestSessionTransition::to(
            SessionState::ConditioningActive,
        ));
        app.update();
        app.update();
        assert_eq!(
            *app.world().resource::<State<SessionState>>().get(),
            SessionState::ConditioningActive
        );
    }

    #[test]
    fn lock_in_sequence_automatically_advances_to_conditioning_active() {
        let mut app = test_app();
        app.world_mut().resource_mut::<LockInConfig>().duration_secs = 1.0;
        app.update();
        app.update();

        app.world_mut()
            .write_message(RequestSessionTransition::to(SessionState::LockInSequence));
        app.update();
        app.update();
        assert_eq!(
            *app.world().resource::<State<SessionState>>().get(),
            SessionState::LockInSequence
        );

        let mut saw_detected = false;
        let mut saw_calibrating = false;
        for _ in 0..12 {
            app.update();
            let p = *app.world().resource::<LifecycleProgress>();
            if p.lock_in_stage == LockInStage::SubjectDetected {
                saw_detected = true;
            }
            if p.lock_in_stage == LockInStage::CalibratingFocus {
                saw_calibrating = true;
            }
        }
        assert!(saw_detected);
        assert!(saw_calibrating);
        assert_eq!(
            *app.world().resource::<State<SessionState>>().get(),
            SessionState::ConditioningActive
        );
    }

    #[test]
    fn lock_in_sequence_can_be_skipped_and_completes_aftercare_or_sleep_fade() {
        // 1. Aftercare flow: IntakeLobby -> LockIn (skipped) -> Conditioning -> MediaEnded -> Awakening -> AftercareRoom -> IntakeLobby
        let mut app = test_app();
        app.world_mut()
            .resource_mut::<AwakeningConfig>()
            .duration_secs = 0.5;
        app.update();
        app.update();

        app.world_mut()
            .write_message(RequestSessionTransition::to(SessionState::LockInSequence));
        app.update();
        app.update();
        assert_eq!(
            *app.world().resource::<State<SessionState>>().get(),
            SessionState::LockInSequence
        );

        // Skip Lock-In immediately.
        app.world_mut().write_message(SkipSequenceEvent);
        app.update();
        app.update();
        assert_eq!(
            *app.world().resource::<State<SessionState>>().get(),
            SessionState::ConditioningActive
        );

        // Media finishes under EndBehavior::Aftercare -> enters AwakeningSequence -> AftercareRoom.
        app.world_mut()
            .resource_mut::<SessionDefaults>()
            .end_behavior = EndBehavior::Aftercare;
        app.world_mut().write_message(MediaPlaybackEndedEvent);
        app.update();
        app.update();
        assert_eq!(
            *app.world().resource::<State<SessionState>>().get(),
            SessionState::AwakeningSequence
        );

        for _ in 0..7 {
            app.update();
        }
        assert_eq!(
            *app.world().resource::<State<SessionState>>().get(),
            SessionState::AftercareRoom
        );

        // Return from AftercareRoom to IntakeLobby.
        app.world_mut()
            .write_message(RequestSessionTransition::to(SessionState::IntakeLobby));
        app.update();
        app.update();
        assert_eq!(
            *app.world().resource::<State<SessionState>>().get(),
            SessionState::IntakeLobby
        );

        // 2. SleepFade flow: Conditioning -> MediaEnded -> SleepFadeOut -> OLED black low-power idle
        app.world_mut()
            .resource_mut::<SleepFadeConfig>()
            .post_media_fade_secs = 0.5;
        app.world_mut()
            .resource_mut::<SessionDefaults>()
            .end_behavior = EndBehavior::SleepFade;
        app.world_mut()
            .resource_mut::<NextState<SessionState>>()
            .set(SessionState::ConditioningActive);
        app.update();
        app.world_mut().write_message(MediaPlaybackEndedEvent);
        app.update();
        app.update();
        assert_eq!(
            *app.world().resource::<State<SessionState>>().get(),
            SessionState::SleepFadeOut
        );

        for _ in 0..7 {
            app.update();
        }
        let progress = *app.world().resource::<LifecycleProgress>();
        assert_eq!(progress.luminance_scale, 0.0);
        assert_eq!(progress.shader_velocity_scale, 0.0);
        assert!(progress.sleep_low_power_idle);
    }

    #[test]
    fn meta_pause_toggles_between_conditioning_and_paused_overlay() {
        let mut app = test_app();
        app.update();
        app.update();

        app.world_mut()
            .resource_mut::<NextState<SessionState>>()
            .set(SessionState::ConditioningActive);
        app.update();
        assert_eq!(
            *app.world().resource::<State<SessionState>>().get(),
            SessionState::ConditioningActive
        );

        app.world_mut()
            .resource_mut::<SafewordInputState>()
            .pause_toggled = true;
        app.update();
        app.world_mut()
            .resource_mut::<SafewordInputState>()
            .pause_toggled = false;
        app.update();
        assert_eq!(
            *app.world().resource::<State<SessionState>>().get(),
            SessionState::PausedSafeOverlay
        );

        app.world_mut()
            .resource_mut::<SafewordInputState>()
            .pause_toggled = true;
        app.update();
        app.world_mut()
            .resource_mut::<SafewordInputState>()
            .pause_toggled = false;
        app.update();
        assert_eq!(
            *app.world().resource::<State<SessionState>>().get(),
            SessionState::ConditioningActive
        );
    }

    #[test]
    fn watchdog_triggers_emergency_safe_room_within_one_frame_from_every_state() {
        use SessionState::*;
        let all_non_emergency = [
            BootCalibration,
            IntakeLobby,
            LockInSequence,
            ConditioningActive,
            PausedSafeOverlay,
            AwakeningSequence,
            AftercareRoom,
            SleepFadeOut,
        ];

        for start_state in all_non_emergency {
            let mut app = test_app();
            app.world_mut()
                .resource_mut::<NextState<SessionState>>()
                .set(start_state);
            app.update();
            assert_eq!(
                *app.world().resource::<State<SessionState>>().get(),
                start_state
            );

            // Simulate double-tap Escape safeword.
            app.world_mut()
                .resource_mut::<SafewordInputState>()
                .quick_tap_pressed = true;
            app.update();
            app.world_mut()
                .resource_mut::<SafewordInputState>()
                .quick_tap_pressed = true;
            app.update();

            assert_eq!(
                *app.world().resource::<State<SessionState>>().get(),
                EmergencySafeRoom,
                "expected 1-frame emergency eject from {start_state:?}"
            );
            assert!(app.world().resource::<SafetyConfig>().emergency_triggered);
        }
    }

    #[test]
    fn watchdog_preempts_queued_director_transition_on_same_frame() {
        let mut app = test_app();
        app.update();
        app.update();
        assert_eq!(
            *app.world().resource::<State<SessionState>>().get(),
            SessionState::IntakeLobby
        );

        app.world_mut()
            .resource_mut::<SafewordInputState>()
            .quick_tap_pressed = true;
        app.update();

        app.world_mut()
            .write_message(RequestSessionTransition::to(SessionState::LockInSequence));
        app.world_mut()
            .resource_mut::<SafewordInputState>()
            .quick_tap_pressed = true;
        app.update();

        assert_eq!(
            *app.world().resource::<State<SessionState>>().get(),
            SessionState::EmergencySafeRoom
        );
    }

    #[test]
    fn conditioning_state_preserves_across_pause_and_resets_on_new_session() {
        let mut app = test_app();
        app.insert_resource(comply_xr::XrTelemetry {
            has_focal_anchor: true,
            gaze_deviation_deg: 2.5,
            stillness_metric: 0.95,
            controllers_idle: true,
            ..Default::default()
        });
        app.insert_resource(comply_dsp::AudioTelemetry::default());

        app.update();
        app.update();

        // Enter ConditioningActive directly via LockIn skip.
        app.world_mut()
            .write_message(RequestSessionTransition::to(SessionState::LockInSequence));
        app.update();
        app.update();
        app.world_mut().write_message(SkipSequenceEvent);
        app.update();
        app.update();
        assert_eq!(
            *app.world().resource::<State<SessionState>>().get(),
            SessionState::ConditioningActive
        );

        // Run 20 seconds of calm stillness (200 * 100ms).
        for _ in 0..200 {
            app.update();
        }
        let before_pause = *app.world().resource::<ConditioningState>();
        assert!(before_pause.trance_depth > 0.20);
        assert!(before_pause.diegetic_resistance < 0.85);

        // Toggle Meta-Pause and resume -> ConditioningState must be preserved seamlessly!
        app.world_mut()
            .resource_mut::<SafewordInputState>()
            .pause_toggled = true;
        app.update();
        app.world_mut()
            .resource_mut::<SafewordInputState>()
            .pause_toggled = false;
        app.update();
        assert_eq!(
            *app.world().resource::<State<SessionState>>().get(),
            SessionState::PausedSafeOverlay
        );
        app.world_mut()
            .resource_mut::<SafewordInputState>()
            .pause_toggled = true;
        app.update();
        app.world_mut()
            .resource_mut::<SafewordInputState>()
            .pause_toggled = false;
        app.update();
        assert_eq!(
            *app.world().resource::<State<SessionState>>().get(),
            SessionState::ConditioningActive
        );
        let after_resume = *app.world().resource::<ConditioningState>();
        assert!(
            after_resume.trance_depth >= before_pause.trance_depth - 0.01,
            "resuming from Meta-Pause must preserve trance_depth"
        );

        // Return to IntakeLobby & start a new session -> ConditioningState resets cleanly!
        app.world_mut()
            .resource_mut::<NextState<SessionState>>()
            .set(SessionState::IntakeLobby);
        app.update();
        let reset_state = *app.world().resource::<ConditioningState>();
        assert_eq!(reset_state.trance_depth, 0.0);
        assert_eq!(reset_state.diegetic_resistance, 1.0);
        assert_eq!(reset_state.normalized_progress, 0.0);
        assert_eq!(reset_state.phase, ConditioningPhase::Induction);
    }

    #[test]
    fn open_ended_session_drives_mantras_without_media_exits_on_safeword_or_pause_awakening() {
        let mut app = test_app();
        app.add_message::<MediaTransportCommand>();
        app.insert_resource(MediaClock::default());
        app.world_mut().resource_mut::<UserMantraBank>().preset = MantraBankPreset::DeepFocus;
        app.world_mut()
            .resource_mut::<SessionDefaults>()
            .end_behavior = EndBehavior::SleepFade;

        app.update();
        app.update();

        // Enter LockInSequence in OpenEndedNoMedia mode.
        *app.world_mut().resource_mut::<SessionMediaMode>() = SessionMediaMode::OpenEndedNoMedia;
        app.world_mut()
            .write_message(RequestSessionTransition::to(SessionState::LockInSequence));
        app.update();
        app.update();
        app.world_mut().write_message(SkipSequenceEvent);
        app.update();
        app.update();
        assert_eq!(
            *app.world().resource::<State<SessionState>>().get(),
            SessionState::ConditioningActive
        );

        // Must NOT have sent MediaTransportCommand::Play when OpenEndedNoMedia is active.
        let play_msgs: Vec<_> = app
            .world_mut()
            .resource_mut::<bevy::ecs::message::Messages<MediaTransportCommand>>()
            .drain()
            .collect();
        assert!(
            !play_msgs
                .iter()
                .any(|m| matches!(m, MediaTransportCommand::Play))
        );

        // Advance time with MediaClock Stopped -> fallback mantras cycle continuously & no SleepFade pre-fade occurs.
        let mut seen_phrases = std::collections::HashSet::new();
        for _ in 0..120 {
            app.update();
            if let Some(txt) = app
                .world()
                .resource::<ActiveSidecarState>()
                .active_text
                .as_deref()
            {
                seen_phrases.insert(txt.to_string());
            }
        }
        assert_eq!(
            *app.world().resource::<State<SessionState>>().get(),
            SessionState::ConditioningActive
        );
        assert!(app.world().resource::<ConditioningState>().open_ended_mode);
        assert!(
            seen_phrases.len() >= 2,
            "UserMantraBank fallback phrases must cycle continuously without media; saw {seen_phrases:?}"
        );
        assert_eq!(
            app.world().resource::<LifecycleProgress>().luminance_scale,
            1.0
        );

        // Pause -> Begin Aftercare Awakening (PausedSafeOverlay -> AwakeningSequence).
        app.world_mut().write_message(RequestSessionTransition::to(
            SessionState::PausedSafeOverlay,
        ));
        app.update();
        app.update();
        assert_eq!(
            *app.world().resource::<State<SessionState>>().get(),
            SessionState::PausedSafeOverlay
        );
        app.world_mut().write_message(RequestSessionTransition::to(
            SessionState::AwakeningSequence,
        ));
        app.update();
        app.update();
        assert_eq!(
            *app.world().resource::<State<SessionState>>().get(),
            SessionState::AwakeningSequence
        );

        // Safeword from OpenEndedNoMedia jumps cleanly in 1 frame to EmergencySafeRoom.
        app.world_mut()
            .resource_mut::<SafewordInputState>()
            .quick_tap_pressed = true;
        app.update();
        app.world_mut()
            .resource_mut::<SafewordInputState>()
            .quick_tap_pressed = true;
        app.update();
        assert_eq!(
            *app.world().resource::<State<SessionState>>().get(),
            SessionState::EmergencySafeRoom
        );
    }
}
