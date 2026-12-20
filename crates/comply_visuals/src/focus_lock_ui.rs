use std::f32::consts::FRAC_PI_2;

use bevy::asset::{Assets, Handle};
use bevy::camera::visibility::Visibility;
use bevy::color::{Color, ColorToComponents, LinearRgba};
use bevy::ecs::component::Component;
use bevy::ecs::entity::Entity;
use bevy::ecs::message::{MessageReader, MessageWriter};
use bevy::ecs::query::{With, Without};
use bevy::ecs::system::{Commands, Query, Res, ResMut};
use bevy::input::ButtonInput;
use bevy::input::mouse::MouseButton;
use bevy::math::primitives::{Sphere, Torus};
use bevy::math::{Quat, Vec3};
use bevy::mesh::{Mesh, Mesh3d, Meshable};
use bevy::pbr::{MeshMaterial3d, StandardMaterial};
use bevy::time::Time;
use bevy::transform::components::Transform;
use comply_director::{FocusLockMilestoneEvent, ForcedFocusLockState, LifecycleProgress};
use comply_dsp::{ChamberSfxEvent, ChamberSfxKind};
use comply_safety::{ForcedFocusLockMode, SafetyConfig, apply_saturated_red_guard};
use comply_xr::{DesktopRigState, XrBackendMode, XrInputSnapshot};

use crate::mesh_kit::{build_beveled_cuboid, merge_meshes};
use crate::visualizer::VisualizerConfig;

/// Marker on all 3D entities belonging to the diegetic Forced Focus Lock target rig (`FEAT-32`).
#[derive(Component, Debug, Clone, Copy)]
pub struct FocusLockVisualEntity;

/// Outer glowing 3D target ring hovering `2.5 cm` in front of the calibrated focal plane.
#[derive(Component, Debug, Clone)]
pub struct FocusLockRingEntity {
    pub material: Handle<StandardMaterial>,
}

/// Subtle inner head-aim dot projected onto the focal plane so the user feels alignment with the ring.
#[derive(Component, Debug, Clone)]
pub struct FocusLockAimDotEntity {
    pub material: Handle<StandardMaterial>,
}

/// Directional return chevron pointing from head aim back toward the target ring while drifting.
#[derive(Component, Debug, Clone)]
pub struct FocusLockChevronEntity {
    pub material: Handle<StandardMaterial>,
}

