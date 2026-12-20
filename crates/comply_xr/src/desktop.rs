use std::f32::consts::{PI, TAU};

use bevy::app::{App, Plugin, PostUpdate, PreUpdate, Startup, Update};
use bevy::camera::visibility::RenderLayers;
use bevy::camera::{Camera, Camera3d, PerspectiveProjection, Projection};
use bevy::ecs::component::Component;
use bevy::ecs::hierarchy::ChildOf;
use bevy::ecs::query::{With, Without};
use bevy::ecs::resource::Resource;
use bevy::ecs::schedule::IntoScheduleConfigs;
use bevy::ecs::system::{Commands, Query, Res, ResMut};
use bevy::input::keyboard::KeyCode;
use bevy::input::mouse::{AccumulatedMouseMotion, MouseButton};
use bevy::input::{ButtonInput, InputSystems};
use bevy::math::{EulerRot, Quat, Vec3};
use bevy::time::Time;
use bevy::transform::components::Transform;
use comply_safety::{ComfortConfig, ComplySet, SafewordInputState, StereoDesktopMode};
use tracing::info;

use crate::haptics_bridge::XrHapticOutputQueue;
use crate::input::{HandSide, XrBackendMode, XrInputSnapshot};
use crate::rig::{
    RENDER_LAYER_LEFT_EYE, RENDER_LAYER_RIGHT_EYE, RENDER_LAYER_WORLD, RigHand, RigHead, RigRoot,
};

/// Marker on the standard 2D desktop simulator `Camera3d` child under [`RigHead`].
#[derive(Component, Debug, Clone, Copy)]
pub struct DesktopMonoCamera;

/// Marker on each stereoscopic eye `Camera3d` child under [`RigHead`] for non-VR SBS/TB 3D displays.
#[derive(Component, Debug, Clone, Copy, Eq, PartialEq, Hash)]
pub struct DesktopStereoEye(pub HandSide);

/// Computes local horizontal eye offset in meters (`-IPD/2` left, `+IPD/2` right).
pub fn compute_stereo_eye_offset_x(hand: HandSide, ipd_mm: f32) -> f32 {
    let ipd_m = if ipd_mm.is_finite() {
        ipd_mm.clamp(52.0, 76.0) * 0.001
    } else {
        0.063
    };
    match hand {
        HandSide::Left => -ipd_m * 0.5,
        HandSide::Right => ipd_m * 0.5,
    }
}

/// Computes the per-eye camera projection aspect ratio for Full-SBS, Half-SBS, and Top-Bottom modes.
///
/// - **Full-SBS (`3840×1080`):** Each half is native `16:9` -> `(W/2) / H`.
/// - **Half-SBS (`1920×1080`):** Display stretches each half 2× horizontally -> `W / H` (anamorphic).
/// - **Top-Bottom:** Full-height (`H >= W`, e.g. `1920×2160`) -> `W / (H/2)`; Half-height (`1920×1080`) -> `W / H`.
pub fn compute_stereo_eye_aspect(mode: StereoDesktopMode, win_w: f32, win_h: f32) -> f32 {
    let w = win_w.max(1.0);
    let h = win_h.max(1.0);
    match mode {
        StereoDesktopMode::FullSbs => (w * 0.5) / h,
        StereoDesktopMode::HalfSbs | StereoDesktopMode::Off => w / h,
        StereoDesktopMode::TopBottom => {
            if h >= w {
                w / (h * 0.5)
            } else {
                w / h
            }
        }
    }
}

/// Tunable controls for the flatscreen desktop XR simulator.
#[derive(Resource, Debug, Clone, Copy)]
pub struct DesktopSimConfig {
    /// Radians rotated per pixel of Right-Click + Drag mouse movement.
    pub look_sensitivity: f32,
    /// Horizontal nudge speed in meters per second (`W`/`A`/`S`/`D`).
    pub move_speed: f32,
    /// Maximum absolute camera pitch in radians (~85° allows simulating lying flat).
    pub pitch_limit_rad: f32,
    /// Initial seated eye height above tracking floor in meters.
    pub eye_height_m: f32,
}

