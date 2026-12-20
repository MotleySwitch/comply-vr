use bevy::asset::Assets;
use bevy::camera::visibility::Visibility;
use bevy::color::Color;
use bevy::ecs::component::Component;
use bevy::ecs::entity::Entity;
use bevy::ecs::hierarchy::ChildOf;
use bevy::ecs::message::MessageReader;
use bevy::ecs::query::With;
use bevy::ecs::resource::Resource;
use bevy::ecs::system::{Commands, Query, Res, ResMut};
use bevy::math::primitives::{Cone, Cylinder};
use bevy::math::{EulerRot, Quat, Vec3};
use bevy::mesh::{Mesh, Mesh3d, Meshable};
use bevy::pbr::{MeshMaterial3d, StandardMaterial};
use bevy::time::Time;
use bevy::transform::components::Transform;
use comply_xr::{
    CalibratePostureEvent, DEFAULT_WORLD_EYE_ORIGIN, FocalAnchor, HandSide, XrBackendMode,
    XrInputSnapshot,
};

use crate::mesh_kit::{build_beveled_cuboid, merge_meshes};
use crate::reception::room::{ReceptionKioskMount, ReceptionLoungeEntity};
use crate::reception::types::{ArmrestCalibrationState, IntakeLobbyEntity};
use crate::vr_world_ui::{VR_UI_PANEL_WIDTH_M, VrUiPointerState};

/// Close-range physical paper sheet dimensions on the VR intake clipboard (exact 16:9 matching `1920x1080`).
pub const CLIPBOARD_SHEET_WIDTH_M: f32 = 0.66;
pub const CLIPBOARD_SHEET_HEIGHT_M: f32 = 0.37125;

/// Uniform scale ratio mapping the distant `2.14 m` panel quad cleanly down to clipboard sheet dimensions.
pub const CLIPBOARD_SCALE_RATIO: f32 = CLIPBOARD_SHEET_WIDTH_M / VR_UI_PANEL_WIDTH_M;

/// Ergonomic arm's-length reading position in world space (~0.68 m forward, slightly below eye level).
pub const CLIPBOARD_REST_POS: Vec3 = Vec3::new(0.0, DEFAULT_WORLD_EYE_ORIGIN.y - 0.12, -0.68);

/// Negative X rotation tilts the clipboard's front face (+Z) upward ~20° toward the viewer's eyes.
pub const CLIPBOARD_REST_PITCH_RAD: f32 = -0.349_065_84; // -20 degrees

/// Smooth "handed to subject" arrival origin near the reception desk edge.
pub const CLIPBOARD_HANDOFF_START_POS: Vec3 = Vec3::new(0.0, 0.88, -1.28);
pub const CLIPBOARD_HANDOFF_START_PITCH_RAD: f32 = -0.907_571_2; // -52 degrees (nearly flat on desk)
pub const CLIPBOARD_HANDOFF_DURATION_SECS: f32 = 0.65;

/// Single-hand VR grip pickup proximity & comfortable parked distance bounds.
pub const CLIPBOARD_GRAB_PROXIMITY_M: f32 = 0.35;
pub const CLIPBOARD_MIN_DIST_M: f32 = 0.48;
pub const CLIPBOARD_MAX_DIST_M: f32 = 1.35;

/// Close-range stylus nib engagement distance & paper contact tap threshold.
pub const CLIPBOARD_STYLUS_ENGAGE_DIST_M: f32 = 0.18;
pub const CLIPBOARD_POKE_TOUCH_DIST_M: f32 = 0.02;

/// Marker on the root 3D clipboard assembly entity (`FEAT-58`).
#[derive(Component, Debug, Clone, Copy)]
pub struct ReceptionClipboard;

/// Marker on the side-docked stylus pen mesh (hidden when the user is actively holding/pointing stylus).
#[derive(Component, Debug, Clone, Copy)]
pub struct ReceptionClipboardDockedPen;

/// Tracks diegetic clipboard arrival animation, single-hand VR grab state, and parked pose (`FEAT-58`).
#[derive(Resource, Debug, Clone)]
pub struct ReceptionClipboardState {
    pub handoff_progress: f32,
    pub current_pose: Transform,
    pub custom_parked_pose: Option<Transform>,
    pub grabbed_hand: Option<HandSide>,
    pub grab_local_offset: Transform,
    pub prev_left_grip: bool,
    pub prev_right_grip: bool,
    pub stylus_active: bool,
}

