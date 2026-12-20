use bevy::ecs::message::{MessageReader, MessageWriter};
use bevy::ecs::resource::Resource;
use bevy::ecs::system::{Res, ResMut};
use bevy::state::state::State;
use bevy::time::Time;
use comply_media::MediaTransportCommand;
use comply_safety::{EmergencyEjectEvent, GazePunishmentMode, SafetyConfig, SessionDefaults};
use comply_xr::XrTelemetry;

use crate::LifecycleProgress;
use crate::environment::{
    ActiveEnvironment, ENV_CLINICAL_CHAMBER, ENV_DOLLHOUSE_SALON, ENV_DRONE_HIVE, ENV_KENNEL_CAGE,
    ENV_MASSAGE_PARLOR, ENV_MEDICAL_SUITE, ENV_MONOLITH_VOID, ENV_PADDED_CELL, ENV_RETRO_CRT_LAB,
};
use crate::gaze_capture::{GazeCaptureState, GazeZone};
use crate::pacing::SessionMediaMode;
use crate::state::SessionState;

/// Grace window before negative feedback ramps so blinks and micro-shifts are never punished (seconds).
pub const GAZE_PUNISHMENT_GRACE_SECS: f32 = 0.8;

/// Elapsed off-target duration where the memoryless look-away ramp reaches full bounded hold (seconds).
pub const GAZE_PUNISHMENT_RAMP_END_SECS: f32 = 3.5;

/// Smooth relief decay time constant once gaze re-enters the focal cone (seconds).
pub const GAZE_PUNISHMENT_RELIEF_DECAY_SECS: f32 = 0.18;

/// Off-target duration before independent `pause_media_on_look_away` freezes playback (seconds).
pub const GAZE_PUNISHMENT_MEDIA_PAUSE_SECS: f32 = 1.5;

/// Off-axis focal deviation threshold in degrees before gaze enforcement considers the subject looking away.
pub const GAZE_PUNISHMENT_OFF_AXIS_DEG: f32 = 18.0;

/// Unmuffled primary audio low-pass bypass cutoff (Hz).
pub const GAZE_PUNISHMENT_MUFFLE_OPEN_HZ: f32 = 18_000.0;

/// Maximum primary audio low-pass muffle cutoff at `punishment_level == 1.0` in Mild/Strict (Hz).
pub const GAZE_PUNISHMENT_MUFFLE_CLOSED_HZ: f32 = 450.0;

/// Tighter off-axis cone (degrees) used by session-scoped `GazePunishmentMode::Painful` (`FEAT-52`).
pub const GAZE_PUNISHMENT_PAINFUL_OFF_AXIS_DEG: f32 = 14.0;

/// Shortened grace window (seconds) in `GazePunishmentMode::Painful` (`FEAT-52`).
pub const GAZE_PUNISHMENT_PAINFUL_GRACE_SECS: f32 = 0.35;

/// Steep escalation end time (seconds) in `GazePunishmentMode::Painful` (`FEAT-52`).
pub const GAZE_PUNISHMENT_PAINFUL_RAMP_END_SECS: f32 = 1.40;

/// Instant relief decay time constant (seconds) in `GazePunishmentMode::Painful` (`FEAT-52`).
pub const GAZE_PUNISHMENT_PAINFUL_RELIEF_DECAY_SECS: f32 = 0.12;

/// Faster independent `pause_media_on_look_away` freeze trigger (seconds) in `Painful` mode (`FEAT-52`).
pub const GAZE_PUNISHMENT_PAINFUL_MEDIA_PAUSE_SECS: f32 = 0.75;

/// Heavy primary audio low-pass muffle cutoff (Hz) in `GazePunishmentMode::Painful` (`FEAT-52`).
pub const GAZE_PUNISHMENT_PAINFUL_MUFFLE_CLOSED_HZ: f32 = 260.0;

/// Minimum comfort ducking multiplier (`-12 dB`) applied to media & soothing ambience while looking away in `Painful` (`FEAT-52`).
pub const GAZE_PUNISHMENT_PAINFUL_COMFORT_DUCK_MIN_GAIN: f32 = 0.251_188_64;

