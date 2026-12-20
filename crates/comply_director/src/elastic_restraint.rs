use bevy::ecs::message::{MessageReader, MessageWriter};
use bevy::ecs::resource::Resource;
use bevy::ecs::system::{Res, ResMut};
use bevy::math::Vec3;
use bevy::state::state::State;
use bevy::time::Time;
use comply_dsp::{ChamberSfxEvent, ChamberSfxKind};
use comply_safety::{ComfortConfig, ConditioningMode, SafetyConfig, SessionDefaults};
use comply_xr::{
    CalibratePostureEvent, DEFAULT_RESTRAINT_MAX_STRETCH_M, HandSide, RESTRAINT_REST_DEADZONE_M,
    XrInputSnapshot, compute_elastic_restraint_tension,
};

use crate::state::SessionState;
use crate::{LifecycleProgress, SLEEP_FADE_SUPPRESS_LUMINANCE};

/// Minimum cooldown (seconds) between subtle passive elastic stretch creak SFX cues.
pub const ELASTIC_STRETCH_SFX_COOLDOWN_SECS: f32 = 0.90;

/// Per-hand continuous elastic restraint state in `RigRoot`-local coordinates (`FEAT-39` / `FEAT-40`).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct ElasticHandState {
    /// Captured comfortable resting hand pose in `RigRoot`-local space.
    pub rest_local_pos: Option<Vec3>,
    /// Whether this controller is currently tracked.
    pub tracked: bool,
    /// Current 3D Euclidean distance (meters) from `rest_local_pos`.
    pub distance_m: f32,
    /// Normalized Hooke-inspired elastic tension (`0.0` at rest/deadzone -> `1.0` at full stretch).
    pub normalized_tension: f32,
    /// Unit vector in `RigRoot`-local space pointing from the hand back toward `rest_local_pos`.
    pub pull_back_dir_local: Vec3,
    /// Outward stretch velocity in meters/second (positive while pulling away from rest).
    pub pull_velocity_m_s: f32,
    prev_distance_m: f32,
    strain_sfx_cooldown_secs: f32,
}

impl ElasticHandState {
    pub fn suspend(&mut self) {
        self.distance_m = 0.0;
        self.normalized_tension = 0.0;
        self.pull_back_dir_local = Vec3::ZERO;
        self.pull_velocity_m_s = 0.0;
        self.prev_distance_m = 0.0;
    }

    pub fn reset(&mut self) {
        *self = Self::default();
    }
}

/// Live continuous elastic wrist-restraint tension state shared across visuals (`FEAT-39`),
/// distance-proportional controller haptics (`FEAT-40`), and `ActiveResistance` (`FEAT-17`).
///
/// Active during `SessionState::ConditioningActive` in both `PassiveSurrender` and `ActiveResistance`,
/// and strictly zeroed on Pause, Awakening, Sleep Fade (`luminance_scale < 0.85`), and `0ms` Safeword eject.
#[derive(Resource, Debug, Clone, Copy, PartialEq, Default)]
pub struct ElasticRestraintState {
    pub active: bool,
    pub left: ElasticHandState,
    pub right: ElasticHandState,
}

impl ElasticRestraintState {
    pub fn hand(&self, side: HandSide) -> &ElasticHandState {
        match side {
            HandSide::Left => &self.left,
            HandSide::Right => &self.right,
        }
    }

    pub fn hand_mut(&mut self, side: HandSide) -> &mut ElasticHandState {
        match side {
            HandSide::Left => &mut self.left,
            HandSide::Right => &mut self.right,
        }
    }

    /// Suspends live tension immediately while preserving captured rest positions across pause/resume.
    pub fn suspend(&mut self) {
        self.active = false;
        self.left.suspend();
        self.right.suspend();
    }

    /// Full reset on new session, lobby return, or emergency eject.
    pub fn reset(&mut self) {
        *self = Self::default();
    }
}

pub fn reset_elastic_restraint_state(mut state: ResMut<ElasticRestraintState>) {
    state.reset();
}

pub fn suspend_elastic_restraint_state(mut state: ResMut<ElasticRestraintState>) {
    state.suspend();
}

pub fn handle_emergency_eject_elastic_restraint(
    mut eject_events: MessageReader<comply_safety::EmergencyEjectEvent>,
    mut state: ResMut<ElasticRestraintState>,
) {
    if eject_events.read().next().is_some() {
        state.reset();
    }
}

