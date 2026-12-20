use bevy::ecs::message::{Message, MessageReader, MessageWriter};
use bevy::ecs::resource::Resource;
use bevy::ecs::system::{Res, ResMut};
use bevy::math::EulerRot;
use bevy::state::state::State;
use bevy::time::Time;
use comply_safety::{
    EmergencyEjectEvent, NodComplianceMode, SafetyConfig, SessionDefaults,
    SessionDesignationConfig, UnreliableRealityMode,
};
use comply_xr::XrInputSnapshot;

use crate::LifecycleProgress;
use crate::environment::{
    ENV_DOLLHOUSE_SALON, ENV_DRONE_HIVE, ENV_KENNEL_CAGE, ENV_MASSAGE_PARLOR, ENV_MEDICAL_SUITE,
    ENV_MONOLITH_VOID, ENV_PADDED_CELL, ENV_RETRO_CRT_LAB,
};
use crate::state::SessionState;

/// Maximum duration (seconds) a downward pitch dip may last before being rejected as sustained look-down.
pub const NOD_MAX_DIP_DURATION_SECS: f32 = 1.4;

/// Horizontal yaw excursion (degrees) that classifies motion as a head-shake and rejects nod confirmation.
pub const NOD_YAW_SHAKE_REJECT_DEG: f32 = 14.0;

/// Conditioning trance-depth surge rewarded for each confirmed nod (`+5%`).
pub const NOD_CONFIRM_DEPTH_SURGE: f32 = 0.05;

/// How a compliance nod prompt was confirmed.
#[derive(Debug, Clone, Copy, Eq, PartialEq, Hash)]
pub enum NodConfirmSource {
    /// Physical HMD downward-pitch-and-rebound gesture.
    PhysicalPitchNod,
    /// Desktop `[N]` key or clicking the diegetic `[ Nod / Confirm ]` pill.
    DesktopFallback,
    /// `UnreliableRealityMode::Playful` micro-nod or silence praise.
    PlayfulMicroOrSilence,
}

/// Emitted whenever a Physical Nod-to-Confirm prompt is satisfied (`FEAT-35`), triggering
/// `ChamberSfxKind::ComplianceChime`, reward haptics, and a `+0.05` depth surge.
#[derive(Message, Debug, Clone, Copy, PartialEq, Eq)]
pub struct NodConfirmedEvent {
    pub prompt_index: u32,
    pub source: NodConfirmSource,
}

/// Manual confirmation request from desktop `[N]` key or clicking the diegetic prompt pill.
#[derive(Message, Debug, Clone, Copy, Default)]
pub struct NodManualConfirmEvent;

/// Live opt-in **Physical Nod-to-Confirm** compliance prompt & pitch-gesture detector (`FEAT-35`).
///
/// Strictly active ONLY during non-sleep `SessionState::ConditioningActive` (`luminance_scale >= 0.85`).
/// Automatically suspended on `SleepFadeOut`, `PausedSafeOverlay`, `AwakeningSequence`, `IntakeLobby`,
/// and frame 1 of `EmergencyEjectEvent`.
#[derive(Resource, Debug, Clone)]
pub struct NodComplianceState {
    pub mode: NodComplianceMode,
    pub active: bool,
    pub prompt_visible: bool,
    pub prompt_text: String,
    pub prompt_elapsed_secs: f32,
    pub prompt_cooldown_secs: f32,
    /// Slow EMA pitch baseline (degrees) supporting both Upright and Reclined postures seamlessly.
    pub baseline_pitch_deg: f32,
    pub baseline_yaw_deg: f32,
    /// Live downward pitch dip relative to baseline (degrees; positive = nodding down).
    pub current_pitch_dip_deg: f32,
    /// Normalized visual fill (`0.0..=1.0`) for the diegetic nod-deflection progress bar.
    pub nod_progress: f32,
    pub confirmed_count: u32,
    pub confirmation_timer: f32,
    pub confirmation_text: String,
    /// One-shot depth surge consumed by `pacing::update_conditioning_pacing`.
    pub pending_depth_surge: f32,
    baseline_initialized: bool,
    dip_armed: bool,
    dip_hold_secs: f32,
    peak_dip_deg: f32,
    yaw_reject_timer: f32,
    playful_hesitation_secs: f32,
    rng_state: u32,
}

