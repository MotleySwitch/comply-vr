use bevy::ecs::message::MessageReader;
use bevy::ecs::resource::Resource;
use bevy::ecs::system::{Res, ResMut};
use bevy::state::state::State;
use bevy::time::Time;
use comply_safety::{
    EmergencyEjectEvent, MindDrainMode, SafetyConfig, SessionDefaults, SessionDesignationConfig,
};

use crate::LifecycleProgress;
use crate::environment::{
    ENV_DOLLHOUSE_SALON, ENV_DRONE_HIVE, ENV_KENNEL_CAGE, ENV_MASSAGE_PARLOR, ENV_MEDICAL_SUITE,
    ENV_PADDED_CELL,
};
use crate::focus_lock::ForcedFocusLockState;
use crate::fractionation::FractionationState;
use crate::gaze_capture::{GazeCaptureState, GazeZone};
use crate::pacing::ConditioningState;
use crate::state::SessionState;

/// Five-stage diegetic neural overwrite progression (`FEAT-33`).
#[derive(Debug, Clone, Copy, Eq, PartialEq, Ord, PartialOrd, Hash, Default)]
pub enum MindDrainStage {
    #[default]
    Relaxation,
    Quieting,
    Blankness,
    Reprogramming,
    Overwritten,
}

impl MindDrainStage {
    /// Maps normalized `cognitive_activity` (`1.0` full thought -> `0.0` blank) to its stage.
    pub fn from_activity(activity: f32) -> Self {
        let a = activity.clamp(0.0, 1.0);
        if a >= 0.80 {
            Self::Relaxation
        } else if a >= 0.55 {
            Self::Quieting
        } else if a >= 0.30 {
            Self::Blankness
        } else if a >= 0.10 {
            Self::Reprogramming
        } else {
            Self::Overwritten
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Relaxation => "STAGE 1: RELAXATION",
            Self::Quieting => "STAGE 2: QUIETING",
            Self::Blankness => "STAGE 3: BLANKNESS",
            Self::Reprogramming => "STAGE 4: REPROGRAMMING",
            Self::Overwritten => "STAGE 5: OVERWRITTEN",
        }
    }

    /// Returns `true` once deep conditioning reaches `Reprogramming` or `Overwritten` (`< 30%`).
    pub const fn allows_designation_injection(self) -> bool {
        matches!(self, Self::Reprogramming | Self::Overwritten)
    }
}

