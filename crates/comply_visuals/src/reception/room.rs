use std::f32::consts::TAU;

use bevy::asset::{Assets, Handle};
use bevy::color::{Color, LinearRgba};
use bevy::ecs::component::Component;
use bevy::ecs::query::With;
use bevy::ecs::resource::Resource;
use bevy::ecs::system::{Commands, Query, Res, ResMut};
use bevy::light::{DirectionalLight, PointLight};
use bevy::material::AlphaMode;
use bevy::math::Vec3;
use bevy::mesh::{Mesh, Mesh3d};
use bevy::pbr::{MeshMaterial3d, StandardMaterial};
use bevy::time::Time;
use bevy::transform::components::Transform;
use comply_director::{
    ENV_CLINICAL_CHAMBER, ENV_DOLLHOUSE_SALON, ENV_DRONE_HIVE, ENV_KENNEL_CAGE, ENV_MASSAGE_PARLOR,
    ENV_MEDICAL_SUITE, ENV_MONOLITH_VOID, ENV_PADDED_CELL, ENV_RETRO_CRT_LAB,
};
use comply_dsp::MicBreathSyncConfig;
use comply_safety::{
    IntifaceConfig, IntifaceConnectionState, IntifaceStatusSnapshot, SessionDefaults,
    apply_saturated_red_guard,
};
#[cfg(test)]
use comply_xr::FocalAnchor;
use tracing::info;

use crate::mesh_kit::{build_beveled_cuboid, build_contoured_cushion, merge_meshes};
use crate::reception::types::IntakeLobbyEntity;

/// Maximum static + diegetic triangle budget for the 3D Reception Lounge (FEAT-53).
pub const RECEPTION_LOUNGE_TRIANGLE_BUDGET: usize = 42_000;

/// Maximum per-eye stereo mesh draw calls for the 3D Reception Lounge (FEAT-53).
pub const RECEPTION_LOUNGE_MAX_DRAW_CALLS: usize = 45;

/// Warm sunlit limestone backdrop color used for `ClearColor` inside `SessionState::IntakeLobby`.
pub const RECEPTION_LOUNGE_CLEAR_COLOR: Color = Color::srgb(0.84, 0.82, 0.78);

/// Canonical world-space center of the diegetic Reception check-in clipboard (`FEAT-58`, `z = -0.68`).
pub const RECEPTION_KIOSK_CENTER: Vec3 = crate::reception::clipboard::CLIPBOARD_REST_POS;

/// Marker attached to every 3D mesh and light belonging to the Reception Lounge (`FEAT-53`).
#[derive(Component, Debug, Clone, Copy)]
pub struct ReceptionLoungeEntity;

/// Marker placed on the satin-aluminum desk kiosk frame holding `FocalAnchor` (`VrWorldUiPanel` mount).
#[derive(Component, Debug, Clone, Copy)]
pub struct ReceptionKioskMount;

/// Frosted corridor transom bar above the numbered chamber door whose tint reflects the chosen chamber.
#[derive(Component, Debug, Clone)]
pub struct ReceptionCorridorTransom {
    pub material: Handle<StandardMaterial>,
}

/// Soft corridor doorway accent light matching the active [`ReceptionCorridorTransom`] palette.
#[derive(Component, Debug, Clone, Copy)]
pub struct ReceptionCorridorLight;

/// Passive hardware readiness indicator embedded on the brushed-aluminum reception kiosk bezel.
#[derive(Debug, Clone, Copy, Eq, PartialEq, Hash)]
pub enum ReceptionHardwareLedKind {
    Intiface,
    MicBreath,
}

#[derive(Component, Debug, Clone)]
pub struct ReceptionHardwareLed {
    pub kind: ReceptionHardwareLedKind,
    pub material: Handle<StandardMaterial>,
}

/// Live animation smoothing state for the Reception Lounge transom and hardware status LEDs.
#[derive(Resource, Debug, Clone, Copy)]
pub struct ReceptionLoungeState {
    pub current_transom_rgb: [f32; 3],
    pub pulse_phase: f32,
}

impl Default for ReceptionLoungeState {
    fn default() -> Self {
        Self {
            current_transom_rgb: [0.22, 0.76, 0.86],
            pulse_phase: 0.0,
        }
    }
}