impl Default for NodComplianceState {
    fn default() -> Self {
        Self {
            mode: NodComplianceMode::Off,
            active: false,
            prompt_visible: false,
            prompt_text: "NOD TO CONFIRM YOU ARE LISTENING".to_string(),
            prompt_elapsed_secs: 0.0,
            prompt_cooldown_secs: 16.0,
            baseline_pitch_deg: 0.0,
            baseline_yaw_deg: 0.0,
            current_pitch_dip_deg: 0.0,
            nod_progress: 0.0,
            confirmed_count: 0,
            confirmation_timer: 0.0,
            confirmation_text: "CONDITIONED REFLEX VERIFIED".to_string(),
            pending_depth_surge: 0.0,
            baseline_initialized: false,
            dip_armed: false,
            dip_hold_secs: 0.0,
            peak_dip_deg: 0.0,
            yaw_reject_timer: 0.0,
            playful_hesitation_secs: 13.0,
            rng_state: 0x4E0D_CAFE,
        }
    }
}

#[inline]
fn shortest_angle_deg(target: f32, current: f32) -> f32 {
    (target - current + 180.0).rem_euclid(360.0) - 180.0
}

impl NodComplianceState {
    /// Immediately hides active prompts and zeroes transient feedback (`PausedSafeOverlay`,
    /// `AwakeningSequence`, `SleepFadeOut`, `EmergencyEjectEvent`).
    pub fn suspend(&mut self) {
        self.active = false;
        self.prompt_visible = false;
        self.nod_progress = 0.0;
        self.confirmation_timer = 0.0;
        self.pending_depth_surge = 0.0;
        self.baseline_initialized = false;
        self.prompt_cooldown_secs = self.prompt_cooldown_secs.max(4.0);
        self.dip_armed = false;
        self.dip_hold_secs = 0.0;
        self.peak_dip_deg = 0.0;
        self.yaw_reject_timer = 0.0;
    }

    /// Full reset when returning to `IntakeLobby` or beginning a fresh `LockInSequence`.
    pub fn reset_all(&mut self) {
        *self = Self::default();
    }

    fn next_rng_frac(&mut self) -> f32 {
        self.rng_state = self
            .rng_state
            .wrapping_mul(1_664_525)
            .wrapping_add(1_013_904_223);
        ((self.rng_state >> 16) & 0xFFFF) as f32 / 65535.0
    }

    fn next_cooldown_secs(&mut self, mode: NodComplianceMode) -> f32 {
        let f = self.next_rng_frac();
        match mode {
            NodComplianceMode::Gentle => 45.0 + f * 30.0,
            NodComplianceMode::Strict => 28.0 + f * 22.0,
            NodComplianceMode::Off => 60.0,
        }
    }

