pub mod buttplug;
pub mod intiface;
pub mod sink;
pub mod web_intiface;
#[cfg(not(target_arch = "wasm32"))]
pub mod ws_client;

use bevy::app::{App, Plugin, PreUpdate, Update};
use bevy::ecs::change_detection::DetectChanges;
use bevy::ecs::message::MessageReader;
use bevy::ecs::resource::Resource;
use bevy::ecs::schedule::IntoScheduleConfigs;
use bevy::ecs::system::{Local, Res, ResMut};
use bevy::state::state::{OnEnter, State};
use bevy::time::Time;
use comply_director::{
    ConditioningState, CueHapticTriggerEvent, ElasticRestraintState, FocusLockMilestoneEvent,
    ForcedFocusLockState, FractionationDropEvent, FractionationState, GazePunishmentState,
    LifecycleProgress, NodConfirmedEvent, OverrideDeniedEvent, PhantomLatchEvent,
    RestraintPullTensionEvent, SLEEP_FADE_SUPPRESS_LUMINANCE, SessionState, SkipSequenceEvent,
};
use comply_dsp::AudioTelemetry;
use comply_safety::{
    ComfortConfig, ComplySet, EmergencyEjectEvent, GazePunishmentIntifaceMode, IntifaceConfig,
    IntifaceControlEvent, IntifaceStatusSnapshot, SafetyConfig, SessionDefaults,
};
use comply_xr::{HandSide, XrHapticOutputQueue};
use tracing::info;

pub use buttplug::{
    BUTTPLUG_PROTOCOL_VERSION, ButtplugDevice, ButtplugServerMessage, ScalarActuator,
};
pub use intiface::{
    INTIFACE_LINEAR_MIN_INTERVAL_MS, INTIFACE_SCALAR_DEADBAND, INTIFACE_SCALAR_MIN_INTERVAL_MS,
    INTIFACE_TEST_PULSE_INTENSITY, IntifaceBridgeHandle, IntifaceHapticSink,
    compute_intiface_conditioning_targets,
};
pub use sink::{
    HapticChannel, HapticEvent, HapticRouter, HapticSink, HapticSource, OpenXrHapticSink,
    RecordingHapticSink, RecordingSinkLog,
};

/// Minimum sub-bass energy required to trigger a rhythmic controller beat pulse.
pub const SUB_BASS_PEAK_FLOOR: f32 = 0.24;

/// Minimum rise above the smoothed sub-bass baseline to classify as a beat onset.
pub const SUB_BASS_ONSET_DELTA: f32 = 0.08;

/// Minimum cooldown (seconds) between rhythmic sub-bass haptic pulses (prevents continuous buzzing).
pub const SUB_BASS_PULSE_COOLDOWN_SECS: f32 = 0.16;

/// Minimum cooldown (seconds) between sustained wrist-restraint tension strain pulses.
pub const RESTRAINT_TENSION_PULSE_COOLDOWN_SECS: f32 = 0.14;

/// Maximum controller vibration amplitude (`0.0..=1.0`) at full elastic restraint stretch (`FEAT-40`).
pub const MAX_ELASTIC_HAPTIC_INTENSITY: f32 = 0.90;

/// Overlapping pulse duration (ms) for gap-free continuous elastic restraint controller vibration.
pub const ELASTIC_HAPTIC_PULSE_MS: u32 = 45;

/// Refresh interval (seconds) for continuous elastic restraint haptics (~35 Hz smooth overlap).
pub const ELASTIC_HAPTIC_REFRESH_SECS: f32 = 0.028;

/// Steady center gaze recovery duration (seconds) required after Intiface `PleasureDenial` (`FEAT-45`).
pub const GAZE_PUNISHMENT_DENIAL_RECOVERY_SECS: f32 = 1.5;

/// Extended steady center gaze recovery duration (seconds) for Intiface `PleasureDenial` in Painful mode (`FEAT-52`).
pub const GAZE_PUNISHMENT_PAINFUL_DENIAL_RECOVERY_SECS: f32 = 2.5;

/// Choppy burst period parameters for coarse VR controller look-away correction (`FEAT-45`).
const GAZE_PUNISHMENT_BURST_ON_SECS: f32 = 0.085;
const GAZE_PUNISHMENT_BURST_OFF_SECS: f32 = 0.045;

/// Tighter staccato burst cadence for Painful controller hammers (`FEAT-52`: 65ms ON / 20ms OFF).
const GAZE_PUNISHMENT_PAINFUL_BURST_ON_SECS: f32 = 0.065;
const GAZE_PUNISHMENT_PAINFUL_BURST_OFF_SECS: f32 = 0.020;

/// Normalized `LockInSequence` progress thresholds for the 4 sequential restraint latches
/// (matching `comply_visuals::chamber` hydraulic latch timings).
pub const LOCK_IN_LATCH_THRESHOLDS: [f32; 4] = [0.12, 0.26, 0.40, 0.54];

/// Normalized `LockInSequence` progress threshold for the final visor-seal thud.
pub const LOCK_IN_VISOR_SEAL_THRESHOLD: f32 = 0.85;

/// Internal state tracking beat onsets, cooldowns, and one-shot lifecycle latch triggers.
#[derive(Resource, Debug, Clone, Copy)]
pub struct HapticTriggerState {
    pub sub_bass_ema: f32,
    pub sub_bass_cooldown_secs: f32,
    pub left_tension_cooldown_secs: f32,
    pub right_tension_cooldown_secs: f32,
    pub lock_latches_fired: [bool; 4],
    pub lock_visor_seal_fired: bool,
    was_enabled: bool,
}

impl Default for HapticTriggerState {
    fn default() -> Self {
        Self {
            sub_bass_ema: 0.0,
            sub_bass_cooldown_secs: 0.0,
            left_tension_cooldown_secs: 0.0,
            right_tension_cooldown_secs: 0.0,
            lock_latches_fired: [false; 4],
            lock_visor_seal_fired: false,
            was_enabled: true,
        }
    }
}

impl HapticTriggerState {
    pub fn reset_lock_in(&mut self) {
        self.lock_latches_fired = [false; 4];
        self.lock_visor_seal_fired = false;
    }

    pub fn reset_session(&mut self) {
        self.sub_bass_ema = 0.0;
        self.sub_bass_cooldown_secs = 0.0;
        self.left_tension_cooldown_secs = 0.0;
        self.right_tension_cooldown_secs = 0.0;
        self.reset_lock_in();
    }
}

/// OpenXR controller haptics and modular multi-sink tactile output plugin.
#[derive(Default)]
pub struct ComplyHapticsPlugin;

impl Plugin for ComplyHapticsPlugin {
    fn build(&self, app: &mut App) {
        // Connect OpenXrHapticSink to the shared `XrHapticOutputQueue` (reusing ComplyXrPlugin's queue if present).
        let queue = if let Some(existing) = app.world().get_resource::<XrHapticOutputQueue>() {
            existing.clone()
        } else {
            let created = XrHapticOutputQueue::new();
            app.insert_resource(created.clone());
            created
        };

        let intiface_bridge = IntifaceBridgeHandle::spawn();

        let mut router = HapticRouter::new();
        router.register_sink(OpenXrHapticSink::new(queue));
        router.register_sink(IntifaceHapticSink::new(intiface_bridge.clone()));

        app.insert_resource(router)
            .insert_resource(intiface_bridge)
            .init_resource::<HapticTriggerState>()
            .init_resource::<IntifaceEnvelopeState>()
            .init_resource::<GazePunishmentHapticState>()
            .add_systems(
                PreUpdate,
                handle_emergency_eject_haptics.after(ComplySet::SafetyWatchdog),
            )
            .add_systems(
                OnEnter(SessionState::LockInSequence),
                on_enter_lock_in_haptics,
            )
            .add_systems(
                OnEnter(SessionState::PausedSafeOverlay),
                stop_all_haptics_immediately,
            )
            .add_systems(
                OnEnter(SessionState::EmergencySafeRoom),
                stop_all_haptics_immediately,
            )
            .add_systems(
                OnEnter(SessionState::SleepFadeOut),
                stop_all_haptics_immediately,
            )
            .add_systems(
                OnEnter(SessionState::AwakeningSequence),
                stop_all_haptics_immediately,
            )
            .add_systems(
                OnEnter(SessionState::IntakeLobby),
                on_enter_intake_lobby_haptics,
            )
            .add_systems(
                Update,
                (
                    sync_haptics_config,
                    sync_intiface_bridge_and_controls,
                    drive_lock_in_latch_haptics,
                    drive_conditioning_haptics,
                    drive_elastic_restraint_haptics,
                    drive_focus_lock_haptics,
                    drive_fractionation_drop_haptics,
                    drive_nod_compliance_haptics,
                    drive_gaze_punishment_haptics,
                    drive_intiface_conditioning_envelope,
                )
                    .chain()
                    .in_set(ComplySet::VisualAndHaptics),
            );

        info!(
            target: "comply::haptics",
            "Initialized ComplyHapticsPlugin (OpenXrHapticSink + IntifaceHapticSink + HapticRouter)"
        );
    }
}