impl Default for ReceptionClipboardState {
    fn default() -> Self {
        Self {
            handoff_progress: 0.0,
            current_pose: Self::handoff_start_pose(),
            custom_parked_pose: None,
            grabbed_hand: None,
            grab_local_offset: Transform::IDENTITY,
            prev_left_grip: false,
            prev_right_grip: false,
            stylus_active: false,
        }
    }
}

impl ReceptionClipboardState {
    pub fn default_reading_pose() -> Transform {
        Transform {
            translation: CLIPBOARD_REST_POS,
            rotation: Quat::from_rotation_x(CLIPBOARD_REST_PITCH_RAD),
            scale: Vec3::ONE,
        }
    }

    pub fn handoff_start_pose() -> Transform {
        Transform {
            translation: CLIPBOARD_HANDOFF_START_POS,
            rotation: Quat::from_rotation_x(CLIPBOARD_HANDOFF_START_PITCH_RAD),
            scale: Vec3::ONE,
        }
    }

    pub fn reset_for_lobby(&mut self) {
        self.handoff_progress = 0.0;
        self.current_pose = Self::handoff_start_pose();
        self.custom_parked_pose = None;
        self.grabbed_hand = None;
        self.grab_local_offset = Transform::IDENTITY;
        self.prev_left_grip = false;
        self.prev_right_grip = false;
        self.stylus_active = false;
    }

    pub fn recenter(&mut self) {
        self.handoff_progress = 1.0;
        self.custom_parked_pose = None;
        self.grabbed_hand = None;
        self.grab_local_offset = Transform::IDENTITY;
        self.current_pose = Self::default_reading_pose();
    }

    pub fn clear_grab_for_exit(&mut self) {
        self.grabbed_hand = None;
        self.prev_left_grip = false;
        self.prev_right_grip = false;
        self.stylus_active = false;
    }
}

/// Computes `child` relative to `parent` (`parent.inverse() * child`) cleanly for VR rigid grabs.
pub fn transform_inverse_relative(parent: Transform, child: Transform) -> Transform {
    let inv_rot = parent.rotation.inverse();
    Transform {
        translation: inv_rot * (child.translation - parent.translation),
        rotation: inv_rot * child.rotation,
        scale: Vec3::ONE,
    }
}

/// Clamps a released clipboard pose into a comfortable VR reading shell `[0.48 m, 1.35 m]` around
/// `head_pos` and prevents extreme upside-down roll.
pub fn clamp_clipboard_parked_pose(pose: Transform, head_pos: Vec3) -> Transform {
    let delta = pose.translation - head_pos;
    let dist = delta.length();
    let clamped_offset = if dist < 1e-4 {
        Vec3::new(0.0, -0.12, -CLIPBOARD_MIN_DIST_M)
    } else {
        delta / dist * dist.clamp(CLIPBOARD_MIN_DIST_M, CLIPBOARD_MAX_DIST_M)
    };

    let (yaw, pitch, roll) = pose.rotation.to_euler(EulerRot::YXZ);
    let clamped_pitch = pitch.clamp(-65.0_f32.to_radians(), 35.0_f32.to_radians());
    let clamped_roll = roll.clamp(-22.0_f32.to_radians(), 22.0_f32.to_radians());

    Transform {
        translation: head_pos + clamped_offset,
        rotation: Quat::from_euler(EulerRot::YXZ, yaw, clamped_pitch, clamped_roll),
        scale: Vec3::ONE,
    }
}

