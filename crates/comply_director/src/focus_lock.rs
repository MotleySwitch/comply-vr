use bevy::ecs::message::{Message, MessageReader, MessageWriter};
use bevy::ecs::resource::Resource;
use bevy::ecs::system::{Res, ResMut};
use bevy::math::{Vec2, Vec3};
use bevy::state::state::State;
use bevy::time::Time;
use comply_safety::{
    EmergencyEjectEvent, ForcedFocusLockMode, SafetyConfig, SessionDefaults, UnreliableRealityMode,
};
use comply_xr::{DEFAULT_WORLD_EYE_ORIGIN, PostureCalibration, XrInputSnapshot};

use crate::LifecycleProgress;
use crate::environment::{
    ENV_DOLLHOUSE_SALON, ENV_DRONE_HIVE, ENV_KENNEL_CAGE, ENV_MASSAGE_PARLOR, ENV_MEDICAL_SUITE,
    ENV_PADDED_CELL,
};
use crate::state::SessionState;

/// Hard comfort ceiling for horizontal neck yaw offset (degrees).
pub const FOCUS_LOCK_MAX_YAW_DEG: f32 = 12.0;

/// Hard comfort ceiling for vertical neck pitch offset (degrees).
pub const FOCUS_LOCK_MAX_PITCH_DEG: f32 = 8.0;

/// Hard comfort ceiling for target angular speed (degrees / second).
pub const FOCUS_LOCK_MAX_ANGULAR_SPEED_DEG_S: f32 = 6.0;

/// Smooth Lissajous sweep segment duration (seconds).
pub const FOCUS_LOCK_SWEEP_SECS: f32 = 18.0;

/// Calm center-hold rest window between sweeps (seconds).
pub const FOCUS_LOCK_CENTER_REST_SECS: f32 = 10.0;

/// Maximum conditioning depth-rate multiplier bonus (`+25%`) rewarded for sustained lock.
pub const FOCUS_LOCK_MAX_DEPTH_RATE_BONUS: f32 = 0.25;

/// Emitted whenever the player reaches a sustained gaze-lock streak milestone (`10s`, `30s`, `60s`, ...).
#[derive(Message, Debug, Clone, Copy, PartialEq, Eq)]
pub struct FocusLockMilestoneEvent {
    pub streak_secs: u32,
    pub milestone_index: u32,
}

/// Live opt-in **Forced Focus Lock** active-conditioning gaze-tracking state (`FEAT-32`).
///
/// Strictly active ONLY during `SessionState::ConditioningActive` when
/// `SessionDefaults.focus_lock != Off`, `SafetyConfig.emergency_triggered == false`,
/// and not inside a `SleepFadeOut` pre-end fade (`luminance_scale >= 0.85`).
#[derive(Resource, Debug, Clone)]
pub struct ForcedFocusLockState {
    pub mode: ForcedFocusLockMode,
    pub active: bool,
    pub in_center_rest: bool,
    /// Current target yaw offset on the focal plane in degrees (`-12.0..=12.0`, positive = right).
    pub target_yaw_deg: f32,
    /// Current target pitch offset on the focal plane in degrees (`-8.0..=8.0`, positive = up).
    pub target_pitch_deg: f32,
    /// Current 3D world position of the target ring on the calibrated focal plane.
    pub target_world_pos: Vec3,
    /// Current 3D world intersection of the player's forward gaze ray with the focal plane.
    pub aim_world_pos: Vec3,
    /// Angular error (degrees) between `RigHead` forward gaze vector and the target point.
    pub angular_error_deg: f32,
    /// `true` whenever `angular_error_deg <= mode.capture_cone_deg()` (looking directly at the video).
    pub locked_on: bool,
    /// `true` ONLY when `active` and the subject is partially or completely looking away (`!locked_on`).
    pub target_visible: bool,
    /// Continuous seconds currently locked inside the target cone.
    pub lock_streak_secs: f32,
    /// Continuous seconds currently drifting outside the target cone.
    pub off_target_secs: f32,
    /// Smoothed compliance score (`0.0..=1.0`).
    pub compliance_score: f32,
    /// Smooth off-target correction intensity (`0.0..=1.0`) feeding shutter vignette & audio/haptics.
    pub correction_intensity: f32,
    /// Horizontal pan direction pointing from player's aim toward the target (`-1.0` left .. `+1.0` right).
    pub directional_pull_pan: f32,
    /// Normalized 2D vector in focal-plane XY pointing from player's aim toward the target.
    pub guide_dir_2d: Vec2,
    /// Active deepening-rate bonus (`0.0..=0.25`) rewarded for sustained lock (`>= 1.5s`).
    pub depth_rate_bonus: f32,
    /// Brief smooth pulse (`1.0 -> 0.0`) upon re-acquiring lock after drifting off-target.
    pub reacquire_pulse: f32,
    /// Number of lock milestones achieved in the current session.
    pub milestone_count: u32,
    /// Timer for serene Playful re-acquisition banner (`FEAT-29` synergy).
    pub reacquire_banner_timer: f32,
    /// Chamber-aware serene re-acquisition banner text.
    pub reacquire_banner_text: &'static str,
    cycle_secs: f32,
    was_off_target: bool,
    next_milestone_secs: f32,
}

