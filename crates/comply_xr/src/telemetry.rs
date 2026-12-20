use std::collections::VecDeque;

use bevy::ecs::component::Component;
use bevy::ecs::resource::Resource;
use bevy::ecs::system::{Query, Res, ResMut};
use bevy::math::Vec3;
use bevy::time::Time;
use bevy::transform::components::{GlobalTransform, Transform};

use crate::input::{HandSide, XrInputSnapshot};

/// Rolling window duration (seconds) for HMD and controller stillness RMS calculation.
pub const STILLNESS_WINDOW_SECS: f32 = 5.0;

/// Free-movement slack radius (meters) around a locked virtual wrist restraint before tension begins.
pub const RESTRAINT_SLACK_RADIUS_M: f32 = 0.14;

/// Additional outward pull distance (meters) beyond slack to reach `1.0` full restraint tension.
pub const RESTRAINT_MAX_PULL_SPAN_M: f32 = 0.24;

/// Comfortable micro-movement rest deadzone (meters) around each hand's elastic restraint rest
/// position where normalized tension and controller vibration remain strictly `0.0` (`FEAT-40`).
pub const RESTRAINT_REST_DEADZONE_M: f32 = 0.035;

/// Default stretch span (meters) beyond [`RESTRAINT_REST_DEADZONE_M`] to reach `1.0` full elastic tension.
pub const DEFAULT_RESTRAINT_MAX_STRETCH_M: f32 = 0.35;

/// Progressive Hooke-inspired elastic resistance curve exponent (`linear^1.35`).
pub const ELASTIC_TENSION_EXPONENT: f32 = 1.35;

/// Computes continuous elastic restraint `(distance_m, normalized_tension, pull_back_dir)` from
/// a tracked hand position relative to its resting anchor (`FEAT-40`).
///
/// Guarantees:
/// - Strictly `0.0` tension everywhere inside `deadzone_m` (zero vibration at rest).
/// - Smooth, strictly monotonic increase from `0.0` to `1.0` over `max_stretch_m`.
/// - `pull_back_dir` is a unit vector pointing from `hand_pos` back toward `rest_pos` (or `Vec3::ZERO` at rest).
pub fn compute_elastic_restraint_tension(
    hand_pos: Vec3,
    rest_pos: Vec3,
    deadzone_m: f32,
    max_stretch_m: f32,
) -> (f32, f32, Vec3) {
    if !hand_pos.is_finite() || !rest_pos.is_finite() {
        return (0.0, 0.0, Vec3::ZERO);
    }
    let delta = hand_pos - rest_pos;
    let dist = delta.length();
    if !dist.is_finite() || dist <= 1e-6 {
        return (0.0, 0.0, Vec3::ZERO);
    }
    let pull_back_dir = -delta / dist;
    let dz = if deadzone_m.is_finite() {
        deadzone_m.clamp(0.0, 0.25)
    } else {
        RESTRAINT_REST_DEADZONE_M
    };
    let span = if max_stretch_m.is_finite() {
        max_stretch_m.clamp(0.05, 1.5)
    } else {
        DEFAULT_RESTRAINT_MAX_STRETCH_M
    };
    if dist <= dz {
        (dist, 0.0, pull_back_dir)
    } else {
        let linear = ((dist - dz) / span).clamp(0.0, 1.0);
        let tension = linear.powf(ELASTIC_TENSION_EXPONENT).clamp(0.0, 1.0);
        (dist, tension, pull_back_dir)
    }
}

/// Computes normalized outward pull tension (`0.0..=1.0`) when a tracked VR hand pulls away
/// from its locked virtual wrist-restraint anchor beyond [`RESTRAINT_SLACK_RADIUS_M`].
pub fn compute_restraint_pull_tension(hand_pos: Vec3, anchor_pos: Vec3, side: HandSide) -> f32 {
    let delta = hand_pos - anchor_pos;
    // Favor outward/upward pull away from the armrest restraint while also detecting radial strain.
    let outward_x = match side {
        HandSide::Left => (-delta.x).max(0.0),
        HandSide::Right => delta.x.max(0.0),
    };
    let radial = delta.length();
    let effective_pull = radial.max(outward_x * 1.15);
    if effective_pull <= RESTRAINT_SLACK_RADIUS_M {
        0.0
    } else {
        ((effective_pull - RESTRAINT_SLACK_RADIUS_M) / RESTRAINT_MAX_PULL_SPAN_M).clamp(0.0, 1.0)
    }
}