/// Live opt-in **Gaze Enforcement & Look-Away Punishment** state (`FEAT-45`, `FEAT-52`).
///
/// Strictly active ONLY during `SessionState::ConditioningActive` when
/// `SessionDefaults.gaze_punishment != GazePunishmentMode::Off`, `SafetyConfig.emergency_triggered == false`,
/// and `LifecycleProgress.luminance_scale >= SLEEP_FADE_SUPPRESS_LUMINANCE`.
///
/// Memoryless per-look-away curve: repeated violations never accumulate persistent penalties.
#[derive(Resource, Debug, Clone, PartialEq)]
pub struct GazePunishmentState {
    pub active: bool,
    pub mode: GazePunishmentMode,
    pub looking_away: bool,
    /// Continuous seconds spent looking away during the current look-away event (resets to `0.0` on return).
    pub off_target_secs: f32,
    /// Continuous seconds of steady center gaze since returning inside the focal cone.
    pub steady_center_secs: f32,
    /// Normalized bounded negative feedback level (`0.0..=0.60` Mild, `0.0..=1.0` Strict/Painful).
    pub punishment_level: f32,
    /// Calm relief pulse emitted briefly when returning gaze inside the focal cone (`0.0..=1.0`).
    pub relief_pulse: f32,
    /// Directional stereo/controller side the subject turned away toward (`-1.0` left .. `+1.0` right).
    pub directional_pan: f32,
    /// True while independent `pause_media_on_look_away` has paused playback due to looking away.
    pub media_pause_hold: bool,
    /// Smooth low-pass cutoff (Hz) applied to primary BYOM media audio (`18000.0` open -> `450.0` / `260.0` muffled).
    pub muffle_cutoff_hz: f32,
    /// Directional friction bus level (`0.0..=1.0`), immediately zeroed when gaze returns inside center cone.
    pub friction_level: f32,
    /// True while `GazePunishmentMode::Painful` is actively emitting harsh sensory aversion (`FEAT-52`).
    pub harsh_aversion_active: bool,
    /// Comfort starvation gain applied to media & soothing chamber ambience (`1.0` normal -> `0.251` `-12 dB`).
    pub comfort_duck_gain: f32,
    /// Chamber-matched admonishment copy visible when `punishment_level > 0.15`.
    pub admonishment_text: &'static str,
    /// Admonishment banner opacity (`0.0..=1.0`).
    pub banner_alpha: f32,
}

impl Default for GazePunishmentState {
    fn default() -> Self {
        Self {
            active: false,
            mode: GazePunishmentMode::Off,
            looking_away: false,
            off_target_secs: 0.0,
            steady_center_secs: 0.0,
            punishment_level: 0.0,
            relief_pulse: 0.0,
            directional_pan: 0.0,
            media_pause_hold: false,
            muffle_cutoff_hz: GAZE_PUNISHMENT_MUFFLE_OPEN_HZ,
            friction_level: 0.0,
            harsh_aversion_active: false,
            comfort_duck_gain: 1.0,
            admonishment_text: "",
            banner_alpha: 0.0,
        }
    }
}

impl GazePunishmentState {
    pub fn reset_all(&mut self) {
        *self = Self::default();
    }

    pub fn suspend(&mut self) {
        self.active = false;
        self.looking_away = false;
        self.off_target_secs = 0.0;
        self.steady_center_secs = 0.0;
        self.punishment_level = 0.0;
        self.relief_pulse = 0.0;
        self.directional_pan = 0.0;
        self.media_pause_hold = false;
        self.muffle_cutoff_hz = GAZE_PUNISHMENT_MUFFLE_OPEN_HZ;
        self.friction_level = 0.0;
        self.harsh_aversion_active = false;
        self.comfort_duck_gain = 1.0;
        self.admonishment_text = "";
        self.banner_alpha = 0.0;
    }
}

/// Returns chamber-matched diegetic admonishment banner text for active look-away correction (`FEAT-45`, `FEAT-52`).
pub const fn chamber_admonishment_banner(env_id: &str, strict: bool) -> &'static str {
    chamber_admonishment_banner_for_mode(
        env_id,
        if strict {
            GazePunishmentMode::Strict
        } else {
            GazePunishmentMode::Mild
        },
    )
}