/// Immediately halts all controller and external haptic sinks on `EmergencyEjectEvent`
/// inside `PreUpdate` (0ms residual vibration, guaranteed before any `Update` haptic systems run).
fn handle_emergency_eject_haptics(
    mut eject_events: MessageReader<EmergencyEjectEvent>,
    safety: Res<SafetyConfig>,
    mut router: ResMut<HapticRouter>,
    mut trigger_state: ResMut<HapticTriggerState>,
) {
    let mut triggered = false;
    for _ in eject_events.read() {
        triggered = true;
    }

    if triggered || safety.emergency_triggered {
        if triggered || !router.emergency_locked {
            router.emergency_locked = true;
            router.stop_all();
            trigger_state.reset_session();
            info!(
                target: "comply::haptics",
                "Emergency eject active — halted all HapticSinks immediately"
            );
        }
    } else if router.emergency_locked {
        router.emergency_locked = false;
    }
}

fn stop_all_haptics_immediately(mut router: ResMut<HapticRouter>) {
    router.stop_all();
}

fn on_enter_lock_in_haptics(mut trigger_state: ResMut<HapticTriggerState>) {
    trigger_state.reset_lock_in();
}

fn on_enter_intake_lobby_haptics(
    mut router: ResMut<HapticRouter>,
    mut trigger_state: ResMut<HapticTriggerState>,
    mut env_state: ResMut<IntifaceEnvelopeState>,
    bridge: Res<IntifaceBridgeHandle>,
) {
    router.stop_all();
    bridge.set_muted(false);
    trigger_state.reset_session();
    *env_state = IntifaceEnvelopeState::default();
}

/// Smoothed low-pass audio envelope & FEAT-45 look-away state for continuous Intiface modulation.
#[derive(Resource, Debug, Default, Clone, Copy)]
struct IntifaceEnvelopeState {
    sub_bass_smooth: f32,
    rms_smooth: f32,
    was_conditioning: bool,
    denial_active: bool,
    aversive_phase_secs: f32,
}

/// Choppy burst cadence tracker for coarse asymmetric OpenXR controller look-away haptics (`FEAT-45`).
#[derive(Resource, Debug, Default, Clone, Copy)]
struct GazePunishmentHapticState {
    burst_timer_secs: f32,
    burst_on: bool,
    was_active: bool,
}

/// Syncs `IntifaceConfig`, consumes UI control requests (`StartScan`, `TestPulse`, `ToggleSessionMute`),
/// and publishes RAM-only live connection/device status into `IntifaceStatusSnapshot`.
fn sync_intiface_bridge_and_controls(
    safety: Res<SafetyConfig>,
    intiface_cfg: Option<Res<IntifaceConfig>>,
    mut status_out: Option<ResMut<IntifaceStatusSnapshot>>,
    mut controls: Option<MessageReader<IntifaceControlEvent>>,
    bridge: Res<IntifaceBridgeHandle>,
    mut initialized: Local<bool>,
    mut last_status_version: Local<u64>,
) {
    if let Some(cfg) = intiface_cfg.as_ref()
        && (!*initialized || cfg.is_changed())
    {
        *initialized = true;
        bridge.update_config((*cfg).clone());
    }

    if let Some(reader) = controls.as_mut() {
        for ev in reader.read() {
            match *ev {
                IntifaceControlEvent::StartScan => bridge.start_scan(),
                IntifaceControlEvent::TestPulse => {
                    if !safety.emergency_triggered {
                        bridge.send_test_pulse();
                    }
                }
                IntifaceControlEvent::ToggleSessionMute => {
                    bridge.set_muted(!bridge.is_muted());
                }
            }
        }
    }

    bridge.poll_web();

    let version = bridge.status_version();
    if version != *last_status_version
        && let Some(out) = status_out.as_deref_mut()
    {
        *last_status_version = version;
        let latest = bridge.status_snapshot();
        if *out != latest {
            *out = latest;
        }
    }
}

/// Applies FEAT-45 gaze-enforcement Intiface modulation (`PleasureDenial` or `AversivePulse`)
/// strictly bounded by `max_intensity_cap`. Returns `(effective_scalar, allow_linear)`.
pub fn apply_gaze_punishment_to_intiface(
    base_scalar: f32,
    dt_secs: f32,
    gp: &GazePunishmentState,
    mode: GazePunishmentIntifaceMode,
    max_intensity_cap: f32,
    denial_active: &mut bool,
    aversive_phase_secs: &mut f32,
) -> (f32, bool) {
    let cap = max_intensity_cap.clamp(0.0, 1.0);
    if !gp.active {
        *denial_active = false;
        *aversive_phase_secs = 0.0;
        return (base_scalar.clamp(0.0, 1.0), true);
    }

    match mode {
        GazePunishmentIntifaceMode::PleasureDenial => {
            *aversive_phase_secs = 0.0;
            if gp.looking_away && gp.punishment_level > 0.0 {
                *denial_active = true;
                return (0.0, false);
            }
            if *denial_active {
                let recovery_secs = if gp.mode.is_painful() {
                    GAZE_PUNISHMENT_PAINFUL_DENIAL_RECOVERY_SECS
                } else {
                    GAZE_PUNISHMENT_DENIAL_RECOVERY_SECS
                };
                if !gp.looking_away && gp.steady_center_secs >= recovery_secs {
                    *denial_active = false;
                    (base_scalar.clamp(0.0, 1.0), true)
                } else {
                    (0.0, false)
                }
            } else {
                (base_scalar.clamp(0.0, 1.0), true)
            }
        }
        GazePunishmentIntifaceMode::AversivePulse => {
            *denial_active = false;
            if gp.looking_away && gp.punishment_level > 0.0 {
                const PULSE_PERIOD_SECS: f32 = 0.25;
                let pulse_on_secs = if gp.mode.is_painful() { 0.16 } else { 0.14 };
                *aversive_phase_secs =
                    (*aversive_phase_secs + dt_secs.max(0.0)) % PULSE_PERIOD_SECS;
                if *aversive_phase_secs < pulse_on_secs {
                    let level = gp.punishment_level.clamp(0.0, 1.0);
                    let pulse = if gp.mode.is_painful() {
                        cap
                    } else {
                        (0.35 + 0.65 * level).clamp(0.0, 1.0).min(cap)
                    };
                    (pulse, false)
                } else {
                    (0.0, false)
                }
            } else {
                *aversive_phase_secs = 0.0;
                (base_scalar.clamp(0.0, 1.0), true)
            }
        }
    }
}