/// Marks a primary visual target (e.g., focal visor, screen, or lobby landmark) for gaze tracking.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub struct FocalAnchor {
    /// Higher-priority active anchor wins when multiple anchors exist simultaneously.
    pub priority: i32,
    pub active: bool,
}

impl Default for FocalAnchor {
    fn default() -> Self {
        Self {
            priority: 0,
            active: true,
        }
    }
}

/// Real-time gaze alignment and physical stillness metrics derived from XR tracking.
#[derive(Resource, Debug, Clone, Copy, PartialEq)]
pub struct XrTelemetry {
    /// True when at least one active [`FocalAnchor`] is present in the world.
    pub has_focal_anchor: bool,
    /// Total angular deviation (degrees, `0.0..=180.0`) from HMD forward to active focal anchor.
    pub gaze_deviation_deg: f32,
    /// Signed horizontal offset (degrees): positive = anchor is to the right of head center.
    pub gaze_yaw_offset_deg: f32,
    /// Signed vertical offset (degrees): positive = anchor is above head center.
    pub gaze_pitch_offset_deg: f32,
    /// Rolling 5-second RMS angular speed of HMD in radians/second.
    pub head_angular_rms_rad_s: f32,
    /// Rolling 5-second RMS linear speed of HMD in meters/second.
    pub head_linear_rms_m_s: f32,
    /// Rolling 5-second RMS linear speed of tracked controllers in meters/second.
    pub controller_linear_rms_m_s: f32,
    /// True when controllers are untracked/set down or resting calmly with no buttons pressed.
    pub controllers_idle: bool,
    /// Smoothed physical stillness score (`0.0` = active motion/jitter, `1.0` = deeply still).
    pub stillness_metric: f32,
}

impl Default for XrTelemetry {
    fn default() -> Self {
        Self {
            has_focal_anchor: false,
            gaze_deviation_deg: 0.0,
            gaze_yaw_offset_deg: 0.0,
            gaze_pitch_offset_deg: 0.0,
            head_angular_rms_rad_s: 0.0,
            head_linear_rms_m_s: 0.0,
            controller_linear_rms_m_s: 0.0,
            controllers_idle: true,
            stillness_metric: 0.5,
        }
    }
}

#[derive(Debug, Clone, Copy)]
struct MotionSample {
    dt: f32,
    head_ang_sq: f32,
    head_lin_sq: f32,
    hand_lin_sq: f32,
}

/// Internal rolling 5-second motion accumulator for stillness telemetry.
///
/// Tracks `local_pose` deltas (tracking-root space) so posture calibration adjustments on
/// `RigRoot` never introduce false movement spikes.
#[derive(Resource, Debug, Clone)]
pub struct MotionWindowTracker {
    window_secs: f32,
    samples: VecDeque<MotionSample>,
    accumulated_dt: f32,
    prev_head: Option<Transform>,
    prev_left: Option<Vec3>,
    prev_right: Option<Vec3>,
    smoothed_stillness: f32,
}

impl Default for MotionWindowTracker {
    fn default() -> Self {
        Self::new(STILLNESS_WINDOW_SECS)
    }
}

impl MotionWindowTracker {
    pub fn new(window_secs: f32) -> Self {
        Self {
            window_secs: window_secs.max(0.1),
            samples: VecDeque::with_capacity(512),
            accumulated_dt: 0.0,
            prev_head: None,
            prev_left: None,
            prev_right: None,
            smoothed_stillness: 0.5,
        }
    }

    pub fn reset(&mut self) {
        self.samples.clear();
        self.accumulated_dt = 0.0;
        self.prev_head = None;
        self.prev_left = None;
        self.prev_right = None;
        self.smoothed_stillness = 0.5;
    }