/// Maps each built-in conditioning environment ID to a calm, wellness-tuned architectural transom tint.
/// Filtered unconditionally through `apply_saturated_red_guard` (zero saturated red / zero strobing).
pub fn reception_chamber_transom_color(env_id: &str) -> (Color, LinearRgba) {
    let raw_rgb = match env_id {
        ENV_CLINICAL_CHAMBER => [0.20, 0.76, 0.88],
        ENV_RETRO_CRT_LAB => [0.26, 0.84, 0.44],
        ENV_MONOLITH_VOID => [0.56, 0.46, 0.90],
        ENV_DOLLHOUSE_SALON => [0.88, 0.48, 0.72],
        ENV_DRONE_HIVE => [0.22, 0.82, 0.72],
        ENV_MEDICAL_SUITE => [0.42, 0.86, 0.74],
        ENV_PADDED_CELL => [0.64, 0.78, 0.90],
        ENV_KENNEL_CAGE => [0.88, 0.64, 0.24],
        ENV_MASSAGE_PARLOR => [0.84, 0.56, 0.40],
        _ => [0.48, 0.74, 0.82],
    };
    let safe = apply_saturated_red_guard(raw_rgb);
    (
        Color::srgba(safe[0], safe[1], safe[2], 0.86),
        LinearRgba::new(safe[0] * 0.85, safe[1] * 0.85, safe[2] * 0.85, 1.0),
    )
}