/// Captures comfortable per-hand rest positions upon entering `ConditioningActive`
/// (preserving existing rest positions across `PausedSafeOverlay -> ConditioningActive`).
pub fn capture_elastic_restraint_rest_positions(
    snapshot: Option<Res<XrInputSnapshot>>,
    mut state: ResMut<ElasticRestraintState>,
) {
    let Some(snap) = snapshot.as_deref() else {
        return;
    };
    if state.left.rest_local_pos.is_none() && snap.left.tracked {
        state.left.rest_local_pos = Some(snap.left.local_pose.translation);
    }
    if state.right.rest_local_pos.is_none() && snap.right.tracked {
        state.right.rest_local_pos = Some(snap.right.local_pose.translation);
    }
}

/// Updates continuous per-hand elastic restraint stretch, tension, and velocity every frame in
/// `ComplySet::DirectorLogic`.
#[allow(clippy::too_many_arguments)]
pub fn update_elastic_restraint_state(
    time: Option<Res<Time>>,
    state: Res<State<SessionState>>,
    safety: Option<Res<SafetyConfig>>,
    comfort: Option<Res<ComfortConfig>>,
    defaults: Option<Res<SessionDefaults>>,
    lifecycle: Option<Res<LifecycleProgress>>,
    snapshot: Option<Res<XrInputSnapshot>>,
    mut calibrate_events: Option<MessageReader<CalibratePostureEvent>>,
    mut elastic: ResMut<ElasticRestraintState>,
    mut sfx_writer: Option<MessageWriter<ChamberSfxEvent>>,
) {
    let dt = time
        .map(|t| t.delta_secs())
        .unwrap_or(1.0 / 90.0)
        .clamp(1e-4, 0.25);

    let recalibrated = calibrate_events
        .as_mut()
        .is_some_and(|reader| reader.read().next().is_some());

    let emergency = safety.as_deref().is_some_and(|s| s.emergency_triggered);
    let lum_scale = lifecycle
        .as_deref()
        .map(|l| l.luminance_scale.clamp(0.0, 1.0))
        .unwrap_or(1.0);
    let is_active = *state.get() == SessionState::ConditioningActive
        && !emergency
        && lum_scale >= SLEEP_FADE_SUPPRESS_LUMINANCE;

    if !is_active {
        if elastic.active
            || elastic.left.normalized_tension > 0.0
            || elastic.right.normalized_tension > 0.0
        {
            elastic.suspend();
        }
        return;
    }

    elastic.active = true;

    let Some(snap) = snapshot.as_deref() else {
        elastic.left.suspend();
        elastic.right.suspend();
        return;
    };

    let max_stretch_m = comfort
        .as_deref()
        .map(|c| c.restraint_max_stretch_m)
        .unwrap_or(DEFAULT_RESTRAINT_MAX_STRETCH_M);
    let active_resistance_mode = defaults
        .as_deref()
        .is_some_and(|d| d.conditioning_mode == ConditioningMode::ActiveResistance);

    for (side, ctrl, pan) in [
        (HandSide::Left, snap.left, -0.62_f32),
        (HandSide::Right, snap.right, 0.62_f32),
    ] {
        let hand = elastic.hand_mut(side);
        hand.strain_sfx_cooldown_secs = (hand.strain_sfx_cooldown_secs - dt).max(0.0);
        hand.tracked = ctrl.tracked;

        if !ctrl.tracked {
            hand.rest_local_pos = None;
            hand.suspend();
            continue;
        }

        let pos = ctrl.local_pose.translation;
        if recalibrated || hand.rest_local_pos.is_none() {
            hand.rest_local_pos = Some(pos);
            hand.suspend();
            continue;
        }

        let rest_pos = hand.rest_local_pos.unwrap_or(pos);
        let (dist, tension, pull_dir) = compute_elastic_restraint_tension(
            pos,
            rest_pos,
            RESTRAINT_REST_DEADZONE_M,
            max_stretch_m,
        );
        let vel = (dist - hand.prev_distance_m) / dt;
        hand.prev_distance_m = dist;
        hand.distance_m = dist;
        hand.normalized_tension = tension;
        hand.pull_back_dir_local = pull_dir;
        hand.pull_velocity_m_s = vel;

        // In PassiveSurrender, emit subtle elastic stretch creak on brisk outward pull.
        // (In ActiveResistance, `update_active_resistance` manages strain SFX + denial surge.)
        if !active_resistance_mode
            && tension > 0.45
            && vel > 0.15
            && hand.strain_sfx_cooldown_secs <= 0.0
            && let Some(writer) = sfx_writer.as_mut()
        {
            hand.strain_sfx_cooldown_secs = ELASTIC_STRETCH_SFX_COOLDOWN_SECS;
            writer.write(ChamberSfxEvent::new(ChamberSfxKind::RestraintStrain {
                pan,
                tension: tension * 0.72,
            }));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ComplyDirectorPlugin;
    use bevy::app::App;
    use bevy::state::app::StatesPlugin;
    use bevy::state::state::NextState;
    use bevy::time::{TimePlugin, TimeUpdateStrategy};
    use comply_media::{MediaPlaybackEndedEvent, MediaTransportCommand};
    use comply_safety::{ComplySafetyPlugin, EmergencyEjectEvent, ProfilePath};
    use std::time::Duration;

    fn elastic_test_app() -> App {
        let mut app = App::new();
        app.insert_resource(ProfilePath(None))
            .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_millis(
                50,
            )))
            .add_message::<MediaPlaybackEndedEvent>()
            .add_message::<MediaTransportCommand>()
            .add_message::<ChamberSfxEvent>()
            .add_message::<CalibratePostureEvent>()
            .init_resource::<XrInputSnapshot>()
            .add_plugins((
                TimePlugin,
                StatesPlugin,
                ComplySafetyPlugin,
                ComplyDirectorPlugin,
            ));
        app
    }

    #[test]
    fn elastic_restraint_works_in_passive_and_active_reanchors_on_calibrate_and_zeroes_on_eject() {
        let mut app = elastic_test_app();
        app.update();
        app.update();

        {
            let mut snap = app.world_mut().resource_mut::<XrInputSnapshot>();
            snap.left.tracked = true;
            snap.left.local_pose.translation = Vec3::new(-0.42, 0.85, -0.36);
            snap.right.tracked = true;
            snap.right.local_pose.translation = Vec3::new(0.42, 0.85, -0.36);
        }
        // PassiveSurrender must still drive elastic restraints!
        app.world_mut()
            .resource_mut::<SessionDefaults>()
            .conditioning_mode = ConditioningMode::PassiveSurrender;
        app.world_mut()
            .resource_mut::<NextState<SessionState>>()
            .set(SessionState::ConditioningActive);
        app.update();
        app.update();

        // At rest -> strictly 0.0 tension on both hands.
        {
            let e = *app.world().resource::<ElasticRestraintState>();
            assert!(e.active);
            assert_eq!(e.left.normalized_tension, 0.0);
            assert_eq!(e.right.normalized_tension, 0.0);
        }

        // Pull right hand 0.25m outward -> right rises while left stays exact 0.0.
        app.world_mut()
            .resource_mut::<XrInputSnapshot>()
            .right
            .local_pose
            .translation = Vec3::new(0.67, 0.85, -0.36);
        app.update();
        {
            let e = *app.world().resource::<ElasticRestraintState>();
            assert_eq!(e.left.normalized_tension, 0.0);
            assert!(
                e.right.normalized_tension > 0.45,
                "expected significant right elastic tension, got {}",
                e.right.normalized_tension
            );
            assert!(e.right.pull_velocity_m_s > 0.0);
        }

        // Posture recalibration re-anchors rest positions to current pose -> immediate 0.0 tension!
        app.world_mut()
            .write_message(CalibratePostureEvent::default());
        app.update();
        {
            let e = *app.world().resource::<ElasticRestraintState>();
            assert_eq!(e.right.normalized_tension, 0.0);
        }

        // Pull left hand outward, then trigger EmergencyEjectEvent -> immediate 0ms zeroing.
        app.world_mut()
            .resource_mut::<XrInputSnapshot>()
            .left
            .local_pose
            .translation = Vec3::new(-0.80, 0.85, -0.36);
        app.update();
        assert!(
            app.world()
                .resource::<ElasticRestraintState>()
                .left
                .normalized_tension
                > 0.9
        );

        app.world_mut().write_message(EmergencyEjectEvent);
        app.update();
        let after_eject = *app.world().resource::<ElasticRestraintState>();
        assert!(!after_eject.active);
        assert_eq!(after_eject.left.normalized_tension, 0.0);
        assert_eq!(after_eject.right.normalized_tension, 0.0);
    }
}
