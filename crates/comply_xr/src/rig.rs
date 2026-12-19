use bevy::camera::visibility::Visibility;
use bevy::ecs::component::Component;
use bevy::ecs::query::{With, Without};
use bevy::ecs::resource::Resource;
use bevy::ecs::system::{Query, ResMut};
use bevy::math::{UVec2, Vec2};
use bevy::transform::components::Transform;

use crate::input::{HandSide, XrInputSnapshot};

/// Shared render layer visible to all cameras (world geometry, mono video, UI).
pub const RENDER_LAYER_WORLD: usize = 0;

/// Stereoscopic left-eye render layer (visible to OpenXR `XrCamera(0)` and Desktop Simulator).
pub const RENDER_LAYER_LEFT_EYE: usize = 1;

/// Stereoscopic right-eye render layer (visible to OpenXR `XrCamera(1)`).
pub const RENDER_LAYER_RIGHT_EYE: usize = 2;

/// Backend-agnostic marker on active OpenXR eye cameras (`FEAT-57`), decoupling `comply_visuals`
/// from `bevy_mod_xr`/`bevy_mod_openxr`.
#[derive(Component, Debug, Clone, Copy, Eq, PartialEq, Hash)]
pub struct XrEyeCamera(pub HandSide);

/// Backend-agnostic OpenXR mirror telemetry synced each frame for `comply_visuals::VrMirrorPlugin`.
#[derive(Resource, Debug, Clone, Copy, PartialEq)]
pub struct XrMirrorRuntimeState {
    pub should_render: bool,
    pub left_optical_center_uv: Vec2,
    pub right_optical_center_uv: Vec2,
    pub eye_resolution: UVec2,
}

impl Default for XrMirrorRuntimeState {
    fn default() -> Self {
        Self {
            should_render: false,
            left_optical_center_uv: Vec2::splat(0.5),
            right_optical_center_uv: Vec2::splat(0.5),
            eye_resolution: UVec2::ZERO,
        }
    }
}

/// Computes normalized `(u, v)` optical center (`0..1`, `y=0` top) from asymmetrical OpenXR FOV
/// half-angles (in radians). Non-finite or degenerate FOV inputs fall back to `(0.5, 0.5)`.
pub fn compute_openxr_optical_center_uv(
    angle_left: f32,
    angle_right: f32,
    angle_down: f32,
    angle_up: f32,
) -> Vec2 {
    if !angle_left.is_finite()
        || !angle_right.is_finite()
        || !angle_down.is_finite()
        || !angle_up.is_finite()
    {
        return Vec2::splat(0.5);
    }

    let tan_l = angle_left.tan();
    let tan_r = angle_right.tan();
    let tan_d = angle_down.tan();
    let tan_u = angle_up.tan();

    let span_x = tan_r - tan_l;
    let span_y = tan_u - tan_d;

    let u = if span_x.abs() > 1e-4 {
        (-tan_l / span_x).clamp(0.15, 0.85)
    } else {
        0.5
    };
    let v = if span_y.abs() > 1e-4 {
        (tan_u / span_y).clamp(0.15, 0.85)
    } else {
        0.5
    };
    Vec2::new(u, v)
}

/// Spatial origin of the user's tracking space (aligned by posture calibration in FEAT-04).
#[derive(Component, Debug, Clone, Copy, Default)]
#[require(Transform, Visibility)]
pub struct RigRoot;

/// Entity tracking the user's HMD / desktop simulator head pose under [`RigRoot`].
#[derive(Component, Debug, Clone, Copy, Default)]
#[require(Transform, Visibility)]
pub struct RigHead;

/// Entity tracking a left or right controller/hand pose under [`RigRoot`].
#[derive(Component, Debug, Clone, Copy, Eq, PartialEq, Hash)]
#[require(Transform, Visibility)]
pub struct RigHand(pub HandSide);

/// Mirrors local and world transforms from [`RigRoot`], [`RigHead`], and [`RigHand`] into
/// [`XrInputSnapshot`] with zero-frame lag after posture calibration updates [`RigRoot`].
pub fn sync_rig_poses_to_snapshot(
    root_query: Query<&Transform, With<RigRoot>>,
    head_query: Query<&Transform, (With<RigHead>, Without<RigRoot>)>,
    hand_query: Query<(&RigHand, &Transform), (Without<RigRoot>, Without<RigHead>)>,
    mut snapshot: ResMut<XrInputSnapshot>,
) {
    let root_tf = root_query.single().copied().unwrap_or(Transform::IDENTITY);

    if let Ok(local) = head_query.single() {
        snapshot.head_local_pose = *local;
        snapshot.head_world_pose = root_tf.mul_transform(*local);
    }

    for (hand, local) in &hand_query {
        let target = match hand.0 {
            HandSide::Left => &mut snapshot.left,
            HandSide::Right => &mut snapshot.right,
        };
        target.local_pose = *local;
        target.world_pose = root_tf.mul_transform(*local);
    }
}
