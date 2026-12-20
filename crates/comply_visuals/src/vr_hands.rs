use std::f32::consts::FRAC_PI_2;

use bevy::asset::{Assets, Handle};
use bevy::camera::visibility::Visibility;
use bevy::color::{Color, LinearRgba};
use bevy::ecs::component::Component;
use bevy::ecs::entity::Entity;
use bevy::ecs::hierarchy::ChildOf;
use bevy::ecs::query::Without;
use bevy::ecs::system::{Commands, Local, Query, Res, ResMut};
use bevy::math::primitives::Cylinder;
use bevy::math::{EulerRot, Quat, Vec3};
use bevy::mesh::{Mesh, Mesh3d, Meshable};
use bevy::pbr::{MeshMaterial3d, StandardMaterial};
use bevy::state::state::State;
use bevy::time::Time;
use bevy::transform::components::Transform;
use comply_director::{LifecycleProgress, SessionState};
use comply_safety::SessionDefaults;
use comply_xr::{HandSide, RigHand, WRIST_CUFF_LOCAL_OFFSET, XrBackendMode, XrInputSnapshot};

use crate::mesh_kit::{build_beveled_cuboid, merge_meshes};
use crate::procedural_materials::RestraintTheme;
use crate::restraint_models::restraint_theme_for_environment;
use crate::vr_world_ui::VrUiPointerState;

/// Maximum triangle budget across both stylized procedural 3D VR hands (`FEAT-38`).
pub const MAX_VR_HANDS_TRIANGLE_BUDGET: usize = 1_200;

/// Marker on each `RigHand` that already has a spawned [`VrHandVisual`] child hierarchy.
#[derive(Component, Debug, Clone, Copy)]
pub struct VrHandAttached;

/// Root visual entity of a visible 3D VR hand parented 1:1 under `RigHand(side)`.
#[derive(Component, Debug, Clone)]
pub struct VrHandVisual {
    pub side: HandSide,
    pub glove_material: Handle<StandardMaterial>,
}

/// Canonical wrist-cuff attachment socket child on each visible VR hand (`FEAT-38` / `FEAT-39`).
#[derive(Component, Debug, Clone, Copy)]
pub struct WristCuffSocket {
    pub side: HandSide,
}

/// Articulated index finger pivot child (curls with trigger; extends cleanly while pointing at UI).
#[derive(Component, Debug, Clone, Copy)]
pub struct VrHandIndexFinger {
    pub side: HandSide,
    pub base_rot: Quat,
}

/// Articulated middle/ring/pinky finger cluster pivot child (curls smoothly with grip).
#[derive(Component, Debug, Clone, Copy)]
pub struct VrHandGripCluster {
    pub side: HandSide,
    pub base_rot: Quat,
}