/// Spawns the lightweight 3-draw-call 3D Forced Focus Lock target ring, aim dot, and chevron
/// upon entering `SessionState::ConditioningActive` (hidden unless `ForcedFocusLockMode != Off`).
pub fn enter_focus_lock_visuals(
    mut commands: Commands,
    existing: Query<Entity, With<FocusLockVisualEntity>>,
    mut meshes: Option<ResMut<Assets<Mesh>>>,
    mut materials: Option<ResMut<Assets<StandardMaterial>>>,
) {
    if !existing.is_empty() {
        return;
    }
    let (Some(meshes), Some(materials)) = (meshes.as_deref_mut(), materials.as_deref_mut()) else {
        return;
    };

    let ring_mat = materials.add(StandardMaterial {
        base_color: Color::srgba(0.18, 0.88, 0.96, 0.88),
        emissive: LinearRgba::new(0.15, 0.75, 0.88, 1.0),
        alpha_mode: bevy::material::AlphaMode::Blend,
        unlit: true,
        ..Default::default()
    });
    let dot_mat = materials.add(StandardMaterial {
        base_color: Color::srgba(0.92, 0.98, 1.0, 0.85),
        emissive: LinearRgba::new(0.75, 0.92, 1.0, 1.0),
        alpha_mode: bevy::material::AlphaMode::Blend,
        unlit: true,
        ..Default::default()
    });
    let chevron_mat = materials.add(StandardMaterial {
        base_color: Color::srgba(1.0, 0.68, 0.22, 0.85),
        emissive: LinearRgba::new(0.95, 0.58, 0.16, 1.0),
        alpha_mode: bevy::material::AlphaMode::Blend,
        unlit: true,
        ..Default::default()
    });

    // 1. Sleek 3D Torus ring (unit radius 0.14m, dynamically scaled per Gentle/Strict cone).
    let ring_mesh: Mesh = Torus::new(0.132, 0.142)
        .mesh()
        .minor_resolution(12)
        .major_resolution(40)
        .into();
    commands.spawn((
        FocusLockVisualEntity,
        FocusLockRingEntity {
            material: ring_mat.clone(),
        },
        Mesh3d(meshes.add(ring_mesh)),
        MeshMaterial3d(ring_mat),
        Transform::from_xyz(0.0, 1.35, -2.075).with_rotation(Quat::from_rotation_x(FRAC_PI_2)),
        Visibility::Hidden,
    ));

    // 2. Subtle inner aim dot on focal plane.
    let dot_mesh: Mesh = Sphere::new(0.013)
        .mesh()
        .ico(2)
        .unwrap_or_else(|_| build_beveled_cuboid(Vec3::splat(0.022), 0.005));
    commands.spawn((
        FocusLockVisualEntity,
        FocusLockAimDotEntity {
            material: dot_mat.clone(),
        },
        Mesh3d(meshes.add(dot_mesh)),
        MeshMaterial3d(dot_mat),
        Transform::from_xyz(0.0, 1.35, -2.072),
        Visibility::Hidden,
    ));

    // 3. Directional return V-chevron pointing along local +X (rotated toward `guide_dir_2d`).
    let arm_top = (
        build_beveled_cuboid(Vec3::new(0.068, 0.012, 0.006), 0.002),
        Transform::from_xyz(-0.02, 0.022, 0.0).with_rotation(Quat::from_rotation_z(-0.58)),
    );
    let arm_bot = (
        build_beveled_cuboid(Vec3::new(0.068, 0.012, 0.006), 0.002),
        Transform::from_xyz(-0.02, -0.022, 0.0).with_rotation(Quat::from_rotation_z(0.58)),
    );
    let chevron_mesh = merge_meshes(&[arm_top, arm_bot]);
    commands.spawn((
        FocusLockVisualEntity,
        FocusLockChevronEntity {
            material: chevron_mat.clone(),
        },
        Mesh3d(meshes.add(chevron_mesh)),
        MeshMaterial3d(chevron_mat),
        Transform::from_xyz(0.0, 1.35, -2.070),
        Visibility::Hidden,
    ));
}