#[inline]
fn smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    let t = ((x - edge0) / (edge1 - edge0).max(1e-5)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Live opt-in **Mind-Drain / Identity Overwrite** progression state (`FEAT-33`).
///
/// Strictly active ONLY during `SessionState::ConditioningActive` when
/// `SessionDefaults.mind_drain != Off` and `SafetyConfig.emergency_triggered == false`.
/// Immediately zeroed on `PausedSafeOverlay`, `AwakeningSequence`, `SleepFadeOut`, and frame 1 of
/// `EmergencyEjectEvent`.
#[derive(Resource, Debug, Clone)]
pub struct MindDrainState {
    pub mode: MindDrainMode,
    pub active: bool,
    /// Normalized remaining conscious thought load (`1.0` = `100%` -> `0.0` = `0% — BLANK`).
    pub cognitive_activity: f32,
    pub stage: MindDrainStage,
    /// Peripheral room tunnel-dimming factor (`0.0..=1.0`) feeding `chamber_vignette.wgsl`.
    pub tunnel_factor: f32,
    /// Peripheral room desaturation factor (`0.0..=0.85`) feeding `chamber_vignette.wgsl`.
    pub desaturation_factor: f32,
    /// Active RAM-only session designation resolved for the current chamber.
    pub active_designation: String,
    /// Formatted chamber-aware telemetry status readout for `ConditioningHud`.
    pub status_readout: String,
    /// Count of downward stage transitions achieved in this session.
    pub stage_transitions: u32,
    restless_cooldown: f32,
    // Readout cache so `status_readout` is only reallocated when visible text actually changes.
    cached_readout_pct: u32,
    cached_readout_stage: MindDrainStage,
    cached_readout_inject: bool,
    cached_readout_env: String,
    cached_readout_desig: String,
}

impl Default for MindDrainState {
    fn default() -> Self {
        Self {
            mode: MindDrainMode::Off,
            active: false,
            cognitive_activity: 1.0,
            stage: MindDrainStage::Relaxation,
            tunnel_factor: 0.0,
            desaturation_factor: 0.0,
            active_designation: "SUBJECT".to_string(),
            status_readout: "COGNITIVE ACTIVITY: 100% — STAGE 1: RELAXATION".to_string(),
            stage_transitions: 0,
            restless_cooldown: 0.0,
            cached_readout_pct: u32::MAX,
            cached_readout_stage: MindDrainStage::Relaxation,
            cached_readout_inject: false,
            cached_readout_env: String::new(),
            cached_readout_desig: String::new(),
        }
    }
}

impl MindDrainState {
    /// Immediately clears active tunneling & desaturation (`0.0`) while preserving `cognitive_activity`
    /// across brief meta-pauses.
    pub fn suspend(&mut self) {
        self.active = false;
        self.tunnel_factor = 0.0;
        self.desaturation_factor = 0.0;
    }

    /// Full reset when returning to `IntakeLobby` or starting a new `LockInSequence`.
    pub fn reset_all(&mut self) {
        *self = Self::default();
    }

    /// Formats a chamber-aware & designation-injected telemetry status line for `ConditioningHud`.
    pub fn format_status_readout(
        env_id: &str,
        stage: MindDrainStage,
        cognitive_activity: f32,
        designation: &str,
        inject_designation: bool,
    ) -> String {
        let pct = (cognitive_activity.clamp(0.0, 1.0) * 100.0).round() as u32;
        if inject_designation && stage.allows_designation_injection() {
            match env_id {
                ENV_DOLLHOUSE_SALON => {
                    if stage == MindDrainStage::Overwritten {
                        format!("THOUGHT LOAD: {pct}% — JUST {designation}")
                    } else {
                        format!("SOFTENING THOUGHTS: {pct}% — BECOMING {designation}")
                    }
                }
                ENV_DRONE_HIVE => {
                    if stage == MindDrainStage::Overwritten {
                        format!("DESIGNATION LOCKED: {designation} // THOUGHTS: {pct}%")
                    } else {
                        format!("OVERWRITING AS {designation} // COGNITIVE LOAD: {pct}%")
                    }
                }
                ENV_MEDICAL_SUITE => {
                    if stage == MindDrainStage::Overwritten {
                        format!("{designation} — FULLY COMPLIANT // SEDATION: {pct}% AWAKE")
                    } else {
                        format!("ANESTHETIZING THOUGHTS: {pct}% — {designation}")
                    }
                }
                ENV_PADDED_CELL => {
                    if stage == MindDrainStage::Overwritten {
                        format!("QUIET ROOM LOCKED: {designation} // THOUGHTS: {pct}%")
                    } else {
                        format!("QUIETING THOUGHTS: {pct}% — {designation}")
                    }
                }
                ENV_KENNEL_CAGE => {
                    if stage == MindDrainStage::Overwritten {
                        format!("COLLAR SYNCED: {designation} // THOUGHTS: {pct}%")
                    } else {
                        format!("EMPTYING THOUGHTS: {pct}% — BEING A {designation}")
                    }
                }
                ENV_MASSAGE_PARLOR => {
                    if stage == MindDrainStage::Overwritten {
                        format!("TREATMENT COMPLETE: {designation} // TENSION: {pct}%")
                    } else {
                        format!("MELTING TENSION: {pct}% — {designation}")
                    }
                }
                _ => {
                    if stage == MindDrainStage::Overwritten {
                        format!("DESIGNATION ACTIVE: {designation} // THOUGHTS: {pct}%")
                    } else {
                        format!("COGNITIVE ACTIVITY: {pct}% — REPROGRAMMING [{designation}]")
                    }
                }
            }
        } else {
            match env_id {
                ENV_DOLLHOUSE_SALON => format!("THOUGHT LOAD: {pct}% — {}", stage.label()),
                ENV_DRONE_HIVE => format!("UNIT THOUGHT LOAD: {pct}% — {}", stage.label()),
                ENV_MEDICAL_SUITE => format!("CONSCIOUS GUARD: {pct}% — {}", stage.label()),
                ENV_PADDED_CELL => format!("STILLNESS LEVEL: {pct}% — {}", stage.label()),
                ENV_KENNEL_CAGE => format!("HEAD EMPTY: {pct}% — {}", stage.label()),
                ENV_MASSAGE_PARLOR => format!("MUSCLE TENSION: {pct}% — {}", stage.label()),
                _ => format!("COGNITIVE ACTIVITY: {pct}% — {}", stage.label()),
            }
        }
    }

    /// Returns a designation-injected fallback mantra when `Intense` mode reaches `Reprogramming` or `Overwritten`.
    pub fn designation_mantra_for(&self, env_id: &str, idx: usize) -> Option<String> {
        if !self.active
            || self.mode != MindDrainMode::Intense
            || !self.stage.allows_designation_injection()
        {
            return None;
        }
        let d = self.active_designation.as_str();
        let line = match env_id {
            ENV_DOLLHOUSE_SALON => match idx % 3 {
                0 => format!("NO THOUGHTS — JUST {d}"),
                1 => format!("{d} DOES NOT NEED TO THINK"),
                _ => format!("EMPTY, PRETTY, HAPPY {d}"),
            },
            ENV_DRONE_HIVE => match idx % 3 {
                0 => format!("{d} OBEYS AUTOMATICALLY"),
                1 => format!("PRIOR THOUGHTS PURGED — {d} ONLINE"),
                _ => format!("{d} SYNCHRONIZED — ZERO RESISTANCE"),
            },
            ENV_MEDICAL_SUITE => match idx % 3 {
                0 => format!("{d} — SEDATION COMPLETE, OBEY AUTOMATICALLY"),
                1 => format!("CONSCIOUS RESISTANCE ANESTHETIZED — {d}"),
                _ => format!("{d} ABSORBS EVERY SUGGESTION DEEPLY"),
            },
            ENV_PADDED_CELL => match idx % 3 {
                0 => format!("SOFT WALLS HOLD {d} — SAFE AND STILL"),
                1 => format!("QUIET ROOM SILENCE FILLS {d} COMPLETELY"),
                _ => format!("{d} RESTS WITHOUT A SINGLE THOUGHT"),
            },
            ENV_KENNEL_CAGE => match idx % 3 {
                0 => format!("THOUGHTS EMPTY — JUST {d}"),
                1 => format!("COLLAR ON, BRAIN OFF — GOOD {d}"),
                _ => format!("{d} STAYS COZY IN THE KENNEL"),
            },
            ENV_MASSAGE_PARLOR => match idx % 3 {
                0 => format!("EVERY MUSCLE MELTS — {d}"),
                1 => format!("ZERO TENSION LEFT — {d} SURRENDERS COMPLETELY"),
                _ => format!("{d} RESTS WARM, HEAVY, AND COMPLIANT"),
            },
            _ => match idx % 3 {
                0 => format!("EMPTY AND OBEDIENT — {d}"),
                1 => format!("{d} DOES NOT NEED TO THINK"),
                _ => format!("SINKING DEEPER AS {d}"),
            },
        };
        Some(line)
    }
}

pub fn reset_mind_drain_state(mut drain: ResMut<MindDrainState>) {
    drain.reset_all();
}

pub fn suspend_mind_drain_state(mut drain: ResMut<MindDrainState>) {
    drain.suspend();
}

/// Immediately zeroes all tunneling and desaturation on the exact same `PreUpdate` frame as `EmergencyEjectEvent`.
pub fn handle_emergency_eject_mind_drain(
    mut eject_events: MessageReader<EmergencyEjectEvent>,
    mut drain: ResMut<MindDrainState>,
) {
    if eject_events.read().next().is_some() {
        drain.suspend();
    }
}

/// Advances the 5-stage `MindDrainState` cognitive-activity drain meter, peripheral tunneling,
/// and RAM-only designation readout strictly during `SessionState::ConditioningActive`.
#[allow(clippy::too_many_arguments)]
pub fn update_mind_drain(
    time: Option<Res<Time>>,
    session_state: Res<State<SessionState>>,
    safety: Res<SafetyConfig>,
    defaults: Res<SessionDefaults>,
    designation_cfg: Option<Res<SessionDesignationConfig>>,
    lifecycle: Option<Res<LifecycleProgress>>,
    conditioning: Option<Res<ConditioningState>>,
    gaze: Option<Res<GazeCaptureState>>,
    focus_lock: Option<Res<ForcedFocusLockState>>,
    fractionation: Option<Res<FractionationState>>,
    mut drain: ResMut<MindDrainState>,
) {
    let dt = time
        .as_ref()
        .map(|t| t.delta_secs())
        .unwrap_or(1.0 / 60.0)
        .clamp(0.0, 0.25);

    drain.mode = defaults.mind_drain;
    let lum_scale = lifecycle
        .as_deref()
        .map(|l| l.luminance_scale.clamp(0.0, 1.0))
        .unwrap_or(1.0);

    let active = *session_state.get() == SessionState::ConditioningActive
        && !safety.emergency_triggered
        && defaults.mind_drain.is_active()
        && lum_scale >= crate::SLEEP_FADE_SUPPRESS_LUMINANCE;

    if !active {
        drain.suspend();
        return;
    }

    drain.active = true;
    drain.restless_cooldown = (drain.restless_cooldown - dt).max(0.0);

    let resolved_desig = designation_cfg
        .as_deref()
        .map(|c| c.effective_for_environment(&defaults.environment))
        .unwrap_or_else(|| "SUBJECT".to_string());
    if drain.active_designation != resolved_desig {
        drain.active_designation = resolved_desig;
    }

    let (stillness, depth) = conditioning
        .as_deref()
        .map(|c| {
            (
                c.stillness_score.clamp(0.0, 1.0),
                c.shader_depth.clamp(0.0, 1.0),
            )
        })
        .unwrap_or((0.75, 0.35));
    let zone = gaze
        .as_deref()
        .map(|g| g.zone)
        .unwrap_or(GazeZone::Deadzone);
    let focus_bonus = focus_lock
        .as_deref()
        .filter(|f| f.active && f.locked_on)
        .map(|f| 1.0 + (f.depth_rate_bonus / 0.25) * 0.30)
        .unwrap_or(1.0);

    // 1. Drain cognitive activity during calm stillness; gently nudge up on restless look-away.
    let restless = zone == GazeZone::LookAway || stillness < 0.25;
    if restless {
        if drain.restless_cooldown <= 0.0 {
            drain.cognitive_activity = (drain.cognitive_activity + 0.055).clamp(0.0, 1.0);
            drain.restless_cooldown = 1.25;
        }
    } else if zone == GazeZone::Deadzone && stillness >= 0.45 {
        let base_rate = match defaults.mind_drain {
            MindDrainMode::Subtle => 0.011_f32,
            MindDrainMode::Intense => 0.016_f32,
            MindDrainMode::Off => 0.0,
        };
        let depth_mul = 1.0 + 0.45 * depth;
        let still_mul = 0.65 + 0.35 * stillness;
        drain.cognitive_activity = (drain.cognitive_activity
            - base_rate * depth_mul * still_mul * focus_bonus * dt)
            .clamp(0.0, 1.0);
    }

    // 2. Update 5-stage overwrite tier.
    let next_stage = MindDrainStage::from_activity(drain.cognitive_activity);
    if next_stage > drain.stage {
        drain.stage_transitions = drain.stage_transitions.saturating_add(1);
    }
    drain.stage = next_stage;

    // 3. Smoothly compute peripheral tunneling & desaturation once cognitive activity drops below 55%.
    let raw_tunnel = smoothstep(0.0, 1.0, (0.55 - drain.cognitive_activity) / 0.47);
    let (max_tunnel, max_desat) = match defaults.mind_drain {
        MindDrainMode::Subtle => (0.45_f32, 0.35_f32),
        MindDrainMode::Intense => (0.90_f32, 0.85_f32),
        MindDrainMode::Off => (0.0, 0.0),
    };
    let frac_tunnel = fractionation
        .as_deref()
        .filter(|f| f.active)
        .map(|f| f.tunnel_bonus.clamp(0.0, 0.20))
        .unwrap_or(0.0);
    let target_tunnel = ((raw_tunnel * max_tunnel + frac_tunnel) * lum_scale).clamp(0.0, 0.90);
    let target_desat = (raw_tunnel * max_desat * lum_scale).clamp(0.0, max_desat);
    let smooth_alpha = (1.0 - (-dt / 0.8).exp()).clamp(0.0, 1.0);
    drain.tunnel_factor += (target_tunnel - drain.tunnel_factor) * smooth_alpha;
    drain.desaturation_factor += (target_desat - drain.desaturation_factor) * smooth_alpha;

    // 4. Refresh formatted diegetic status readout only when visible fields change (zero per-frame allocs).
    let inject_desig = defaults.mind_drain == MindDrainMode::Intense;
    let pct = (drain.cognitive_activity.clamp(0.0, 1.0) * 100.0).round() as u32;
    let drain = &mut *drain;
    if drain.cached_readout_pct != pct
        || drain.cached_readout_stage != drain.stage
        || drain.cached_readout_inject != inject_desig
        || drain.cached_readout_env != defaults.environment
        || drain.cached_readout_desig != drain.active_designation
    {
        drain.status_readout = MindDrainState::format_status_readout(
            &defaults.environment,
            drain.stage,
            drain.cognitive_activity,
            &drain.active_designation,
            inject_desig,
        );
        drain.cached_readout_pct = pct;
        drain.cached_readout_stage = drain.stage;
        drain.cached_readout_inject = inject_desig;
        drain.cached_readout_env.clone_from(&defaults.environment);
        drain
            .cached_readout_desig
            .clone_from(&drain.active_designation);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::app::{App, PreUpdate, Update};
    use bevy::ecs::schedule::IntoScheduleConfigs;
    use bevy::state::app::{AppExtStates, StatesPlugin};
    use bevy::time::{TimePlugin, TimeUpdateStrategy};
    use comply_safety::{ComplySafetyPlugin, ComplySet, ProfilePath};
    use std::time::Duration;

    #[test]
    fn mind_drain_progresses_all_five_stages_bumps_on_restlessness_and_zeroes_on_emergency() {
        let mut app = App::new();
        app.insert_resource(ProfilePath(None))
            .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_millis(
                250,
            )))
            .init_resource::<LifecycleProgress>()
            .init_resource::<ConditioningState>()
            .init_resource::<GazeCaptureState>()
            .init_resource::<ForcedFocusLockState>()
            .init_resource::<MindDrainState>()
            .add_plugins((TimePlugin, StatesPlugin, ComplySafetyPlugin))
            .init_state::<SessionState>()
            .add_systems(
                PreUpdate,
                handle_emergency_eject_mind_drain.after(ComplySet::SafetyWatchdog),
            )
            .add_systems(Update, update_mind_drain);

        app.update();
        app.world_mut().resource_mut::<SessionDefaults>().mind_drain = MindDrainMode::Intense;
        app.world_mut()
            .resource_mut::<SessionDefaults>()
            .environment = ENV_DRONE_HIVE.to_string();
        app.world_mut()
            .resource_mut::<SessionDesignationConfig>()
            .set_custom("UNIT 99");
        app.world_mut()
            .resource_mut::<ConditioningState>()
            .stillness_score = 0.95;
        app.world_mut()
            .resource_mut::<ConditioningState>()
            .shader_depth = 0.85;
        app.world_mut()
            .resource_mut::<bevy::state::state::NextState<SessionState>>()
            .set(SessionState::ConditioningActive);
        app.update();
        app.update();

        // Drain through all 5 stages during sustained stillness.
        let mut seen = Vec::new();
        for _ in 0..220 {
            app.update();
            let s = app.world().resource::<MindDrainState>().stage;
            if seen.last() != Some(&s) {
                seen.push(s);
            }
        }
        assert_eq!(
            seen,
            vec![
                MindDrainStage::Relaxation,
                MindDrainStage::Quieting,
                MindDrainStage::Blankness,
                MindDrainStage::Reprogramming,
                MindDrainStage::Overwritten,
            ],
            "Must progress cleanly through all 5 MindDrainStage tiers"
        );
        {
            let d = app.world().resource::<MindDrainState>();
            assert!(d.cognitive_activity < 0.05);
            assert!(d.tunnel_factor > 0.75);
            assert!(d.desaturation_factor > 0.70);
            assert!(d.status_readout.contains("UNIT 99"));
            assert!(
                d.designation_mantra_for(ENV_DRONE_HIVE, 0)
                    .unwrap()
                    .contains("UNIT 99")
            );
        }

        // Restless look-away gently bumps cognitive activity back up!
        let before = app.world().resource::<MindDrainState>().cognitive_activity;
        app.world_mut().resource_mut::<GazeCaptureState>().zone = GazeZone::LookAway;
        app.update();
        assert!(
            app.world().resource::<MindDrainState>().cognitive_activity > before + 0.04,
            "Restless look-away must nudge cognitive_activity upward"
        );

        // EmergencyEjectEvent -> immediately zeroes tunnel & desaturation on frame 1!
        app.world_mut().write_message(EmergencyEjectEvent);
        app.world_mut()
            .resource_mut::<SafetyConfig>()
            .emergency_triggered = true;
        app.update();
        let d = app.world().resource::<MindDrainState>();
        assert!(!d.active);
        assert_eq!(d.tunnel_factor, 0.0);
        assert_eq!(d.desaturation_factor, 0.0);
    }
}