    /// Pushes one tracking sample (`dt` seconds since last frame) and returns updated
    /// `(head_ang_rms, head_lin_rms, hand_lin_rms, controllers_idle, stillness_metric)`.
    pub fn record(&mut self, snapshot: &XrInputSnapshot, dt: f32) -> (f32, f32, f32, bool, f32) {
        if !dt.is_finite() || dt <= 1e-5 {
            return (0.0, 0.0, 0.0, true, self.smoothed_stillness);
        }

        let (head_ang_vel, head_lin_vel) = if snapshot.head_tracked {
            let curr = snapshot.head_local_pose;
            let result = match self.prev_head {
                Some(prev) => {
                    let delta_angle = crate::calibration::safe_normalize_quat(prev.rotation)
                        .angle_between(crate::calibration::safe_normalize_quat(curr.rotation));
                    let delta_pos = (curr.translation - prev.translation).length();
                    let ang = if delta_angle.is_finite() {
                        delta_angle / dt
                    } else {
                        0.0
                    };
                    let lin = if delta_pos.is_finite() {
                        delta_pos / dt
                    } else {
                        0.0
                    };
                    (ang, lin)
                }
                None => (0.0, 0.0),
            };
            self.prev_head = Some(curr);
            result
        } else {
            self.prev_head = None;
            (0.0, 0.0)
        };

        let mut max_hand_vel = 0.0_f32;
        if snapshot.left.tracked {
            let pos = snapshot.left.local_pose.translation;
            if let Some(prev) = self.prev_left {
                max_hand_vel = max_hand_vel.max((pos - prev).length() / dt);
            }
            self.prev_left = Some(pos);
        } else {
            self.prev_left = None;
        }

        if snapshot.right.tracked {
            let pos = snapshot.right.local_pose.translation;
            if let Some(prev) = self.prev_right {
                max_hand_vel = max_hand_vel.max((pos - prev).length() / dt);
            }
            self.prev_right = Some(pos);
        } else {
            self.prev_right = None;
        }

        self.samples.push_back(MotionSample {
            dt,
            head_ang_sq: head_ang_vel * head_ang_vel,
            head_lin_sq: head_lin_vel * head_lin_vel,
            hand_lin_sq: max_hand_vel * max_hand_vel,
        });
        self.accumulated_dt += dt;

        while self.accumulated_dt > self.window_secs && self.samples.len() > 1 {
            if let Some(oldest) = self.samples.pop_front() {
                self.accumulated_dt = (self.accumulated_dt - oldest.dt).max(0.0);
            }
        }

        let denom = self.accumulated_dt.max(1e-5);
        let mut ang_sum = 0.0_f32;
        let mut lin_sum = 0.0_f32;
        let mut hand_sum = 0.0_f32;
        for sample in &self.samples {
            ang_sum += sample.head_ang_sq * sample.dt;
            lin_sum += sample.head_lin_sq * sample.dt;
            hand_sum += sample.hand_lin_sq * sample.dt;
        }

        let head_ang_rms = (ang_sum / denom).sqrt();
        let head_lin_rms = (lin_sum / denom).sqrt();
        let hand_lin_rms = (hand_sum / denom).sqrt();

        let any_button = snapshot.left.trigger_pressed
            || snapshot.left.grip_pressed
            || snapshot.left.menu_pressed
            || snapshot.right.trigger_pressed
            || snapshot.right.grip_pressed
            || snapshot.right.menu_pressed;
        let any_hand_tracked = snapshot.left.tracked || snapshot.right.tracked;
        let controllers_idle = !any_button && (!any_hand_tracked || hand_lin_rms < 0.04);

        // Map RMS velocities into normalized stillness scores:
        // - Head angular: <= 0.03 rad/s (~1.7°/s) -> 1.0; >= 0.45 rad/s (~25°/s) -> 0.0
        // - Head linear:  <= 0.01 m/s -> 1.0; >= 0.20 m/s -> 0.0
        // - Hand linear:  <= 0.03 m/s (or idle) -> 1.0; >= 0.35 m/s -> 0.0
        let ang_score = inverse_lerp_clamped(head_ang_rms, 0.45, 0.03);
        let lin_score = inverse_lerp_clamped(head_lin_rms, 0.20, 0.01);
        let hand_score = if controllers_idle {
            1.0
        } else {
            inverse_lerp_clamped(hand_lin_rms, 0.35, 0.03)
        };

        let raw_stillness =
            (0.55 * ang_score + 0.25 * lin_score + 0.20 * hand_score).clamp(0.0, 1.0);

        // Exponential smoothing (tau = 0.6s) gives responsive decay on jitter and gentle rise when calm.
        let alpha = 1.0 - (-dt / 0.6).exp();
        self.smoothed_stillness += (raw_stillness - self.smoothed_stillness) * alpha;
        self.smoothed_stillness = self.smoothed_stillness.clamp(0.0, 1.0);

        (
            head_ang_rms,
            head_lin_rms,
            hand_lin_rms,
            controllers_idle,
            self.smoothed_stillness,
        )
    }
}