/// Spawns the 3D beveled walnut/slate **Clinical Intake Clipboard** prop handed smoothly to the subject.
pub fn spawn_reception_clipboard(
    commands: &mut Commands,
    meshes: Option<&mut Assets<Mesh>>,
    materials: Option<&mut Assets<StandardMaterial>>,
) -> Entity {
    let root = commands
        .spawn((
            IntakeLobbyEntity,
            ReceptionLoungeEntity,
            ReceptionKioskMount,
            ReceptionClipboard,
            FocalAnchor {
                priority: 6,
                active: true,
            },
            ReceptionClipboardState::handoff_start_pose(),
            Visibility::Inherited,
        ))
        .id();

    let (Some(meshes), Some(materials)) = (meshes, materials) else {
        return root;
    };

    let board_w = CLIPBOARD_SHEET_WIDTH_M + 0.036;
    let board_h = CLIPBOARD_SHEET_HEIGHT_M + 0.068;

    // 1. Beveled dark walnut / clinical slate clipboard backing board
    let board_mat = materials.add(StandardMaterial {
        base_color: Color::srgb(0.24, 0.17, 0.12),
        perceptual_roughness: 0.44,
        metallic: 0.04,
        ..Default::default()
    });
    let board_mesh = build_beveled_cuboid(Vec3::new(board_w, board_h, 0.010), 0.008);
    commands.spawn((
        IntakeLobbyEntity,
        ReceptionLoungeEntity,
        ChildOf(root),
        Mesh3d(meshes.add(board_mesh)),
        MeshMaterial3d(board_mat),
        Transform::from_xyz(0.0, 0.016, -0.012),
        Visibility::Inherited,
    ));

    // 2. Layered matte ivory cardstock pad sitting cleanly behind the crisp VrWorldUiPanel sheet
    let paper_pad_mat = materials.add(StandardMaterial {
        base_color: Color::srgb(0.955, 0.938, 0.902),
        perceptual_roughness: 0.88,
        metallic: 0.0,
        ..Default::default()
    });
    let paper_pad_mesh = build_beveled_cuboid(
        Vec3::new(
            CLIPBOARD_SHEET_WIDTH_M + 0.006,
            CLIPBOARD_SHEET_HEIGHT_M + 0.006,
            0.004,
        ),
        0.0015,
    );
    commands.spawn((
        IntakeLobbyEntity,
        ReceptionLoungeEntity,
        ChildOf(root),
        Mesh3d(meshes.add(paper_pad_mesh)),
        MeshMaterial3d(paper_pad_mat),
        Transform::from_xyz(0.0, 0.0, -0.0045),
        Visibility::Inherited,
    ));

    // 3. Brushed steel top spring-clip mechanism gripping the top margin of the form
    let clip_metal_mat = materials.add(StandardMaterial {
        base_color: Color::srgb(0.76, 0.79, 0.83),
        perceptual_roughness: 0.26,
        metallic: 0.88,
        ..Default::default()
    });
    let top_edge_y = CLIPBOARD_SHEET_HEIGHT_M * 0.5;
    let clip_mesh = merge_meshes(&[
        // Back base anchor plate
        (
            build_beveled_cuboid(Vec3::new(0.145, 0.036, 0.007), 0.003),
            Transform::from_xyz(0.0, top_edge_y + 0.025, -0.003),
        ),
        // Upper spring lever & arched finger tab
        (
            build_beveled_cuboid(Vec3::new(0.095, 0.022, 0.008), 0.003),
            Transform::from_xyz(0.0, top_edge_y + 0.034, 0.005)
                .with_rotation(Quat::from_rotation_x(0.18)),
        ),
        // Front clamping bar pressing lightly over top header margin
        (
            build_beveled_cuboid(Vec3::new(0.138, 0.014, 0.006), 0.0025),
            Transform::from_xyz(0.0, top_edge_y + 0.008, 0.005),
        ),
        // Twin spring pivot ears & rivets
        (
            build_beveled_cuboid(Vec3::new(0.012, 0.024, 0.012), 0.002),
            Transform::from_xyz(-0.048, top_edge_y + 0.024, 0.002),
        ),
        (
            build_beveled_cuboid(Vec3::new(0.012, 0.024, 0.012), 0.002),
            Transform::from_xyz(0.048, top_edge_y + 0.024, 0.002),
        ),
    ]);
    commands.spawn((
        IntakeLobbyEntity,
        ReceptionLoungeEntity,
        ChildOf(root),
        Mesh3d(meshes.add(clip_mesh)),
        MeshMaterial3d(clip_metal_mat),
        Transform::IDENTITY,
        Visibility::Inherited,
    ));

    // 4. Docked clinical stylus pen on the right rim (hidden when subject aims up close in stylus mode)
    let stylus_mat = materials.add(StandardMaterial {
        base_color: Color::srgb(0.16, 0.44, 0.48),
        perceptual_roughness: 0.34,
        metallic: 0.32,
        ..Default::default()
    });
    let stylus_mesh = merge_meshes(&[
        (
            Cylinder::new(0.005, 0.135).mesh().resolution(10).into(),
            Transform::IDENTITY,
        ),
        (
            Cone::new(0.005, 0.018).mesh().resolution(10).into(),
            Transform::from_xyz(0.0, -0.076, 0.0)
                .with_rotation(Quat::from_rotation_x(std::f32::consts::PI)),
        ),
        (
            build_beveled_cuboid(Vec3::new(0.016, 0.026, 0.014), 0.003),
            Transform::from_xyz(-0.010, 0.01, -0.003),
        ),
    ]);
    commands.spawn((
        IntakeLobbyEntity,
        ReceptionLoungeEntity,
        ReceptionClipboardDockedPen,
        ChildOf(root),
        Mesh3d(meshes.add(stylus_mesh)),
        MeshMaterial3d(stylus_mat),
        Transform::from_xyz(board_w * 0.5 + 0.004, 0.0, 0.001),
        Visibility::Inherited,
    ));

    root
}