/// Drives smooth continuous audio-envelope, breathing-wave, and linear-actuator motion on connected
/// Intiface Central devices during `SessionState::ConditioningActive` (halting cleanly outside).
#[allow(clippy::too_many_arguments)]
fn drive_intiface_conditioning_envelope(
    time: Option<Res<Time>>,
    state: Res<State<SessionState>>,
    safety: Res<SafetyConfig>,
    defaults: Option<Res<SessionDefaults>>,
    intiface_cfg: Option<Res<IntifaceConfig>>,
    lifecycle: Option<Res<LifecycleProgress>>,
    conditioning: Option<Res<ConditioningState>>,
    focus_lock: Option<Res<ForcedFocusLockState>>,
    fractionation: Option<Res<FractionationState>>,
    gaze_punishment: Option<Res<GazePunishmentState>>,
    telemetry: Option<Res<AudioTelemetry>>,
    mut env_state: ResMut<IntifaceEnvelopeState>,
    bridge: Res<IntifaceBridgeHandle>,
) {
    let active = *state.get() == SessionState::ConditioningActive
        && !safety.emergency_triggered
        && !bridge.is_muted()
        && intiface_cfg.as_deref().is_some_and(|c| c.enabled);

    if !active {
        if env_state.was_conditioning {
            bridge.set_continuous_scalar(0.0);
            env_state.sub_bass_smooth = 0.0;
            env_state.rms_smooth = 0.0;
            env_state.was_conditioning = false;
            env_state.denial_active = false;
            env_state.aversive_phase_secs = 0.0;
        }
        bridge.poll_web();
        return;
    }

    let Some(cfg) = intiface_cfg.as_deref() else {
        bridge.poll_web();
        return;
    };
    let lum_scale = lifecycle
        .as_deref()
        .map(|l| l.luminance_scale.clamp(0.0, 1.0))
        .unwrap_or(1.0);
    if lum_scale <= 0.01 {
        if env_state.was_conditioning {
            bridge.set_continuous_scalar(0.0);
            env_state.was_conditioning = false;
            env_state.denial_active = false;
            env_state.aversive_phase_secs = 0.0;
        }
        bridge.poll_web();
        return;
    }

    env_state.was_conditioning = true;
    let dt = time
        .map(|t| t.delta_secs())
        .unwrap_or(1.0 / 90.0)
        .clamp(0.0, 0.25);

    if let Some(audio) = telemetry.as_deref() {
        let sub = if audio.sub_bass.is_finite() {
            audio.sub_bass.clamp(0.0, 1.0)
        } else {
            0.0
        };
        let rms = if audio.rms_total.is_finite() {
            audio.rms_total.clamp(0.0, 1.0)
        } else {
            0.0
        };
        let alpha = (dt * 6.0).clamp(0.04, 0.45);
        env_state.sub_bass_smooth += (sub - env_state.sub_bass_smooth) * alpha;
        env_state.rms_smooth += (rms - env_state.rms_smooth) * alpha;
    }

    let (breath_phase, surrender_depth) = conditioning
        .as_deref()
        .map(|c| (c.breath_phase, c.shader_depth))
        .unwrap_or((0.0, 0.0));

    let (mut scalar, linear_pos) = compute_intiface_conditioning_targets(
        cfg.drive_mode,
        env_state.sub_bass_smooth,
        env_state.rms_smooth,
        breath_phase,
        surrender_depth,
        lum_scale,
    );
    if let Some(fl) = focus_lock.as_deref()
        && fl.active
        && fl.locked_on
        && fl.lock_streak_secs >= 1.5
    {
        scalar = (scalar + 0.08 * lum_scale).clamp(0.0, 1.0);
    }
    if let Some(frac) = fractionation.as_deref()
        && frac.active
    {
        // Gently soften during Surfacing, swell smoothly during DropTransition / DeepFlood.
        scalar = (scalar * frac.audio_presence_mul).clamp(0.0, 1.0);
    }

    let mut allow_linear = true;
    let mut abrupt_aversive = false;
    if let Some(gp) = gaze_punishment.as_deref() {
        let intiface_mode = defaults
            .as_deref()
            .map(|d| d.gaze_punishment_intiface_mode)
            .unwrap_or(GazePunishmentIntifaceMode::PleasureDenial);
        let mut denial_active = env_state.denial_active;
        let mut aversive_phase = env_state.aversive_phase_secs;
        let (adj_scalar, adj_linear) = apply_gaze_punishment_to_intiface(
            scalar,
            dt,
            gp,
            intiface_mode,
            cfg.max_intensity_cap,
            &mut denial_active,
            &mut aversive_phase,
        );
        env_state.denial_active = denial_active;
        env_state.aversive_phase_secs = aversive_phase;
        scalar = adj_scalar;
        allow_linear = adj_linear;
        abrupt_aversive = gp.active
            && gp.looking_away
            && gp.punishment_level > 0.0
            && gp.mode.is_painful()
            && intiface_mode == GazePunishmentIntifaceMode::AversivePulse;
    }

    if abrupt_aversive {
        bridge.set_continuous_scalar_abrupt(scalar);
    } else {
        bridge.set_continuous_scalar(scalar);
    }
    if cfg.enable_linear_actuators
        && allow_linear
        && let Some(pos) = linear_pos
    {
        bridge.set_linear(pos, 380);
    }
    bridge.poll_web();
}

fn sync_haptics_config(
    safety: Res<SafetyConfig>,
    defaults: Res<SessionDefaults>,
    mut router: ResMut<HapticRouter>,
    mut trigger_state: ResMut<HapticTriggerState>,
) {
    router.enabled = defaults.enable_controller_haptics && !safety.emergency_triggered;
    router.gain = if defaults.haptic_gain.is_finite() {
        defaults.haptic_gain.clamp(0.0, 1.0)
    } else {
        0.0
    };

    // If user toggles haptics off mid-session, cut any residual motor buzz immediately.
    if trigger_state.was_enabled && !router.enabled {
        router.stop_all();
    }
    trigger_state.was_enabled = router.enabled;
}

/// Fires crisp alternating mechanical thuds on left/right controllers as each restraint latches
/// during `SessionState::LockInSequence`.
fn drive_lock_in_latch_haptics(
    state: Res<State<SessionState>>,
    progress: Option<Res<LifecycleProgress>>,
    mut skips: Option<MessageReader<SkipSequenceEvent>>,
    mut trigger_state: ResMut<HapticTriggerState>,
    mut router: ResMut<HapticRouter>,
) {
    let skipped = skips
        .as_mut()
        .is_some_and(|reader| reader.read().next().is_some());
    if *state.get() != SessionState::LockInSequence {
        return;
    }
    if skipped {
        // Suppress simultaneous 5-pulse burst when the user skips Lock-In immediately.
        trigger_state.lock_latches_fired = [true; 4];
        trigger_state.lock_visor_seal_fired = true;
        return;
    }
    let Some(progress) = progress.as_deref() else {
        return;
    };

    const LATCH_CHANNELS: [HapticChannel; 4] = [
        HapticChannel::LeftHand,
        HapticChannel::RightHand,
        HapticChannel::LeftHand,
        HapticChannel::RightHand,
    ];

    let p = progress.lock_in_progress;
    for (i, &threshold) in LOCK_IN_LATCH_THRESHOLDS.iter().enumerate() {
        if p >= threshold && !trigger_state.lock_latches_fired[i] {
            trigger_state.lock_latches_fired[i] = true;
            router.dispatch(
                HapticEvent::new(LATCH_CHANNELS[i], 0.72, 95.0, 110)
                    .with_source(HapticSource::Lifecycle),
            );
        }
    }

    if p >= LOCK_IN_VISOR_SEAL_THRESHOLD && !trigger_state.lock_visor_seal_fired {
        trigger_state.lock_visor_seal_fired = true;
        router.dispatch(
            HapticEvent::new(HapticChannel::BothHands, 0.55, 65.0, 180)
                .with_source(HapticSource::Lifecycle),
        );
    }
}

/// Routes active conditioning haptic triggers:
/// 1. Sub-bass transient beat peaks (`AudioTelemetry`)
/// 2. Virtual wrist-restraint pull tension & `"OVERRIDE DENIED"` pulses (`FEAT-17`)
/// 3. Timestamped sidecar `haptic_pulse` choreography cues (`FEAT-18`)
#[allow(clippy::too_many_arguments)]
fn drive_conditioning_haptics(
    time: Option<Res<Time>>,
    state: Res<State<SessionState>>,
    safety: Res<SafetyConfig>,
    lifecycle: Option<Res<LifecycleProgress>>,
    telemetry: Option<Res<AudioTelemetry>>,
    mut restraint_pulls: Option<MessageReader<RestraintPullTensionEvent>>,
    mut override_denials: Option<MessageReader<OverrideDeniedEvent>>,
    mut sidecar_haptics: Option<MessageReader<CueHapticTriggerEvent>>,
    mut phantom_latches: Option<MessageReader<PhantomLatchEvent>>,
    mut trigger_state: ResMut<HapticTriggerState>,
    mut router: ResMut<HapticRouter>,
) {
    let dt = time
        .map(|t| t.delta_secs())
        .unwrap_or(1.0 / 90.0)
        .clamp(0.0, 0.25);

    trigger_state.sub_bass_cooldown_secs = (trigger_state.sub_bass_cooldown_secs - dt).max(0.0);
    trigger_state.left_tension_cooldown_secs =
        (trigger_state.left_tension_cooldown_secs - dt).max(0.0);
    trigger_state.right_tension_cooldown_secs =
        (trigger_state.right_tension_cooldown_secs - dt).max(0.0);

    // Drain any buffered events when not in ConditioningActive or during emergency so stale
    // triggers never fire upon resuming later.
    if *state.get() != SessionState::ConditioningActive || safety.emergency_triggered {
        if let Some(reader) = restraint_pulls.as_mut() {
            for _ in reader.read() {}
        }
        if let Some(reader) = override_denials.as_mut() {
            for _ in reader.read() {}
        }
        if let Some(reader) = sidecar_haptics.as_mut() {
            for _ in reader.read() {}
        }
        if let Some(reader) = phantom_latches.as_mut() {
            for _ in reader.read() {}
        }
        return;
    }

    // Respect SleepFadeOut pre-fade scaling so haptics soften gently before sleep silence.
    let lum_scale = lifecycle
        .as_deref()
        .map(|l| l.luminance_scale.clamp(0.0, 1.0))
        .unwrap_or(1.0);
    if lum_scale <= 0.01 {
        return;
    }

    // 1. Sub-bass transient beat detection from `AudioTelemetry`.
    if let Some(audio) = telemetry.as_deref() {
        let sub = if audio.sub_bass.is_finite() {
            audio.sub_bass.clamp(0.0, 1.0)
        } else {
            0.0
        };
        let baseline = trigger_state.sub_bass_ema;
        let is_peak = sub >= SUB_BASS_PEAK_FLOOR
            && (sub - baseline) >= SUB_BASS_ONSET_DELTA
            && trigger_state.sub_bass_cooldown_secs <= 0.0;

        // Smooth adaptive baseline (fast decay, moderate attack so beats stand out cleanly).
        let alpha = (dt * 4.5).clamp(0.02, 0.5);
        trigger_state.sub_bass_ema = baseline + (sub - baseline) * alpha;

        if is_peak {
            trigger_state.sub_bass_cooldown_secs = SUB_BASS_PULSE_COOLDOWN_SECS;
            let pan = if audio.stereo_pan.is_finite() {
                audio.stereo_pan.clamp(-1.0, 1.0)
            } else {
                0.0
            };
            let channel = if pan < -0.35 {
                HapticChannel::LeftHand
            } else if pan > 0.35 {
                HapticChannel::RightHand
            } else {
                HapticChannel::BothHands
            };
            let intensity = (0.22 + sub * 0.68).clamp(0.0, 0.90) * lum_scale;
            router.dispatch(
                HapticEvent::new(channel, intensity, 75.0, 85)
                    .with_source(HapticSource::SubBassBeat),
            );
        }
    }

    // 2. Virtual wrist-restraint pull tension & `"OVERRIDE DENIED"` pulses (FEAT-17).
    if let Some(reader) = restraint_pulls.as_mut() {
        for pull in reader.read() {
            let tension = if pull.tension.is_finite() {
                pull.tension.clamp(0.0, 1.0)
            } else {
                0.0
            };
            if tension <= 0.05 {
                continue;
            }
            let cooldown = match pull.hand {
                comply_xr::HandSide::Left => &mut trigger_state.left_tension_cooldown_secs,
                comply_xr::HandSide::Right => &mut trigger_state.right_tension_cooldown_secs,
            };
            if pull.just_strained || *cooldown <= 0.0 {
                *cooldown = RESTRAINT_TENSION_PULSE_COOLDOWN_SECS;
                let intensity = (0.18 + tension * 0.72).clamp(0.0, 0.92) * lum_scale;
                let freq = 110.0 + tension * 70.0;
                let duration_ms = if pull.just_strained { 120 } else { 70 };
                router.dispatch(
                    HapticEvent::new(
                        HapticChannel::from_hand(pull.hand),
                        intensity,
                        freq,
                        duration_ms,
                    )
                    .with_source(HapticSource::Restraint),
                );
            }
        }
    }

    if let Some(reader) = override_denials.as_mut() {
        for _ in reader.read() {
            router.dispatch(
                HapticEvent::new(HapticChannel::BothHands, 0.82 * lum_scale, 160.0, 165)
                    .with_source(HapticSource::Restraint),
            );
        }
    }

    // 3. Timestamped sidecar `haptic_pulse` choreography cues (FEAT-18).
    if let Some(reader) = sidecar_haptics.as_mut() {
        for cue in reader.read() {
            router.dispatch(
                HapticEvent::new(
                    HapticChannel::BothHands,
                    cue.intensity * lum_scale,
                    120.0,
                    cue.duration_ms,
                )
                .with_source(HapticSource::SidecarCue),
            );
        }
    }

    // 4. Opt-in Unreliable Reality subtle 15% phantom wrist latch tap (FEAT-30, never during SleepFade).
    if let Some(reader) = phantom_latches.as_mut() {
        for latch in reader.read() {
            if lum_scale >= SLEEP_FADE_SUPPRESS_LUMINANCE {
                router.dispatch(
                    HapticEvent::new(
                        HapticChannel::from_hand(latch.hand),
                        0.15 * lum_scale,
                        145.0,
                        65,
                    )
                    .with_source(HapticSource::Restraint),
                );
            }
        }
    }
}