/// Computes `(total_deviation_deg, signed_yaw_offset_deg, signed_pitch_offset_deg)` from
/// `head_world_pose` toward `anchor_world_pos`.
pub fn compute_gaze_offsets(head_world_pose: Transform, anchor_world_pos: Vec3) -> (f32, f32, f32) {
    let to_anchor = anchor_world_pos - head_world_pose.translation;
    let dist_sq = to_anchor.length_squared();
    if !dist_sq.is_finite() || dist_sq <= 1e-8 {
        return (0.0, 0.0, 0.0);
    }

    let dir_world = to_anchor / dist_sq.sqrt();
    let head_rot = crate::calibration::safe_normalize_quat(head_world_pose.rotation);
    let head_forward = head_rot * Vec3::NEG_Z;
    let total_deg = head_forward
        .dot(dir_world)
        .clamp(-1.0, 1.0)
        .acos()
        .to_degrees();

    // Express target direction in head-local space (-Z forward, +X right, +Y up).
    let dir_local = head_rot.inverse() * dir_world;
    let yaw_deg = dir_local.x.atan2(-dir_local.z).to_degrees();
    let horiz_len = (dir_local.x * dir_local.x + dir_local.z * dir_local.z).sqrt();
    let pitch_deg = dir_local.y.atan2(horiz_len).to_degrees();

    (total_deg, yaw_deg, pitch_deg)
}

/// Updates [`XrTelemetry`] every frame in `ComplySet::XrTelemetry`.
pub fn update_xr_telemetry(
    time: Res<Time>,
    snapshot: Res<XrInputSnapshot>,
    anchors: Query<(&FocalAnchor, Option<&GlobalTransform>, &Transform)>,
    mut tracker: ResMut<MotionWindowTracker>,
    mut telemetry: ResMut<XrTelemetry>,
) {
    // 1. Select highest-priority active FocalAnchor.
    let best_anchor_pos = anchors
        .iter()
        .filter(|(anchor, _, _)| anchor.active)
        .max_by_key(|(anchor, _, _)| anchor.priority)
        .map(|(_, global, local)| {
            global
                .filter(|g| g.translation().is_finite() && *g != &GlobalTransform::IDENTITY)
                .map(|g| g.translation())
                .unwrap_or(local.translation)
        });

    if let Some(anchor_pos) = best_anchor_pos {
        let (dev, yaw, pitch) = compute_gaze_offsets(snapshot.head_world_pose, anchor_pos);
        telemetry.has_focal_anchor = true;
        telemetry.gaze_deviation_deg = dev;
        telemetry.gaze_yaw_offset_deg = yaw;
        telemetry.gaze_pitch_offset_deg = pitch;
    } else {
        telemetry.has_focal_anchor = false;
        telemetry.gaze_deviation_deg = 0.0;
        telemetry.gaze_yaw_offset_deg = 0.0;
        telemetry.gaze_pitch_offset_deg = 0.0;
    }

    // 2. Rolling 5-second stillness RMS & controller idle detection.
    let (ang_rms, lin_rms, hand_rms, controllers_idle, stillness) =
        tracker.record(&snapshot, time.delta_secs());
    telemetry.head_angular_rms_rad_s = ang_rms;
    telemetry.head_linear_rms_m_s = lin_rms;
    telemetry.controller_linear_rms_m_s = hand_rms;
    telemetry.controllers_idle = controllers_idle;
    telemetry.stillness_metric = stillness;
}