/// Animates the 3D Focus Lock Ring, aim dot, and directional return chevron, and forwards
/// sustained-lock milestones to `ChamberSfxKind::FocusLockChime`.
#[allow(clippy::too_many_arguments, clippy::type_complexity)]
pub fn update_focus_lock_visuals(
    safety: Res<SafetyConfig>,
    lifecycle: Option<Res<LifecycleProgress>>,
    focus_lock: Option<Res<ForcedFocusLockState>>,
    visualizer: Option<Res<VisualizerConfig>>,
    mut milestones: Option<MessageReader<FocusLockMilestoneEvent>>,
    mut sfx_writer: Option<MessageWriter<ChamberSfxEvent>>,
    mut materials: Option<ResMut<Assets<StandardMaterial>>>,
    mut rings: Query<
        (&FocusLockRingEntity, &mut Transform, &mut Visibility),
        (
            Without<FocusLockAimDotEntity>,
            Without<FocusLockChevronEntity>,
        ),
    >,
    mut dots: Query<
        (&FocusLockAimDotEntity, &mut Transform, &mut Visibility),
        (
            Without<FocusLockRingEntity>,
            Without<FocusLockChevronEntity>,
        ),
    >,
    mut chevrons: Query<
        (&FocusLockChevronEntity, &mut Transform, &mut Visibility),
        (Without<FocusLockRingEntity>, Without<FocusLockAimDotEntity>),
    >,
) {
    let lum = lifecycle
        .as_deref()
        .map(|l| l.luminance_scale.clamp(0.0, 1.0))
        .unwrap_or(1.0);
    let fl_opt = focus_lock
        .as_deref()
        .filter(|f| f.active && !safety.emergency_triggered && lum >= 0.85);

    if let Some(reader) = milestones.as_mut() {
        for _ in reader.read() {
            if fl_opt.is_some()
                && let Some(writer) = sfx_writer.as_mut()
            {
                writer.write(ChamberSfxEvent::new(ChamberSfxKind::FocusLockChime));
            }
        }
    }

    let Some(fl) = fl_opt.filter(|f| f.target_visible && !f.locked_on) else {
        for (_, _, mut vis) in &mut rings {
            if *vis != Visibility::Hidden {
                *vis = Visibility::Hidden;
            }
        }
        for (_, _, mut vis) in &mut dots {
            if *vis != Visibility::Hidden {
                *vis = Visibility::Hidden;
            }
        }
        for (_, _, mut vis) in &mut chevrons {
            if *vis != Visibility::Hidden {
                *vis = Visibility::Hidden;
            }
        }
        return;
    };

    let raw_rgb = visualizer
        .as_deref()
        .map(|v| {
            let a = v.primary_color.to_f32_array();
            [a[0], a[1], a[2]]
        })
        .unwrap_or([0.14, 0.86, 0.96]);
    let locked_rgb = apply_saturated_red_guard(raw_rgb);
    let drift_rgb = [0.96_f32, 0.64, 0.16];
    let drift_t = fl.correction_intensity.clamp(0.0, 1.0);
    let ring_rgb = [
        locked_rgb[0] + (drift_rgb[0] - locked_rgb[0]) * drift_t,
        locked_rgb[1] + (drift_rgb[1] - locked_rgb[1]) * drift_t,
        locked_rgb[2] + (drift_rgb[2] - locked_rgb[2]) * drift_t,
    ];

    let mode_scale = match fl.mode {
        ForcedFocusLockMode::Strict => 0.78,
        ForcedFocusLockMode::Gentle => 1.12,
        ForcedFocusLockMode::Off => 1.0,
    };
    let pulse_scale = mode_scale * (1.0 + 0.14 * fl.reacquire_pulse);
    let ring_alpha =
        (0.68 + 0.24 * fl.compliance_score + 0.20 * fl.reacquire_pulse).clamp(0.0, 0.96) * lum;
    let ring_glow = (0.70 + 0.55 * (fl.depth_rate_bonus / 0.25) + 0.65 * fl.reacquire_pulse) * lum;

    for (ring, mut tf, mut vis) in &mut rings {
        if *vis != Visibility::Inherited {
            *vis = Visibility::Inherited;
        }
        tf.translation = fl.target_world_pos + Vec3::new(0.0, 0.0, 0.025);
        tf.rotation = Quat::from_rotation_x(FRAC_PI_2);
        tf.scale = Vec3::splat(pulse_scale);

        if let Some(mats) = materials.as_deref_mut()
            && let Some(mut mat) = mats.get_mut(&ring.material)
        {
            mat.base_color = Color::srgba(ring_rgb[0], ring_rgb[1], ring_rgb[2], ring_alpha);
            mat.emissive = LinearRgba::new(
                ring_rgb[0] * ring_glow,
                ring_rgb[1] * ring_glow,
                ring_rgb[2] * ring_glow,
                1.0,
            );
        }
    }

    for (dot, mut tf, mut vis) in &mut dots {
        if *vis != Visibility::Inherited {
            *vis = Visibility::Inherited;
        }
        tf.translation = fl.aim_world_pos + Vec3::new(0.0, 0.0, 0.028);
        if let Some(mats) = materials.as_deref_mut()
            && let Some(mut mat) = mats.get_mut(&dot.material)
        {
            let dot_alpha = (if fl.locked_on { 0.52 } else { 0.86 }) * lum;
            mat.base_color = Color::srgba(ring_rgb[0], ring_rgb[1], ring_rgb[2], dot_alpha);
        }
    }

    let show_chevron =
        !fl.locked_on && fl.correction_intensity > 0.10 && fl.guide_dir_2d.length_squared() > 1e-4;
    for (chev, mut tf, mut vis) in &mut chevrons {
        let desired = if show_chevron {
            Visibility::Inherited
        } else {
            Visibility::Hidden
        };
        if *vis != desired {
            *vis = desired;
        }
        if show_chevron {
            let dir = fl.guide_dir_2d;
            let offset = Vec3::new(dir.x * 0.11, dir.y * 0.11, 0.030);
            tf.translation = fl.aim_world_pos + offset;
            tf.rotation = Quat::from_rotation_z(dir.y.atan2(dir.x));
            if let Some(mats) = materials.as_deref_mut()
                && let Some(mut mat) = mats.get_mut(&chev.material)
            {
                let a = (0.35 + 0.60 * fl.correction_intensity).clamp(0.0, 0.95) * lum;
                mat.base_color = Color::srgba(1.0, 0.68, 0.20, a);
            }
        }
    }
}