/// Builds the 3 batched low-poly meshes (`palm_and_thumb`, `index_finger`, `grip_cluster`)
/// for a sleek stylized left or right VR hand (`<= 3` draw calls per hand, `< 1,200` tris total).
pub fn build_stylized_hand_meshes(side: HandSide) -> (Mesh, Mesh, Mesh) {
    let sign = match side {
        HandSide::Left => -1.0_f32,
        HandSide::Right => 1.0_f32,
    };
    // Inner thumb side faces toward body midline: +X for Left hand, -X for Right hand.
    let inner_x = -sign;

    // 1. Sculpted palm + tapered wrist forearm stub + relaxed sculpted thumb (1 draw call).
    let mut palm_parts: Vec<(Mesh, Transform)> = Vec::with_capacity(6);
    // Main metacarpal palm body centered slightly behind aim origin.
    palm_parts.push((
        build_beveled_cuboid(Vec3::new(0.078, 0.026, 0.088), 0.008),
        Transform::from_xyz(0.0, -0.008, 0.022),
    ));
    // Knuckle ridge bridge for crisp silhouette under chamber rim lighting.
    palm_parts.push((
        build_beveled_cuboid(Vec3::new(0.076, 0.020, 0.022), 0.006),
        Transform::from_xyz(0.0, -0.004, -0.022),
    ));
    // Wrist & short lower-forearm stub extending back through `WRIST_CUFF_LOCAL_OFFSET` (`z = +0.105`).
    palm_parts.push((
        Cylinder::new(0.027, 0.095).mesh().resolution(12).into(),
        Transform::from_xyz(0.0, -0.016, 0.098)
            .with_rotation(Quat::from_rotation_x(FRAC_PI_2))
            .with_scale(Vec3::new(1.12, 1.0, 0.80)),
    ));
    // Sculpted thumb base (metacarpal) & tip angled naturally on inner edge of palm.
    palm_parts.push((
        build_beveled_cuboid(Vec3::new(0.020, 0.018, 0.040), 0.005),
        Transform::from_xyz(inner_x * 0.044, -0.012, 0.014).with_rotation(Quat::from_euler(
            EulerRot::YXZ,
            -inner_x * 0.55,
            -0.18,
            0.0,
        )),
    ));
    palm_parts.push((
        build_beveled_cuboid(Vec3::new(0.016, 0.015, 0.032), 0.004),
        Transform::from_xyz(inner_x * 0.058, -0.018, -0.012).with_rotation(Quat::from_euler(
            EulerRot::YXZ,
            -inner_x * 0.32,
            -0.22,
            0.0,
        )),
    ));
    let palm_mesh = merge_meshes(&palm_parts);

    // 2. Articulated index finger with pivot at knuckle (0, 0, 0), pointing forward along -Z (1 draw call).
    let index_mesh = merge_meshes(&[
        (
            build_beveled_cuboid(Vec3::new(0.015, 0.015, 0.040), 0.004),
            Transform::from_xyz(0.0, 0.0, -0.020),
        ),
        (
            build_beveled_cuboid(Vec3::new(0.013, 0.013, 0.032), 0.004),
            Transform::from_xyz(0.0, -0.004, -0.054).with_rotation(Quat::from_rotation_x(-0.16)),
        ),
    ]);

    // 3. Articulated middle, ring, and pinky finger cluster pivoting at knuckles (1 draw call).
    let mut grip_parts: Vec<(Mesh, Transform)> = Vec::with_capacity(6);
    // Relative X offsets from cluster pivot (middle -> ring -> pinky moving outward along `sign`).
    let fingers = [
        (0.0_f32, 0.044_f32, 0.034_f32, 0.015_f32),
        (sign * 0.019, 0.041_f32, 0.031_f32, 0.014_f32),
        (sign * 0.037, 0.033_f32, 0.025_f32, 0.012_f32),
    ];
    for (fx, prox_len, dist_len, thick) in fingers {
        grip_parts.push((
            build_beveled_cuboid(Vec3::new(thick, thick, prox_len), 0.0035),
            Transform::from_xyz(fx, 0.0, -prox_len * 0.5),
        ));
        grip_parts.push((
            build_beveled_cuboid(Vec3::new(thick * 0.88, thick * 0.88, dist_len), 0.003),
            Transform::from_xyz(fx, -0.005, -(prox_len + dist_len * 0.45))
                .with_rotation(Quat::from_rotation_x(-0.22)),
        ));
    }
    let grip_mesh = merge_meshes(&grip_parts);

    (palm_mesh, index_mesh, grip_mesh)
}

/// Resolves a calm, glare-free matte glove palette for the active session state & chamber theme.
fn glove_base_color_for(state: SessionState, env_id: &str) -> (Color, LinearRgba) {
    let in_chamber = matches!(
        state,
        SessionState::LockInSequence
            | SessionState::ConditioningActive
            | SessionState::PausedSafeOverlay
            | SessionState::AwakeningSequence
            | SessionState::SleepFadeOut
    );
    if !in_chamber {
        return (
            Color::srgb(0.24, 0.28, 0.34),
            LinearRgba::new(0.015, 0.025, 0.035, 1.0),
        );
    }
    match restraint_theme_for_environment(env_id) {
        RestraintTheme::ClinicalGunmetal => (
            Color::srgb(0.20, 0.24, 0.29),
            LinearRgba::new(0.012, 0.028, 0.038, 1.0),
        ),
        RestraintTheme::RetroBrassSteel => (
            Color::srgb(0.24, 0.22, 0.19),
            LinearRgba::new(0.022, 0.016, 0.008, 1.0),
        ),
        RestraintTheme::MonolithObsidian => (
            Color::srgb(0.14, 0.15, 0.20),
            LinearRgba::new(0.015, 0.014, 0.032, 1.0),
        ),
        RestraintTheme::VelvetRoseGold => (
            Color::srgb(0.32, 0.24, 0.29),
            LinearRgba::new(0.030, 0.015, 0.024, 1.0),
        ),
        RestraintTheme::LatexHiveChrome => (
            Color::srgb(0.12, 0.13, 0.16),
            LinearRgba::new(0.008, 0.028, 0.030, 1.0),
        ),
        RestraintTheme::SterileMedical => (
            Color::srgb(0.56, 0.68, 0.70),
            LinearRgba::new(0.012, 0.026, 0.028, 1.0),
        ),
        RestraintTheme::PaddedCellVinyl => (
            Color::srgb(0.64, 0.63, 0.59),
            LinearRgba::new(0.014, 0.022, 0.020, 1.0),
        ),
        RestraintTheme::KennelLeatherBrass => (
            Color::srgb(0.22, 0.15, 0.11),
            LinearRgba::new(0.026, 0.017, 0.007, 1.0),
        ),
        RestraintTheme::SpaTeakBronze => (
            Color::srgb(0.68, 0.60, 0.50),
            LinearRgba::new(0.026, 0.016, 0.009, 1.0),
        ),
    }
}