/// Updates the Reception Lounge clipboard arrival glide, `[C]` / posture re-centering,
/// single-hand VR grip grab/reposition, and docked stylus pen visibility (`FEAT-58`).
#[allow(clippy::too_many_arguments)]
pub fn update_reception_clipboard(
    time: Option<Res<Time>>,
    backend: Option<Res<XrBackendMode>>,
    snapshot: Option<Res<XrInputSnapshot>>,
    pointer: Option<Res<VrUiPointerState>>,
    armrest_cal: Option<Res<ArmrestCalibrationState>>,
    mut cal_events: MessageReader<CalibratePostureEvent>,
    mut clipboard_state: ResMut<ReceptionClipboardState>,
    mut clipboards: Query<&mut Transform, With<ReceptionClipboard>>,
    mut docked_pens: Query<&mut Visibility, With<ReceptionClipboardDockedPen>>,
) {
    let dt = time
        .map(|t| t.delta_secs())
        .unwrap_or(1.0 / 60.0)
        .clamp(0.0, 0.1);

    if cal_events.read().next().is_some() {
        clipboard_state.recenter();
    }

    let snap = snapshot.as_deref().copied().unwrap_or_default();
    let is_openxr = backend
        .as_deref()
        .is_some_and(|b| *b == XrBackendMode::OpenXr);
    let armrest_countdown_active = armrest_cal
        .as_deref()
        .is_some_and(|a| a.countdown_secs.is_some());
    let dual_grips_held = snap.left.grip_pressed && snap.right.grip_pressed;

    // Never interfere with FEAT-41 dual-grip armrest capture or timed armrest countdown.
    if !is_openxr || armrest_countdown_active || dual_grips_held {
        if let Some(_hand) = clipboard_state.grabbed_hand.take() {
            let parked = clamp_clipboard_parked_pose(
                clipboard_state.current_pose,
                snap.head_world_pose.translation,
            );
            clipboard_state.custom_parked_pose = Some(parked);
            clipboard_state.current_pose = parked;
        }
    } else {
        let left_just =
            snap.left.grip_pressed && !clipboard_state.prev_left_grip && !snap.right.grip_pressed;
        let right_just =
            snap.right.grip_pressed && !clipboard_state.prev_right_grip && !snap.left.grip_pressed;

        if clipboard_state.grabbed_hand.is_none() {
            let candidate = if left_just && snap.left.tracked {
                Some((HandSide::Left, snap.left.world_pose))
            } else if right_just && snap.right.tracked {
                Some((HandSide::Right, snap.right.world_pose))
            } else {
                None
            };

            if let Some((hand, hand_pose)) = candidate {
                let near_clipboard =
                    (hand_pose.translation - clipboard_state.current_pose.translation).length()
                        <= CLIPBOARD_GRAB_PROXIMITY_M;
                let laser_on_clipboard = pointer
                    .as_deref()
                    .is_some_and(|p| p.hit_uv.is_some() && p.active_hand == hand);
                if near_clipboard || laser_on_clipboard {
                    clipboard_state.grabbed_hand = Some(hand);
                    clipboard_state.grab_local_offset =
                        transform_inverse_relative(hand_pose, clipboard_state.current_pose);
                    clipboard_state.handoff_progress = 1.0;
                }
            }
        }

        if let Some(grab_hand) = clipboard_state.grabbed_hand {
            let ctrl = match grab_hand {
                HandSide::Left => snap.left,
                HandSide::Right => snap.right,
            };
            if ctrl.grip_pressed && ctrl.tracked {
                let target = ctrl
                    .world_pose
                    .mul_transform(clipboard_state.grab_local_offset);
                let alpha = if dt > 0.0 {
                    (1.0 - (-dt / 0.045).exp()).clamp(0.15, 1.0)
                } else {
                    1.0
                };
                clipboard_state.current_pose.translation = clipboard_state
                    .current_pose
                    .translation
                    .lerp(target.translation, alpha);
                clipboard_state.current_pose.rotation = clipboard_state
                    .current_pose
                    .rotation
                    .slerp(target.rotation, alpha);
            } else {
                let parked = clamp_clipboard_parked_pose(
                    clipboard_state.current_pose,
                    snap.head_world_pose.translation,
                );
                clipboard_state.custom_parked_pose = Some(parked);
                clipboard_state.current_pose = parked;
                clipboard_state.grabbed_hand = None;
            }
        }
    }

    clipboard_state.prev_left_grip = snap.left.grip_pressed;
    clipboard_state.prev_right_grip = snap.right.grip_pressed;

    if clipboard_state.grabbed_hand.is_none() {
        if let Some(parked) = clipboard_state.custom_parked_pose {
            clipboard_state.current_pose = parked;
        } else {
            clipboard_state.handoff_progress =
                (clipboard_state.handoff_progress + dt / CLIPBOARD_HANDOFF_DURATION_SECS).min(1.0);
            let ease = 1.0 - (1.0 - clipboard_state.handoff_progress).powi(3);
            let start = ReceptionClipboardState::handoff_start_pose();
            let rest = ReceptionClipboardState::default_reading_pose();
            clipboard_state.current_pose = Transform {
                translation: start.translation.lerp(rest.translation, ease),
                rotation: start.rotation.slerp(rest.rotation, ease),
                scale: Vec3::ONE,
            };
        }
    }

    for mut tf in &mut clipboards {
        *tf = clipboard_state.current_pose;
    }

    let desired_pen_vis = if clipboard_state.stylus_active {
        Visibility::Hidden
    } else {
        Visibility::Inherited
    };
    for mut vis in &mut docked_pens {
        if *vis != desired_pen_vis {
            *vis = desired_pen_vis;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::app::{App, Update};
    use bevy::ecs::message::Messages;
    use bevy::time::{TimePlugin, TimeUpdateStrategy};
    use std::time::Duration;

    fn clipboard_test_app() -> App {
        let mut app = App::new();
        app.insert_resource(XrBackendMode::OpenXr)
            .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_millis(
                50,
            )))
            .init_resource::<XrInputSnapshot>()
            .init_resource::<VrUiPointerState>()
            .init_resource::<ArmrestCalibrationState>()
            .init_resource::<ReceptionClipboardState>()
            .add_message::<CalibratePostureEvent>()
            .add_plugins(TimePlugin)
            .add_systems(Update, update_reception_clipboard);
        app
    }

    #[test]
    fn clipboard_glides_from_desk_edge_to_tilted_reading_pose_and_tilts_toward_eyes() {
        let mut app = clipboard_test_app();
        app.world_mut()
            .resource_mut::<ReceptionClipboardState>()
            .reset_for_lobby();

        let root = {
            let world = app.world_mut();
            let id = spawn_reception_clipboard(&mut world.commands(), None, None);
            world.flush();
            id
        };

        // Initial desk edge pose.
        assert!(
            app.world()
                .entity(root)
                .get::<Transform>()
                .unwrap()
                .translation
                .z
                < -1.1
        );

        // Advance > 0.65s -> arrives cleanly at close-range tilted reading pose (~0.68m, +20° up normal).
        for _ in 0..16 {
            app.update();
        }
        let pose = *app.world().entity(root).get::<Transform>().unwrap();
        assert!((pose.translation - CLIPBOARD_REST_POS).length() < 1e-4);
        let front_normal = pose.rotation * Vec3::Z;
        assert!(
            front_normal.y > 0.30 && front_normal.z > 0.90,
            "tilted clipboard normal must face upward & back toward viewer: {front_normal:?}"
        );
    }

    #[test]
    fn single_hand_grip_grabs_and_parks_clipboard_without_interfering_with_dual_grip_or_step4() {
        let mut app = clipboard_test_app();
        let root = {
            let world = app.world_mut();
            let id = spawn_reception_clipboard(&mut world.commands(), None, None);
            world.flush();
            id
        };
        app.world_mut()
            .resource_mut::<ReceptionClipboardState>()
            .recenter();
        app.update();

        // 1. Both grips held simultaneously -> must NOT grab clipboard (reserved for FEAT-41).
        {
            let mut snap = app.world_mut().resource_mut::<XrInputSnapshot>();
            snap.left.tracked = true;
            snap.right.tracked = true;
            snap.left.world_pose = Transform::from_translation(CLIPBOARD_REST_POS);
            snap.right.world_pose = Transform::from_translation(CLIPBOARD_REST_POS);
            snap.left.set_grip(1.0);
            snap.right.set_grip(1.0);
        }
        app.update();
        assert_eq!(
            app.world()
                .resource::<ReceptionClipboardState>()
                .grabbed_hand,
            None
        );

        // Release both grips.
        {
            let mut snap = app.world_mut().resource_mut::<XrInputSnapshot>();
            snap.left.set_grip(0.0);
            snap.right.set_grip(0.0);
        }
        app.update();

        // 2. Single left grip near clipboard grabs and follows controller movement.
        {
            let mut snap = app.world_mut().resource_mut::<XrInputSnapshot>();
            snap.left.world_pose = Transform::from_xyz(-0.10, 1.20, -0.60);
            snap.left.set_grip(1.0);
        }
        app.update();
        assert_eq!(
            app.world()
                .resource::<ReceptionClipboardState>()
                .grabbed_hand,
            Some(HandSide::Left)
        );

        app.world_mut()
            .resource_mut::<XrInputSnapshot>()
            .left
            .world_pose = Transform::from_xyz(-0.22, 1.28, -0.52);
        for _ in 0..8 {
            app.update();
        }
        let moved = app
            .world()
            .entity(root)
            .get::<Transform>()
            .unwrap()
            .translation;
        assert!(
            moved.x < -0.05 && moved.z > -0.64,
            "clipboard must follow grabbed hand pose smoothly: {moved:?}"
        );

        // 3. Releasing grip parks clipboard in world space within clamped comfort envelope.
        app.world_mut()
            .resource_mut::<XrInputSnapshot>()
            .left
            .set_grip(0.0);
        app.update();
        assert_eq!(
            app.world()
                .resource::<ReceptionClipboardState>()
                .grabbed_hand,
            None
        );
        assert!(
            app.world()
                .resource::<ReceptionClipboardState>()
                .custom_parked_pose
                .is_some()
        );

        // 4. CalibratePostureEvent [C] cleanly recenters clipboard back to default reading pose.
        app.world_mut()
            .resource_mut::<Messages<CalibratePostureEvent>>()
            .write(CalibratePostureEvent::default());
        app.update();
        let recentered = app
            .world()
            .entity(root)
            .get::<Transform>()
            .unwrap()
            .translation;
        assert!((recentered - CLIPBOARD_REST_POS).length() < 1e-4);

        // 5. During Step 4 armrest countdown, single-hand grip must NOT hijack clipboard.
        app.world_mut()
            .resource_mut::<ArmrestCalibrationState>()
            .countdown_secs = Some(1.5);
        app.world_mut()
            .resource_mut::<XrInputSnapshot>()
            .left
            .set_grip(1.0);
        app.update();
        assert_eq!(
            app.world()
                .resource::<ReceptionClipboardState>()
                .grabbed_hand,
            None
        );
    }
}