impl Default for DesktopSimConfig {
    fn default() -> Self {
        Self {
            look_sensitivity: 0.003,
            move_speed: 1.6,
            pitch_limit_rad: 85.0_f32.to_radians(),
            eye_height_m: 1.35,
        }
    }
}

/// Internal camera orientation and position state for desktop simulation.
#[derive(Resource, Debug, Clone, Copy)]
pub struct DesktopRigState {
    pub yaw: f32,
    pub pitch: f32,
    pub position: Vec3,
    /// Smooth desktop debug pull (`0.0..=1.0`) displacing the virtual left hand outward (`KeyJ`).
    pub left_hand_pull: f32,
    /// Smooth desktop debug pull (`0.0..=1.0`) displacing the virtual right hand outward (`KeyL`).
    pub right_hand_pull: f32,
}

impl Default for DesktopRigState {
    fn default() -> Self {
        Self {
            yaw: 0.0,
            pitch: 0.0,
            position: Vec3::new(0.0, 1.35, 0.0),
            left_hand_pull: 0.0,
            right_hand_pull: 0.0,
        }
    }
}

/// Desktop flatscreen simulator plugin emulating an HMD and two VR controllers.
pub struct DesktopXrPlugin;

impl Plugin for DesktopXrPlugin {
    fn build(&self, app: &mut App) {
        let config = DesktopSimConfig::default();
        let initial_state = DesktopRigState {
            yaw: 0.0,
            pitch: 0.0,
            position: Vec3::new(0.0, config.eye_height_m, 0.0),
            left_hand_pull: 0.0,
            right_hand_pull: 0.0,
        };

        app.insert_resource(XrBackendMode::DesktopSimulator)
            .insert_resource(config)
            .insert_resource(initial_state)
            .add_systems(Startup, spawn_desktop_rig)
            .add_systems(
                PreUpdate,
                update_desktop_simulator
                    .after(InputSystems)
                    .before(ComplySet::SafetyWatchdog),
            )
            .add_systems(
                Update,
                sync_desktop_stereo_eye_rig.in_set(ComplySet::XrTelemetry),
            )
            .add_systems(PostUpdate, drain_desktop_haptics_queue);

        info!(
            target: "comply::xr",
            "Desktop XR simulator active (RMB+Drag look, WASD move, Q/E triggers, 1/2 grips, M menu, Esc/Space/C meta, F9 SBS 3D)"
        );
    }
}

fn spawn_desktop_rig(
    mut commands: Commands,
    rig_state: Res<DesktopRigState>,
    comfort: Option<Res<ComfortConfig>>,
) {
    let root = commands.spawn(RigRoot).id();
    let cfg = comfort.as_deref().cloned().unwrap_or_default();
    let stereo_active = cfg.stereo_desktop_mode.is_active();
    let fov_rad = cfg.stereo_fov_deg.clamp(30.0, 110.0).to_radians();

    // `RigHead` carries the shared head pose transform; mono & stereo eye cameras attach as children
    // so calibration, gaze telemetry, and desktop look work identically in 2D and SBS 3D modes.
    let head = commands
        .spawn((
            RigHead,
            Transform::from_translation(rig_state.position),
            ChildOf(root),
        ))
        .id();

    // Standard 2D desktop camera (active when StereoDesktopMode::Off).
    commands.spawn((
        DesktopMonoCamera,
        Camera3d::default(),
        Camera {
            is_active: !stereo_active,
            ..Default::default()
        },
        RenderLayers::from_layers(&[RENDER_LAYER_WORLD, RENDER_LAYER_LEFT_EYE]),
        Transform::IDENTITY,
        ChildOf(head),
    ));

    // Strictly parallel Left/Right eye cameras for non-VR SBS/TB 3D devices (e.g. RayNeo AR glasses).
    // `comply_visuals::StereoDesktopCompositorPlugin` attaches their offscreen RenderTargets.
    for (hand, order, eye_layer) in [
        (HandSide::Left, 0_isize, RENDER_LAYER_LEFT_EYE),
        (HandSide::Right, 1_isize, RENDER_LAYER_RIGHT_EYE),
    ] {
        commands.spawn((
            DesktopStereoEye(hand),
            Camera3d::default(),
            Camera {
                order,
                is_active: stereo_active,
                ..Default::default()
            },
            Projection::Perspective(PerspectiveProjection {
                fov: fov_rad,
                aspect_ratio: 16.0 / 9.0,
                ..Default::default()
            }),
            RenderLayers::from_layers(&[RENDER_LAYER_WORLD, eye_layer]),
            Transform::from_xyz(compute_stereo_eye_offset_x(hand, cfg.ipd_mm), 0.0, 0.0),
            ChildOf(head),
        ));
    }

    let (left_pose, right_pose) = compute_virtual_hand_poses(&rig_state, 0.0, 0.0, 0.0, 0.0);
    commands.spawn((RigHand(HandSide::Left), left_pose, ChildOf(root)));
    commands.spawn((RigHand(HandSide::Right), right_pose, ChildOf(root)));
}