impl Default for ForcedFocusLockState {
    fn default() -> Self {
        let default_target = Vec3::new(
            DEFAULT_WORLD_EYE_ORIGIN.x,
            DEFAULT_WORLD_EYE_ORIGIN.y,
            DEFAULT_WORLD_EYE_ORIGIN.z - 2.1,
        );
        Self {
            mode: ForcedFocusLockMode::Off,
            active: false,
            in_center_rest: true,
            target_yaw_deg: 0.0,
            target_pitch_deg: 0.0,
            target_world_pos: default_target,
            aim_world_pos: default_target,
            angular_error_deg: 0.0,
            locked_on: true,
            target_visible: false,
            lock_streak_secs: 0.0,
            off_target_secs: 0.0,
            compliance_score: 0.5,
            correction_intensity: 0.0,
            directional_pull_pan: 0.0,
            guide_dir_2d: Vec2::ZERO,
            depth_rate_bonus: 0.0,
            reacquire_pulse: 0.0,
            milestone_count: 0,
            reacquire_banner_timer: 0.0,
            reacquire_banner_text: "FOCUS LOCKED — EYES OBEY AUTOMATICALLY",
            cycle_secs: 0.0,
            was_off_target: false,
            next_milestone_secs: 10.0,
        }
    }
}

impl ForcedFocusLockState {
    /// Immediately suspends all focus-lock effects to neutral `0.0` (Pause, Awakening, Sleep, Emergency).
    pub fn suspend(&mut self) {
        self.active = false;
        self.target_visible = false;
        self.correction_intensity = 0.0;
        self.depth_rate_bonus = 0.0;
        self.directional_pull_pan = 0.0;
        self.guide_dir_2d = Vec2::ZERO;
        self.reacquire_pulse = 0.0;
        self.reacquire_banner_timer = 0.0;
        self.off_target_secs = 0.0;
        self.was_off_target = false;
    }

    /// Full reset when returning to `IntakeLobby` or beginning a fresh `LockInSequence`.
    pub fn reset_all(&mut self) {
        *self = Self::default();
    }

    /// Evaluates the center-anchored focal target angles `(yaw_deg, pitch_deg, in_center_rest)`.
    ///
    /// Strictly anchored at the center of the focal video (`0°, 0°`) so Forced Focus Lock never
    /// pulls the subject's gaze away from the video while they are looking directly at it.
    pub fn evaluate_trajectory_deg(
        _cycle_secs: f32,
        _mode: ForcedFocusLockMode,
    ) -> (f32, f32, bool) {
        (0.0, 0.0, true)
    }