/// Drives smooth, continuous per-hand VR controller vibration whose intensity & frequency scale
/// proportionally with distance from each hand's elastic restraint rest position (`FEAT-40`).
///
/// Guarantees:
/// - Strictly **zero vibration at rest** (`normalized_tension == 0.0`) with a crisp single-hand stop
///   pulse on the frame a hand relaxes back into its rest deadzone.
/// - Isolated strictly to VR controllers (`HapticSource::ElasticRestraint` is ignored by Intiface).
/// - `0ms` cutoff on `EmergencyEjectEvent`, Pause, Awakening, and `SleepFadeOut`.
#[allow(clippy::too_many_arguments)]
fn drive_elastic_restraint_haptics(
    time: Option<Res<Time>>,
    state: Res<State<SessionState>>,
    safety: Res<SafetyConfig>,
    comfort: Option<Res<ComfortConfig>>,
    lifecycle: Option<Res<LifecycleProgress>>,
    elastic: Option<Res<ElasticRestraintState>>,
    mut router: ResMut<HapticRouter>,
    mut prev_active: Local<[bool; 2]>,
    mut refresh_timer: Local<[f32; 2]>,
) {
    let dt = time
        .map(|t| t.delta_secs())
        .unwrap_or(1.0 / 90.0)
        .clamp(0.0, 0.25);

    let lum_scale = lifecycle
        .as_deref()
        .map(|l| l.luminance_scale.clamp(0.0, 1.0))
        .unwrap_or(1.0);
    let enabled = comfort
        .as_deref()
        .map(|c| c.enable_elastic_restraint_haptics)
        .unwrap_or(true);
    let can_drive = *state.get() == SessionState::ConditioningActive
        && !safety.emergency_triggered
        && enabled
        && lum_scale >= SLEEP_FADE_SUPPRESS_LUMINANCE
        && elastic.as_deref().is_some_and(|e| e.active);

    if !can_drive {
        for (idx, side) in [(0, HandSide::Left), (1, HandSide::Right)] {
            if prev_active[idx] {
                router.stop_hand(side);
                prev_active[idx] = false;
            }
            refresh_timer[idx] = 0.0;
        }
        return;
    }

    let Some(elastic) = elastic.as_deref() else {
        return;
    };

    for (idx, side, hand) in [
        (0, HandSide::Left, elastic.left),
        (1, HandSide::Right, elastic.right),
    ] {
        let tension = if hand.tracked && hand.normalized_tension.is_finite() {
            hand.normalized_tension.clamp(0.0, 1.0)
        } else {
            0.0
        };

        if tension <= 0.001 {
            if prev_active[idx] {
                router.stop_hand(side);
                prev_active[idx] = false;
            }
            refresh_timer[idx] = 0.0;
            continue;
        }

        refresh_timer[idx] = (refresh_timer[idx] - dt).max(0.0);
        if !prev_active[idx] || refresh_timer[idx] <= 0.0 {
            refresh_timer[idx] = ELASTIC_HAPTIC_REFRESH_SECS;
            prev_active[idx] = true;

            let intensity = (tension * MAX_ELASTIC_HAPTIC_INTENSITY * lum_scale)
                .clamp(0.0, MAX_ELASTIC_HAPTIC_INTENSITY);
            let freq = 60.0 + tension * 140.0;
            router.dispatch(
                HapticEvent::new(
                    HapticChannel::from_hand(side),
                    intensity,
                    freq,
                    ELASTIC_HAPTIC_PULSE_MS,
                )
                .with_source(HapticSource::ElasticRestraint),
            );
        }
    }
}

/// Drives soothing reward purrs on sustained Forced Focus Lock streaks, warm milestone pulses,
/// and gentle directional off-target hand nudges (`FEAT-32`), strictly halted outside
/// `ConditioningActive` or during `SleepFadeOut` / `EmergencyEjectEvent`.
#[allow(clippy::too_many_arguments)]
fn drive_focus_lock_haptics(
    time: Option<Res<Time>>,
    state: Res<State<SessionState>>,
    safety: Res<SafetyConfig>,
    lifecycle: Option<Res<LifecycleProgress>>,
    focus_lock: Option<Res<ForcedFocusLockState>>,
    mut milestones: Option<MessageReader<FocusLockMilestoneEvent>>,
    mut router: ResMut<HapticRouter>,
    mut purr_cooldown: Local<f32>,
    mut nudge_cooldown: Local<f32>,
) {
    let lum_scale = lifecycle
        .as_deref()
        .map(|l| l.luminance_scale.clamp(0.0, 1.0))
        .unwrap_or(1.0);

    let is_active = *state.get() == SessionState::ConditioningActive
        && !safety.emergency_triggered
        && lum_scale >= SLEEP_FADE_SUPPRESS_LUMINANCE
        && focus_lock.as_deref().is_some_and(|f| f.active);

    if !is_active {
        if let Some(reader) = milestones.as_mut() {
            for _ in reader.read() {}
        }
        *purr_cooldown = 0.0;
        *nudge_cooldown = 0.0;
        return;
    }

    let dt = time
        .map(|t| t.delta_secs())
        .unwrap_or(1.0 / 90.0)
        .clamp(0.0, 0.25);
    *purr_cooldown = (*purr_cooldown - dt).max(0.0);
    *nudge_cooldown = (*nudge_cooldown - dt).max(0.0);

    // 1. Warm streak milestone reward pulse (`10s / 30s / 60s`).
    if let Some(reader) = milestones.as_mut() {
        for _ in reader.read() {
            router.dispatch(
                HapticEvent::new(HapticChannel::BothHands, 0.38 * lum_scale, 85.0, 260)
                    .with_source(HapticSource::FocusLock),
            );
        }
    }

    let Some(fl) = focus_lock.as_deref() else {
        return;
    };

    // 2. Gentle periodic reward purr while locked on >= 1.5s.
    if fl.locked_on && fl.lock_streak_secs >= 1.5 && *purr_cooldown <= 0.0 {
        *purr_cooldown = 1.25;
        router.dispatch(
            HapticEvent::new(HapticChannel::BothHands, 0.14 * lum_scale, 62.0, 120)
                .with_source(HapticSource::FocusLock),
        );
    }

    // 3. Subtle directional hand nudge pointing back toward the target while drifting off-target.
    if !fl.locked_on && fl.correction_intensity > 0.18 && *nudge_cooldown <= 0.0 {
        *nudge_cooldown = 0.90;
        let channel = if fl.directional_pull_pan < -0.15 {
            HapticChannel::LeftHand
        } else if fl.directional_pull_pan > 0.15 {
            HapticChannel::RightHand
        } else {
            HapticChannel::BothHands
        };
        let intensity = (0.16 + 0.20 * fl.correction_intensity).clamp(0.0, 0.36) * lum_scale;
        router.dispatch(
            HapticEvent::new(channel, intensity, 115.0, 75).with_source(HapticSource::FocusLock),
        );
    }
}