    /// Generates chamber-aware compliance prompt text across all 5 chambers, optionally weaving in
    /// the RAM-only `SessionDesignationConfig`.
    pub fn prompt_for(env_id: &str, idx: u32, designation: Option<&str>) -> String {
        let d = designation.map(str::trim).filter(|s| !s.is_empty());
        match env_id {
            ENV_DOLLHOUSE_SALON => match idx % 3 {
                0 => "NOD IF YOU FEEL PRETTY & BLANK".to_string(),
                1 => match d {
                    Some(name) => format!("NOD TO STAY A SOFT, HAPPY {name}"),
                    None => "NOD TO STAY SOFT & HAPPY".to_string(),
                },
                _ => "NOD TO LET HEAVY THOUGHTS MELT AWAY".to_string(),
            },
            ENV_DRONE_HIVE => match idx % 3 {
                0 => match d {
                    Some(name) => format!("NOD TO VERIFY {name} SYNC"),
                    None => "NOD TO VERIFY UNIT SYNC".to_string(),
                },
                1 => "NOD TO ACCEPT CALIBRATION".to_string(),
                _ => "NOD TO CONFIRM ZERO RESISTANCE".to_string(),
            },
            ENV_RETRO_CRT_LAB => match idx % 3 {
                0 => "NOD TO CONFIRM TAPE ALIGNMENT".to_string(),
                1 => "NOD TO KEEP FOLLOWING THE SIGNAL".to_string(),
                _ => "NOD TO ERASE STRAY THOUGHTS".to_string(),
            },
            ENV_MONOLITH_VOID => match idx % 3 {
                0 => "NOD TO SINK INTO THE QUIET".to_string(),
                1 => "NOD TO SURRENDER EXCESS THOUGHT".to_string(),
                _ => "NOD TO REMAIN COMPLETELY STILL".to_string(),
            },
            ENV_MEDICAL_SUITE => match idx % 3 {
                0 => "NOD TO CONFIRM SEDATION".to_string(),
                1 => "NOD IF YOUR MIND FEELS HEAVY".to_string(),
                _ => match d {
                    Some(name) => format!("NOD TO ACCEPT FULL COMPLIANCE, {name}"),
                    None => "NOD TO ACCEPT FULL COMPLIANCE".to_string(),
                },
            },
            ENV_PADDED_CELL => match idx % 3 {
                0 => "NOD TO STAY SAFE AND QUIET".to_string(),
                1 => "NOD TO LET THE SOFT WALLS HOLD YOU".to_string(),
                _ => match d {
                    Some(name) => format!("NOD IF YOUR MIND IS COMPLETELY STILL, {name}"),
                    None => "NOD IF YOUR MIND IS COMPLETELY STILL".to_string(),
                },
            },
            ENV_KENNEL_CAGE => match idx % 3 {
                0 => "NOD LIKE A GOOD PUP TO CONFIRM".to_string(),
                1 => "NOD TO STAY COZY IN YOUR KENNEL".to_string(),
                _ => match d {
                    Some(name) => format!("NOD TO LET YOUR MIND GO BLANK, {name}"),
                    None => "NOD TO LET YOUR MIND GO BLANK".to_string(),
                },
            },
            ENV_MASSAGE_PARLOR => match idx % 3 {
                0 => "NOD TO LET EVERY MUSCLE MELT".to_string(),
                1 => "NOD IF THE WARMTH FEELS EFFORTLESS".to_string(),
                _ => match d {
                    Some(name) => format!("NOD TO SURRENDER COMPLETELY, {name}"),
                    None => "NOD TO SURRENDER COMPLETELY".to_string(),
                },
            },
            _ => match idx % 3 {
                0 => "NOD TO CONFIRM YOU ARE LISTENING".to_string(),
                1 => "NOD TO ERASE STRAY THOUGHTS".to_string(),
                _ => match d {
                    Some(name) => format!("NOD TO SINK DEEPER AS {name}"),
                    None => "NOD TO SINK DEEPER".to_string(),
                },
            },
        }
    }

    fn complete_prompt(
        &mut self,
        mode: NodComplianceMode,
        source: NodConfirmSource,
        writer: &mut Option<MessageWriter<NodConfirmedEvent>>,
    ) {
        self.confirmed_count = self.confirmed_count.saturating_add(1);
        self.prompt_visible = false;
        self.prompt_elapsed_secs = 0.0;
        self.nod_progress = 1.0;
        self.dip_armed = false;
        self.dip_hold_secs = 0.0;
        self.peak_dip_deg = 0.0;
        self.confirmation_timer = 2.6;
        self.pending_depth_surge = (self.pending_depth_surge + NOD_CONFIRM_DEPTH_SURGE).min(0.15);
        self.prompt_cooldown_secs = self.next_cooldown_secs(mode);

        self.confirmation_text = match source {
            NodConfirmSource::PlayfulMicroOrSilence => {
                if self.confirmed_count.is_multiple_of(2) {
                    "SILENT NOD RECORDED — GOOD".to_string()
                } else {
                    "NOD DETECTED — EAGER COMPLIANCE".to_string()
                }
            }
            _ => {
                if self.confirmed_count.is_multiple_of(2) {
                    "GOOD — KEEP LISTENING".to_string()
                } else {
                    "CONDITIONED REFLEX VERIFIED".to_string()
                }
            }
        };

        if let Some(w) = writer.as_mut() {
            w.write(NodConfirmedEvent {
                prompt_index: self.confirmed_count,
                source,
            });
        }
    }
}

pub fn reset_nod_compliance_state(mut nod: ResMut<NodComplianceState>) {
    nod.reset_all();
}

pub fn suspend_nod_compliance_state(mut nod: ResMut<NodComplianceState>) {
    nod.suspend();
}

/// Immediately suppresses nod prompts and pending surges on the exact same `PreUpdate` frame as `EmergencyEjectEvent`.
pub fn handle_emergency_eject_nod_compliance(
    mut eject_events: MessageReader<EmergencyEjectEvent>,
    mut nod: ResMut<NodComplianceState>,
) {
    if eject_events.read().next().is_some() {
        nod.suspend();
    }
}