/// Desktop Simulator only: when RMB is released while partially or completely looking away from
/// the video in Forced Focus Lock, gently steers virtual desktop gaze back toward the center of
/// the screen (`0°, 0°`, `<= 18°/s`). Never pulls away from the video center.
///
/// Strictly disabled in OpenXR VR mode so real HMD orientation is NEVER hijacked.
pub fn apply_desktop_focus_lock_pull(
    time: Option<Res<Time>>,
    snapshot: Option<Res<XrInputSnapshot>>,
    focus_lock: Option<Res<ForcedFocusLockState>>,
    mouse_buttons: Option<Res<ButtonInput<MouseButton>>>,
    mut desktop_rig: Option<ResMut<DesktopRigState>>,
) {
    // Hard VR comfort invariant: never rotate a real OpenXR HMD camera.
    if snapshot
        .as_deref()
        .is_none_or(|s| s.mode != XrBackendMode::DesktopSimulator)
    {
        return;
    }
    if mouse_buttons
        .as_deref()
        .is_some_and(|b| b.pressed(MouseButton::Right))
    {
        return;
    }
    let (Some(fl), Some(rig)) = (focus_lock.as_deref(), desktop_rig.as_deref_mut()) else {
        return;
    };
    if !fl.active || !fl.target_visible || fl.locked_on || fl.correction_intensity <= 0.05 {
        return;
    }

    let dt = time
        .map(|t| t.delta_secs())
        .unwrap_or(1.0 / 60.0)
        .clamp(0.0, 0.1);
    let max_step = (12.0 + 10.0 * fl.correction_intensity).to_radians() * dt;

    // Pull strictly back toward the center of the video (`yaw = 0.0, pitch = 0.0`).
    let pull_toward_zero = |val: f32, step: f32| -> f32 {
        if val.abs() <= step {
            0.0
        } else {
            val - val.signum() * step
        }
    };
    rig.yaw = pull_toward_zero(rig.yaw, max_step);
    rig.pitch = pull_toward_zero(rig.pitch, max_step);
}

