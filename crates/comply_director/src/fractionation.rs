use std::f32::consts::PI;

use bevy::ecs::message::{Message, MessageReader, MessageWriter};
use bevy::ecs::resource::Resource;
use bevy::ecs::system::{Res, ResMut};
use bevy::state::state::State;
use bevy::time::Time;
use comply_safety::{EmergencyEjectEvent, FractionationMode, SafetyConfig, SessionDefaults};

use crate::LifecycleProgress;
use crate::state::SessionState;

/// Escalating depth-floor step gained on each completed fractionation drop (`+8%` per cycle).
pub const FRACTIONATION_DEPTH_FLOOR_STEP: f32 = 0.08;

/// Hard ceiling on the escalating fractionation depth floor (`85%`).
pub const FRACTIONATION_MAX_DEPTH_FLOOR: f32 = 0.85;

/// Maximum outward focal relaxation during `Surfacing` (`+12 cm`).
pub const FRACTIONATION_MAX_OUTWARD_PULL_M: f32 = 0.12;

/// Maximum inward focal draw during `DropTransition` / `DeepFlood` (`-14 cm`).
pub const FRACTIONATION_MAX_INWARD_PULL_M: f32 = -0.14;

/// Four smooth phases of an escalating hypnotic fractionation macro-cycle (`FEAT-34`).
#[derive(Debug, Clone, Copy, Eq, PartialEq, Hash, Default)]
pub enum FractionationPhase {
    /// Steady deep conditioning riding the escalating depth floor.
    #[default]
    Cruise,
    /// Brief gentle pull-up (`8–10s`): slightly brighter lights, slower spiral, relaxed focal distance.
    Surfacing,
    /// Smooth PSE-safe plunge (`2.6–3.5s`) into a synchronized sub-bass, focal-pull, and haptic drop.
    DropTransition,
    /// Elevated deep-flood window (`20–22s`) locking in the newly raised depth floor before easing to `Cruise`.
    DeepFlood,
}

impl FractionationPhase {
    pub const fn label(self) -> &'static str {
        match self {
            Self::Cruise => "CRUISE",
            Self::Surfacing => "SURFACING",
            Self::DropTransition => "DROP",
            Self::DeepFlood => "DEEP FLOOD",
        }
    }
}

/// Emitted on the exact frame `FractionationPhase::Surfacing` plunges into `DropTransition`,
/// synchronizing the warm sub-bass SFX dive (`comply_dsp`) and rolling haptic drop wave (`comply_haptics`).
#[derive(Message, Debug, Clone, Copy, PartialEq)]
pub struct FractionationDropEvent {
    pub cycle_index: u32,
    pub depth_floor_bonus: f32,
}

#[inline]
fn smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    let t = ((x - edge0) / (edge1 - edge0).max(1e-5)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

#[inline]
fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t.clamp(0.0, 1.0)
}

/// Live opt-in **Fractionation Engine** macro-cycle state (`FEAT-34`).
///
/// Strictly active ONLY during `SessionState::ConditioningActive` when
/// `SessionDefaults.fractionation != Off`, `SafetyConfig.emergency_triggered == false`,
/// and `LifecycleProgress.luminance_scale >= 0.85` (automatically suppressed during `SleepFadeOut`
/// pre-end fades so sleep sessions never wake the user).
#[derive(Resource, Debug, Clone)]
pub struct FractionationState {
    pub mode: FractionationMode,
    pub active: bool,
    pub phase: FractionationPhase,
    pub phase_elapsed_secs: f32,
    pub phase_duration_secs: f32,
    pub completed_cycles: u32,
    /// Escalating depth floor (`0.0..=0.85`, `+0.08` per drop) applied to `ConditioningState`.
    pub depth_floor_bonus: f32,
    /// Temporary chamber key-light lift (`0.0..=0.40`) during `Surfacing`.
    pub lighting_lift: f32,
    /// Smooth visualizer velocity multiplier (`0.45..=1.32`).
    pub visualizer_velocity_mul: f32,
    /// Focal convergence offset in meters (`-0.14..=+0.12`, always clamped by downstream min/max).
    pub focal_pull_offset_m: f32,
    /// Aux entrainment bed presence multiplier (`0.60..=1.18`).
    pub audio_presence_mul: f32,
    /// Additional peripheral tunneling boost (`0.0..=0.18`) during `DeepFlood`.
    pub tunnel_bonus: f32,
}