fn inverse_lerp_clamped(value: f32, edge0: f32, edge1: f32) -> f32 {
    if (edge1 - edge0).abs() < 1e-6 {
        return 0.0;
    }
    ((value - edge0) / (edge1 - edge0)).clamp(0.0, 1.0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::math::{EulerRot, Quat};

    #[test]
    fn gaze_angle_math_reports_accurate_deviation_and_signed_offsets() {
        let head = Transform::from_xyz(0.0, 1.35, 0.0);

        // Dead ahead (-Z) -> 0 deg.
        let (dev, yaw, pitch) = compute_gaze_offsets(head, Vec3::new(0.0, 1.35, -2.0));
        assert!(dev.abs() < 1e-3);
        assert!(yaw.abs() < 1e-3);
        assert!(pitch.abs() < 1e-3);

        // 45 deg to the right (+X, -Z).
        let (dev, yaw, pitch) = compute_gaze_offsets(head, Vec3::new(2.0, 1.35, -2.0));
        assert!((dev - 45.0).abs() < 0.05);
        assert!((yaw - 45.0).abs() < 0.05);
        assert!(pitch.abs() < 0.05);

        // 30 deg above center (+Y, -Z).
        let y_offset = 2.0 * 30.0_f32.to_radians().tan();
        let (dev, yaw, pitch) = compute_gaze_offsets(head, Vec3::new(0.0, 1.35 + y_offset, -2.0));
        assert!((dev - 30.0).abs() < 0.05);
        assert!(yaw.abs() < 0.05);
        assert!((pitch - 30.0).abs() < 0.05);

        // Directly behind (+Z) -> 180 deg.
        let (dev, _, _) = compute_gaze_offsets(head, Vec3::new(0.0, 1.35, 2.0));
        assert!((dev - 180.0).abs() < 0.05);
    }

    #[test]
    fn stillness_rises_when_calm_and_decays_under_synthetic_jitter() {
        let mut tracker = MotionWindowTracker::new(5.0);
        let mut snap = XrInputSnapshot {
            head_tracked: true,
            head_local_pose: Transform::from_xyz(0.0, 1.35, 0.0),
            ..Default::default()
        };

        // 4 seconds of calm stillness -> stillness_metric should climb above 0.95.
        let mut stillness = 0.0;
        for _ in 0..80 {
            let (_, _, _, idle, s) = tracker.record(&snap, 0.05);
            assert!(idle);
            stillness = s;
        }
        assert!(
            stillness > 0.95,
            "expected calm stillness > 0.95, got {stillness}"
        );

        // 2.5 seconds of active head jitter + hand movement -> stillness_metric should drop sharply.
        snap.left.tracked = true;
        let mut last_idle = true;
        for i in 0..50 {
            let sign = if i % 2 == 0 { 1.0 } else { -1.0 };
            snap.head_local_pose.rotation =
                Quat::from_euler(EulerRot::YXZ, sign * 0.12, sign * 0.06, 0.0);
            snap.head_local_pose.translation = Vec3::new(sign * 0.02, 1.35, 0.0);
            snap.left.local_pose.translation = Vec3::new(-0.24 + sign * 0.04, 1.1, -0.4);
            let (_, _, _, idle, s) = tracker.record(&snap, 0.05);
            last_idle = idle;
            stillness = s;
        }
        assert!(!last_idle, "expected controllers not idle during jitter");
        assert!(
            stillness < 0.20,
            "expected jitter stillness < 0.20, got {stillness}"
        );

        // Return to calm for 7.5 seconds -> 5s rolling window flushes and smoother recovers > 0.95.
        snap.head_local_pose = Transform::from_xyz(0.0, 1.35, 0.0);
        snap.left.local_pose = Transform::from_xyz(-0.24, 1.1, -0.4);
        for _ in 0..150 {
            let (_, _, _, _, s) = tracker.record(&snap, 0.05);
            stillness = s;
        }
        assert!(
            stillness > 0.95,
            "expected recovered stillness > 0.95, got {stillness}"
        );
    }

    #[test]
    fn elastic_restraint_tension_is_zero_in_deadzone_and_rises_monotonically_with_distance() {
        let rest = Vec3::new(-0.44, 0.80, -0.34);

        // Exact rest & inside 3.5 cm deadzone -> strictly 0.0 tension.
        let (d0, t0, _) = compute_elastic_restraint_tension(
            rest,
            rest,
            RESTRAINT_REST_DEADZONE_M,
            DEFAULT_RESTRAINT_MAX_STRETCH_M,
        );
        assert_eq!(d0, 0.0);
        assert_eq!(t0, 0.0);

        let (_, t_dead, _) = compute_elastic_restraint_tension(
            rest + Vec3::new(-0.02, 0.02, 0.0),
            rest,
            RESTRAINT_REST_DEADZONE_M,
            DEFAULT_RESTRAINT_MAX_STRETCH_M,
        );
        assert_eq!(
            t_dead, 0.0,
            "micro-movement inside deadzone must remain 0.0"
        );

        // Monotonic rise with distance + pull_back_dir points back toward rest.
        let mut prev_t = 0.0_f32;
        for step in 1..=10 {
            let offset_m =
                RESTRAINT_REST_DEADZONE_M + (step as f32 / 10.0) * DEFAULT_RESTRAINT_MAX_STRETCH_M;
            let hand = rest + Vec3::new(-offset_m, 0.0, 0.0);
            let (dist, tension, dir) = compute_elastic_restraint_tension(
                hand,
                rest,
                RESTRAINT_REST_DEADZONE_M,
                DEFAULT_RESTRAINT_MAX_STRETCH_M,
            );
            assert!((dist - offset_m).abs() < 1e-4);
            assert!(
                tension > prev_t,
                "tension must increase strictly monotonically with stretch (step={step}, prev={prev_t}, cur={tension})"
            );
            assert!(
                (dir - Vec3::X).length() < 1e-4,
                "pull-back dir must point toward rest"
            );
            prev_t = tension;
        }
        assert!((prev_t - 1.0).abs() < 1e-4);
    }
}