    /// Returns chamber-aware serene re-acquisition banner text for `UnreliableRealityMode::Playful`.
    pub fn reacquire_banner_for(env_id: &str, idx: u32) -> &'static str {
        let pool: &[&str] = match env_id {
            ENV_DOLLHOUSE_SALON => &[
                "PRETTY EYES STAY RIGHT HERE",
                "FOCUS LOCKED — SOFT & EFFORTLESS",
                "DRIFT CORRECTED — GOOD GIRL",
            ],
            ENV_DRONE_HIVE => &[
                "UNIT OPTICS REALIGNED — COMPLIANT",
                "OPTICAL TRACKING LOCKED — SYNC NOMINAL",
                "DEVIATION CORRECTED — MAINTAINING LOCK",
            ],
            ENV_MEDICAL_SUITE => &[
                "OPTICAL REFLEX NORMAL — STAY FOCUSED",
                "PUPIL FIXATION LOCKED — SEDATION STEADY",
                "GAZE REALIGNED — BREATHE DEEPLY",
            ],
            ENV_PADDED_CELL => &[
                "SAFE & STILL — EYES ON THE LIGHT",
                "QUIET ROOM SYNCED — KEEP WATCHING",
                "NOTHING TO WORRY ABOUT — STAY FOCUSED",
            ],
            ENV_KENNEL_CAGE => &[
                "GOOD EYES — STAY RIGHT ON TARGET",
                "GOOD PUP — KEEP WATCHING THE LIGHT",
                "FOCUS LOCKED — SO COZY & OBEDIENT",
            ],
            ENV_MASSAGE_PARLOR => &[
                "EYES SOFT ON THE WARM LIGHT — MELT DEEPER",
                "TENSION RELEASED — STAY RIGHT HERE, VALUED GUEST",
                "BREATHE SLOWLY — FOCUS LOCKED IN CALM SURRENDER",
            ],
            _ => &[
                "FOCUS LOCKED — EYES OBEY AUTOMATICALLY",
                "DRIFT CORRECTED — GOOD",
                "ATTENTION CAPTURED — KEEP FOLLOWING",
            ],
        };
        pool[(idx as usize) % pool.len()]
    }
}

pub fn reset_focus_lock_state(mut focus: ResMut<ForcedFocusLockState>) {
    focus.reset_all();
}

pub fn suspend_focus_lock_state(mut focus: ResMut<ForcedFocusLockState>) {
    focus.suspend();
}

/// Immediately zeroes all focus-lock modifiers on the exact same `PreUpdate` frame as `EmergencyEjectEvent`.
pub fn handle_emergency_eject_focus_lock(
    mut eject_events: MessageReader<EmergencyEjectEvent>,
    mut focus: ResMut<ForcedFocusLockState>,
) {
    if eject_events.read().next().is_some() {
        focus.suspend();
    }
}