/// Drives a smooth `2.2s` rolling haptic drop wave across OpenXR controllers & Intiface sinks
/// whenever `FractionationDropEvent` fires (`FEAT-34`), strictly zeroed on pause/sleep/emergency.
#[allow(clippy::too_many_arguments)]
fn drive_fractionation_drop_haptics(
    time: Option<Res<Time>>,
    state: Res<State<SessionState>>,
    safety: Res<SafetyConfig>,
    lifecycle: Option<Res<LifecycleProgress>>,
    mut drops: Option<MessageReader<FractionationDropEvent>>,
    mut router: ResMut<HapticRouter>,
    mut wave_remaining_secs: Local<f32>,
    mut pulse_cooldown: Local<f32>,
) {
    let lum_scale = lifecycle
        .as_deref()
        .map(|l| l.luminance_scale.clamp(0.0, 1.0))
        .unwrap_or(1.0);
    let active = *state.get() == SessionState::ConditioningActive
        && !safety.emergency_triggered
        && lum_scale >= SLEEP_FADE_SUPPRESS_LUMINANCE;

    if !active {
        if let Some(reader) = drops.as_mut() {
            for _ in reader.read() {}
        }
        *wave_remaining_secs = 0.0;
        *pulse_cooldown = 0.0;
        return;
    }

    if let Some(reader) = drops.as_mut() {
        for _ in reader.read() {
            *wave_remaining_secs = 2.2;
            *pulse_cooldown = 0.0;
        }
    }
    if *wave_remaining_secs <= 0.0 {
        return;
    }

    let dt = time
        .map(|t| t.delta_secs())
        .unwrap_or(1.0 / 90.0)
        .clamp(0.0, 0.25);
    *wave_remaining_secs = (*wave_remaining_secs - dt).max(0.0);
    *pulse_cooldown = (*pulse_cooldown - dt).max(0.0);

    if *pulse_cooldown <= 0.0 {
        *pulse_cooldown = 0.22;
        let progress = (1.0 - (*wave_remaining_secs / 2.2)).clamp(0.0, 1.0);
        // Smooth bell envelope peaking mid-drop (`0.52`), descending frequency `110 Hz -> 52 Hz`.
        let bell = (std::f32::consts::PI * progress).sin().max(0.15);
        let intensity = (0.52 * bell * lum_scale).clamp(0.0, 0.55);
        let freq = 110.0 - 58.0 * progress;
        router.dispatch(
            HapticEvent::new(HapticChannel::BothHands, intensity, freq, 210)
                .with_source(HapticSource::Fractionation),
        );
    }
}

/// Sends a brief `350ms` warm reward pulse to OpenXR controllers & Intiface sinks whenever a
/// Physical Nod-to-Confirm prompt is satisfied (`FEAT-35`), strictly suppressed outside active conditioning.
fn drive_nod_compliance_haptics(
    state: Res<State<SessionState>>,
    safety: Res<SafetyConfig>,
    lifecycle: Option<Res<LifecycleProgress>>,
    mut nods: Option<MessageReader<NodConfirmedEvent>>,
    mut router: ResMut<HapticRouter>,
) {
    let lum_scale = lifecycle
        .as_deref()
        .map(|l| l.luminance_scale.clamp(0.0, 1.0))
        .unwrap_or(1.0);
    let active = *state.get() == SessionState::ConditioningActive
        && !safety.emergency_triggered
        && lum_scale >= SLEEP_FADE_SUPPRESS_LUMINANCE;

    let Some(reader) = nods.as_mut() else {
        return;
    };
    for _ in reader.read() {
        if active {
            router.dispatch(
                HapticEvent::new(HapticChannel::BothHands, 0.34 * lum_scale, 78.0, 350)
                    .with_source(HapticSource::NodReward),
            );
        }
    }
}