/// Spawns the warm modern wellness/clinical **3D Reception Lounge** and diegetic check-in kiosk mount.
///
/// Every spawned entity carries [`IntakeLobbyEntity`] so `exit_intake_lobby` despawns the full scene
/// deterministically on state transition or emergency eject.
pub fn spawn_reception_lounge(
    commands: &mut Commands,
    meshes: Option<&mut Assets<Mesh>>,
    materials: Option<&mut Assets<StandardMaterial>>,
) {
    if let (Some(meshes), Some(materials)) = (meshes, materials) {
        // 1. Pale Honed Limestone Floor & Recessed Center Corridor Runner (1 draw call)
        let floor_mat = materials.add(StandardMaterial {
            base_color: Color::srgb(0.84, 0.81, 0.75),
            perceptual_roughness: 0.78,
            metallic: 0.0,
            ..Default::default()
        });
        let floor_mesh = merge_meshes(&[
            (
                build_beveled_cuboid(Vec3::new(9.6, 0.08, 8.6), 0.01),
                Transform::from_xyz(0.0, -0.04, -1.1),
            ),
            (
                build_beveled_cuboid(Vec3::new(2.35, 0.014, 5.4), 0.004),
                Transform::from_xyz(0.0, 0.005, -2.55),
            ),
        ]);
        commands.spawn((
            IntakeLobbyEntity,
            ReceptionLoungeEntity,
            Mesh3d(meshes.add(floor_mesh)),
            MeshMaterial3d(floor_mat),
            Transform::IDENTITY,
        ));

        // 2. Warm Architectural Plaster Walls, Doorway Framing & Indirect Cove Ceiling (1 draw call)
        let plaster_mat = materials.add(StandardMaterial {
            base_color: Color::srgb(0.90, 0.87, 0.82),
            perceptual_roughness: 0.88,
            metallic: 0.0,
            ..Default::default()
        });
        let plaster_mesh = merge_meshes(&[
            // Left & right side walls
            (
                build_beveled_cuboid(Vec3::new(0.18, 3.4, 8.6), 0.01),
                Transform::from_xyz(-4.45, 1.70, -1.1),
            ),
            (
                build_beveled_cuboid(Vec3::new(0.18, 3.4, 8.6), 0.01),
                Transform::from_xyz(4.45, 1.70, -1.1),
            ),
            // Rear wall behind user
            (
                build_beveled_cuboid(Vec3::new(9.1, 3.4, 0.18), 0.01),
                Transform::from_xyz(0.0, 1.70, 3.05),
            ),
            // Front wall wings & lintel framing the central chamber corridor bay (x in [-1.15, +1.15])
            (
                build_beveled_cuboid(Vec3::new(3.35, 3.4, 0.18), 0.01),
                Transform::from_xyz(-2.82, 1.70, -5.05),
            ),
            (
                build_beveled_cuboid(Vec3::new(3.35, 3.4, 0.18), 0.01),
                Transform::from_xyz(2.82, 1.70, -5.05),
            ),
            (
                build_beveled_cuboid(Vec3::new(2.4, 0.70, 0.18), 0.01),
                Transform::from_xyz(0.0, 3.05, -5.05),
            ),
            // Indirect ceiling slab & left/right recessed soffits
            (
                build_beveled_cuboid(Vec3::new(9.1, 0.14, 8.6), 0.01),
                Transform::from_xyz(0.0, 3.42, -1.1),
            ),
            (
                build_beveled_cuboid(Vec3::new(1.1, 0.18, 8.2), 0.01),
                Transform::from_xyz(-3.85, 3.24, -1.1),
            ),
            (
                build_beveled_cuboid(Vec3::new(1.1, 0.18, 8.2), 0.01),
                Transform::from_xyz(3.85, 3.24, -1.1),
            ),
        ]);
        commands.spawn((
            IntakeLobbyEntity,
            ReceptionLoungeEntity,
            Mesh3d(meshes.add(plaster_mesh)),
            MeshMaterial3d(plaster_mat),
            Transform::IDENTITY,
        ));

        // 3. Warm Light-Oak Acoustic Wood Slats & Ribbed Reception Desk Apron (1 draw call)
        let oak_mat = materials.add(StandardMaterial {
            base_color: Color::srgb(0.64, 0.49, 0.34),
            perceptual_roughness: 0.62,
            metallic: 0.0,
            ..Default::default()
        });
        let mut oak_parts: Vec<(Mesh, Transform)> = Vec::new();
        // Left & right side-wall vertical acoustic slats
        for idx in 0..8 {
            let z = -3.8 + idx as f32 * 0.72;
            oak_parts.push((
                build_beveled_cuboid(Vec3::new(0.045, 2.75, 0.09), 0.006),
                Transform::from_xyz(-4.32, 1.52, z),
            ));
            oak_parts.push((
                build_beveled_cuboid(Vec3::new(0.045, 2.75, 0.09), 0.006),
                Transform::from_xyz(4.32, 1.52, z),
            ));
        }
        // Front wall warm timber slat bays flanking the chamber corridor
        for idx in 0..7 {
            let offset = 1.60 + idx as f32 * 0.34;
            oak_parts.push((
                build_beveled_cuboid(Vec3::new(0.08, 2.75, 0.045), 0.006),
                Transform::from_xyz(-offset, 1.52, -4.92),
            ));
            oak_parts.push((
                build_beveled_cuboid(Vec3::new(0.08, 2.75, 0.045), 0.006),
                Transform::from_xyz(offset, 1.52, -4.92),
            ));
        }
        // Faceted curved reception desk base + ribbed tambour front slats
        oak_parts.push((
            build_beveled_cuboid(Vec3::new(3.15, 0.70, 0.56), 0.02),
            Transform::from_xyz(0.0, 0.37, -2.28),
        ));
        for idx in -12..=12 {
            let x = idx as f32 * 0.12;
            oak_parts.push((
                build_beveled_cuboid(Vec3::new(0.055, 0.64, 0.03), 0.005),
                Transform::from_xyz(x, 0.38, -1.99),
            ));
        }
        commands.spawn((
            IntakeLobbyEntity,
            ReceptionLoungeEntity,
            Mesh3d(meshes.add(merge_meshes(&oak_parts))),
            MeshMaterial3d(oak_mat.clone()),
            Transform::IDENTITY,
        ));

        // 4. Honed Limestone Reception Countertop & Architectural Planter Vessels (1 draw call)
        let stone_mat = materials.add(StandardMaterial {
            base_color: Color::srgb(0.92, 0.90, 0.86),
            perceptual_roughness: 0.42,
            metallic: 0.04,
            ..Default::default()
        });
        let stone_mesh = merge_meshes(&[
            // Main reception desk top slab (`y = 0.75 m`)
            (
                build_beveled_cuboid(Vec3::new(3.32, 0.055, 0.72), 0.015),
                Transform::from_xyz(0.0, 0.745, -2.24),
            ),
            // Angled desk wings
            (
                build_beveled_cuboid(Vec3::new(0.92, 0.055, 0.68), 0.015),
                Transform::from_xyz(-1.95, 0.745, -2.02)
                    .with_rotation(bevy::math::Quat::from_rotation_y(0.32)),
            ),
            (
                build_beveled_cuboid(Vec3::new(0.92, 0.055, 0.68), 0.015),
                Transform::from_xyz(1.95, 0.745, -2.02)
                    .with_rotation(bevy::math::Quat::from_rotation_y(-0.32)),
            ),
            // Twin corner limestone planter vessels
            (
                build_beveled_cuboid(Vec3::new(0.62, 0.56, 0.62), 0.04),
                Transform::from_xyz(-2.65, 0.28, -4.15),
            ),
            (
                build_beveled_cuboid(Vec3::new(0.62, 0.56, 0.62), 0.04),
                Transform::from_xyz(2.65, 0.28, -4.15),
            ),
        ]);
        commands.spawn((
            IntakeLobbyEntity,
            ReceptionLoungeEntity,
            Mesh3d(meshes.add(stone_mesh)),
            MeshMaterial3d(stone_mat),
            Transform::IDENTITY,
        ));

        // 5. Brushed Satin Aluminum Trim (Corridor Door Jambs, Crossbar & Handle — 1 draw call;
        //    the old desk "TV monitor" bezel and smoked-glass backing are retired by FEAT-58)
        let aluminum_mat = materials.add(StandardMaterial {
            base_color: Color::srgb(0.76, 0.79, 0.83),
            perceptual_roughness: 0.30,
            metallic: 0.86,
            ..Default::default()
        });
        let aluminum_mesh = merge_meshes(&[
            // Chamber corridor brushed door frame jambs + crossbar + door handle
            (
                build_beveled_cuboid(Vec3::new(0.09, 2.72, 0.16), 0.01),
                Transform::from_xyz(-1.14, 1.36, -4.96),
            ),
            (
                build_beveled_cuboid(Vec3::new(0.09, 2.72, 0.16), 0.01),
                Transform::from_xyz(1.14, 1.36, -4.96),
            ),
            (
                build_beveled_cuboid(Vec3::new(2.38, 0.09, 0.16), 0.01),
                Transform::from_xyz(0.0, 2.48, -4.96),
            ),
            (
                build_beveled_cuboid(Vec3::new(0.04, 0.42, 0.05), 0.008),
                Transform::from_xyz(0.86, 1.12, -4.89),
            ),
        ]);
        commands.spawn((
            IntakeLobbyEntity,
            ReceptionLoungeEntity,
            Mesh3d(meshes.add(aluminum_mesh)),
            MeshMaterial3d(aluminum_mat),
            Transform::IDENTITY,
        ));

        // 6. Diegetic Hand-Held Clinical Intake Clipboard (`ReceptionClipboard` + `FocalAnchor`)
        crate::reception::clipboard::spawn_reception_clipboard(
            commands,
            Some(meshes),
            Some(materials),
        );

        // 7. Frosted Architectural Privacy Glass Screens & Chamber Corridor Door (1 draw call)
        let frosted_glass_mat = materials.add(StandardMaterial {
            base_color: Color::srgba(0.86, 0.91, 0.93, 0.62),
            perceptual_roughness: 0.28,
            metallic: 0.08,
            alpha_mode: AlphaMode::Blend,
            ..Default::default()
        });
        let glass_mesh = merge_meshes(&[
            // Recessed chamber corridor door leaves
            (
                build_beveled_cuboid(Vec3::new(1.06, 2.40, 0.045), 0.008),
                Transform::from_xyz(-0.54, 1.21, -4.96),
            ),
            (
                build_beveled_cuboid(Vec3::new(1.06, 2.40, 0.045), 0.008),
                Transform::from_xyz(0.54, 1.21, -4.96),
            ),
            // Privacy glass flank dividers beside reception desk
            (
                build_beveled_cuboid(Vec3::new(0.04, 1.85, 1.40), 0.008),
                Transform::from_xyz(-3.05, 1.05, -2.35),
            ),
            (
                build_beveled_cuboid(Vec3::new(0.04, 1.85, 1.40), 0.008),
                Transform::from_xyz(3.05, 1.05, -2.35),
            ),
        ]);
        commands.spawn((
            IntakeLobbyEntity,
            ReceptionLoungeEntity,
            Mesh3d(meshes.add(glass_mesh)),
            MeshMaterial3d(frosted_glass_mat),
            Transform::IDENTITY,
        ));

        // 8. Stylized Botanical Greenery in Corner Limestone Planters (1 draw call)
        let botanical_mat = materials.add(StandardMaterial {
            base_color: Color::srgb(0.30, 0.46, 0.34),
            perceptual_roughness: 0.78,
            metallic: 0.0,
            ..Default::default()
        });
        let mut foliage_parts = Vec::new();
        for side_x in [-2.65_f32, 2.65_f32] {
            for (dx, dy, dz, rot_z, rot_x) in [
                (0.0, 0.88, 0.0, 0.08, 0.06),
                (-0.14, 0.82, 0.10, 0.34, -0.22),
                (0.15, 0.80, -0.09, -0.32, 0.24),
                (-0.08, 0.76, -0.14, 0.24, 0.30),
                (0.10, 0.78, 0.14, -0.28, -0.26),
            ] {
                foliage_parts.push((
                    build_beveled_cuboid(Vec3::new(0.16, 0.56, 0.12), 0.03),
                    Transform::from_xyz(side_x + dx, dy, -4.15 + dz).with_rotation(
                        bevy::math::Quat::from_euler(bevy::math::EulerRot::XYZ, rot_x, 0.2, rot_z),
                    ),
                ));
            }
        }
        commands.spawn((
            IntakeLobbyEntity,
            ReceptionLoungeEntity,
            Mesh3d(meshes.add(merge_meshes(&foliage_parts))),
            MeshMaterial3d(botanical_mat),
            Transform::IDENTITY,
        ));

        // 9. Seated Wellness Lounge Chair Base & Warm Linen Cushions (2 draw calls)
        let chair_shell_mesh = build_beveled_cuboid(Vec3::new(0.84, 0.42, 0.80), 0.03);
        commands.spawn((
            IntakeLobbyEntity,
            ReceptionLoungeEntity,
            Mesh3d(meshes.add(chair_shell_mesh)),
            MeshMaterial3d(oak_mat),
            Transform::from_xyz(0.0, 0.22, 0.06),
        ));
        let linen_mat = materials.add(StandardMaterial {
            base_color: Color::srgb(0.82, 0.79, 0.74),
            perceptual_roughness: 0.90,
            metallic: 0.0,
            ..Default::default()
        });
        let seat_cushion = build_contoured_cushion(0.68, 0.14, 0.64, 0.035, 4);
        let back_cushion = build_contoured_cushion(0.66, 0.14, 0.78, 0.045, 5);
        let cushions_mesh = merge_meshes(&[
            (seat_cushion, Transform::from_xyz(0.0, 0.48, 0.02)),
            (
                back_cushion,
                Transform::from_xyz(0.0, 0.86, 0.34)
                    .with_rotation(bevy::math::Quat::from_rotation_x(-1.26)),
            ),
        ]);
        commands.spawn((
            IntakeLobbyEntity,
            ReceptionLoungeEntity,
            Mesh3d(meshes.add(cushions_mesh)),
            MeshMaterial3d(linen_mat),
            Transform::IDENTITY,
        ));

        // 10. Soft Warm Indirect Ceiling Cove Light Strips (1 draw call)
        let cove_mat = materials.add(StandardMaterial {
            base_color: Color::srgb(1.0, 0.96, 0.90),
            emissive: LinearRgba::new(0.85, 0.78, 0.68, 1.0),
            unlit: true,
            ..Default::default()
        });
        let cove_mesh = merge_meshes(&[
            (
                build_beveled_cuboid(Vec3::new(0.05, 0.04, 7.6), 0.008),
                Transform::from_xyz(-3.28, 3.28, -1.1),
            ),
            (
                build_beveled_cuboid(Vec3::new(0.05, 0.04, 7.6), 0.008),
                Transform::from_xyz(3.28, 3.28, -1.1),
            ),
        ]);
        commands.spawn((
            IntakeLobbyEntity,
            ReceptionLoungeEntity,
            Mesh3d(meshes.add(cove_mesh)),
            MeshMaterial3d(cove_mat),
            Transform::IDENTITY,
        ));

        // 11. Reactive Chamber Corridor Door Transom (tint tracks selected chamber palette, 1 draw call)
        let (transom_base, transom_emissive) =
            reception_chamber_transom_color(ENV_CLINICAL_CHAMBER);
        let transom_mat = materials.add(StandardMaterial {
            base_color: transom_base,
            emissive: transom_emissive,
            perceptual_roughness: 0.25,
            alpha_mode: AlphaMode::Blend,
            ..Default::default()
        });
        let transom_mesh = merge_meshes(&[
            (
                build_beveled_cuboid(Vec3::new(2.16, 0.20, 0.06), 0.01),
                Transform::from_xyz(0.0, 2.63, -4.92),
            ),
            (
                build_beveled_cuboid(Vec3::new(0.035, 2.28, 0.035), 0.005),
                Transform::from_xyz(-1.22, 1.25, -4.90),
            ),
            (
                build_beveled_cuboid(Vec3::new(0.035, 2.28, 0.035), 0.005),
                Transform::from_xyz(1.22, 1.25, -4.90),
            ),
        ]);
        commands.spawn((
            IntakeLobbyEntity,
            ReceptionLoungeEntity,
            ReceptionCorridorTransom {
                material: transom_mat.clone(),
            },
            Mesh3d(meshes.add(transom_mesh)),
            MeshMaterial3d(transom_mat),
            Transform::IDENTITY,
        ));

        // 12. Passive Desk Hardware Status LEDs (Intiface & Mic Breath readiness, 2 draw calls)
        let intiface_led_mat = materials.add(StandardMaterial {
            base_color: Color::srgb(0.32, 0.36, 0.40),
            emissive: LinearRgba::new(0.02, 0.02, 0.03, 1.0),
            perceptual_roughness: 0.25,
            ..Default::default()
        });
        let mic_led_mat = materials.add(StandardMaterial {
            base_color: Color::srgb(0.32, 0.36, 0.40),
            emissive: LinearRgba::new(0.02, 0.02, 0.03, 1.0),
            perceptual_roughness: 0.25,
            ..Default::default()
        });
        let led_mesh = meshes.add(build_beveled_cuboid(Vec3::new(0.055, 0.018, 0.022), 0.004));
        commands.spawn((
            IntakeLobbyEntity,
            ReceptionLoungeEntity,
            ReceptionHardwareLed {
                kind: ReceptionHardwareLedKind::Intiface,
                material: intiface_led_mat.clone(),
            },
            Mesh3d(led_mesh.clone()),
            MeshMaterial3d(intiface_led_mat),
            Transform::from_xyz(0.84, 0.785, -2.01),
        ));
        commands.spawn((
            IntakeLobbyEntity,
            ReceptionLoungeEntity,
            ReceptionHardwareLed {
                kind: ReceptionHardwareLedKind::MicBreath,
                material: mic_led_mat.clone(),
            },
            Mesh3d(led_mesh),
            MeshMaterial3d(mic_led_mat),
            Transform::from_xyz(0.93, 0.785, -2.01),
        ));
    } else {
        // Headless test fallback preserving `ReceptionClipboard` + `FocalAnchor`.
        crate::reception::clipboard::spawn_reception_clipboard(commands, None, None);
    }

    // 13. Calm Wellness Daylight & Indirect Cove Lighting (zero shadow maps for 60 FPS WebGL2/PCVR)
    commands.spawn((
        IntakeLobbyEntity,
        ReceptionLoungeEntity,
        DirectionalLight {
            color: Color::srgb(1.0, 0.96, 0.90),
            illuminance: 5_800.0,
            shadow_maps_enabled: false,
            ..Default::default()
        },
        Transform::from_xyz(2.2, 4.8, 2.8).looking_at(Vec3::new(0.0, 1.2, -2.0), Vec3::Y),
    ));

    commands.spawn((
        IntakeLobbyEntity,
        ReceptionLoungeEntity,
        PointLight {
            color: Color::srgb(0.98, 0.94, 0.88),
            intensity: 26_000.0,
            shadow_maps_enabled: false,
            ..Default::default()
        },
        Transform::from_xyz(-2.1, 2.85, -0.4),
    ));

    commands.spawn((
        IntakeLobbyEntity,
        ReceptionLoungeEntity,
        PointLight {
            color: Color::srgb(0.98, 0.94, 0.88),
            intensity: 24_000.0,
            shadow_maps_enabled: false,
            ..Default::default()
        },
        Transform::from_xyz(2.1, 2.85, -0.4),
    ));

    commands.spawn((
        IntakeLobbyEntity,
        ReceptionLoungeEntity,
        ReceptionCorridorLight,
        PointLight {
            color: Color::srgb(0.24, 0.78, 0.88),
            intensity: 14_000.0,
            shadow_maps_enabled: false,
            ..Default::default()
        },
        Transform::from_xyz(0.0, 2.55, -4.45),
    ));

    info!(
        target: "comply::visuals",
        "Spawned warm wellness Reception Lounge environment & diegetic check-in kiosk"
    );
}