/// Lazily attaches visible 3D stylized hand rigs and [`WristCuffSocket`] children to every
/// newly spawned [`RigHand`] entity (`OpenXR` and `DesktopSimulator` alike).
pub fn attach_vr_hand_visuals(
    mut commands: Commands,
    unattached: Query<(Entity, &RigHand), Without<VrHandAttached>>,
    mut meshes: Option<ResMut<Assets<Mesh>>>,
    mut materials: Option<ResMut<Assets<StandardMaterial>>>,
) {
    if unattached.is_empty() {
        return;
    }
    let (Some(meshes), Some(materials)) = (meshes.as_deref_mut(), materials.as_deref_mut()) else {
        return;
    };

    for (rig_entity, rig_hand) in &unattached {
        let side = rig_hand.0;
        let sign = match side {
            HandSide::Left => -1.0_f32,
            HandSide::Right => 1.0_f32,
        };
        let inner_x = -sign;

        let (palm_mesh, index_mesh, grip_mesh) = build_stylized_hand_meshes(side);
        let glove_mat = materials.add(StandardMaterial {
            base_color: Color::srgb(0.22, 0.26, 0.31),
            emissive: LinearRgba::new(0.015, 0.025, 0.035, 1.0),
            perceptual_roughness: 0.58,
            metallic: 0.08,
            ..Default::default()
        });

        commands.entity(rig_entity).insert(VrHandAttached);

        let hand_root = commands
            .spawn((
                VrHandVisual {
                    side,
                    glove_material: glove_mat.clone(),
                },
                ChildOf(rig_entity),
                Transform::IDENTITY,
                Visibility::Hidden,
            ))
            .id();

        // 1. Palm + Wrist + Sculpted Thumb
        commands.spawn((
            ChildOf(hand_root),
            Mesh3d(meshes.add(palm_mesh)),
            MeshMaterial3d(glove_mat.clone()),
            Transform::IDENTITY,
        ));

        // 2. Articulated Index Finger
        let index_base_rot = Quat::from_rotation_x(-0.08);
        commands.spawn((
            VrHandIndexFinger {
                side,
                base_rot: index_base_rot,
            },
            ChildOf(hand_root),
            Mesh3d(meshes.add(index_mesh)),
            MeshMaterial3d(glove_mat.clone()),
            Transform::from_xyz(inner_x * 0.026, -0.005, -0.026).with_rotation(index_base_rot),
        ));

        // 3. Articulated Middle / Ring / Pinky Cluster
        let grip_base_rot = Quat::from_rotation_x(-0.18);
        commands.spawn((
            VrHandGripCluster {
                side,
                base_rot: grip_base_rot,
            },
            ChildOf(hand_root),
            Mesh3d(meshes.add(grip_mesh)),
            MeshMaterial3d(glove_mat),
            Transform::from_xyz(inner_x * 0.006, -0.006, -0.026).with_rotation(grip_base_rot),
        ));

        // Canonical Wrist Cuff Socket child (exact attachment point for `FEAT-39` elastic wrist cuffs).
        commands.spawn((
            WristCuffSocket { side },
            ChildOf(hand_root),
            Transform::from_translation(WRIST_CUFF_LOCAL_OFFSET),
            Visibility::Inherited,
        ));
    }
}