impl Default for FractionationState {
    fn default() -> Self {
        Self {
            mode: FractionationMode::Off,
            active: false,
            phase: FractionationPhase::Cruise,
            phase_elapsed_secs: 0.0,
            phase_duration_secs: 90.0,
            completed_cycles: 0,
            depth_floor_bonus: 0.0,
            lighting_lift: 0.0,
            visualizer_velocity_mul: 1.0,
            focal_pull_offset_m: 0.0,
            audio_presence_mul: 1.0,
            tunnel_bonus: 0.0,
        }
    }
}

impl FractionationState {
    /// Immediately clears all active visual/audio/focal modifiers to neutral (`PausedSafeOverlay`,
    /// `AwakeningSequence`, `SleepFadeOut`, `EmergencyEjectEvent`).
    pub fn suspend(&mut self) {
        self.active = false;
        self.lighting_lift = 0.0;
        self.visualizer_velocity_mul = 1.0;
        self.focal_pull_offset_m = 0.0;
        self.audio_presence_mul = 1.0;
        self.tunnel_bonus = 0.0;
    }

    /// Full reset when returning to `IntakeLobby` or beginning a fresh `LockInSequence`.
    pub fn reset_all(&mut self) {
        *self = Self::default();
    }

    /// Returns phase duration (seconds) for `(mode, phase, completed_cycles)`.
    pub fn phase_duration(mode: FractionationMode, phase: FractionationPhase, cycles: u32) -> f32 {
        match (mode, phase) {
            (FractionationMode::Off, _) => 120.0,
            (FractionationMode::Gentle, FractionationPhase::Cruise) => {
                if cycles == 0 {
                    90.0
                } else {
                    260.0
                }
            }
            (FractionationMode::Gentle, FractionationPhase::Surfacing) => 10.0,
            (FractionationMode::Gentle, FractionationPhase::DropTransition) => 3.5,
            (FractionationMode::Gentle, FractionationPhase::DeepFlood) => 20.0,
            (FractionationMode::Intense, FractionationPhase::Cruise) => {
                if cycles == 0 {
                    55.0
                } else {
                    148.0
                }
            }
            (FractionationMode::Intense, FractionationPhase::Surfacing) => 8.0,
            (FractionationMode::Intense, FractionationPhase::DropTransition) => 2.6,
            (FractionationMode::Intense, FractionationPhase::DeepFlood) => 22.0,
        }
    }
}

pub fn reset_fractionation_state(mut frac: ResMut<FractionationState>) {
    frac.reset_all();
}

pub fn suspend_fractionation_state(mut frac: ResMut<FractionationState>) {
    frac.suspend();
}

/// Immediately zeroes all fractionation modifiers on the exact same `PreUpdate` frame as `EmergencyEjectEvent`.
pub fn handle_emergency_eject_fractionation(
    mut eject_events: MessageReader<EmergencyEjectEvent>,
    mut frac: ResMut<FractionationState>,
) {
    if eject_events.read().next().is_some() {
        frac.suspend();
    }
}