/// Runs the posture-agnostic HMD pitch-nod detector and compliance prompt scheduler strictly
/// during non-sleep `SessionState::ConditioningActive`.
#[allow(clippy::too_many_arguments)]
pub fn update_nod_compliance(
    time: Option<Res<Time>>,
    session_state: Res<State<SessionState>>,
    safety: Res<SafetyConfig>,
    defaults: Res<SessionDefaults>,
    designation: Option<Res<SessionDesignationConfig>>,
    lifecycle: Option<Res<LifecycleProgress>>,
    snapshot: Option<Res<XrInputSnapshot>>,
    mut manual_confirms: MessageReader<NodManualConfirmEvent>,
    mut confirmed_writer: Option<MessageWriter<NodConfirmedEvent>>,
    mut nod: ResMut<NodComplianceState>,
) {
    let dt = time
        .as_ref()
        .map(|t| t.delta_secs())
        .unwrap_or(1.0 / 60.0)
        .clamp(0.0, 0.25);

    nod.mode = defaults.nod_compliance;
    let lum_scale = lifecycle
        .as_deref()
        .map(|l| l.luminance_scale.clamp(0.0, 1.0))
        .unwrap_or(1.0);

    let active = *session_state.get() == SessionState::ConditioningActive
        && !safety.emergency_triggered
        && defaults.nod_compliance.is_active()
        && lum_scale >= crate::SLEEP_FADE_SUPPRESS_LUMINANCE;

    if !active {
        for _ in manual_confirms.read() {}
        nod.suspend();
        return;
    }

    nod.active = true;
    nod.confirmation_timer = (nod.confirmation_timer - dt).max(0.0);
    nod.yaw_reject_timer = (nod.yaw_reject_timer - dt).max(0.0);

    // 1. Extract head yaw & pitch (degrees) from `XrInputSnapshot.head_world_pose`.
    let (yaw_rad, pitch_rad, _) = snapshot
        .as_deref()
        .map(|s| s.head_world_pose.rotation.to_euler(EulerRot::YXZ))
        .unwrap_or((0.0, 0.0, 0.0));
    let yaw_deg = yaw_rad.to_degrees();
    let pitch_deg = pitch_rad.to_degrees();

    if !nod.baseline_initialized {
        nod.baseline_pitch_deg = pitch_deg;
        nod.baseline_yaw_deg = yaw_deg;
        nod.baseline_initialized = true;
    } else if !nod.dip_armed {
        // Slow 2.5s EMA tracks natural Upright / Reclined posture without absorbing fast nods.
        let alpha = (1.0 - (-dt / 2.5).exp()).clamp(0.0, 1.0);
        nod.baseline_pitch_deg += (pitch_deg - nod.baseline_pitch_deg) * alpha;
        let yaw_err = shortest_angle_deg(yaw_deg, nod.baseline_yaw_deg);
        nod.baseline_yaw_deg = shortest_angle_deg(nod.baseline_yaw_deg + yaw_err * alpha, 0.0);
    }

    let pitch_dip_deg = nod.baseline_pitch_deg - pitch_deg;
    let yaw_delta_deg = shortest_angle_deg(yaw_deg, nod.baseline_yaw_deg).abs();
    nod.current_pitch_dip_deg = pitch_dip_deg;

    // 2. Prompt scheduling & active gesture evaluation.
    if !nod.prompt_visible {
        for _ in manual_confirms.read() {}
        nod.nod_progress = 0.0;
        nod.dip_armed = false;
        nod.prompt_cooldown_secs -= dt;
        if nod.prompt_cooldown_secs <= 0.0 {
            let resolved_desig = designation
                .as_deref()
                .map(|d| d.effective_for_environment(&defaults.environment));
            nod.prompt_text = NodComplianceState::prompt_for(
                &defaults.environment,
                nod.confirmed_count,
                resolved_desig.as_deref(),
            );
            nod.prompt_visible = true;
            nod.prompt_elapsed_secs = 0.0;
            nod.playful_hesitation_secs = 10.0 + nod.next_rng_frac() * 8.0;
        }
        return;
    }

    nod.prompt_elapsed_secs += dt;

    // Manual `[N]` / click fallback confirms immediately.
    if manual_confirms.read().next().is_some() {
        nod.complete_prompt(
            defaults.nod_compliance,
            NodConfirmSource::DesktopFallback,
            &mut confirmed_writer,
        );
        return;
    }

    // Reject horizontal yaw head-shakes ("no") cleanly.
    if yaw_delta_deg > NOD_YAW_SHAKE_REJECT_DEG {
        nod.dip_armed = false;
        nod.dip_hold_secs = 0.0;
        nod.peak_dip_deg = 0.0;
        nod.yaw_reject_timer = 0.8;
        nod.nod_progress = 0.0;
        return;
    }

    let playful = defaults.unreliable_reality == UnreliableRealityMode::Playful;
    let strict_thresh = defaults.nod_compliance.pitch_threshold_deg();
    let detect_thresh = if playful { 2.0 } else { strict_thresh };

    if nod.yaw_reject_timer <= 0.0 {
        if !nod.dip_armed {
            nod.nod_progress = (pitch_dip_deg / strict_thresh).clamp(0.0, 0.95);
            if pitch_dip_deg >= detect_thresh {
                nod.dip_armed = true;
                nod.dip_hold_secs = 0.0;
                nod.peak_dip_deg = pitch_dip_deg;
            }
        } else {
            nod.dip_hold_secs += dt;
            nod.peak_dip_deg = nod.peak_dip_deg.max(pitch_dip_deg);
            nod.nod_progress =
                0.85 + 0.15 * (1.0 - (pitch_dip_deg / detect_thresh).clamp(0.0, 1.0));

            if nod.dip_hold_secs > NOD_MAX_DIP_DURATION_SECS {
                // Sustained downward gaze is NOT a nod -> cancel cleanly & allow baseline to adapt.
                nod.dip_armed = false;
                nod.dip_hold_secs = 0.0;
                nod.peak_dip_deg = 0.0;
                nod.nod_progress = 0.0;
            } else if pitch_dip_deg <= detect_thresh * 0.45 {
                let source = if playful && nod.peak_dip_deg < strict_thresh {
                    NodConfirmSource::PlayfulMicroOrSilence
                } else {
                    NodConfirmSource::PhysicalPitchNod
                };
                nod.complete_prompt(defaults.nod_compliance, source, &mut confirmed_writer);
                return;
            }
        }
    }

    // Playful Unreliable Reality synergy: lingering past variable hesitation window counts as eager nod!
    if playful && nod.prompt_elapsed_secs >= nod.playful_hesitation_secs {
        nod.complete_prompt(
            defaults.nod_compliance,
            NodConfirmSource::PlayfulMicroOrSilence,
            &mut confirmed_writer,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::app::{App, PreUpdate, Update};
    use bevy::ecs::schedule::IntoScheduleConfigs;
    use bevy::math::Quat;
    use bevy::state::app::{AppExtStates, StatesPlugin};
    use bevy::time::{TimePlugin, TimeUpdateStrategy};
    use bevy::transform::components::Transform;
    use comply_safety::{ComplySafetyPlugin, ComplySet, ProfilePath};
    use std::time::Duration;

    fn setup_nod_app(mode: NodComplianceMode, baseline_pitch_deg: f32) -> App {
        let mut app = App::new();
        app.insert_resource(ProfilePath(None))
            .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_millis(
                100,
            )))
            .init_resource::<LifecycleProgress>()
            .init_resource::<XrInputSnapshot>()
            .init_resource::<NodComplianceState>()
            .add_message::<NodConfirmedEvent>()
            .add_message::<NodManualConfirmEvent>()
            .add_plugins((TimePlugin, StatesPlugin, ComplySafetyPlugin))
            .init_state::<SessionState>()
            .add_systems(
                PreUpdate,
                handle_emergency_eject_nod_compliance.after(ComplySet::SafetyWatchdog),
            )
            .add_systems(Update, update_nod_compliance);

        app.update();
        app.world_mut()
            .resource_mut::<SessionDefaults>()
            .nod_compliance = mode;
        app.world_mut()
            .resource_mut::<XrInputSnapshot>()
            .head_world_pose = Transform::from_rotation(Quat::from_euler(
            EulerRot::YXZ,
            0.0,
            baseline_pitch_deg.to_radians(),
            0.0,
        ));
        app.world_mut()
            .resource_mut::<bevy::state::state::NextState<SessionState>>()
            .set(SessionState::ConditioningActive);
        app.update();
        app.update();
        // Open prompt immediately for deterministic gesture testing.
        {
            let mut n = app.world_mut().resource_mut::<NodComplianceState>();
            n.prompt_cooldown_secs = 0.0;
        }
        app.update();
        app
    }

    #[test]
    fn detects_nods_in_upright_and_reclined_rejects_lookdown_and_yaw_shake_and_supports_fallback() {
        // 1. Reclined posture (+35° pitch baseline) -> nodding down by 9° and returning confirms!
        let mut app = setup_nod_app(NodComplianceMode::Strict, 35.0);
        assert!(app.world().resource::<NodComplianceState>().prompt_visible);

        // First test yaw head-shake ("no", 22° yaw) + dip -> must be rejected!
        app.world_mut()
            .resource_mut::<XrInputSnapshot>()
            .head_world_pose = Transform::from_rotation(Quat::from_euler(
            EulerRot::YXZ,
            22.0_f32.to_radians(),
            26.0_f32.to_radians(),
            0.0,
        ));
        app.update();
        app.world_mut()
            .resource_mut::<XrInputSnapshot>()
            .head_world_pose = Transform::from_rotation(Quat::from_euler(
            EulerRot::YXZ,
            0.0,
            35.0_f32.to_radians(),
            0.0,
        ));
        for _ in 0..10 {
            app.update();
        }
        assert_eq!(
            app.world().resource::<NodComplianceState>().confirmed_count,
            0,
            "Yaw head-shake must not confirm a nod"
        );

        // Next test sustained downward gaze (> 1.4s without returning) -> must be rejected!
        app.world_mut()
            .resource_mut::<XrInputSnapshot>()
            .head_world_pose = Transform::from_rotation(Quat::from_euler(
            EulerRot::YXZ,
            0.0,
            25.0_f32.to_radians(),
            0.0,
        ));
        for _ in 0..16 {
            app.update();
        }
        assert_eq!(
            app.world().resource::<NodComplianceState>().confirmed_count,
            0,
            "Sustained downward gaze must be rejected"
        );

        // Return to +35° baseline and settle cleanly, then perform a crisp 9° nod & rebound!
        app.world_mut()
            .resource_mut::<XrInputSnapshot>()
            .head_world_pose = Transform::from_rotation(Quat::from_euler(
            EulerRot::YXZ,
            0.0,
            35.0_f32.to_radians(),
            0.0,
        ));
        for _ in 0..25 {
            app.update();
        }
        app.world_mut()
            .resource_mut::<XrInputSnapshot>()
            .head_world_pose = Transform::from_rotation(Quat::from_euler(
            EulerRot::YXZ,
            0.0,
            25.0_f32.to_radians(),
            0.0,
        ));
        app.update();
        app.update();
        app.world_mut()
            .resource_mut::<XrInputSnapshot>()
            .head_world_pose = Transform::from_rotation(Quat::from_euler(
            EulerRot::YXZ,
            0.0,
            35.0_f32.to_radians(),
            0.0,
        ));
        app.update();
        {
            let n = app.world().resource::<NodComplianceState>();
            assert_eq!(n.confirmed_count, 1, "Crisp reclined nod must confirm");
            assert!(!n.prompt_visible);
            assert!(n.pending_depth_surge >= NOD_CONFIRM_DEPTH_SURGE - 1e-5);
        }

        // 2. Desktop `[N]` manual fallback confirms immediately on upright app!
        let mut upright = setup_nod_app(NodComplianceMode::Gentle, 0.0);
        upright.world_mut().write_message(NodManualConfirmEvent);
        upright.update();
        assert_eq!(
            upright
                .world()
                .resource::<NodComplianceState>()
                .confirmed_count,
            1
        );

        // 3. EmergencyEjectEvent immediately suppresses active prompt & surge on frame 1!
        upright
            .world_mut()
            .resource_mut::<NodComplianceState>()
            .prompt_visible = true;
        upright.world_mut().write_message(EmergencyEjectEvent);
        upright
            .world_mut()
            .resource_mut::<SafetyConfig>()
            .emergency_triggered = true;
        upright.update();
        let n = upright.world().resource::<NodComplianceState>();
        assert!(!n.active);
        assert!(!n.prompt_visible);
        assert_eq!(n.pending_depth_surge, 0.0);
    }
}