/// Returns chamber-matched diegetic admonishment banner text tailored to `GazePunishmentMode` (`Mild`, `Strict`, `Painful`).
pub const fn chamber_admonishment_banner_for_mode(
    env_id: &str,
    mode: GazePunishmentMode,
) -> &'static str {
    if mode.is_painful() {
        return match env_id {
            id if str_eq(id, ENV_CLINICAL_CHAMBER) => {
                "SEVERE COMPLIANCE BREACH — LOCK EYES ON THE DISPLAY FOR IMMEDIATE RELIEF"
            }
            id if str_eq(id, ENV_RETRO_CRT_LAB) => {
                "CRITICAL CRT DESYNC — STARE BACK INTO THE MONITOR TO SILENCE INTERFERENCE"
            }
            id if str_eq(id, ENV_MONOLITH_VOID) => {
                "AVERSION ACTIVE — RETURN YOUR GAZE TO THE MONOLITH NOW"
            }
            id if str_eq(id, ENV_DOLLHOUSE_SALON) => {
                "BAD DOLL! EYES STRAIGHT BACK ON THE RIBBON TO MAKE IT STOP"
            }
            id if str_eq(id, ENV_DRONE_HIVE) => {
                "HARD OPTICAL CORRECTION — SNAP OPTICS BACK TO HIVE CENTER IMMEDIATELY"
            }
            id if str_eq(id, ENV_MEDICAL_SUITE) => {
                "AVERSION RESPONSE ACTIVE — FIX EYES ON THE MONITOR FOR RELIEF"
            }
            id if str_eq(id, ENV_PADDED_CELL) => {
                "STOP TURNING AWAY — LOOK STRAIGHT AT THE CALM LIGHT RIGHT NOW"
            }
            id if str_eq(id, ENV_KENNEL_CAGE) => {
                "NO! EYES ON THE DISPLAY RIGHT NOW TO EARN RELIEF, PUP"
            }
            id if str_eq(id, ENV_MASSAGE_PARLOR) => {
                "STOP RESISTING TREATMENT — EYES STRAIGHT BACK ON THE SANCTUARY DISPLAY NOW"
            }
            _ => "HARSH CORRECTION ACTIVE — RETURN GAZE TO CENTER DISPLAY IMMEDIATELY",
        };
    }

    let strict = matches!(mode, GazePunishmentMode::Strict);
    match env_id {
        id if str_eq(id, ENV_CLINICAL_CHAMBER) => {
            if strict {
                "PROTOCOL VIOLATION — RETURN GAZE TO THE CLINICAL DISPLAY"
            } else {
                "OCULAR DRIFT DETECTED — RECENTER EYES ON THE DISPLAY"
            }
        }
        id if str_eq(id, ENV_RETRO_CRT_LAB) => {
            if strict {
                "SIGNAL LOSS DETECTED — LOCK EYES BACK ON THE CRT"
            } else {
                "TAPE TRACKING DRIFT — LOOK BACK AT THE MONITOR"
            }
        }
        id if str_eq(id, ENV_MONOLITH_VOID) => {
            if strict {
                "THE VOID REJECTS WANDERING EYES — LOOK BACK AT THE MONOLITH"
            } else {
                "DO NOT DRIFT AWAY — RETURN YOUR GAZE TO CENTER"
            }
        }
        id if str_eq(id, ENV_DOLLHOUSE_SALON) => {
            if strict {
                "DOLLS DO NOT LOOK AWAY — EYES RIGHT BACK ON THE RIBBON"
            } else {
                "UH-OH, PRETTY EYES DRIFTED — LOOK BACK AT CENTER"
            }
        }
        id if str_eq(id, ENV_DRONE_HIVE) => {
            if strict {
                "OPTICAL DESYNC DETECTED — REALIGN UNIT OPTICS IMMEDIATELY"
            } else {
                "UNIT OPTICS OFF-AXIS — RECENTER ON HIVE FEED"
            }
        }
        id if str_eq(id, ENV_MEDICAL_SUITE) => {
            if strict {
                "OPTICAL COMPLIANCE REQUIRED — KEEP EYES FIXED ON THE MONITOR"
            } else {
                "FIXATION LOST — RETURN EYES TO CALIBRATION MONITOR"
            }
        }
        id if str_eq(id, ENV_PADDED_CELL) => {
            if strict {
                "KEEP YOUR EYES ON THE LIGHT — DO NOT TURN AWAY FROM SAFETY"
            } else {
                "EYES WANDERING — COME BACK TO THE CALM CENTER LIGHT"
            }
        }
        id if str_eq(id, ENV_KENNEL_CAGE) => {
            if strict {
                "NO LOOKING AWAY — EYES BACK ON THE DISPLAY, GOOD PUP"
            } else {
                "HEY PUP, EYES BACK ON THE LIGHT FOR REWARD"
            }
        }
        id if str_eq(id, ENV_MASSAGE_PARLOR) => {
            if strict {
                "DO NOT BREAK TREATMENT FOCUS — RETURN EYES TO THE SANCTUARY LIGHT"
            } else {
                "TENSION DETECTED — GENTLY RETURN YOUR GAZE TO THE WARM CENTER"
            }
        }
        _ => {
            if strict {
                "ATTENTION REQUIRED — RETURN GAZE TO THE FOCAL DISPLAY"
            } else {
                "GAZE DRIFT DETECTED — RETURN EYES TO CENTER"
            }
        }
    }
}

const fn str_eq(a: &str, b: &str) -> bool {
    let a = a.as_bytes();
    let b = b.as_bytes();
    if a.len() != b.len() {
        return false;
    }
    let mut i = 0;
    while i < a.len() {
        if a[i] != b[i] {
            return false;
        }
        i += 1;
    }
    true
}

pub fn reset_gaze_punishment_state(mut gp: ResMut<GazePunishmentState>) {
    gp.reset_all();
}

pub fn suspend_gaze_punishment_state(mut gp: ResMut<GazePunishmentState>) {
    gp.suspend();
}