/// Updates visibility, smooth finger articulation, chamber theme tinting, and `SleepFadeOut`
/// OLED `#000000` dimming for both visible 3D VR hands every frame (`FEAT-38`).
#[allow(clippy::too_many_arguments)]
pub fn update_vr_hand_visuals(
    time: Option<Res<Time>>,
    state: Res<State<SessionState>>,
    backend: Option<Res<XrBackendMode>>,
    snapshot: Option<Res<XrInputSnapshot>>,
    lifecycle: Option<Res<LifecycleProgress>>,
    defaults: Option<Res<SessionDefaults>>,
    vr_pointer: Option<Res<VrUiPointerState>>,
    mut materials: Option<ResMut<Assets<StandardMaterial>>>,
    mut hands: Query<(&VrHandVisual, &mut Visibility)>,
    mut index_fingers: Query<(&VrHandIndexFinger, &mut Transform), Without<VrHandGripCluster>>,
    mut grip_clusters: Query<(&VrHandGripCluster, &mut Transform), Without<VrHandIndexFinger>>,
    mut smooth_curls: Local<[(f32, f32); 2]>,
) {
    let dt = time
        .map(|t| t.delta_secs())
        .unwrap_or(1.0 / 90.0)
        .clamp(0.0, 0.1);
    let current = *state.get();
    let is_openxr = backend
        .as_deref()
        .is_some_and(|b| *b == XrBackendMode::OpenXr);
    let hide_sleep_idle = current == SessionState::SleepFadeOut
        && lifecycle.as_deref().is_some_and(|l| l.sleep_low_power_idle);
    let lum = lifecycle
        .as_deref()
        .map(|l| l.luminance_scale.clamp(0.0, 1.0))
        .unwrap_or(1.0);
    let in_chamber_state = matches!(
        current,
        SessionState::LockInSequence
            | SessionState::ConditioningActive
            | SessionState::PausedSafeOverlay
            | SessionState::AwakeningSequence
            | SessionState::SleepFadeOut
    );
    let env_id = defaults
        .as_deref()
        .map(|d| d.environment.as_str())
        .unwrap_or(comply_director::ENV_CLINICAL_CHAMBER);

    let (base_col, base_em) = glove_base_color_for(current, env_id);
    let base_lin = base_col.to_linear();
    let target_base = Color::LinearRgba(LinearRgba::new(
        base_lin.red * lum,
        base_lin.green * lum,
        base_lin.blue * lum,
        1.0,
    ));
    let target_em = LinearRgba::new(
        base_em.red * lum,
        base_em.green * lum,
        base_em.blue * lum,
        1.0,
    );

    // Smooth finger curl targets per hand.
    let pointer_hover = vr_pointer
        .as_deref()
        .filter(|p| p.hovering_button)
        .map(|p| p.active_hand);
    let curl_alpha = (1.0 - (-dt / 0.045).exp()).clamp(0.0, 1.0);
    for (idx, side) in [(0, HandSide::Left), (1, HandSide::Right)] {
        let (target_idx, target_grip) = snapshot
            .as_deref()
            .map(|s| {
                let (i, g, _) = s.controller(side).finger_curls();
                // Keep index extended naturally while aiming laser at a VR UI button.
                let idx_curl = if pointer_hover == Some(side) {
                    i * 0.25
                } else {
                    i
                };
                (idx_curl, g)
            })
            .unwrap_or((0.0, 0.0));
        smooth_curls[idx].0 += (target_idx - smooth_curls[idx].0) * curl_alpha;
        smooth_curls[idx].1 += (target_grip - smooth_curls[idx].1) * curl_alpha;
    }

    for (hand, mut vis) in &mut hands {
        let tracked = snapshot
            .as_deref()
            .is_some_and(|s| s.controller(hand.side).tracked);
        let show = !hide_sleep_idle && tracked && (is_openxr || in_chamber_state);
        let desired = if show {
            Visibility::Inherited
        } else {
            Visibility::Hidden
        };
        if *vis != desired {
            *vis = desired;
        }

        if let Some(mats) = materials.as_deref_mut() {
            let needs_update = mats.get(&hand.glove_material).is_some_and(|m| {
                let c = m.base_color.to_linear();
                (c.red - base_lin.red * lum).abs() > 2e-3
                    || (c.green - base_lin.green * lum).abs() > 2e-3
                    || (c.blue - base_lin.blue * lum).abs() > 2e-3
                    || (m.emissive.red - target_em.red).abs() > 2e-3
                    || (m.emissive.green - target_em.green).abs() > 2e-3
                    || (m.emissive.blue - target_em.blue).abs() > 2e-3
            });
            if needs_update && let Some(mut mat) = mats.get_mut(&hand.glove_material) {
                mat.base_color = target_base;
                mat.emissive = target_em;
            }
        }
    }

    for (finger, mut tf) in &mut index_fingers {
        let idx = usize::from(finger.side == HandSide::Right);
        let curl_rad = smooth_curls[idx].0 * 1.15;
        tf.rotation = finger.base_rot * Quat::from_rotation_x(-curl_rad);
    }

    for (cluster, mut tf) in &mut grip_clusters {
        let idx = usize::from(cluster.side == HandSide::Right);
        let curl_rad = smooth_curls[idx].1 * 1.32;
        tf.rotation = cluster.base_rot * Quat::from_rotation_x(-curl_rad);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::app::{App, Update};
    use bevy::ecs::schedule::IntoScheduleConfigs;
    use bevy::state::app::{AppExtStates, StatesPlugin};
    use bevy::state::state::NextState;
    use bevy::time::{TimePlugin, TimeUpdateStrategy};
    use std::time::Duration;

    #[test]
    fn stylized_hands_stay_within_triangle_budget_articulate_and_hide_when_untracked_or_sleep_idle()
    {
        let mut app = App::new();
        app.insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_millis(
            50,
        )))
        .init_resource::<Assets<Mesh>>()
        .init_resource::<Assets<StandardMaterial>>()
        .init_resource::<XrInputSnapshot>()
        .init_resource::<LifecycleProgress>()
        .init_resource::<SessionDefaults>()
        .insert_resource(XrBackendMode::OpenXr)
        .add_plugins((TimePlugin, StatesPlugin))
        .init_state::<SessionState>()
        .add_systems(
            Update,
            (attach_vr_hand_visuals, update_vr_hand_visuals).chain(),
        );

        app.world_mut().spawn(RigHand(HandSide::Left));
        app.world_mut().spawn(RigHand(HandSide::Right));
        app.world_mut()
            .resource_mut::<NextState<SessionState>>()
            .set(SessionState::ConditioningActive);
        app.update();
        app.update();

        // Verify both hands and wrist sockets spawned cleanly within triangle budget.
        let hand_count = app
            .world_mut()
            .query::<&VrHandVisual>()
            .iter(app.world())
            .count();
        let socket_count = app
            .world_mut()
            .query::<&WristCuffSocket>()
            .iter(app.world())
            .count();
        assert_eq!(hand_count, 2);
        assert_eq!(socket_count, 2);

        let total_tris: usize = {
            let mut q = app.world_mut().query::<&Mesh3d>();
            let meshes = app.world().resource::<Assets<Mesh>>();
            q.iter(app.world())
                .filter_map(|m| meshes.get(&m.0))
                .map(|mesh| {
                    mesh.indices()
                        .map(|i| i.len() / 3)
                        .unwrap_or_else(|| mesh.count_vertices() / 3)
                })
                .sum()
        };
        assert!(
            total_tris > 100 && total_tris <= MAX_VR_HANDS_TRIANGLE_BUDGET,
            "both VR hands must fit within {MAX_VR_HANDS_TRIANGLE_BUDGET} tris, got {total_tris}"
        );

        // Untracked -> hidden!
        for (_, vis) in app
            .world_mut()
            .query::<(&VrHandVisual, &Visibility)>()
            .iter(app.world())
        {
            assert_eq!(*vis, Visibility::Hidden);
        }

        // Track left hand + pull trigger & grip -> visible and curled!
        {
            let mut snap = app.world_mut().resource_mut::<XrInputSnapshot>();
            snap.left.tracked = true;
            snap.left.set_trigger(1.0);
            snap.left.set_grip(1.0);
        }
        for _ in 0..8 {
            app.update();
        }
        for (h, vis) in app
            .world_mut()
            .query::<(&VrHandVisual, &Visibility)>()
            .iter(app.world())
        {
            if h.side == HandSide::Left {
                assert_eq!(*vis, Visibility::Inherited);
            } else {
                assert_eq!(*vis, Visibility::Hidden);
            }
        }
        for (finger, tf) in app
            .world_mut()
            .query::<(&VrHandIndexFinger, &Transform)>()
            .iter(app.world())
        {
            if finger.side == HandSide::Left {
                assert!(
                    finger.base_rot.angle_between(tf.rotation) > 0.7,
                    "left index finger should curl on full trigger pull"
                );
            }
        }

        // SleepFadeOut low-power idle -> hidden & OLED black!
        app.world_mut()
            .resource_mut::<NextState<SessionState>>()
            .set(SessionState::SleepFadeOut);
        {
            let mut prog = app.world_mut().resource_mut::<LifecycleProgress>();
            prog.luminance_scale = 0.0;
            prog.sleep_low_power_idle = true;
        }
        app.update();
        app.update();
        for (_, vis) in app
            .world_mut()
            .query::<(&VrHandVisual, &Visibility)>()
            .iter(app.world())
        {
            assert_eq!(*vis, Visibility::Hidden);
        }
    }
}