/// Emits coarse, jagged asymmetric OpenXR controller correction bursts (`180–240 Hz`) weighted
/// heavily onto the hand side the subject looked away toward (`FEAT-45`), halting on the exact
/// frame gaze re-locks or on Pause / Awakening / SleepFade / EmergencyEject.
#[allow(clippy::too_many_arguments)]
fn drive_gaze_punishment_haptics(
    time: Option<Res<Time>>,
    state: Res<State<SessionState>>,
    safety: Res<SafetyConfig>,
    lifecycle: Option<Res<LifecycleProgress>>,
    gaze_punishment: Option<Res<GazePunishmentState>>,
    mut hstate: ResMut<GazePunishmentHapticState>,
    mut router: ResMut<HapticRouter>,
) {
    let lum_scale = lifecycle
        .as_deref()
        .map(|l| l.luminance_scale.clamp(0.0, 1.0))
        .unwrap_or(1.0);
    let gp = gaze_punishment.as_deref();
    let should_buzz = *state.get() == SessionState::ConditioningActive
        && !safety.emergency_triggered
        && lum_scale >= SLEEP_FADE_SUPPRESS_LUMINANCE
        && gp.is_some_and(|g| g.active && g.looking_away && g.punishment_level > 0.0);

    if !should_buzz {
        if hstate.was_active {
            router.stop_hand(HandSide::Left);
            router.stop_hand(HandSide::Right);
            hstate.was_active = false;
        }
        hstate.burst_timer_secs = 0.0;
        hstate.burst_on = false;
        return;
    }

    let Some(gp) = gp else {
        return;
    };
    let dt = time
        .map(|t| t.delta_secs())
        .unwrap_or(1.0 / 90.0)
        .clamp(0.0, 0.25);

    let painful = gp.mode.is_painful();
    let (on_secs, off_secs) = if painful {
        (
            GAZE_PUNISHMENT_PAINFUL_BURST_ON_SECS,
            GAZE_PUNISHMENT_PAINFUL_BURST_OFF_SECS,
        )
    } else {
        (
            GAZE_PUNISHMENT_BURST_ON_SECS,
            GAZE_PUNISHMENT_BURST_OFF_SECS,
        )
    };

    let just_turned_on = if !hstate.was_active {
        hstate.was_active = true;
        hstate.burst_on = true;
        hstate.burst_timer_secs = on_secs;
        true
    } else {
        hstate.burst_timer_secs -= dt;
        if hstate.burst_timer_secs <= 0.0 {
            hstate.burst_on = !hstate.burst_on;
            hstate.burst_timer_secs = if hstate.burst_on { on_secs } else { off_secs };
            if !hstate.burst_on {
                router.stop_hand(HandSide::Left);
                router.stop_hand(HandSide::Right);
                return;
            }
            true
        } else {
            false
        }
    };

    if !just_turned_on || !hstate.burst_on {
        return;
    }

    let level = gp.punishment_level.clamp(0.0, 1.0);
    let (freq_hz, base_amp, pulse_ms, weak_side) = if painful {
        (
            (240.0 + 60.0 * level).clamp(240.0, 300.0),
            (0.75 + 0.25 * level).clamp(0.75, 1.0) * lum_scale,
            70_u32,
            0.08_f32,
        )
    } else {
        (
            (180.0 + 60.0 * level).clamp(180.0, 240.0),
            (0.35 + 0.60 * level).clamp(0.35, 0.95) * lum_scale,
            90_u32,
            0.25_f32,
        )
    };
    let pan = if gp.directional_pan.is_finite() {
        gp.directional_pan.clamp(-1.0, 1.0)
    } else {
        0.0
    };
    let (left_mul, right_mul) = if pan > 0.15 {
        (weak_side, 1.0)
    } else if pan < -0.15 {
        (1.0, weak_side)
    } else if painful {
        (1.0, 1.0)
    } else {
        (0.85, 0.85)
    };

    router.dispatch(
        HapticEvent::new(
            HapticChannel::LeftHand,
            base_amp * left_mul,
            freq_hz,
            pulse_ms,
        )
        .with_source(HapticSource::GazePunishment),
    );
    router.dispatch(
        HapticEvent::new(
            HapticChannel::RightHand,
            base_amp * right_mul,
            freq_hz,
            pulse_ms,
        )
        .with_source(HapticSource::GazePunishment),
    );
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};
    use std::time::Duration;

    use bevy::app::App;
    use bevy::state::app::StatesPlugin;
    use bevy::time::{TimePlugin, TimeUpdateStrategy};
    use comply_director::{
        ComplyDirectorPlugin, CueHapticTriggerEvent, LockInConfig, OverrideDeniedEvent,
        RequestSessionTransition, RestraintPullTensionEvent, SessionState,
    };
    use comply_dsp::AudioTelemetry;
    use comply_safety::{
        ComplySafetyPlugin, EmergencyEjectEvent, ProfilePath, SafewordInputState, SessionDefaults,
    };
    use comply_xr::{HandSide, XrHapticCommand, XrHapticOutputQueue};

    use super::*;

    fn setup_haptics_test_app() -> (App, Arc<Mutex<RecordingSinkLog>>) {
        let mut app = App::new();
        app.insert_resource(ProfilePath(None))
            .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_millis(
                50,
            )))
            .add_plugins((
                TimePlugin,
                StatesPlugin,
                ComplySafetyPlugin,
                ComplyDirectorPlugin,
                ComplyHapticsPlugin,
            ))
            .insert_resource(AudioTelemetry::default());

        let (mock, log) = RecordingHapticSink::new();
        app.world_mut()
            .resource_mut::<HapticRouter>()
            .register_sink(mock);

        // BootCalibration -> IntakeLobby
        app.update();
        app.update();
        (app, log)
    }

    fn transition_to_lock_in(app: &mut App) {
        app.world_mut()
            .write_message(RequestSessionTransition::to(SessionState::LockInSequence));
        app.update();
        app.update();
    }

    fn transition_to_conditioning(app: &mut App) {
        transition_to_lock_in(app);
        app.world_mut().write_message(RequestSessionTransition::to(
            SessionState::ConditioningActive,
        ));
        app.update();
        app.update();
    }

    #[test]
    fn mock_sink_and_openxr_sink_enforce_channel_routing_and_gain_scaling() {
        let queue = XrHapticOutputQueue::new();
        let (mock, log) = RecordingHapticSink::new();

        let mut router = HapticRouter::new();
        router.register_sink(OpenXrHapticSink::new(queue.clone()));
        router.register_sink(mock);
        router.gain = 0.50;

        // Left, Right, Both, and Custom channels with gain scaling.
        assert!(router.dispatch(HapticEvent::new(HapticChannel::LeftHand, 0.80, 100.0, 120)));
        assert!(router.dispatch(HapticEvent::new(HapticChannel::RightHand, 0.60, 140.0, 90)));
        assert!(router.dispatch(HapticEvent::new(HapticChannel::BothHands, 1.0, 80.0, 150)));
        assert!(router.dispatch(HapticEvent::new(HapticChannel::Custom(3), 0.90, 200.0, 100)));

        // Mock sink sees all 4 events scaled by 0.50 (including Custom channel for external bridges).
        let recorded = log.lock().unwrap().events.clone();
        assert_eq!(recorded.len(), 4);
        assert!((recorded[0].intensity - 0.40).abs() < 1e-4);
        assert!((recorded[1].intensity - 0.30).abs() < 1e-4);
        assert!((recorded[2].intensity - 0.50).abs() < 1e-4);
        assert_eq!(recorded[3].channel, HapticChannel::Custom(3));
        assert!((recorded[3].intensity - 0.45).abs() < 1e-4);

        // OpenXrHapticSink forwards Left (1) + Right (1) + Both (2) = 4 hand commands and skips Custom.
        let xr_cmds = queue.drain_all();
        assert_eq!(xr_cmds.len(), 4);
        assert!(matches!(
            xr_cmds[0],
            XrHapticCommand::Pulse { hand: HandSide::Left, amplitude, .. } if (amplitude - 0.40).abs() < 1e-4
        ));
        assert!(matches!(
            xr_cmds[1],
            XrHapticCommand::Pulse { hand: HandSide::Right, amplitude, .. } if (amplitude - 0.30).abs() < 1e-4
        ));
        assert!(matches!(
            xr_cmds[2],
            XrHapticCommand::Pulse { hand: HandSide::Left, amplitude, .. } if (amplitude - 0.50).abs() < 1e-4
        ));
        assert!(matches!(
            xr_cmds[3],
            XrHapticCommand::Pulse { hand: HandSide::Right, amplitude, .. } if (amplitude - 0.50).abs() < 1e-4
        ));

        // Disabling router blocks all dispatches.
        router.enabled = false;
        assert!(!router.dispatch(HapticEvent::new(HapticChannel::BothHands, 1.0, 100.0, 100)));
        assert_eq!(queue.pending_len(), 0);
    }

    #[test]
    fn fires_lock_in_latches_sub_bass_peaks_restraint_pull_and_sidecar_cues() {
        let (mut app, log) = setup_haptics_test_app();
        {
            let mut defaults = app.world_mut().resource_mut::<SessionDefaults>();
            defaults.enable_controller_haptics = true;
            defaults.haptic_gain = 0.80;
        }

        // 1. LockInSequence mechanical latches (4 alternating hands + visor seal = 5 pulses).
        // Drive real LockInSequence progression via LockInConfig (0.50s across 50ms manual steps).
        app.world_mut().resource_mut::<LockInConfig>().duration_secs = 0.50;
        transition_to_lock_in(&mut app);
        for _ in 0..10 {
            app.update();
        }
        {
            let events = &log.lock().unwrap().events;
            assert_eq!(
                events.len(),
                5,
                "expected 4 restraint latches + 1 visor seal pulse, got {}",
                events.len()
            );
            assert_eq!(events[0].channel, HapticChannel::LeftHand);
            assert_eq!(events[1].channel, HapticChannel::RightHand);
            assert_eq!(events[2].channel, HapticChannel::LeftHand);
            assert_eq!(events[3].channel, HapticChannel::RightHand);
            assert_eq!(events[4].channel, HapticChannel::BothHands);
            // Verify gain scaling (0.72 * 0.80 = 0.576).
            assert!((events[0].intensity - 0.72 * 0.80).abs() < 1e-3);
        }

        // 2. LockInSequence automatically completes into ConditioningActive; test sub-bass peak,
        // restraint pull, override denied & sidecar cue.
        app.update();
        assert_eq!(
            *app.world().resource::<State<SessionState>>().get(),
            SessionState::ConditioningActive
        );
        log.lock().unwrap().events.clear();

        // Trigger a sharp sub-bass transient peak panned slightly left.
        {
            let mut audio = app.world_mut().resource_mut::<AudioTelemetry>();
            audio.sub_bass = 0.75;
            audio.stereo_pan = -0.60;
        }
        app.update();
        {
            let events = &log.lock().unwrap().events;
            assert_eq!(
                events.len(),
                1,
                "sub-bass onset should emit 1 rhythmic pulse"
            );
            assert_eq!(events[0].channel, HapticChannel::LeftHand);
        }

        // Immediate next frame (50ms < 160ms cooldown) with steady high sub-bass must NOT spam.
        app.update();
        assert_eq!(log.lock().unwrap().events.len(), 1);

        // Trigger virtual wrist-restraint pull tension on right hand + OverrideDenied + Sidecar cue.
        app.world_mut().resource_mut::<AudioTelemetry>().sub_bass = 0.0;
        app.world_mut().write_message(RestraintPullTensionEvent {
            hand: HandSide::Right,
            tension: 0.80,
            just_strained: true,
        });
        app.world_mut().write_message(OverrideDeniedEvent {
            attempt_count: 1,
            banner_text: "OVERRIDE DENIED",
        });
        app.world_mut().write_message(CueHapticTriggerEvent {
            intensity: 0.50,
            duration_ms: 250,
        });
        app.update();

        let events = log.lock().unwrap().events.clone();
        assert_eq!(events.len(), 4);
        assert_eq!(events[1].channel, HapticChannel::RightHand);
        assert_eq!(events[2].channel, HapticChannel::BothHands);
        assert_eq!(events[3].channel, HapticChannel::BothHands);
        assert_eq!(events[3].duration_ms, 250);
        // Sidecar cue intensity scaled by 0.80 gain: 0.50 * 0.80 = 0.40.
        assert!((events[3].intensity - 0.40).abs() < 1e-3);
    }

    #[test]
    fn pause_and_safeword_immediately_call_stop_all_with_zero_residual_vibration() {
        let (mut app, log) = setup_haptics_test_app();
        transition_to_conditioning(&mut app);

        // Start a vibration pulse.
        app.world_mut().write_message(CueHapticTriggerEvent {
            intensity: 0.8,
            duration_ms: 500,
        });
        app.update();
        assert!(log.lock().unwrap().currently_vibrating);

        // 1. Pause -> immediate stop_all() with 0ms residual vibration.
        let stops_before_pause = log.lock().unwrap().stop_all_count;
        app.world_mut().write_message(RequestSessionTransition::to(
            SessionState::PausedSafeOverlay,
        ));
        app.update();
        app.update();
        {
            let guard = log.lock().unwrap();
            assert!(
                !guard.currently_vibrating,
                "pause must halt vibration immediately"
            );
            assert!(guard.stop_all_count > stops_before_pause);
        }

        // Resume conditioning and trigger another pulse.
        app.world_mut().write_message(RequestSessionTransition::to(
            SessionState::ConditioningActive,
        ));
        app.update();
        app.update();
        app.world_mut().write_message(CueHapticTriggerEvent {
            intensity: 0.9,
            duration_ms: 600,
        });
        app.update();
        assert!(log.lock().unwrap().currently_vibrating);

        // 2. Hardware Safeword / EmergencyEjectEvent -> immediate PreUpdate stop_all() & lock!
        let stops_before_eject = log.lock().unwrap().stop_all_count;
        app.world_mut()
            .resource_mut::<XrHapticOutputQueue>()
            .drain_all();
        app.world_mut().write_message(EmergencyEjectEvent);
        // Also queue a simultaneous sidecar pulse on the exact same frame to prove preemption.
        app.world_mut().write_message(CueHapticTriggerEvent {
            intensity: 1.0,
            duration_ms: 1_000,
        });
        // Also mark safeword input so watchdog doesn't interfere.
        app.world_mut()
            .resource_mut::<SafewordInputState>()
            .chord_held = true;
        app.update();

        {
            let guard = log.lock().unwrap();
            assert!(
                !guard.currently_vibrating,
                "EmergencyEjectEvent must stop all vibration immediately on the same frame"
            );
            assert!(guard.stop_all_count > stops_before_eject);
        }

        // OpenXrHapticSink must have pushed hard Stop commands for both hands (zero residual pulses).
        let xr_cmds = app.world().resource::<XrHapticOutputQueue>().drain_all();
        assert!(
            xr_cmds.iter().any(|c| matches!(
                c,
                XrHapticCommand::Stop {
                    hand: HandSide::Left
                }
            )),
            "expected Left hand Stop command on emergency eject"
        );
        assert!(
            xr_cmds.iter().any(|c| matches!(
                c,
                XrHapticCommand::Stop {
                    hand: HandSide::Right
                }
            )),
            "expected Right hand Stop command on emergency eject"
        );
        assert!(
            !xr_cmds
                .iter()
                .any(|c| matches!(c, XrHapticCommand::Pulse { .. })),
            "no pulse may slip through after EmergencyEjectEvent"
        );
    }

    #[test]
    fn intiface_ecs_pipeline_drives_conditioning_and_halts_on_pause_sleep_and_safeword() {
        use crate::intiface::tests::MockButtplugServer;
        use std::thread;
        use std::time::{Duration, Instant};

        let server = MockButtplugServer::start();
        let (mut app, _log) = setup_haptics_test_app();
        app.insert_resource(ConditioningState {
            breath_phase: 0.5,
            shader_depth: 0.85,
            ..Default::default()
        });
        app.insert_resource(IntifaceConfig {
            enabled: true,
            endpoint: server.url(),
            allow_non_loopback: false,
            max_intensity_cap: 0.60,
            max_slew_rate_per_sec: 4.0,
            drive_mode: comply_safety::IntifaceDriveMode::AudioAndBreath,
            enable_linear_actuators: true,
        });

        // Wait for worker handshake via ECS sync loop.
        let deadline = Instant::now() + Duration::from_millis(1500);
        while Instant::now() < deadline {
            app.update();
            let snap = app.world().resource::<IntifaceStatusSnapshot>();
            if snap.state == comply_safety::IntifaceConnectionState::Connected
                && snap.connected_device_count == 2
            {
                break;
            }
            thread::sleep(Duration::from_millis(15));
        }
        let snap = app.world().resource::<IntifaceStatusSnapshot>().clone();
        assert_eq!(
            snap.state,
            comply_safety::IntifaceConnectionState::Connected,
            "unexpected ECS Intiface snapshot: {snap:?}"
        );

        // Enter ConditioningActive and feed sub-bass + RMS telemetry.
        transition_to_conditioning(&mut app);
        {
            let mut audio = app.world_mut().resource_mut::<AudioTelemetry>();
            audio.sub_bass = 0.85;
            audio.rms_total = 0.60;
        }
        for _ in 0..8 {
            app.update();
            thread::sleep(Duration::from_millis(25));
        }
        assert!(
            server.messages().iter().any(|m| m.contains("ScalarCmd")),
            "expected ScalarCmd during ConditioningActive: {:?}",
            server.messages()
        );

        // 1. Pause -> immediate StopAllDevices.
        let stops_before_pause = server
            .messages()
            .iter()
            .filter(|m| m.contains("StopAllDevices"))
            .count();
        app.world_mut().write_message(RequestSessionTransition::to(
            SessionState::PausedSafeOverlay,
        ));
        app.update();
        app.update();
        thread::sleep(Duration::from_millis(60));
        let stops_after_pause = server
            .messages()
            .iter()
            .filter(|m| m.contains("StopAllDevices"))
            .count();
        assert!(
            stops_after_pause > stops_before_pause,
            "PausedSafeOverlay must trigger StopAllDevices"
        );

        // Resume, then enter SleepFadeOut -> StopAllDevices.
        app.world_mut().write_message(RequestSessionTransition::to(
            SessionState::ConditioningActive,
        ));
        app.update();
        app.update();
        let stops_before_sleep = server
            .messages()
            .iter()
            .filter(|m| m.contains("StopAllDevices"))
            .count();
        app.world_mut()
            .write_message(RequestSessionTransition::to(SessionState::SleepFadeOut));
        app.update();
        app.update();
        thread::sleep(Duration::from_millis(60));
        let stops_after_sleep = server
            .messages()
            .iter()
            .filter(|m| m.contains("StopAllDevices"))
            .count();
        assert!(
            stops_after_sleep > stops_before_sleep,
            "SleepFadeOut must trigger StopAllDevices"
        );

        // 3. Hardware Safeword / EmergencyEjectEvent -> immediate StopAllDevices.
        let stops_before_eject = server
            .messages()
            .iter()
            .filter(|m| m.contains("StopAllDevices"))
            .count();
        app.world_mut().write_message(EmergencyEjectEvent);
        app.update();
        thread::sleep(Duration::from_millis(60));
        let stops_after_eject = server
            .messages()
            .iter()
            .filter(|m| m.contains("StopAllDevices"))
            .count();
        assert!(
            stops_after_eject > stops_before_eject,
            "EmergencyEjectEvent must immediately trigger StopAllDevices"
        );
    }

    #[test]
    fn phantom_latch_dispatches_subtle_15pct_wrist_tap_and_respects_sleep_fade_silence() {
        let (mut app, log) = setup_haptics_test_app();
        transition_to_conditioning(&mut app);

        // 1. Active Conditioning -> subtle 15% single-hand tap (scaled by default 0.60 gain -> 0.09).
        app.world_mut().write_message(PhantomLatchEvent {
            hand: HandSide::Left,
            pan: -0.68,
        });
        app.update();
        {
            let guard = log.lock().unwrap();
            assert_eq!(guard.events.len(), 1);
            assert_eq!(guard.events[0].channel, HapticChannel::LeftHand);
            assert!(guard.events[0].intensity <= 0.15 + 1e-4);
            assert_eq!(guard.events[0].duration_ms, 65);
        }

        // 2. SleepFadeOut -> phantom latch MUST stay silent!
        app.world_mut()
            .write_message(RequestSessionTransition::to(SessionState::SleepFadeOut));
        app.update();
        app.update();
        log.lock().unwrap().events.clear();
        app.world_mut().write_message(PhantomLatchEvent {
            hand: HandSide::Right,
            pan: 0.68,
        });
        app.update();
        assert!(
            log.lock().unwrap().events.is_empty(),
            "phantom latch taps must be suppressed during SleepFadeOut"
        );
    }

    #[test]
    fn elastic_restraint_haptics_silent_at_rest_scales_with_stretch_and_stops_on_return() {
        let (mut app, log) = setup_haptics_test_app();
        app.init_resource::<comply_xr::XrInputSnapshot>();
        {
            let mut snap = app.world_mut().resource_mut::<comply_xr::XrInputSnapshot>();
            snap.left.tracked = true;
            snap.left.local_pose.translation = bevy::math::Vec3::new(-0.42, 0.85, -0.36);
            snap.right.tracked = true;
            snap.right.local_pose.translation = bevy::math::Vec3::new(0.42, 0.85, -0.36);
        }
        transition_to_conditioning(&mut app);
        log.lock().unwrap().events.clear();
        log.lock().unwrap().stop_hand_calls.clear();

        // 1. At rest -> strictly ZERO vibration events!
        app.update();
        app.update();
        assert!(
            log.lock().unwrap().events.is_empty(),
            "resting hands must produce zero haptic vibration"
        );

        // 2. Slight pull on left hand (0.12m) -> gentle LeftHand vibration.
        app.world_mut()
            .resource_mut::<comply_xr::XrInputSnapshot>()
            .left
            .local_pose
            .translation = bevy::math::Vec3::new(-0.54, 0.85, -0.36);
        app.update();
        let gentle_intensity = {
            let guard = log.lock().unwrap();
            let ev = guard
                .events
                .iter()
                .find(|e| e.source == HapticSource::ElasticRestraint)
                .expect("expected elastic restraint haptic on slight pull");
            assert_eq!(ev.channel, HapticChannel::LeftHand);
            ev.intensity
        };

        // 3. Deeper pull on left hand (0.34m) -> strictly stronger vibration & higher frequency!
        log.lock().unwrap().events.clear();
        app.world_mut()
            .resource_mut::<comply_xr::XrInputSnapshot>()
            .left
            .local_pose
            .translation = bevy::math::Vec3::new(-0.76, 0.85, -0.36);
        app.update();
        let strong_intensity = {
            let guard = log.lock().unwrap();
            let ev = guard
                .events
                .iter()
                .find(|e| e.source == HapticSource::ElasticRestraint)
                .expect("expected stronger elastic restraint haptic on deep pull");
            assert_eq!(ev.channel, HapticChannel::LeftHand);
            ev.intensity
        };
        assert!(
            strong_intensity > gentle_intensity * 2.0,
            "deep pull ({strong_intensity}) must vibrate significantly stronger than slight pull ({gentle_intensity})"
        );

        // 4. Return left hand to rest -> emits crisp single-hand stop and zero further pulses!
        log.lock().unwrap().events.clear();
        log.lock().unwrap().stop_hand_calls.clear();
        app.world_mut()
            .resource_mut::<comply_xr::XrInputSnapshot>()
            .left
            .local_pose
            .translation = bevy::math::Vec3::new(-0.42, 0.85, -0.36);
        app.update();
        {
            let guard = log.lock().unwrap();
            assert!(guard.events.is_empty());
            assert_eq!(guard.stop_hand_calls, vec![HandSide::Left]);
        }
    }

    #[test]
    fn gaze_punishment_emits_coarse_asymmetric_controller_bursts_and_halts_on_return() {
        let (mut app, log) = setup_haptics_test_app();
        app.insert_resource(comply_xr::XrTelemetry {
            has_focal_anchor: true,
            gaze_deviation_deg: 42.0,
            gaze_yaw_offset_deg: -35.0, // subject turned RIGHT -> directional_pan > 0
            ..Default::default()
        });
        app.world_mut()
            .resource_mut::<SessionDefaults>()
            .gaze_punishment = comply_safety::GazePunishmentMode::Strict;

        transition_to_conditioning(&mut app);
        log.lock().unwrap().events.clear();
        log.lock().unwrap().stop_hand_calls.clear();

        // Advance past 0.8s grace window into active punishment bursts (~1.5s = 30 ticks of 50ms).
        for _ in 0..30 {
            app.update();
        }
        {
            let guard = log.lock().unwrap();
            let left_ev = guard
                .events
                .iter()
                .rev()
                .find(|e| {
                    e.source == HapticSource::GazePunishment && e.channel == HapticChannel::LeftHand
                })
                .expect("expected left-hand GazePunishment burst");
            let right_ev = guard
                .events
                .iter()
                .rev()
                .find(|e| {
                    e.source == HapticSource::GazePunishment
                        && e.channel == HapticChannel::RightHand
                })
                .expect("expected right-hand GazePunishment burst");
            assert!(right_ev.frequency_hz >= 180.0 && right_ev.frequency_hz <= 240.0);
            assert!(
                right_ev.intensity > left_ev.intensity * 2.0,
                "turned right should weight RightHand heavier: R={}, L={}",
                right_ev.intensity,
                left_ev.intensity
            );
        }

        // Return gaze to center -> halts immediately with crisp stop_hand calls and zero further bursts.
        log.lock().unwrap().events.clear();
        log.lock().unwrap().stop_hand_calls.clear();
        app.world_mut().insert_resource(comply_xr::XrTelemetry {
            has_focal_anchor: true,
            gaze_deviation_deg: 2.0,
            gaze_yaw_offset_deg: 0.0,
            ..Default::default()
        });
        app.update();
        {
            let guard = log.lock().unwrap();
            assert!(
                !guard
                    .events
                    .iter()
                    .any(|e| e.source == HapticSource::GazePunishment)
            );
            assert!(guard.stop_hand_calls.contains(&HandSide::Left));
            assert!(guard.stop_hand_calls.contains(&HandSide::Right));
        }
    }

    #[test]
    fn intiface_gaze_punishment_pleasure_denial_and_aversive_pulse_respect_caps() {
        let mut gp = GazePunishmentState {
            active: true,
            looking_away: true,
            punishment_level: 0.9,
            steady_center_secs: 0.0,
            ..Default::default()
        };
        let mut denial_active = false;
        let mut aversive_phase = 0.0;

        // 1. PleasureDenial: immediately drops scalar to 0.0 while looking away.
        let (s1, lin1) = apply_gaze_punishment_to_intiface(
            0.55,
            0.05,
            &gp,
            GazePunishmentIntifaceMode::PleasureDenial,
            0.75,
            &mut denial_active,
            &mut aversive_phase,
        );
        assert_eq!(s1, 0.0);
        assert!(!lin1);
        assert!(denial_active);

        // Return to center for 1.0s (< 1.5s steady requirement) -> remains denied.
        gp.looking_away = false;
        gp.punishment_level = 0.0;
        gp.steady_center_secs = 1.0;
        let (s2, lin2) = apply_gaze_punishment_to_intiface(
            0.55,
            0.05,
            &gp,
            GazePunishmentIntifaceMode::PleasureDenial,
            0.75,
            &mut denial_active,
            &mut aversive_phase,
        );
        assert_eq!(s2, 0.0);
        assert!(!lin2);

        // Reaches >= 1.5s steady center -> smoothly restored!
        gp.steady_center_secs = 1.5;
        let (s3, lin3) = apply_gaze_punishment_to_intiface(
            0.55,
            0.05,
            &gp,
            GazePunishmentIntifaceMode::PleasureDenial,
            0.75,
            &mut denial_active,
            &mut aversive_phase,
        );
        assert!((s3 - 0.55).abs() < 1e-4);
        assert!(lin3);
        assert!(!denial_active);

        // 2. AversivePulse: choppy ON/OFF alternation clamped <= max_intensity_cap (0.40).
        gp.looking_away = true;
        gp.punishment_level = 1.0;
        let (on_val, lin_pulse) = apply_gaze_punishment_to_intiface(
            0.30,
            0.05,
            &gp,
            GazePunishmentIntifaceMode::AversivePulse,
            0.40,
            &mut denial_active,
            &mut aversive_phase,
        );
        assert!(!lin_pulse);
        assert!(
            on_val > 0.0 && on_val <= 0.40 + 1e-5,
            "aversive pulse must cap at max_intensity_cap=0.40, got {on_val}"
        );

        // Advance into the OFF phase (0.14..0.25s).
        let (off_val, _) = apply_gaze_punishment_to_intiface(
            0.30,
            0.12,
            &gp,
            GazePunishmentIntifaceMode::AversivePulse,
            0.40,
            &mut denial_active,
            &mut aversive_phase,
        );
        assert_eq!(off_val, 0.0);

        // 3. Painful mode extends PleasureDenial recovery to 2.5s and hits 100% of cap during AversivePulse.
        gp.mode = comply_safety::GazePunishmentMode::Painful;
        gp.looking_away = true;
        gp.punishment_level = 0.5;
        let (pain_deny, _) = apply_gaze_punishment_to_intiface(
            0.55,
            0.05,
            &gp,
            GazePunishmentIntifaceMode::PleasureDenial,
            0.35,
            &mut denial_active,
            &mut aversive_phase,
        );
        assert_eq!(pain_deny, 0.0);

        // At 1.8s (< 2.5s), Painful denial stays active.
        gp.looking_away = false;
        gp.punishment_level = 0.0;
        gp.steady_center_secs = 1.8;
        let (still_denied, _) = apply_gaze_punishment_to_intiface(
            0.55,
            0.05,
            &gp,
            GazePunishmentIntifaceMode::PleasureDenial,
            0.35,
            &mut denial_active,
            &mut aversive_phase,
        );
        assert_eq!(still_denied, 0.0);

        gp.steady_center_secs = 2.5;
        let (restored, lin_restored) = apply_gaze_punishment_to_intiface(
            0.55,
            0.05,
            &gp,
            GazePunishmentIntifaceMode::PleasureDenial,
            0.35,
            &mut denial_active,
            &mut aversive_phase,
        );
        assert!((restored - 0.55).abs() < 1e-4);
        assert!(lin_restored);

        gp.looking_away = true;
        gp.punishment_level = 0.5;
        aversive_phase = 0.0;
        let (pain_pulse, _) = apply_gaze_punishment_to_intiface(
            0.30,
            0.05,
            &gp,
            GazePunishmentIntifaceMode::AversivePulse,
            0.35,
            &mut denial_active,
            &mut aversive_phase,
        );
        assert!(
            (pain_pulse - 0.35).abs() < 1e-5,
            "Painful AversivePulse must hit 100% of max_intensity_cap=0.35, got {pain_pulse}"
        );
    }
}