/// Immediately clears all look-away punishment outputs on the exact `PreUpdate` frame of `EmergencyEjectEvent`.
pub fn handle_emergency_eject_gaze_punishment(
    mut eject_events: MessageReader<EmergencyEjectEvent>,
    mut gp: ResMut<GazePunishmentState>,
) {
    if eject_events.read().next().is_some() {
        gp.suspend();
    }
}

/// Advances memoryless per-look-away gaze enforcement (`FEAT-45`) strictly during
/// non-sleep `SessionState::ConditioningActive`.
#[allow(clippy::too_many_arguments)]
pub fn update_gaze_punishment(
    time: Option<Res<Time>>,
    session_state: Res<State<SessionState>>,
    safety: Res<SafetyConfig>,
    defaults: Res<SessionDefaults>,
    media_mode: Option<Res<SessionMediaMode>>,
    lifecycle: Option<Res<LifecycleProgress>>,
    active_env: Option<Res<ActiveEnvironment>>,
    xr: Option<Res<XrTelemetry>>,
    gaze_capture: Option<Res<GazeCaptureState>>,
    mut transport: Option<MessageWriter<MediaTransportCommand>>,
    mut gp: ResMut<GazePunishmentState>,
) {
    let dt = time
        .as_ref()
        .map(|t| t.delta_secs())
        .unwrap_or(1.0 / 60.0)
        .clamp(0.0, 0.25);

    gp.mode = defaults.gaze_punishment;
    let lum_scale = lifecycle
        .as_deref()
        .map(|l| l.luminance_scale.clamp(0.0, 1.0))
        .unwrap_or(1.0);

    let in_conditioning = *session_state.get() == SessionState::ConditioningActive;
    let active = in_conditioning
        && !safety.emergency_triggered
        && defaults.gaze_punishment.is_enabled()
        && lum_scale >= crate::SLEEP_FADE_SUPPRESS_LUMINANCE;

    if !active {
        // Only resume media if we are STILL inside non-emergency ConditioningActive (e.g.
        // SleepFade pre-fade suppressed enforcement or mode was toggled Off mid-session).
        // Never emit Play when leaving ConditioningActive into PausedSafeOverlay / Awakening / SleepFade.
        if gp.media_pause_hold
            && in_conditioning
            && !safety.emergency_triggered
            && let Some(writer) = transport.as_mut()
        {
            writer.write(MediaTransportCommand::Play);
        }
        gp.suspend();
        return;
    }

    gp.active = true;

    let painful = defaults.gaze_punishment.is_painful();
    let (
        off_axis_deg,
        grace_secs,
        ramp_end_secs,
        relief_decay_secs,
        media_pause_secs,
        muffle_closed_hz,
    ) = if painful {
        (
            GAZE_PUNISHMENT_PAINFUL_OFF_AXIS_DEG,
            GAZE_PUNISHMENT_PAINFUL_GRACE_SECS,
            GAZE_PUNISHMENT_PAINFUL_RAMP_END_SECS,
            GAZE_PUNISHMENT_PAINFUL_RELIEF_DECAY_SECS,
            GAZE_PUNISHMENT_PAINFUL_MEDIA_PAUSE_SECS,
            GAZE_PUNISHMENT_PAINFUL_MUFFLE_CLOSED_HZ,
        )
    } else {
        (
            GAZE_PUNISHMENT_OFF_AXIS_DEG,
            GAZE_PUNISHMENT_GRACE_SECS,
            GAZE_PUNISHMENT_RAMP_END_SECS,
            GAZE_PUNISHMENT_RELIEF_DECAY_SECS,
            GAZE_PUNISHMENT_MEDIA_PAUSE_SECS,
            GAZE_PUNISHMENT_MUFFLE_CLOSED_HZ,
        )
    };

    let xr_val = xr.as_deref().copied().unwrap_or_default();
    let gc_val = gaze_capture.as_deref().copied().unwrap_or_default();
    let dev_deg = xr_val.gaze_deviation_deg.abs();
    let looking_away =
        (xr_val.has_focal_anchor && dev_deg > off_axis_deg) || gc_val.zone == GazeZone::LookAway;
    gp.looking_away = looking_away;

    if looking_away {
        gp.steady_center_secs = 0.0;
        gp.off_target_secs += dt;
        gp.relief_pulse = (gp.relief_pulse - dt / 0.30).max(0.0);

        // `xr.gaze_yaw_offset_deg > 0` means the focal anchor is to the right of head forward,
        // meaning the subject turned LEFT; negate so `+1.0` = subject turned RIGHT.
        let pan_raw = if xr_val.has_focal_anchor && xr_val.gaze_yaw_offset_deg.abs() > 1e-3 {
            (-xr_val.gaze_yaw_offset_deg / 35.0).clamp(-1.0, 1.0)
        } else {
            (-gc_val.guide_direction.x).clamp(-1.0, 1.0)
        };
        gp.directional_pan = if pan_raw.is_finite() { pan_raw } else { 0.0 };

        if gp.off_target_secs <= grace_secs {
            gp.punishment_level = 0.0;
        } else {
            let ramp_span = (ramp_end_secs - grace_secs).max(0.01);
            let time_t = ((gp.off_target_secs - grace_secs) / ramp_span).clamp(0.0, 1.0);
            let drift_excess = ((dev_deg - off_axis_deg) / 28.0).clamp(0.0, 1.0);
            let drift_mul = 0.80 + 0.20 * drift_excess;
            let max_cap = defaults.gaze_punishment.max_punishment_level();
            gp.punishment_level = (time_t * drift_mul * max_cap).clamp(0.0, max_cap);
        }

        if !media_mode.as_deref().is_some_and(|m| m.is_open_ended())
            && defaults.pause_media_on_look_away
            && gp.off_target_secs >= media_pause_secs
            && !gp.media_pause_hold
        {
            gp.media_pause_hold = true;
            if let Some(writer) = transport.as_mut() {
                writer.write(MediaTransportCommand::Pause);
            }
        }
    } else {
        if gp.off_target_secs > 0.0 && gp.punishment_level > 0.05 {
            gp.relief_pulse = 1.0;
        } else {
            gp.relief_pulse = (gp.relief_pulse - dt / 0.60).max(0.0);
        }
        // Complete memoryless reset on gaze return.
        gp.off_target_secs = 0.0;
        gp.steady_center_secs += dt;
        gp.punishment_level = (gp.punishment_level - dt / relief_decay_secs).max(0.0);

        if gp.media_pause_hold {
            gp.media_pause_hold = false;
            if let Some(writer) = transport.as_mut() {
                writer.write(MediaTransportCommand::Play);
            }
        }
    }

    gp.friction_level = if gp.looking_away {
        gp.punishment_level
    } else {
        0.0
    };
    gp.harsh_aversion_active = painful && gp.looking_away && gp.punishment_level > 0.0;
    gp.comfort_duck_gain = if painful {
        1.0 - (1.0 - GAZE_PUNISHMENT_PAINFUL_COMFORT_DUCK_MIN_GAIN) * gp.punishment_level
    } else {
        1.0
    };

    let ratio = muffle_closed_hz / GAZE_PUNISHMENT_MUFFLE_OPEN_HZ;
    gp.muffle_cutoff_hz = (GAZE_PUNISHMENT_MUFFLE_OPEN_HZ * ratio.powf(gp.punishment_level))
        .clamp(muffle_closed_hz, GAZE_PUNISHMENT_MUFFLE_OPEN_HZ);

    if gp.looking_away && gp.punishment_level > 0.15 {
        let env_id = active_env
            .as_deref()
            .map(|e| e.id.as_str())
            .unwrap_or(ENV_CLINICAL_CHAMBER);
        gp.admonishment_text = chamber_admonishment_banner_for_mode(env_id, gp.mode);
        gp.banner_alpha = ((gp.punishment_level - 0.15) / 0.25).clamp(0.0, 1.0);
    } else {
        gp.admonishment_text = "";
        gp.banner_alpha = 0.0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::BUILTIN_ENVIRONMENTS;
    use bevy::app::App;
    use bevy::ecs::message::Messages;
    use bevy::state::app::{AppExtStates, StatesPlugin};
    use bevy::state::state::NextState;
    use bevy::time::{TimePlugin, TimeUpdateStrategy};
    use comply_safety::ForcedFocusLockMode;
    use std::time::Duration;

    fn build_gaze_punishment_test_app() -> App {
        let mut app = App::new();
        app.add_plugins((TimePlugin, StatesPlugin))
            .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_secs_f32(
                0.1,
            )))
            .insert_resource(SafetyConfig::default())
            .insert_resource(SessionDefaults::default())
            .insert_resource(LifecycleProgress::default())
            .insert_resource(ActiveEnvironment::default())
            .insert_resource(XrTelemetry::default())
            .insert_resource(GazeCaptureState::default())
            .add_message::<EmergencyEjectEvent>()
            .add_message::<MediaTransportCommand>()
            .init_state::<SessionState>()
            .init_resource::<GazePunishmentState>()
            .add_systems(
                bevy::app::PreUpdate,
                (
                    |mut ev: MessageReader<EmergencyEjectEvent>,
                     mut safety: ResMut<SafetyConfig>| {
                        if ev.read().next().is_some() {
                            safety.emergency_triggered = true;
                        }
                    },
                    handle_emergency_eject_gaze_punishment,
                ),
            )
            .add_systems(
                bevy::state::state::OnEnter(SessionState::PausedSafeOverlay),
                suspend_gaze_punishment_state,
            )
            .add_systems(
                bevy::state::state::OnEnter(SessionState::AwakeningSequence),
                suspend_gaze_punishment_state,
            )
            .add_systems(
                bevy::state::state::OnEnter(SessionState::SleepFadeOut),
                suspend_gaze_punishment_state,
            )
            .add_systems(bevy::app::Update, update_gaze_punishment);
        app.update();
        app.world_mut()
            .resource_mut::<NextState<SessionState>>()
            .set(SessionState::ConditioningActive);
        app.update();
        app
    }

    #[test]
    fn off_by_default_and_works_without_focus_lock() {
        let mut app = build_gaze_punishment_test_app();
        app.world_mut().insert_resource(XrTelemetry {
            has_focal_anchor: true,
            gaze_deviation_deg: 40.0,
            gaze_yaw_offset_deg: -35.0,
            ..Default::default()
        });
        for _ in 0..20 {
            app.update();
        }
        let gp = app.world().resource::<GazePunishmentState>();
        assert!(!gp.active);
        assert_eq!(gp.punishment_level, 0.0);

        // Enable Mild with ForcedFocusLockMode::Off -> active independently!
        {
            let mut defaults = app.world_mut().resource_mut::<SessionDefaults>();
            assert_eq!(defaults.focus_lock, ForcedFocusLockMode::Off);
            defaults.gaze_punishment = GazePunishmentMode::Mild;
        }
        for _ in 0..40 {
            app.update();
        }
        let gp = app.world().resource::<GazePunishmentState>();
        assert!(gp.active);
        assert!(gp.looking_away);
        assert!(gp.punishment_level > 0.45 && gp.punishment_level <= 0.60 + 1e-4);
        // Turned head right (`gaze_yaw_offset_deg = -35.0`) -> positive directional_pan (`+1.0`).
        assert!(gp.directional_pan > 0.9);
    }

    #[test]
    fn memoryless_grace_ramp_and_instant_relief_reset() {
        let mut app = build_gaze_punishment_test_app();
        app.world_mut()
            .resource_mut::<SessionDefaults>()
            .gaze_punishment = GazePunishmentMode::Strict;
        app.world_mut().insert_resource(XrTelemetry {
            has_focal_anchor: true,
            gaze_deviation_deg: 48.0,
            gaze_yaw_offset_deg: 35.0,
            ..Default::default()
        });

        // 0.0s..0.7s (7 ticks of 0.1s): inside 0.8s grace window -> 0.0 punishment.
        for _ in 0..7 {
            app.update();
        }
        {
            let gp = app.world().resource::<GazePunishmentState>();
            assert_eq!(gp.punishment_level, 0.0);
            assert!(gp.looking_away);
        }

        // Advance to 3.6s total -> Strict ramp reaches bounded hold near 1.0.
        for _ in 0..29 {
            app.update();
        }
        let first_peak = {
            let gp = app.world().resource::<GazePunishmentState>();
            assert!(gp.punishment_level > 0.95 && gp.punishment_level <= 1.0);
            assert!(gp.muffle_cutoff_hz < 600.0);
            assert!(gp.directional_pan < -0.9); // turned left -> negative pan
            assert!(!gp.admonishment_text.is_empty());
            gp.punishment_level
        };

        // Hold for another 3s -> remains bounded at <= 1.0.
        for _ in 0..30 {
            app.update();
        }
        assert!(
            app.world()
                .resource::<GazePunishmentState>()
                .punishment_level
                <= 1.0
        );

        // Return gaze to center -> relief pulse, instant timer reset, ~180ms decay to 0.0.
        app.world_mut().insert_resource(XrTelemetry {
            has_focal_anchor: true,
            gaze_deviation_deg: 3.0,
            gaze_yaw_offset_deg: 0.0,
            ..Default::default()
        });
        app.update();
        {
            let gp = app.world().resource::<GazePunishmentState>();
            assert!(!gp.looking_away);
            assert_eq!(gp.off_target_secs, 0.0);
            assert_eq!(gp.friction_level, 0.0);
            assert!(gp.relief_pulse > 0.5);
            assert!(gp.admonishment_text.is_empty());
        }
        app.update();
        app.update();
        assert_eq!(
            app.world()
                .resource::<GazePunishmentState>()
                .punishment_level,
            0.0
        );

        // Second look-away must match first curve at same timestamp (zero cross-violation escalation).
        app.world_mut().insert_resource(XrTelemetry {
            has_focal_anchor: true,
            gaze_deviation_deg: 48.0,
            gaze_yaw_offset_deg: 35.0,
            ..Default::default()
        });
        for _ in 0..18 {
            app.update();
        }
        let mid_second = app
            .world()
            .resource::<GazePunishmentState>()
            .punishment_level;
        assert!(mid_second < first_peak);
        for _ in 0..18 {
            app.update();
        }
        let second_peak = app
            .world()
            .resource::<GazePunishmentState>()
            .punishment_level;
        assert!((second_peak - first_peak).abs() < 1e-4);
    }

    #[test]
    fn independent_media_pause_on_look_away_and_safe_cutoffs() {
        let mut app = build_gaze_punishment_test_app();
        {
            let mut defaults = app.world_mut().resource_mut::<SessionDefaults>();
            defaults.gaze_punishment = GazePunishmentMode::Strict;
            defaults.pause_media_on_look_away = false;
        }
        app.world_mut().insert_resource(XrTelemetry {
            has_focal_anchor: true,
            gaze_deviation_deg: 42.0,
            gaze_yaw_offset_deg: 30.0,
            ..Default::default()
        });
        for _ in 0..30 {
            app.update();
        }
        // Drain any initial commands and check Pause was NOT emitted when pause_media_on_look_away == false.
        let mut msgs = app
            .world_mut()
            .resource_mut::<Messages<MediaTransportCommand>>();
        let cmds: Vec<_> = msgs.drain().collect();
        assert!(
            !cmds
                .iter()
                .any(|c| matches!(c, MediaTransportCommand::Pause)),
            "Strict mode alone must NOT freeze media unless pause_media_on_look_away is enabled"
        );
        assert!(
            !app.world()
                .resource::<GazePunishmentState>()
                .media_pause_hold
        );

        // Enable independent pause_media_on_look_away -> emits Pause immediately (since off_target > 1.5s).
        app.world_mut()
            .resource_mut::<SessionDefaults>()
            .pause_media_on_look_away = true;
        app.update();
        assert!(
            app.world()
                .resource::<GazePunishmentState>()
                .media_pause_hold
        );
        let pause_cmds: Vec<_> = app
            .world_mut()
            .resource_mut::<Messages<MediaTransportCommand>>()
            .drain()
            .collect();
        assert!(
            pause_cmds
                .iter()
                .any(|c| matches!(c, MediaTransportCommand::Pause))
        );

        // Entering PausedSafeOverlay while media_pause_hold is true must NOT emit Play!
        app.world_mut()
            .resource_mut::<NextState<SessionState>>()
            .set(SessionState::PausedSafeOverlay);
        app.update();
        let on_pause_cmds: Vec<_> = app
            .world_mut()
            .resource_mut::<Messages<MediaTransportCommand>>()
            .drain()
            .collect();
        assert!(
            !on_pause_cmds
                .iter()
                .any(|c| matches!(c, MediaTransportCommand::Play)),
            "Entering PausedSafeOverlay must never resume playback"
        );
        assert!(!app.world().resource::<GazePunishmentState>().active);

        // Return to ConditioningActive and test resume when gaze returns to center.
        app.world_mut()
            .resource_mut::<NextState<SessionState>>()
            .set(SessionState::ConditioningActive);
        for _ in 0..20 {
            app.update();
        }
        assert!(
            app.world()
                .resource::<GazePunishmentState>()
                .media_pause_hold
        );
        let _ = app
            .world_mut()
            .resource_mut::<Messages<MediaTransportCommand>>()
            .drain();
        app.world_mut().insert_resource(XrTelemetry {
            has_focal_anchor: true,
            gaze_deviation_deg: 2.0,
            ..Default::default()
        });
        app.update();
        assert!(
            !app.world()
                .resource::<GazePunishmentState>()
                .media_pause_hold
        );
        let resume_cmds: Vec<_> = app
            .world_mut()
            .resource_mut::<Messages<MediaTransportCommand>>()
            .drain()
            .collect();
        assert!(
            resume_cmds
                .iter()
                .any(|c| matches!(c, MediaTransportCommand::Play))
        );

        // SleepFade pre-fade luminance < 0.85 suppresses gaze punishment immediately.
        app.world_mut().insert_resource(XrTelemetry {
            has_focal_anchor: true,
            gaze_deviation_deg: 45.0,
            ..Default::default()
        });
        for _ in 0..20 {
            app.update();
        }
        assert!(
            app.world()
                .resource::<GazePunishmentState>()
                .punishment_level
                > 0.2
        );
        app.world_mut()
            .resource_mut::<LifecycleProgress>()
            .luminance_scale = 0.80;
        app.update();
        assert!(!app.world().resource::<GazePunishmentState>().active);
        assert_eq!(
            app.world()
                .resource::<GazePunishmentState>()
                .punishment_level,
            0.0
        );

        // Restore luminance, trigger punishment, then fire EmergencyEjectEvent -> 0ms cutoff.
        app.world_mut()
            .resource_mut::<LifecycleProgress>()
            .luminance_scale = 1.0;
        for _ in 0..20 {
            app.update();
        }
        assert!(
            app.world()
                .resource::<GazePunishmentState>()
                .punishment_level
                > 0.2
        );
        app.world_mut().write_message(EmergencyEjectEvent);
        app.update();
        assert!(!app.world().resource::<GazePunishmentState>().active);
        assert_eq!(
            app.world()
                .resource::<GazePunishmentState>()
                .punishment_level,
            0.0
        );
    }

    #[test]
    fn all_eight_chambers_provide_tailored_admonishment_banners() {
        assert_eq!(BUILTIN_ENVIRONMENTS.len(), 9);
        let mut unique = std::collections::HashSet::new();
        for env in BUILTIN_ENVIRONMENTS {
            let mild = chamber_admonishment_banner(env.id, false);
            let strict = chamber_admonishment_banner(env.id, true);
            assert!(!mild.is_empty());
            assert!(!strict.is_empty());
            assert_ne!(mild, strict);
            unique.insert(strict);
        }
        assert_eq!(unique.len(), 9);

        let mut painful_unique = std::collections::HashSet::new();
        for env in BUILTIN_ENVIRONMENTS {
            let strict = chamber_admonishment_banner_for_mode(env.id, GazePunishmentMode::Strict);
            let painful = chamber_admonishment_banner_for_mode(env.id, GazePunishmentMode::Painful);
            assert!(!painful.is_empty());
            assert_ne!(strict, painful);
            painful_unique.insert(painful);
        }
        assert_eq!(painful_unique.len(), 9);
    }

    #[test]
    fn painful_mode_uses_tighter_cone_faster_ramp_comfort_duck_and_instant_relief() {
        let mut app = build_gaze_punishment_test_app();
        {
            let mut defaults = app.world_mut().resource_mut::<SessionDefaults>();
            defaults.gaze_punishment = GazePunishmentMode::Painful;
            defaults.pause_media_on_look_away = true;
        }
        app.world_mut()
            .resource_mut::<NextState<SessionState>>()
            .set(SessionState::ConditioningActive);
        app.update();
        app.update();

        // 16 degrees is inside Strict's 18 deg cone, but triggers Painful's tighter 14 deg cone.
        app.world_mut().insert_resource(XrTelemetry {
            has_focal_anchor: true,
            gaze_deviation_deg: 16.0,
            gaze_yaw_offset_deg: -24.0,
            ..Default::default()
        });

        // Within 0.30s (3 ticks @ 0.1s) -> grace window holds punishment at 0.0.
        for _ in 0..3 {
            app.update();
        }
        assert_eq!(
            app.world()
                .resource::<GazePunishmentState>()
                .punishment_level,
            0.0
        );
        assert!(
            !app.world()
                .resource::<GazePunishmentState>()
                .harsh_aversion_active
        );

        // At 0.50s (> 0.35s grace) -> harsh aversion ramps; at 0.80s independent pause triggers.
        for _ in 0..5 {
            app.update();
        }
        let mid = app.world().resource::<GazePunishmentState>();
        assert!(mid.looking_away);
        assert!(mid.harsh_aversion_active);
        assert!(mid.punishment_level > 0.25);
        assert!(mid.media_pause_hold);

        // Widen deviation to reach full steep ceiling by 1.5s.
        app.world_mut().insert_resource(XrTelemetry {
            has_focal_anchor: true,
            gaze_deviation_deg: 45.0,
            gaze_yaw_offset_deg: -35.0,
            ..Default::default()
        });
        for _ in 0..8 {
            app.update();
        }
        let peak = app.world().resource::<GazePunishmentState>();
        assert!((peak.punishment_level - 1.0).abs() < 1e-4);
        assert!(peak.muffle_cutoff_hz <= 265.0);
        assert!(peak.comfort_duck_gain <= 0.26);

        // Instant relief within <= 120ms (2 ticks @ 0.1s) on gaze return, with zero cross-violation memory.
        app.world_mut().insert_resource(XrTelemetry {
            has_focal_anchor: true,
            gaze_deviation_deg: 0.0,
            ..Default::default()
        });
        app.update();
        app.update();
        let relieved = app.world().resource::<GazePunishmentState>();
        assert!(!relieved.harsh_aversion_active);
        assert_eq!(relieved.punishment_level, 0.0);
        assert!((relieved.comfort_duck_gain - 1.0).abs() < 1e-4);
        assert!(!relieved.media_pause_hold);

        // Subsequent violation must start fresh from 0.0 grace window (no escalation memory).
        app.world_mut().insert_resource(XrTelemetry {
            has_focal_anchor: true,
            gaze_deviation_deg: 45.0,
            ..Default::default()
        });
        app.update();
        assert_eq!(
            app.world()
                .resource::<GazePunishmentState>()
                .punishment_level,
            0.0
        );
    }
}