fn drain_desktop_haptics_queue(queue: Option<Res<XrHapticOutputQueue>>) {
    if let Some(q) = queue {
        let _ = q.drain_all();
    }
}

/// Synchronizes stereo eye IPD offsets, parallel optical axes, FOV, and active state from `ComfortConfig`.
pub fn sync_desktop_stereo_eye_rig(
    comfort: Option<Res<ComfortConfig>>,
    mut mono_cams: Query<&mut Camera, (With<DesktopMonoCamera>, Without<DesktopStereoEye>)>,
    mut stereo_eyes: Query<
        (
            &DesktopStereoEye,
            &mut Camera,
            &mut Transform,
            &mut Projection,
        ),
        Without<DesktopMonoCamera>,
    >,
) {
    let Some(comfort) = comfort.as_deref() else {
        return;
    };
    let stereo_active = comfort.stereo_desktop_mode.is_active();
    let fov_rad = comfort.stereo_fov_deg.clamp(30.0, 110.0).to_radians();

    for mut cam in &mut mono_cams {
        if cam.is_active == stereo_active {
            cam.is_active = !stereo_active;
        }
    }

    for (eye, mut cam, mut tf, mut proj) in &mut stereo_eyes {
        if cam.is_active != stereo_active {
            cam.is_active = stereo_active;
        }
        let target_x = compute_stereo_eye_offset_x(eye.0, comfort.ipd_mm);
        if (tf.translation.x - target_x).abs() > 1e-5 {
            tf.translation = Vec3::new(target_x, 0.0, 0.0);
        }
        // Strictly parallel optical axes (zero toe-in prevents vertical keystone eye strain).
        if tf.rotation != Quat::IDENTITY {
            tf.rotation = Quat::IDENTITY;
        }
        if let Projection::Perspective(ref mut persp) = *proj
            && (persp.fov - fov_rad).abs() > 1e-4
        {
            persp.fov = fov_rad;
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn update_desktop_simulator(
    time: Res<Time>,
    config: Res<DesktopSimConfig>,
    keys: Res<ButtonInput<KeyCode>>,
    mouse_buttons: Res<ButtonInput<MouseButton>>,
    mouse_motion: Res<AccumulatedMouseMotion>,
    mut rig_state: ResMut<DesktopRigState>,
    mut head_query: Query<&mut Transform, With<RigHead>>,
    mut hand_query: Query<(&RigHand, &mut Transform), bevy::ecs::query::Without<RigHead>>,
    mut snapshot: ResMut<XrInputSnapshot>,
    mut safeword_input: ResMut<SafewordInputState>,
) {
    // 1. Right-Click + Drag smoothly rotates head yaw & clamped pitch.
    if mouse_buttons.pressed(MouseButton::Right) && mouse_motion.delta != bevy::math::Vec2::ZERO {
        let next_yaw = rig_state.yaw - mouse_motion.delta.x * config.look_sensitivity;
        rig_state.yaw = (next_yaw + PI).rem_euclid(TAU) - PI;
        rig_state.pitch = (rig_state.pitch - mouse_motion.delta.y * config.look_sensitivity)
            .clamp(-config.pitch_limit_rad, config.pitch_limit_rad);
    }

    // 2. WASD horizontal debug nudge (+ R/F vertical nudge).
    let yaw_rot = Quat::from_rotation_y(rig_state.yaw);
    let forward = yaw_rot * Vec3::NEG_Z;
    let right = yaw_rot * Vec3::X;
    let mut move_dir = Vec3::ZERO;

    if keys.pressed(KeyCode::KeyW) {
        move_dir += forward;
    }
    if keys.pressed(KeyCode::KeyS) {
        move_dir -= forward;
    }
    if keys.pressed(KeyCode::KeyD) {
        move_dir += right;
    }
    if keys.pressed(KeyCode::KeyA) {
        move_dir -= right;
    }
    if keys.pressed(KeyCode::KeyR) {
        move_dir += Vec3::Y;
    }
    if keys.pressed(KeyCode::KeyF) {
        move_dir -= Vec3::Y;
    }

    if move_dir.length_squared() > 0.0 {
        rig_state.position += move_dir.normalize() * config.move_speed * time.delta_secs();
    }

    let head_rotation = Quat::from_euler(EulerRot::YXZ, rig_state.yaw, rig_state.pitch, 0.0);
    let head_transform = Transform {
        translation: rig_state.position,
        rotation: head_rotation,
        scale: Vec3::ONE,
    };

    if let Ok(mut head_tf) = head_query.single_mut() {
        *head_tf = head_transform;
    }

    // 3. Virtual controller buttons (Q/E triggers, 1/2 grips, M menu, J/L elastic hand pull).
    let dt = time.delta_secs().clamp(0.0, 0.1);
    let left_trigger = if keys.pressed(KeyCode::KeyQ) {
        1.0
    } else {
        0.0
    };
    let right_trigger = if keys.pressed(KeyCode::KeyE) {
        1.0
    } else {
        0.0
    };
    let left_grip = if keys.pressed(KeyCode::Digit1) {
        1.0
    } else {
        0.0
    };
    let right_grip = if keys.pressed(KeyCode::Digit2) {
        1.0
    } else {
        0.0
    };
    let menu_held = keys.pressed(KeyCode::KeyM);

    let left_pull_target = if keys.pressed(KeyCode::KeyJ) {
        1.0
    } else {
        0.0
    };
    let right_pull_target = if keys.pressed(KeyCode::KeyL) {
        1.0
    } else {
        0.0
    };
    let pull_rate = if left_pull_target > rig_state.left_hand_pull {
        2.4
    } else {
        4.2
    };
    rig_state.left_hand_pull = (rig_state.left_hand_pull
        + (left_pull_target - rig_state.left_hand_pull) * (pull_rate * dt).clamp(0.0, 1.0))
    .clamp(0.0, 1.0);
    let pull_rate_r = if right_pull_target > rig_state.right_hand_pull {
        2.4
    } else {
        4.2
    };
    rig_state.right_hand_pull = (rig_state.right_hand_pull
        + (right_pull_target - rig_state.right_hand_pull) * (pull_rate_r * dt).clamp(0.0, 1.0))
    .clamp(0.0, 1.0);

    let (left_pose, right_pose) = compute_virtual_hand_poses(
        &rig_state,
        left_trigger,
        right_trigger,
        left_grip,
        right_grip,
    );

    for (hand, mut hand_tf) in &mut hand_query {
        *hand_tf = match hand.0 {
            HandSide::Left => left_pose,
            HandSide::Right => right_pose,
        };
    }

    // 4. Populate unified XrInputSnapshot.
    snapshot.mode = XrBackendMode::DesktopSimulator;
    snapshot.session_running = true;
    snapshot.head_tracked = true;
    snapshot.head_local_pose = head_transform;

    snapshot.left.tracked = true;
    snapshot.left.local_pose = left_pose;
    snapshot.left.set_trigger(left_trigger);
    snapshot.left.set_grip(left_grip);
    snapshot.left.menu_pressed = menu_held;

    snapshot.right.tracked = true;
    snapshot.right.local_pose = right_pose;
    snapshot.right.set_trigger(right_trigger);
    snapshot.right.set_grip(right_grip);
    snapshot.right.menu_pressed = menu_held;

    // 5. Meta-keys (Esc / Backspace double-tap, Shift+Esc hold, Shift+Backspace 1-frame web chord, Space pause, C posture calibrate).
    let shift = keys.pressed(KeyCode::ShiftLeft) || keys.pressed(KeyCode::ShiftRight);
    let backspace_just_pressed = keys.just_pressed(KeyCode::Backspace);
    let instant_web_eject = shift && backspace_just_pressed;
    snapshot.meta.safeword_quick_tap =
        keys.just_pressed(KeyCode::Escape) || (backspace_just_pressed && !shift);
    snapshot.meta.safeword_chord_held = keys.pressed(KeyCode::Escape) && shift;
    snapshot.meta.pause_toggled = keys.just_pressed(KeyCode::Space);
    snapshot.meta.calibrate_posture_pressed = keys.just_pressed(KeyCode::KeyC);

    // 6. Publish raw safeword & meta-pause signals for SafetyWatchdog (runs next in PreUpdate).
    safeword_input.chord_held = snapshot.is_safeword_chord_held();
    safeword_input.quick_tap_pressed = snapshot.meta.safeword_quick_tap;
    if instant_web_eject {
        safeword_input.instant_eject_pressed = true;
    }
    safeword_input.pause_toggled = snapshot.meta.pause_toggled;
}

fn compute_virtual_hand_poses(
    rig_state: &DesktopRigState,
    left_trigger: f32,
    right_trigger: f32,
    left_grip: f32,
    right_grip: f32,
) -> (Transform, Transform) {
    let yaw_rot = Quat::from_rotation_y(rig_state.yaw);
    let lp = rig_state.left_hand_pull.max(left_grip * 0.72);
    let rp = rig_state.right_hand_pull.max(right_grip * 0.72);

    // Rest right over the chair armrests (`±0.42, 0.87, -0.44`); holding J/L (or 1/2) stretches
    // outward & upward up to ~0.38m so elastic tether visuals and haptics can be tested on desktop.
    let left_offset = Vec3::new(
        -0.42 - 0.24 * lp,
        -0.48 + 0.24 * lp,
        -0.44 - 0.14 * lp - 0.04 * left_trigger,
    );
    let right_offset = Vec3::new(
        0.42 + 0.24 * rp,
        -0.48 + 0.24 * rp,
        -0.44 - 0.14 * rp - 0.04 * right_trigger,
    );

    let left_pose = Transform {
        translation: rig_state.position + yaw_rot * left_offset,
        rotation: yaw_rot * Quat::from_euler(EulerRot::YXZ, 0.12, 0.18 * lp, 0.08),
        scale: Vec3::ONE,
    };
    let right_pose = Transform {
        translation: rig_state.position + yaw_rot * right_offset,
        rotation: yaw_rot * Quat::from_euler(EulerRot::YXZ, -0.12, 0.18 * rp, -0.08),
        scale: Vec3::ONE,
    };
    (left_pose, right_pose)
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::math::Vec2;
    use bevy::time::TimePlugin;
    use comply_safety::ComplySafetyPlugin;
    use std::time::Duration;

    fn desktop_test_app() -> App {
        let mut app = App::new();
        app.insert_resource(comply_safety::ProfilePath(None))
            .init_resource::<ButtonInput<KeyCode>>()
            .init_resource::<ButtonInput<MouseButton>>()
            .init_resource::<AccumulatedMouseMotion>()
            .add_plugins((
                TimePlugin,
                ComplySafetyPlugin,
                crate::ComplyXrPlugin {
                    force_desktop: true,
                },
            ));
        app
    }

    #[test]
    fn right_click_drag_rotates_head_and_updates_snapshot() {
        let mut app = desktop_test_app();
        app.update();

        app.world_mut()
            .resource_mut::<ButtonInput<MouseButton>>()
            .press(MouseButton::Right);
        app.world_mut()
            .resource_mut::<AccumulatedMouseMotion>()
            .delta = Vec2::new(100.0, -50.0);

        app.update();

        let rig_state = *app.world().resource::<DesktopRigState>();
        let snap = *app.world().resource::<XrInputSnapshot>();
        assert!(rig_state.yaw < -0.2);
        assert!(rig_state.pitch > 0.1);
        assert!(snap.head_tracked);
        assert!(snap.session_running);
        assert_eq!(snap.mode, XrBackendMode::DesktopSimulator);
        assert_ne!(snap.head_local_pose.rotation, Quat::IDENTITY);
    }

    #[test]
    fn keyboard_bindings_update_virtual_controllers_and_meta_keys() {
        let mut app = desktop_test_app();
        app.update();

        {
            let mut time = app.world_mut().resource_mut::<Time>();
            time.advance_by(Duration::from_millis(100));
        }
        {
            let mut keys = app.world_mut().resource_mut::<ButtonInput<KeyCode>>();
            keys.press(KeyCode::KeyQ);
            keys.press(KeyCode::KeyE);
            keys.press(KeyCode::Digit1);
            keys.press(KeyCode::Digit2);
            keys.press(KeyCode::KeyM);
            keys.press(KeyCode::Space);
            keys.press(KeyCode::Escape);
            keys.press(KeyCode::KeyC);
            keys.press(KeyCode::KeyW);
        }

        app.update();

        let snap = *app.world().resource::<XrInputSnapshot>();
        assert!(snap.left.tracked && snap.right.tracked);
        assert_eq!(snap.left.trigger, 1.0);
        assert!(snap.left.trigger_pressed);
        assert_eq!(snap.right.trigger, 1.0);
        assert!(snap.right.trigger_pressed);
        assert_eq!(snap.left.grip, 1.0);
        assert!(snap.left.grip_pressed);
        assert_eq!(snap.right.grip, 1.0);
        assert!(snap.right.grip_pressed);
        assert!(snap.left.menu_pressed && snap.right.menu_pressed);
        assert!(snap.is_safeword_chord_held());
        assert!(snap.meta.safeword_quick_tap);
        assert!(snap.meta.pause_toggled);
        assert!(snap.meta.calibrate_posture_pressed);
        // Pressing W nudges head forward along -Z.
        assert!(snap.head_local_pose.translation.z < 0.0);

        // Browser-safe Shift+Backspace triggers 1-frame emergency eject in SafetyWatchdog.
        {
            let mut keys = app.world_mut().resource_mut::<ButtonInput<KeyCode>>();
            keys.release(KeyCode::Escape);
            keys.press(KeyCode::ShiftLeft);
            keys.press(KeyCode::Backspace);
        }
        app.update();
        assert!(
            app.world()
                .resource::<comply_safety::SafetyConfig>()
                .emergency_triggered
        );
        assert_eq!(
            app.world()
                .resource::<comply_safety::SafetyWatchdogState>()
                .last_trigger_reason,
            Some(comply_safety::SafewordTriggerReason::InstantWebChordOrButton)
        );
    }

    #[test]
    fn stereo_eye_cameras_enforce_parallel_ipd_offsets_and_layer_separation() {
        let mut app = desktop_test_app();
        // Let Startup initialize profile defaults and spawn the desktop rig first.
        app.update();

        {
            let mut comfort = app.world_mut().resource_mut::<ComfortConfig>();
            comfort.stereo_desktop_mode = StereoDesktopMode::FullSbs;
            comfort.ipd_mm = 66.0;
            comfort.stereo_fov_deg = 46.0;
        }
        app.update();

        // Mono camera must be inactive while stereo mode is active.
        let mono_cam = app
            .world_mut()
            .query_filtered::<&Camera, With<DesktopMonoCamera>>()
            .single(app.world())
            .expect("DesktopMonoCamera present");
        assert!(!mono_cam.is_active);

        // Both parallel stereo eye cameras must be active with ±0.033m X offsets, identity rotation,
        // and strictly disjoint LEFT_EYE / RIGHT_EYE render layers!
        let eyes: Vec<_> = app
            .world_mut()
            .query::<(&DesktopStereoEye, &Camera, &Transform, &RenderLayers)>()
            .iter(app.world())
            .map(|(e, c, t, l)| (e.0, c.is_active, *t, l.clone()))
            .collect();
        assert_eq!(eyes.len(), 2);

        let left = eyes.iter().find(|(s, ..)| *s == HandSide::Left).unwrap();
        let right = eyes.iter().find(|(s, ..)| *s == HandSide::Right).unwrap();
        assert!(left.1 && right.1, "Both stereo eyes must be active");
        assert!((left.2.translation.x + 0.033).abs() < 1e-6);
        assert!((right.2.translation.x - 0.033).abs() < 1e-6);
        assert_eq!(left.2.rotation, Quat::IDENTITY);
        assert_eq!(right.2.rotation, Quat::IDENTITY);

        assert!(left.3.intersects(&RenderLayers::layer(RENDER_LAYER_WORLD)));
        assert!(
            left.3
                .intersects(&RenderLayers::layer(RENDER_LAYER_LEFT_EYE))
        );
        assert!(
            !left
                .3
                .intersects(&RenderLayers::layer(RENDER_LAYER_RIGHT_EYE))
        );

        assert!(right.3.intersects(&RenderLayers::layer(RENDER_LAYER_WORLD)));
        assert!(
            right
                .3
                .intersects(&RenderLayers::layer(RENDER_LAYER_RIGHT_EYE))
        );
        assert!(
            !right
                .3
                .intersects(&RenderLayers::layer(RENDER_LAYER_LEFT_EYE))
        );
    }

    #[test]
    fn desktop_hand_pull_keys_displace_virtual_hands_and_spring_back() {
        let mut app = desktop_test_app();
        app.insert_resource(bevy::time::TimeUpdateStrategy::ManualDuration(
            Duration::from_millis(50),
        ));
        app.update();
        let rest_left = app
            .world()
            .resource::<XrInputSnapshot>()
            .left
            .local_pose
            .translation;
        let rest_right = app
            .world()
            .resource::<XrInputSnapshot>()
            .right
            .local_pose
            .translation;

        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .press(KeyCode::KeyJ);
        for _ in 0..15 {
            app.update();
        }
        let pulled_left = app
            .world()
            .resource::<XrInputSnapshot>()
            .left
            .local_pose
            .translation;
        let still_right = app
            .world()
            .resource::<XrInputSnapshot>()
            .right
            .local_pose
            .translation;
        assert!(
            (pulled_left - rest_left).length() > 0.20,
            "holding J must pull left virtual hand smoothly away from rest"
        );
        assert!(
            (still_right - rest_right).length() < 1e-4,
            "holding J must not move right hand"
        );

        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .release(KeyCode::KeyJ);
        for _ in 0..25 {
            app.update();
        }
        let returned_left = app
            .world()
            .resource::<XrInputSnapshot>()
            .left
            .local_pose
            .translation;
        assert!(
            (returned_left - rest_left).length() < 0.03,
            "releasing J must spring left hand smoothly back to rest"
        );
    }
}