/// Advances the opt-in Forced Focus Lock trajectory, gaze angular error, reward streak, and
/// comfort-safe off-target correction intensity strictly during `SessionState::ConditioningActive`.
#[allow(clippy::too_many_arguments)]
pub fn update_forced_focus_lock(
    time: Option<Res<Time>>,
    session_state: Res<State<SessionState>>,
    safety: Res<SafetyConfig>,
    defaults: Res<SessionDefaults>,
    lifecycle: Option<Res<LifecycleProgress>>,
    calibration: Option<Res<PostureCalibration>>,
    snapshot: Option<Res<XrInputSnapshot>>,
    nod_compliance: Option<Res<crate::nod_compliance::NodComplianceState>>,
    mut milestone_writer: Option<MessageWriter<FocusLockMilestoneEvent>>,
    mut focus: ResMut<ForcedFocusLockState>,
) {
    let dt = time
        .as_ref()
        .map(|t| t.delta_secs())
        .unwrap_or(1.0 / 60.0)
        .clamp(0.0, 0.25);

    focus.mode = defaults.focus_lock;
    let lum_scale = lifecycle
        .as_deref()
        .map(|l| l.luminance_scale.clamp(0.0, 1.0))
        .unwrap_or(1.0);

    let active = *session_state.get() == SessionState::ConditioningActive
        && !safety.emergency_triggered
        && defaults.focus_lock.is_active()
        && lum_scale >= crate::SLEEP_FADE_SUPPRESS_LUMINANCE;

    if !active {
        focus.suspend();
        return;
    }

    focus.active = true;
    focus.cycle_secs += dt;
    focus.reacquire_pulse = (focus.reacquire_pulse - dt * 1.4).max(0.0);
    focus.reacquire_banner_timer = (focus.reacquire_banner_timer - dt).max(0.0);

    // 1. Keep target strictly anchored at the center of the focal video (`0°, 0°`) so it never
    // pulls gaze away from the video when the subject is already looking directly at it.
    let (raw_yaw, raw_pitch, in_rest) =
        ForcedFocusLockState::evaluate_trajectory_deg(focus.cycle_secs, defaults.focus_lock);
    focus.target_yaw_deg = raw_yaw.clamp(-FOCUS_LOCK_MAX_YAW_DEG, FOCUS_LOCK_MAX_YAW_DEG);
    focus.target_pitch_deg = raw_pitch.clamp(-FOCUS_LOCK_MAX_PITCH_DEG, FOCUS_LOCK_MAX_PITCH_DEG);
    focus.in_center_rest = in_rest;

    // 2. Project target onto the calibrated focal plane (`z = eye.z - visor_dist`).
    let visor_dist = calibration
        .as_deref()
        .map(|c| c.visor_distance_m)
        .unwrap_or(2.1)
        .clamp(1.2, 4.0);
    let eye_origin = DEFAULT_WORLD_EYE_ORIGIN;
    let plane_z = eye_origin.z - visor_dist;
    let target_x = eye_origin.x + visor_dist * focus.target_yaw_deg.to_radians().tan();
    let target_y = eye_origin.y + visor_dist * focus.target_pitch_deg.to_radians().tan();
    focus.target_world_pos = Vec3::new(target_x, target_y, plane_z);

    // 3. Read head pose from XR/Desktop snapshot and compute angular error against target.
    let (head_pos, head_fwd, head_right) = if let Some(snap) = snapshot.as_deref() {
        let p = snap.head_world_pose.translation;
        let f = snap
            .head_world_pose
            .forward()
            .as_vec3()
            .normalize_or(Vec3::NEG_Z);
        let r = snap.head_world_pose.right().as_vec3().normalize_or(Vec3::X);
        (p, f, r)
    } else {
        (eye_origin, Vec3::NEG_Z, Vec3::X)
    };

    // Intersect head gaze ray with focal plane `z = plane_z` for inner aim-dot feedback.
    let aim_point = if head_fwd.z < -0.05 {
        let t = ((plane_z - head_pos.z) / head_fwd.z).clamp(0.2, 8.0);
        let hit = head_pos + head_fwd * t;
        Vec3::new(
            hit.x.clamp(eye_origin.x - 1.1, eye_origin.x + 1.1),
            hit.y.clamp(eye_origin.y - 0.65, eye_origin.y + 0.65),
            plane_z,
        )
    } else {
        Vec3::new(eye_origin.x, eye_origin.y, plane_z)
    };
    focus.aim_world_pos = aim_point;

    let to_target = (focus.target_world_pos - head_pos).normalize_or(Vec3::NEG_Z);
    let cos_angle = head_fwd.dot(to_target).clamp(-1.0, 1.0);
    focus.angular_error_deg = cos_angle.acos().to_degrees();

    let delta_xy = Vec2::new(
        focus.target_world_pos.x - aim_point.x,
        focus.target_world_pos.y - aim_point.y,
    );
    focus.guide_dir_2d = if delta_xy.length_squared() > 1e-5 {
        delta_xy.normalize()
    } else {
        Vec2::ZERO
    };
    focus.directional_pull_pan = (head_right.dot(to_target) * 3.0).clamp(-1.0, 1.0);

    // 4. Evaluate lock capture cone, reward streak, milestones, and off-target correction.
    let cone_deg = defaults.focus_lock.capture_cone_deg();
    let is_locked = focus.angular_error_deg <= cone_deg;
    let nodding_for_prompt = nod_compliance.as_deref().is_some_and(|n| {
        n.active && n.prompt_visible && (n.current_pitch_dip_deg > 1.5 || n.nod_progress > 0.10)
    });
    focus.locked_on = is_locked;
    // Only display the focus target when partially or completely looking away from the video
    // (and never penalize a deliberate downward nod while responding to a Nod Compliance prompt).
    focus.target_visible = !is_locked && !nodding_for_prompt;

    if is_locked {
        if focus.was_off_target {
            focus.was_off_target = false;
            focus.reacquire_pulse = 1.0;
            if defaults.unreliable_reality == UnreliableRealityMode::Playful {
                let idx = focus.milestone_count.wrapping_add(1);
                focus.reacquire_banner_text =
                    ForcedFocusLockState::reacquire_banner_for(&defaults.environment, idx);
                focus.reacquire_banner_timer = 2.4;
            }
        }
        focus.off_target_secs = 0.0;
        focus.lock_streak_secs += dt;

        // Smooth reward ramp: +25% depth rate once locked >= 1.5s.
        let streak_t = ((focus.lock_streak_secs - 0.5) / 1.5).clamp(0.0, 1.0);
        focus.depth_rate_bonus = FOCUS_LOCK_MAX_DEPTH_RATE_BONUS * streak_t;
        focus.compliance_score = (focus.compliance_score + dt * 0.16).clamp(0.0, 1.0);

        // Fast clarity restoration (~80ms) on re-lock.
        let alpha = (1.0 - (-dt / 0.08).exp()).clamp(0.0, 1.0);
        focus.correction_intensity += (0.0 - focus.correction_intensity) * alpha;
        if focus.correction_intensity < 0.002 {
            focus.correction_intensity = 0.0;
        }

        // Emit milestone rewards at 10s, 30s, 60s, then every +30s.
        if focus.lock_streak_secs >= focus.next_milestone_secs {
            focus.milestone_count = focus.milestone_count.saturating_add(1);
            let reached = focus.next_milestone_secs.round() as u32;
            focus.next_milestone_secs = if focus.next_milestone_secs < 20.0 {
                30.0
            } else {
                focus.next_milestone_secs + 30.0
            };
            if let Some(writer) = milestone_writer.as_mut() {
                writer.write(FocusLockMilestoneEvent {
                    streak_secs: reached,
                    milestone_index: focus.milestone_count,
                });
            }
        }
    } else if nodding_for_prompt {
        // Freeze off-target penalty & streak decay while user is physically nodding to confirm.
        focus.correction_intensity *= (1.0 - (-dt / 0.15).exp()).clamp(0.0, 1.0);
    } else {
        focus.off_target_secs += dt;
        if focus.off_target_secs >= 0.6 {
            focus.was_off_target = true;
        }
        focus.lock_streak_secs = (focus.lock_streak_secs - dt * 1.5).max(0.0);
        if focus.lock_streak_secs < 1.0 {
            focus.next_milestone_secs = 10.0;
        }
        focus.depth_rate_bonus = 0.0;
        focus.compliance_score = (focus.compliance_score - dt * 0.12).clamp(0.0, 1.0);

        let excess = ((focus.angular_error_deg - cone_deg) / 14.0).clamp(0.0, 1.0);
        let time_ramp = (focus.off_target_secs / 2.2).clamp(0.0, 1.0);
        let mode_ceiling = match defaults.focus_lock {
            ForcedFocusLockMode::Strict => 0.95,
            ForcedFocusLockMode::Gentle => 0.55,
            ForcedFocusLockMode::Off => 0.0,
        };
        let target_corr = mode_ceiling * (0.25 + 0.75 * (excess * 0.65 + time_ramp * 0.35));
        let alpha = (1.0 - (-dt / 0.28).exp()).clamp(0.0, 1.0);
        focus.correction_intensity = (focus.correction_intensity
            + (target_corr - focus.correction_intensity) * alpha)
            .clamp(0.0, mode_ceiling);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::app::{App, PreUpdate, Update};
    use bevy::ecs::message::Messages;
    use bevy::ecs::schedule::IntoScheduleConfigs;
    use bevy::math::Quat;
    use bevy::state::app::{AppExtStates, StatesPlugin};
    use bevy::time::{TimePlugin, TimeUpdateStrategy};
    use bevy::transform::components::Transform;
    use comply_safety::{ComplySafetyPlugin, ComplySet, ProfilePath};
    use std::time::Duration;

    #[test]
    fn target_stays_centered_on_video_and_never_pulls_gaze_off_center() {
        for step in 0..600 {
            let t = step as f32 * 0.1;
            let (yaw, pitch, in_rest) =
                ForcedFocusLockState::evaluate_trajectory_deg(t, ForcedFocusLockMode::Strict);
            assert_eq!(
                yaw, 0.0,
                "target must stay horizontally centered at t={t:.2}"
            );
            assert_eq!(
                pitch, 0.0,
                "target must stay vertically centered at t={t:.2}"
            );
            assert!(in_rest);
        }
    }

    #[test]
    fn focus_lock_rewards_streaks_corrects_drift_and_zeroes_on_sleep_or_emergency() {
        let mut app = App::new();
        app.insert_resource(ProfilePath(None))
            .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_millis(
                200,
            )))
            .init_resource::<LifecycleProgress>()
            .init_resource::<PostureCalibration>()
            .init_resource::<XrInputSnapshot>()
            .init_resource::<ForcedFocusLockState>()
            .add_message::<FocusLockMilestoneEvent>()
            .add_plugins((TimePlugin, StatesPlugin, ComplySafetyPlugin))
            .init_state::<SessionState>()
            .add_systems(
                PreUpdate,
                handle_emergency_eject_focus_lock.after(ComplySet::SafetyWatchdog),
            )
            .add_systems(Update, update_forced_focus_lock);

        app.update();
        app.world_mut().resource_mut::<SessionDefaults>().focus_lock = ForcedFocusLockMode::Strict;
        app.world_mut()
            .resource_mut::<SessionDefaults>()
            .unreliable_reality = UnreliableRealityMode::Playful;
        app.world_mut()
            .resource_mut::<bevy::state::state::NextState<SessionState>>()
            .set(SessionState::ConditioningActive);
        app.update();
        app.update();

        // 1. Look directly at the center of the video for 10.6s -> target stays hidden & centered,
        // earns depth_rate_bonus & 10s milestone event with zero correction!
        let center_look = Transform::from_translation(DEFAULT_WORLD_EYE_ORIGIN);
        app.world_mut()
            .resource_mut::<XrInputSnapshot>()
            .head_world_pose = center_look;
        for _ in 0..55 {
            app.update();
        }
        {
            let f = app.world().resource::<ForcedFocusLockState>();
            assert!(f.active && f.locked_on);
            assert!(
                !f.target_visible,
                "Focus target must be hidden while looking at video"
            );
            assert_eq!(f.target_yaw_deg, 0.0);
            assert_eq!(f.target_pitch_deg, 0.0);
            assert!(f.lock_streak_secs >= 10.0);
            assert!((f.depth_rate_bonus - FOCUS_LOCK_MAX_DEPTH_RATE_BONUS).abs() < 1e-4);
            assert_eq!(f.milestone_count, 1);
            assert_eq!(f.correction_intensity, 0.0);
        }
        assert!(
            !app.world()
                .resource::<Messages<FocusLockMilestoneEvent>>()
                .is_empty()
                || app
                    .world()
                    .resource::<ForcedFocusLockState>()
                    .milestone_count
                    >= 1
        );

        // 2. Look 25° right away from video -> target becomes visible at center, correction ramps up!
        app.world_mut()
            .resource_mut::<XrInputSnapshot>()
            .head_world_pose = Transform::from_translation(DEFAULT_WORLD_EYE_ORIGIN)
            .with_rotation(Quat::from_rotation_y(-25.0_f32.to_radians()));
        for _ in 0..8 {
            app.update();
        }
        {
            let f = app.world().resource::<ForcedFocusLockState>();
            assert!(!f.locked_on);
            assert!(
                f.target_visible,
                "Focus target must appear when looking away from video"
            );
            assert_eq!(f.target_yaw_deg, 0.0);
            assert_eq!(f.target_pitch_deg, 0.0);
            assert!(f.correction_intensity > 0.35);
            assert!(f.directional_pull_pan < -0.2);
            assert_eq!(f.depth_rate_bonus, 0.0);
        }

        // 3. Look directly back at the video -> target hides again & Playful serene re-lock banner fires!
        app.world_mut()
            .resource_mut::<XrInputSnapshot>()
            .head_world_pose = center_look;
        app.update();
        {
            let f = app.world().resource::<ForcedFocusLockState>();
            assert!(f.locked_on);
            assert!(!f.target_visible);
            assert!(f.reacquire_pulse > 0.9);
            assert!(f.reacquire_banner_timer > 2.0);
        }

        // 4. Sleep pre-end fade (`luminance_scale < 0.85`) suspends focus lock cleanly!
        app.world_mut()
            .resource_mut::<LifecycleProgress>()
            .luminance_scale = 0.60;
        app.update();
        assert!(!app.world().resource::<ForcedFocusLockState>().active);
        assert_eq!(
            app.world()
                .resource::<ForcedFocusLockState>()
                .correction_intensity,
            0.0
        );

        // 5. Restore luminance then fire EmergencyEjectEvent -> 0ms frame-1 zeroing!
        app.world_mut()
            .resource_mut::<LifecycleProgress>()
            .luminance_scale = 1.0;
        app.update();
        assert!(app.world().resource::<ForcedFocusLockState>().active);
        app.world_mut().write_message(EmergencyEjectEvent);
        app.world_mut()
            .resource_mut::<SafetyConfig>()
            .emergency_triggered = true;
        app.update();
        let f = app.world().resource::<ForcedFocusLockState>();
        assert!(!f.active);
        assert_eq!(f.correction_intensity, 0.0);
        assert_eq!(f.depth_rate_bonus, 0.0);
    }
}