/// Smoothly updates the Reception Lounge's chamber corridor transom tint and passive desk hardware LEDs.
#[allow(clippy::too_many_arguments)]
pub fn animate_reception_lounge(
    time: Option<Res<Time>>,
    defaults: Option<Res<SessionDefaults>>,
    intiface_cfg: Option<Res<IntifaceConfig>>,
    intiface_status: Option<Res<IntifaceStatusSnapshot>>,
    mic_cfg: Option<Res<MicBreathSyncConfig>>,
    mut state: ResMut<ReceptionLoungeState>,
    mut materials: Option<ResMut<Assets<StandardMaterial>>>,
    transoms: Query<&ReceptionCorridorTransom>,
    leds: Query<&ReceptionHardwareLed>,
    mut corridor_lights: Query<&mut PointLight, With<ReceptionCorridorLight>>,
) {
    let dt = time
        .map(|t| t.delta_secs())
        .unwrap_or(1.0 / 60.0)
        .clamp(0.0, 0.1);
    // Calm <= 0.4 Hz indicator breath phase.
    state.pulse_phase = (state.pulse_phase + TAU * 0.40 * dt).rem_euclid(TAU);

    let env_id = defaults
        .as_deref()
        .map(|d| d.environment.as_str())
        .unwrap_or(ENV_CLINICAL_CHAMBER);
    let (target_color, _) = reception_chamber_transom_color(env_id);
    let target_srgba = target_color.to_srgba();
    let lerp_t = (dt * 4.0).clamp(0.0, 1.0);
    state.current_transom_rgb[0] += (target_srgba.red - state.current_transom_rgb[0]) * lerp_t;
    state.current_transom_rgb[1] += (target_srgba.green - state.current_transom_rgb[1]) * lerp_t;
    state.current_transom_rgb[2] += (target_srgba.blue - state.current_transom_rgb[2]) * lerp_t;

    let safe_rgb = apply_saturated_red_guard(state.current_transom_rgb);
    let transom_color = Color::srgba(safe_rgb[0], safe_rgb[1], safe_rgb[2], 0.86);
    let transom_emissive = LinearRgba::new(
        safe_rgb[0] * 0.85,
        safe_rgb[1] * 0.85,
        safe_rgb[2] * 0.85,
        1.0,
    );

    for mut light in &mut corridor_lights {
        light.color = Color::srgb(safe_rgb[0], safe_rgb[1], safe_rgb[2]);
    }

    let Some(materials) = materials.as_deref_mut() else {
        return;
    };

    for transom in &transoms {
        if let Some(mut mat) = materials.get_mut(&transom.material) {
            mat.base_color = transom_color;
            mat.emissive = transom_emissive;
        }
    }

    let breath = 0.55 + 0.45 * state.pulse_phase.sin();
    let intiface_on = intiface_cfg.as_deref().is_some_and(|c| c.enabled);
    let intiface_state = intiface_status
        .as_deref()
        .map(|s| s.state)
        .unwrap_or(IntifaceConnectionState::Disabled);
    let mic_on = mic_cfg.as_deref().is_some_and(|m| m.enabled);

    for led in &leds {
        let Some(mut mat) = materials.get_mut(&led.material) else {
            continue;
        };
        let (base, em) = match led.kind {
            ReceptionHardwareLedKind::Intiface => {
                if !intiface_on || intiface_state == IntifaceConnectionState::Disabled {
                    (
                        Color::srgb(0.32, 0.36, 0.40),
                        LinearRgba::new(0.02, 0.02, 0.03, 1.0),
                    )
                } else {
                    match intiface_state {
                        IntifaceConnectionState::Connected => (
                            Color::srgb(0.24, 0.86, 0.64),
                            LinearRgba::new(0.18, 0.82, 0.56, 1.0),
                        ),
                        IntifaceConnectionState::Connecting => (
                            Color::srgb(0.88, 0.68, 0.24),
                            LinearRgba::new(0.68 * breath, 0.50 * breath, 0.14 * breath, 1.0),
                        ),
                        IntifaceConnectionState::Disconnected | IntifaceConnectionState::Error => (
                            Color::srgb(0.84, 0.54, 0.22),
                            LinearRgba::new(0.42, 0.24, 0.08, 1.0),
                        ),
                        IntifaceConnectionState::Disabled => (
                            Color::srgb(0.32, 0.36, 0.40),
                            LinearRgba::new(0.02, 0.02, 0.03, 1.0),
                        ),
                    }
                }
            }
            ReceptionHardwareLedKind::MicBreath => {
                if mic_on {
                    (
                        Color::srgb(0.28, 0.84, 0.78),
                        LinearRgba::new(0.22, 0.76, 0.70, 1.0),
                    )
                } else {
                    (
                        Color::srgb(0.32, 0.36, 0.40),
                        LinearRgba::new(0.02, 0.02, 0.03, 1.0),
                    )
                }
            }
        };
        mat.base_color = base;
        mat.emissive = em;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::reception::lobby::exit_intake_lobby;
    use bevy::app::App;
    use comply_director::BUILTIN_ENVIRONMENTS;

    fn count_reception_triangles_and_draws(app: &mut App) -> (usize, usize) {
        let mut q = app
            .world_mut()
            .query_filtered::<&Mesh3d, With<ReceptionLoungeEntity>>();
        let meshes = app.world().resource::<Assets<Mesh>>();
        let mut tris = 0usize;
        let mut draws = 0usize;
        for m in q.iter(app.world()) {
            draws += 1;
            if let Some(mesh) = meshes.get(&m.0) {
                tris += mesh
                    .indices()
                    .map(|i| i.len() / 3)
                    .unwrap_or_else(|| mesh.count_vertices() / 3);
            }
        }
        (tris, draws)
    }

    #[test]
    fn reception_lounge_spawns_within_triangle_and_draw_call_budgets_and_cleans_up() {
        let mut app = App::new();
        app.init_resource::<Assets<Mesh>>()
            .init_resource::<Assets<StandardMaterial>>()
            .init_resource::<ReceptionLoungeState>();

        {
            let world = app.world_mut();
            world.resource_scope::<Assets<Mesh>, _>(|world, mut meshes| {
                world.resource_scope::<Assets<StandardMaterial>, _>(|world, mut materials| {
                    let mut commands = world.commands();
                    spawn_reception_lounge(&mut commands, Some(&mut meshes), Some(&mut materials));
                });
            });
            world.flush();
        }

        let (tris, draws) = count_reception_triangles_and_draws(&mut app);
        assert!(
            tris > 1_000,
            "Reception Lounge should build architectural geometry (tris={tris})"
        );
        assert!(
            tris <= RECEPTION_LOUNGE_TRIANGLE_BUDGET,
            "Reception Lounge tris ({tris}) exceeded budget ({RECEPTION_LOUNGE_TRIANGLE_BUDGET})"
        );
        assert!(
            draws <= RECEPTION_LOUNGE_MAX_DRAW_CALLS,
            "Reception Lounge draw calls ({draws}) exceeded budget ({RECEPTION_LOUNGE_MAX_DRAW_CALLS})"
        );

        assert_eq!(
            app.world_mut()
                .query_filtered::<&crate::reception::clipboard::ReceptionClipboard, With<FocalAnchor>>()
                .iter(app.world())
                .count(),
            1
        );
        assert_eq!(
            app.world_mut()
                .query::<&crate::reception::clipboard::ReceptionClipboardDockedPen>()
                .iter(app.world())
                .count(),
            1
        );
        assert_eq!(
            app.world_mut()
                .query_filtered::<&ReceptionKioskMount, With<FocalAnchor>>()
                .iter(app.world())
                .count(),
            1
        );
        assert_eq!(
            app.world_mut()
                .query::<&ReceptionCorridorTransom>()
                .iter(app.world())
                .count(),
            1
        );
        assert_eq!(
            app.world_mut()
                .query::<&ReceptionHardwareLed>()
                .iter(app.world())
                .count(),
            2
        );

        // Exiting IntakeLobby must despawn 100% of Reception Lounge entities via IntakeLobbyEntity.
        {
            let world = app.world_mut();
            let entities: Vec<_> = world
                .query_filtered::<bevy::ecs::entity::Entity, With<IntakeLobbyEntity>>()
                .iter(world)
                .collect();
            let mut commands = world.commands();
            for entity in entities {
                commands.entity(entity).try_despawn();
            }
            world.flush();
        }
        let _ = exit_intake_lobby;
        assert_eq!(
            app.world_mut()
                .query::<&ReceptionLoungeEntity>()
                .iter(app.world())
                .count(),
            0
        );
    }

    #[test]
    fn reception_lounge_transom_and_hardware_leds_react_to_all_eight_chambers_and_devices() {
        use bevy::ecs::system::RunSystemOnce;

        assert_eq!(BUILTIN_ENVIRONMENTS.len(), 9);
        let mut seen = std::collections::HashSet::new();
        for env in BUILTIN_ENVIRONMENTS {
            let (col, _) = reception_chamber_transom_color(env.id);
            let srgb = col.to_srgba();
            let key = (
                (srgb.red * 1000.0).round() as i32,
                (srgb.green * 1000.0).round() as i32,
                (srgb.blue * 1000.0).round() as i32,
            );
            assert!(
                seen.insert(key),
                "distinct transom tint expected for {}",
                env.id
            );
        }

        let mut app = App::new();
        app.init_resource::<Assets<Mesh>>()
            .init_resource::<Assets<StandardMaterial>>()
            .init_resource::<ReceptionLoungeState>()
            .init_resource::<SessionDefaults>()
            .init_resource::<IntifaceConfig>()
            .init_resource::<IntifaceStatusSnapshot>()
            .init_resource::<MicBreathSyncConfig>();

        {
            let world = app.world_mut();
            world.resource_scope::<Assets<Mesh>, _>(|world, mut meshes| {
                world.resource_scope::<Assets<StandardMaterial>, _>(|world, mut materials| {
                    let mut commands = world.commands();
                    spawn_reception_lounge(&mut commands, Some(&mut meshes), Some(&mut materials));
                });
            });
            world.flush();
        }

        // Switch selected chamber to Pet Play Kennel and enable Intiface + Mic -> transom & LEDs react.
        app.world_mut()
            .resource_mut::<SessionDefaults>()
            .environment = ENV_KENNEL_CAGE.to_string();
        app.world_mut().resource_mut::<IntifaceConfig>().enabled = true;
        app.world_mut()
            .resource_mut::<IntifaceStatusSnapshot>()
            .state = IntifaceConnectionState::Connected;
        app.world_mut()
            .resource_mut::<MicBreathSyncConfig>()
            .enabled = true;

        for _ in 0..45 {
            app.world_mut()
                .run_system_once(animate_reception_lounge)
                .unwrap();
        }

        let state = app.world().resource::<ReceptionLoungeState>();
        let (kennel_col, _) = reception_chamber_transom_color(ENV_KENNEL_CAGE);
        let kennel_srgb = kennel_col.to_srgba();
        assert!(
            (state.current_transom_rgb[0] - kennel_srgb.red).abs() < 0.08
                && (state.current_transom_rgb[2] - kennel_srgb.blue).abs() < 0.08,
            "transom RGB should smoothly track selected chamber; got {:?}",
            state.current_transom_rgb
        );

        let intiface_handle = app
            .world_mut()
            .query::<&ReceptionHardwareLed>()
            .iter(app.world())
            .find(|l| l.kind == ReceptionHardwareLedKind::Intiface)
            .unwrap()
            .material
            .clone();
        let mic_handle = app
            .world_mut()
            .query::<&ReceptionHardwareLed>()
            .iter(app.world())
            .find(|l| l.kind == ReceptionHardwareLedKind::MicBreath)
            .unwrap()
            .material
            .clone();
        let materials = app.world().resource::<Assets<StandardMaterial>>();
        assert!(materials.get(&intiface_handle).unwrap().emissive.green > 0.5);
        assert!(materials.get(&mic_handle).unwrap().emissive.blue > 0.5);
    }
}
