use bevy::ecs::message::{Message, MessageReader, MessageWriter};
use bevy::ecs::query::With;
use bevy::ecs::resource::Resource;
use bevy::ecs::system::{Query, Res, ResMut};
use bevy::math::{Quat, Vec3};
use bevy::time::Time;
use bevy::transform::components::Transform;
use comply_safety::{ComfortConfig, PostureMode};
use tracing::info;

use crate::input::XrInputSnapshot;
use crate::rig::RigRoot;

/// Standard world-space seated eye origin that calibrated postures align to.
pub const DEFAULT_WORLD_EYE_ORIGIN: Vec3 = Vec3::new(0.0, 1.35, 0.0);

/// Default smooth reorientation duration (seconds) when calibrating posture.
pub const DEFAULT_CALIBRATION_BLEND_SECS: f32 = 0.15;

/// Request to capture the user's current HMD pose and align the tracking root horizon.
#[derive(Message, Debug, Clone, Copy, Default)]
pub struct CalibratePostureEvent {
    /// Overrides `ComfortConfig.default_posture` when `Some`.
    pub mode: Option<PostureMode>,
    /// If `true`, snaps `RigRoot` immediately instead of smoothly blending over `blend_duration_secs`.
    pub instant: bool,
}

/// Active seated or reclined posture calibration applied to [`RigRoot`].
///
/// Never mutates HMD camera orientation; instead applies an inverse transform to `RigRoot`
/// so looking comfortably forward (even lying flat looking upward) maps to world `-Z` with level horizon.
#[derive(Resource, Debug, Clone, Copy, PartialEq)]
pub struct PostureCalibration {
    pub active_mode: PostureMode,
    /// Target rotation applied to `RigRoot` (`ReclineOffset`).
    pub recline_quat: Quat,
    /// Target translation applied to `RigRoot`.
    pub origin_offset: Vec3,
    /// Virtual optical focal distance synced from `ComfortConfig`.
    pub visor_distance_m: f32,
    /// Target eye origin in world space.
    pub world_eye_origin: Vec3,
    /// Whether calibration has been triggered at least once.
    pub calibrated: bool,
    /// Duration of smooth blend when reorienting `RigRoot`.
    pub blend_duration_secs: f32,
    blend_start_rot: Quat,
    blend_start_pos: Vec3,
    blend_elapsed: f32,
}

impl Default for PostureCalibration {
    fn default() -> Self {
        Self {
            active_mode: PostureMode::Reclined,
            recline_quat: Quat::IDENTITY,
            origin_offset: Vec3::ZERO,
            visor_distance_m: 2.1,
            world_eye_origin: DEFAULT_WORLD_EYE_ORIGIN,
            calibrated: false,
            blend_duration_secs: DEFAULT_CALIBRATION_BLEND_SECS,
            blend_start_rot: Quat::IDENTITY,
            blend_start_pos: Vec3::ZERO,
            blend_elapsed: DEFAULT_CALIBRATION_BLEND_SECS,
        }
    }
}

#[inline]
pub(crate) fn safe_normalize_quat(q: Quat) -> Quat {
    let len_sq = q.length_squared();
    if len_sq.is_finite() && len_sq > 1e-12 {
        q.normalize()
    } else {
        Quat::IDENTITY
    }
}

impl PostureCalibration {
    /// Computes the target `(recline_quat, origin_offset)` that aligns `head_local_pose`
    /// to `world_eye_origin` facing `-Z` (world forward).
    pub fn compute_root_alignment(
        head_local_pose: Transform,
        mode: PostureMode,
        world_eye_origin: Vec3,
    ) -> (Quat, Vec3) {
        let head_rot = safe_normalize_quat(head_local_pose.rotation);
        let recline_quat = match mode {
            PostureMode::Reclined => {
                // Pure quaternion inverse avoids gimbal lock even when lying flat (+75° to +90° pitch).
                safe_normalize_quat(head_rot.inverse())
            }
            PostureMode::Upright => {
                // Yaw-only recenter preserves real-world gravity vertical when sitting upright.
                let forward = head_rot * Vec3::NEG_Z;
                let flat_len_sq = forward.x * forward.x + forward.z * forward.z;
                if flat_len_sq.is_finite() && flat_len_sq > 1e-6 {
                    let yaw = (-forward.x).atan2(-forward.z);
                    safe_normalize_quat(Quat::from_rotation_y(-yaw))
                } else {
                    Quat::IDENTITY
                }
            }
        };

        let origin_offset = world_eye_origin - (recline_quat * head_local_pose.translation);
        (recline_quat, origin_offset)
    }

    /// Captures `head_local_pose` as the new neutral horizon and starts a smooth (or instant) blend.
    pub fn capture(
        &mut self,
        head_local_pose: Transform,
        current_root_tf: Transform,
        mode: PostureMode,
        instant: bool,
    ) {
        let (target_rot, target_pos) =
            Self::compute_root_alignment(head_local_pose, mode, self.world_eye_origin);

        self.active_mode = mode;
        self.recline_quat = target_rot;
        self.origin_offset = target_pos;
        self.calibrated = true;

        if instant || self.blend_duration_secs <= 1e-5 {
            self.blend_start_rot = target_rot;
            self.blend_start_pos = target_pos;
            self.blend_elapsed = self.blend_duration_secs;
        } else {
            self.blend_start_rot = current_root_tf.rotation;
            self.blend_start_pos = current_root_tf.translation;
            self.blend_elapsed = 0.0;
        }
    }