/// Despawns the 3D Forced Focus Lock target rig when exiting `SessionState::ConditioningActive`.
pub fn exit_focus_lock_visuals(
    mut commands: Commands,
    entities: Query<Entity, With<FocusLockVisualEntity>>,
) {
    for entity in &entities {
        commands.entity(entity).try_despawn();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::app::{App, Update};
    use bevy::ecs::message::Messages;

    #[test]
    fn focus_lock_visuals_follow_target_show_chevron_on_drift_and_never_rotate_openxr_hmd() {
        let mut app = App::new();
        app.init_resource::<SafetyConfig>()
            .init_resource::<LifecycleProgress>()
            .init_resource::<ForcedFocusLockState>()
            .init_resource::<VisualizerConfig>()
            .init_resource::<Assets<Mesh>>()
            .init_resource::<Assets<StandardMaterial>>()
            .init_resource::<XrInputSnapshot>()
            .init_resource::<DesktopRigState>()
            .init_resource::<ButtonInput<MouseButton>>()
            .add_message::<FocusLockMilestoneEvent>()
            .add_message::<ChamberSfxEvent>()
            .add_systems(
                Update,
                (
                    enter_focus_lock_visuals,
                    update_focus_lock_visuals,
                    apply_desktop_focus_lock_pull,
                ),
            );

        // Inactive by default -> ring, dot, chevron all hidden.
        app.update();
        assert_eq!(
            app.world_mut()
                .query_filtered::<&Visibility, With<FocusLockRingEntity>>()
                .single(app.world())
                .copied()
                .unwrap(),
            Visibility::Hidden
        );

        // Active & looking directly at the video (`locked_on = true`) -> ring, dot, chevron stay hidden
        // and desktop view is NOT pulled away from center!
        {
            let mut fl = app.world_mut().resource_mut::<ForcedFocusLockState>();
            fl.active = true;
            fl.mode = ForcedFocusLockMode::Strict;
            fl.locked_on = true;
            fl.target_visible = false;
            fl.correction_intensity = 0.0;
        }
        app.world_mut().resource_mut::<XrInputSnapshot>().mode = XrBackendMode::DesktopSimulator;
        app.world_mut().resource_mut::<DesktopRigState>().yaw = 0.03;
        app.update();
        assert_eq!(
            app.world_mut()
                .query_filtered::<&Visibility, With<FocusLockRingEntity>>()
                .single(app.world())
                .copied()
                .unwrap(),
            Visibility::Hidden,
            "Focus ring must stay hidden when looking directly at the video"
        );
        assert_eq!(
            app.world_mut()
                .query_filtered::<&Visibility, With<FocusLockAimDotEntity>>()
                .single(app.world())
                .copied()
                .unwrap(),
            Visibility::Hidden,
            "Aim dot must stay hidden when looking directly at the video"
        );
        assert_eq!(
            app.world().resource::<DesktopRigState>().yaw,
            0.03,
            "Desktop view must not be pulled while looking directly at the video"
        );

        // Active & looking away from the video + milestone chime emitted.
        {
            let mut fl = app.world_mut().resource_mut::<ForcedFocusLockState>();
            fl.active = true;
            fl.mode = ForcedFocusLockMode::Strict;
            fl.locked_on = false;
            fl.target_visible = true;
            fl.correction_intensity = 0.7;
            fl.target_yaw_deg = 0.0;
            fl.target_world_pos = Vec3::new(0.0, 1.35, -2.1);
            fl.aim_world_pos = Vec3::new(0.45, 1.35, -2.1);
            fl.guide_dir_2d = -bevy::math::Vec2::X;
        }
        app.world_mut().write_message(FocusLockMilestoneEvent {
            streak_secs: 10,
            milestone_index: 1,
        });
        // Verify OpenXR mode NEVER mutates DesktopRigState.
        app.world_mut().resource_mut::<XrInputSnapshot>().mode = XrBackendMode::OpenXr;
        app.world_mut().resource_mut::<DesktopRigState>().yaw = 0.35;
        app.update();
        assert_eq!(
            app.world().resource::<DesktopRigState>().yaw,
            0.35,
            "OpenXR mode must NEVER rotate camera via desktop pull"
        );
        assert_eq!(
            app.world_mut()
                .query_filtered::<&Visibility, With<FocusLockRingEntity>>()
                .single(app.world())
                .copied()
                .unwrap(),
            Visibility::Inherited
        );
        assert_eq!(
            app.world_mut()
                .query_filtered::<&Visibility, With<FocusLockChevronEntity>>()
                .single(app.world())
                .copied()
                .unwrap(),
            Visibility::Inherited
        );
        assert!(
            !app.world()
                .resource::<Messages<ChamberSfxEvent>>()
                .is_empty(),
            "Milestone must trigger ChamberSfxKind::FocusLockChime"
        );

        // DesktopSimulator mode with RMB released gently pulls yaw back toward center (`0.0`).
        app.world_mut().resource_mut::<XrInputSnapshot>().mode = XrBackendMode::DesktopSimulator;
        app.update();
        let pulled_yaw = app.world().resource::<DesktopRigState>().yaw;
        assert!(
            pulled_yaw < 0.35 && pulled_yaw >= 0.0,
            "Desktop simulator should gently steer back toward screen center (0.0), got {pulled_yaw}"
        );
    }
}