/// Advances the 4-phase Fractionation macro-cycle strictly during non-sleep `ConditioningActive`.
pub fn update_fractionation_engine(
    time: Option<Res<Time>>,
    session_state: Res<State<SessionState>>,
    safety: Res<SafetyConfig>,
    defaults: Res<SessionDefaults>,
    lifecycle: Option<Res<LifecycleProgress>>,
    mut drop_writer: Option<MessageWriter<FractionationDropEvent>>,
    mut frac: ResMut<FractionationState>,
) {
    let dt = time
        .as_ref()
        .map(|t| t.delta_secs())
        .unwrap_or(1.0 / 60.0)
        .clamp(0.0, 0.25);

    let prev_mode = frac.mode;
    frac.mode = defaults.fractionation;
    let lum_scale = lifecycle
        .as_deref()
        .map(|l| l.luminance_scale.clamp(0.0, 1.0))
        .unwrap_or(1.0);

    // Suppress pull-ups/drops cleanly during SleepFade pre-end fades (`lum_scale < 0.85`).
    let active = *session_state.get() == SessionState::ConditioningActive
        && !safety.emergency_triggered
        && defaults.fractionation.is_active()
        && lum_scale >= crate::SLEEP_FADE_SUPPRESS_LUMINANCE;

    if !active {
        frac.suspend();
        return;
    }

    if !frac.active || prev_mode != defaults.fractionation {
        frac.phase_duration_secs = FractionationState::phase_duration(
            defaults.fractionation,
            frac.phase,
            frac.completed_cycles,
        );
    }
    frac.active = true;
    frac.phase_elapsed_secs += dt;

    // Advance phase transitions cleanly when elapsed exceeds current phase duration.
    if frac.phase_elapsed_secs >= frac.phase_duration_secs.max(0.5) {
        frac.phase_elapsed_secs = 0.0;
        frac.phase = match frac.phase {
            FractionationPhase::Cruise => FractionationPhase::Surfacing,
            FractionationPhase::Surfacing => {
                frac.completed_cycles = frac.completed_cycles.saturating_add(1);
                frac.depth_floor_bonus = (frac.depth_floor_bonus + FRACTIONATION_DEPTH_FLOOR_STEP)
                    .clamp(0.0, FRACTIONATION_MAX_DEPTH_FLOOR);
                if let Some(writer) = drop_writer.as_mut() {
                    writer.write(FractionationDropEvent {
                        cycle_index: frac.completed_cycles,
                        depth_floor_bonus: frac.depth_floor_bonus,
                    });
                }
                FractionationPhase::DropTransition
            }
            FractionationPhase::DropTransition => FractionationPhase::DeepFlood,
            FractionationPhase::DeepFlood => FractionationPhase::Cruise,
        };
        frac.phase_duration_secs = FractionationState::phase_duration(
            defaults.fractionation,
            frac.phase,
            frac.completed_cycles,
        );
    }

    let u = (frac.phase_elapsed_secs / frac.phase_duration_secs.max(0.5)).clamp(0.0, 1.0);
    let (peak_lift, peak_vel, inward_pull, peak_tunnel) = match defaults.fractionation {
        FractionationMode::Intense => (
            0.40_f32,
            1.32_f32,
            FRACTIONATION_MAX_INWARD_PULL_M,
            0.18_f32,
        ),
        FractionationMode::Gentle => (0.25_f32, 1.20_f32, -0.10_f32, 0.10_f32),
        FractionationMode::Off => (0.0, 1.0, 0.0, 0.0),
    };

    let (target_lift, target_vel, target_pull, target_audio, target_tunnel) = match frac.phase {
        FractionationPhase::Cruise => (0.0, 1.0, 0.0, 1.0, 0.0),
        FractionationPhase::Surfacing => {
            // Smooth cosine pull-up (zero harsh transitions).
            let ease = 0.5 - 0.5 * (PI * u).cos();
            (
                peak_lift * ease,
                lerp(1.0, 0.45, ease),
                lerp(0.0, FRACTIONATION_MAX_OUTWARD_PULL_M, ease),
                lerp(1.0, 0.60, ease),
                0.0,
            )
        }
        FractionationPhase::DropTransition => {
            // Smooth PSE-safe plunge from surface peak into deep flood.
            let ease = smoothstep(0.0, 1.0, u);
            (
                lerp(peak_lift, 0.0, ease),
                lerp(0.45, peak_vel, ease),
                lerp(FRACTIONATION_MAX_OUTWARD_PULL_M, inward_pull, ease),
                lerp(0.60, 1.18, ease),
                lerp(0.0, peak_tunnel, ease),
            )
        }
        FractionationPhase::DeepFlood => {
            // Hold peak flood for first 60%, then smoothly settle toward Cruise baseline while retaining depth_floor_bonus.
            let settle = smoothstep(0.60, 1.0, u);
            (
                0.0,
                lerp(peak_vel, 1.0, settle),
                lerp(inward_pull, 0.0, settle),
                lerp(1.18, 1.0, settle),
                lerp(peak_tunnel, 0.0, settle),
            )
        }
    };

    // Smoothly slew all modifiers (`tau = 0.16s`) so resuming from Pause mid-Surfacing or
    // mid-DeepFlood blends seamlessly without snapping lights or focal distance on frame 1.
    let slew = (1.0 - (-dt / 0.16).exp()).clamp(0.0, 1.0);
    frac.lighting_lift += (target_lift - frac.lighting_lift) * slew;
    frac.visualizer_velocity_mul += (target_vel - frac.visualizer_velocity_mul) * slew;
    frac.focal_pull_offset_m += (target_pull - frac.focal_pull_offset_m) * slew;
    frac.audio_presence_mul += (target_audio - frac.audio_presence_mul) * slew;
    frac.tunnel_bonus += (target_tunnel - frac.tunnel_bonus) * slew;
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::app::{App, PreUpdate, Update};
    use bevy::ecs::message::Messages;
    use bevy::ecs::schedule::IntoScheduleConfigs;
    use bevy::state::app::{AppExtStates, StatesPlugin};
    use bevy::time::{TimePlugin, TimeUpdateStrategy};
    use comply_safety::{ComplySafetyPlugin, ComplySet, ProfilePath};
    use std::time::Duration;

    #[test]
    fn fractionation_cycles_all_four_phases_escalates_floor_and_suppresses_on_sleep_or_emergency() {
        let mut app = App::new();
        app.insert_resource(ProfilePath(None))
            .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_millis(
                250,
            )))
            .init_resource::<LifecycleProgress>()
            .init_resource::<FractionationState>()
            .add_message::<FractionationDropEvent>()
            .add_plugins((TimePlugin, StatesPlugin, ComplySafetyPlugin))
            .init_state::<SessionState>()
            .add_systems(
                PreUpdate,
                handle_emergency_eject_fractionation.after(ComplySet::SafetyWatchdog),
            )
            .add_systems(Update, update_fractionation_engine);

        app.update();
        app.world_mut()
            .resource_mut::<SessionDefaults>()
            .fractionation = FractionationMode::Intense;
        app.world_mut()
            .resource_mut::<bevy::state::state::NextState<SessionState>>()
            .set(SessionState::ConditioningActive);
        app.update();
        app.update();

        // Advance through Cruise (55s) -> Surfacing (8s) -> DropTransition (2.6s) -> DeepFlood (22s) -> Cruise!
        let mut seen = Vec::new();
        let mut saw_surface_lift = false;
        let mut saw_inward_pull = false;
        for _ in 0..380 {
            app.update();
            let f = app.world().resource::<FractionationState>();
            if seen.last() != Some(&f.phase) {
                seen.push(f.phase);
            }
            if f.phase == FractionationPhase::Surfacing && f.lighting_lift > 0.20 {
                saw_surface_lift = true;
            }
            if f.phase == FractionationPhase::DeepFlood && f.focal_pull_offset_m < -0.10 {
                saw_inward_pull = true;
            }
            assert!(
                f.focal_pull_offset_m >= FRACTIONATION_MAX_INWARD_PULL_M - 1e-4
                    && f.focal_pull_offset_m <= FRACTIONATION_MAX_OUTWARD_PULL_M + 1e-4
            );
            assert!(f.depth_floor_bonus <= FRACTIONATION_MAX_DEPTH_FLOOR + 1e-5);
        }

        assert_eq!(
            seen,
            vec![
                FractionationPhase::Cruise,
                FractionationPhase::Surfacing,
                FractionationPhase::DropTransition,
                FractionationPhase::DeepFlood,
                FractionationPhase::Cruise,
            ]
        );
        assert!(
            saw_surface_lift,
            "Surfacing must smoothly lift chamber lighting"
        );
        assert!(
            saw_inward_pull,
            "Drop/DeepFlood must draw focal convergence inward"
        );
        {
            let f = app.world().resource::<FractionationState>();
            assert_eq!(f.completed_cycles, 1);
            assert!((f.depth_floor_bonus - FRACTIONATION_DEPTH_FLOOR_STEP).abs() < 1e-4);
        }

        // SleepFadeOut pre-end fade (`luminance_scale < 0.85`) suppresses pull-ups & zeroes modifiers!
        app.world_mut()
            .resource_mut::<LifecycleProgress>()
            .luminance_scale = 0.70;
        app.update();
        assert!(!app.world().resource::<FractionationState>().active);
        assert_eq!(
            app.world().resource::<FractionationState>().lighting_lift,
            0.0
        );
        assert_eq!(
            app.world()
                .resource::<FractionationState>()
                .focal_pull_offset_m,
            0.0
        );

        // Restore luminance, enter Surfacing, then trigger EmergencyEjectEvent -> 0ms frame-1 zero!
        app.world_mut()
            .resource_mut::<LifecycleProgress>()
            .luminance_scale = 1.0;
        {
            let mut f = app.world_mut().resource_mut::<FractionationState>();
            f.phase = FractionationPhase::Surfacing;
            f.phase_elapsed_secs = 4.0;
            f.phase_duration_secs = 8.0;
        }
        app.update();
        assert!(app.world().resource::<FractionationState>().lighting_lift > 0.15);

        app.world_mut().write_message(EmergencyEjectEvent);
        app.world_mut()
            .resource_mut::<SafetyConfig>()
            .emergency_triggered = true;
        app.update();
        let f = app.world().resource::<FractionationState>();
        assert!(!f.active);
        assert_eq!(f.lighting_lift, 0.0);
        assert_eq!(f.visualizer_velocity_mul, 1.0);
        assert_eq!(f.focal_pull_offset_m, 0.0);
        assert_eq!(
            app.world()
                .resource::<Messages<FractionationDropEvent>>()
                .len(),
            0
        );
    }
}