    /// Advances the calibration blend by `dt` seconds and returns the `Transform` to apply to `RigRoot`.
    pub fn sample_root_transform(&mut self, dt: f32) -> Transform {
        if !self.calibrated {
            return Transform::IDENTITY;
        }

        if self.blend_duration_secs <= 1e-5 || self.blend_elapsed >= self.blend_duration_secs {
            return Transform {
                translation: self.origin_offset,
                rotation: self.recline_quat,
                scale: Vec3::ONE,
            };
        }

        self.blend_elapsed = (self.blend_elapsed + dt.max(0.0)).min(self.blend_duration_secs);
        let raw_t = (self.blend_elapsed / self.blend_duration_secs).clamp(0.0, 1.0);
        // Smoothstep easing for gentle, non-jarring visual horizon shift.
        let smooth_t = raw_t * raw_t * (3.0 - 2.0 * raw_t);

        Transform {
            translation: self.blend_start_pos.lerp(self.origin_offset, smooth_t),
            rotation: safe_normalize_quat(
                safe_normalize_quat(self.blend_start_rot)
                    .slerp(safe_normalize_quat(self.recline_quat), smooth_t),
            ),
            scale: Vec3::ONE,
        }
    }

    /// Returns `true` when the smooth calibration blend has finished settling.
    pub fn is_settled(&self) -> bool {
        !self.calibrated
            || self.blend_duration_secs <= 1e-5
            || self.blend_elapsed >= self.blend_duration_secs
    }
}

/// Emits [`CalibratePostureEvent`] when the user triggers calibration via `XrInputSnapshot`.
pub fn forward_calibrate_input(
    snapshot: Res<XrInputSnapshot>,
    mut writer: MessageWriter<CalibratePostureEvent>,
) {
    if snapshot.meta.calibrate_posture_pressed {
        writer.write(CalibratePostureEvent {
            mode: None,
            instant: false,
        });
    }
}

/// Applies [`CalibratePostureEvent`] requests and updates [`RigRoot`]'s transform cleanly.
pub fn update_posture_calibration(
    time: Res<Time>,
    comfort: Res<ComfortConfig>,
    snapshot: Res<XrInputSnapshot>,
    mut events: MessageReader<CalibratePostureEvent>,
    mut calibration: ResMut<PostureCalibration>,
    mut root_query: Query<&mut Transform, With<RigRoot>>,
) {
    calibration.visor_distance_m = comfort.visor_distance_m;

    let Ok(mut root_tf) = root_query.single_mut() else {
        return;
    };

    for event in events.read() {
        if !snapshot.head_tracked {
            continue;
        }
        let mode = event.mode.unwrap_or(comfort.default_posture);
        calibration.capture(snapshot.head_local_pose, *root_tf, mode, event.instant);
        info!(
            target: "comply::xr",
            ?mode,
            instant = event.instant,
            visor_distance_m = calibration.visor_distance_m,
            "Captured posture calibration"
        );
    }

    if calibration.calibrated {
        *root_tf = calibration.sample_root_transform(time.delta_secs());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::math::EulerRot;

    #[test]
    fn reclined_calibration_aligns_75_deg_upward_pitch_to_world_forward() {
        let pitch_rad = 75.0_f32.to_radians();
        let yaw_rad = 22.0_f32.to_radians();
        let head_local = Transform {
            translation: Vec3::new(0.2, 0.65, 0.3),
            rotation: Quat::from_euler(EulerRot::YXZ, yaw_rad, pitch_rad, 0.0),
            scale: Vec3::ONE,
        };

        let (recline_quat, origin_offset) = PostureCalibration::compute_root_alignment(
            head_local,
            PostureMode::Reclined,
            DEFAULT_WORLD_EYE_ORIGIN,
        );

        let root_tf = Transform {
            translation: origin_offset,
            rotation: recline_quat,
            scale: Vec3::ONE,
        };
        let world_head = root_tf.mul_transform(head_local);

        assert!(
            (world_head.translation - DEFAULT_WORLD_EYE_ORIGIN).length() < 1e-4,
            "world head pos should match eye origin: {:?}",
            world_head.translation
        );
        let world_forward = world_head.rotation * Vec3::NEG_Z;
        assert!(
            world_forward.dot(Vec3::NEG_Z) > 0.9999,
            "world forward should align to -Z: {world_forward:?}"
        );
    }

    #[test]
    fn upright_calibration_recenters_yaw_and_preserves_pitch() {
        let pitch_rad = 20.0_f32.to_radians();
        let yaw_rad = -45.0_f32.to_radians();
        let head_local = Transform {
            translation: Vec3::new(-0.3, 1.4, 0.1),
            rotation: Quat::from_euler(EulerRot::YXZ, yaw_rad, pitch_rad, 0.0),
            scale: Vec3::ONE,
        };

        let (recline_quat, origin_offset) = PostureCalibration::compute_root_alignment(
            head_local,
            PostureMode::Upright,
            DEFAULT_WORLD_EYE_ORIGIN,
        );
        let world_head = Transform {
            translation: origin_offset,
            rotation: recline_quat,
            scale: Vec3::ONE,
        }
        .mul_transform(head_local);

        let world_forward = world_head.rotation * Vec3::NEG_Z;
        // Horizontal X component is zeroed (centered on -Z), while upward pitch (+Y) is preserved.
        assert!(world_forward.x.abs() < 1e-4);
        assert!(world_forward.z < 0.0);
        assert!((world_forward.y - pitch_rad.sin()).abs() < 1e-4);
    }
}
