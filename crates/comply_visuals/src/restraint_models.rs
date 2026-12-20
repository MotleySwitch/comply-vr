use std::f32::consts::{FRAC_PI_2, PI, TAU};

use bevy::asset::{Assets, Handle, RenderAssetUsages};
use bevy::camera::visibility::Visibility;
use bevy::color::{Color, LinearRgba};
use bevy::ecs::component::Component;
use bevy::ecs::entity::Entity;
use bevy::ecs::hierarchy::ChildOf;
use bevy::ecs::query::Without;
use bevy::ecs::system::{Commands, Query, Res, ResMut};
use bevy::math::primitives::{Cylinder, Torus};
use bevy::math::{EulerRot, Quat, Vec3};
use bevy::mesh::{Indices, Mesh, Mesh3d, Meshable, PrimitiveTopology};
use bevy::pbr::{MeshMaterial3d, StandardMaterial};
use bevy::state::state::State;
use bevy::transform::components::Transform;
use comply_director::{ElasticRestraintState, LifecycleProgress, SessionState};
use comply_safety::{
    ComfortConfig, DEFAULT_ARMREST_FORWARD_Z_M, DEFAULT_ARMREST_HALF_WIDTH_M,
    DEFAULT_ARMREST_HEIGHT_M, EntrainmentVisorStyle, MAX_ARMREST_FORWARD_Z_M,
    MAX_ARMREST_HALF_WIDTH_M, MAX_ARMREST_HEIGHT_M, MIN_ARMREST_FORWARD_Z_M,
    MIN_ARMREST_HALF_WIDTH_M, MIN_ARMREST_HEIGHT_M, apply_saturated_red_guard,
};
use comply_xr::{HandSide, WRIST_CUFF_LOCAL_OFFSET, XrInputSnapshot};

use crate::chamber::{ChamberEntity, ConditioningVisorRig, RestraintPart};
use crate::mesh_kit::{
    build_beveled_cuboid, build_clamshell_cuff_half, build_contoured_cushion, build_knurled_collar,
    build_swept_profile, chamfered_rect_profile, merge_meshes,
};
use crate::procedural_materials::{
    ProceduralSurfaceTextures, RestraintMaterialSet, RestraintTheme,
};

/// Diegetic lock-status LED strip embedded in each mechanical restraint latch (`0..3`),
/// smoothly transitioning emissive color (`standby -> locking -> locked`) in sync with
/// `LockInSequence`, `ConditioningActive`, `AwakeningSequence`, and `SleepFadeOut`.
#[derive(Component, Debug, Clone)]
pub struct RestraintStatusLed {
    pub sequence_order: u8,
    pub material: bevy::asset::Handle<StandardMaterial>,
    pub standby_emissive: LinearRgba,
    pub locking_emissive: LinearRgba,
    pub locked_emissive: LinearRgba,
}

/// Head-mounted diegetic 3D AVE Flashing Entrainment Headset / Visor rig (`FEAT-31`).
///
/// Mounted relative to `RigHead` (or eye origin fallback) so it visibly descends from above the
/// player's brow into peripheral view during `LockInSequence`, frames the focal screen without
/// obstructing the center, pulses independent Left/Right recessed diffuser LED pods, and hinges
/// back up during `AwakeningSequence`. Hidden by default until the session PSE waiver is unlocked
/// and the visor is armed.
#[derive(Component, Debug, Clone)]
pub struct EntrainmentHeadsetRig {
    pub retracted_offset: Vec3,
    pub lowered_offset: Vec3,
    pub retracted_pitch_rad: f32,
    pub lowered_pitch_rad: f32,
    pub left_led_material: Handle<StandardMaterial>,
    pub right_led_material: Handle<StandardMaterial>,
    pub trim_emissive_material: Handle<StandardMaterial>,
    pub theme: RestraintTheme,
    pub active_style: EntrainmentVisorStyle,
}

/// Tags every child geometry entity belonging to an [`EntrainmentHeadsetRig`] so live
/// mid-session visor style switching can despawn and rebuild parts cleanly (`FEAT-60`).
#[derive(Component, Debug, Clone, Copy, Eq, PartialEq)]
pub struct EntrainmentVisorPart(pub Entity);

/// Opaque matte light-absorbing face gasket/cowl child on [`EntrainmentHeadsetRig`] blocking
/// chamber light outside the visor optical viewport (`FEAT-59`).
#[derive(Component, Debug, Clone, Copy)]
pub struct EntrainmentLightSealCowl;

/// Resolves the matching [`RestraintTheme`] for the active chamber environment ID.
pub fn restraint_theme_for_environment(env_id: &str) -> RestraintTheme {
    match env_id {
        comply_director::ENV_RETRO_CRT_LAB => RestraintTheme::RetroBrassSteel,
        comply_director::ENV_MONOLITH_VOID => RestraintTheme::MonolithObsidian,
        comply_director::ENV_DOLLHOUSE_SALON => RestraintTheme::VelvetRoseGold,
        comply_director::ENV_DRONE_HIVE => RestraintTheme::LatexHiveChrome,
        comply_director::ENV_MEDICAL_SUITE => RestraintTheme::SterileMedical,
        comply_director::ENV_PADDED_CELL => RestraintTheme::PaddedCellVinyl,
        comply_director::ENV_KENNEL_CAGE => RestraintTheme::KennelLeatherBrass,
        comply_director::ENV_MASSAGE_PARLOR => RestraintTheme::SpaTeakBronze,
        _ => RestraintTheme::ClinicalGunmetal,
    }
}

#[inline]
fn smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    if (edge1 - edge0).abs() < 1e-6 {
        return if x >= edge1 { 1.0 } else { 0.0 };
    }
    let t = ((x - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

#[inline]
fn lerp_linear(a: LinearRgba, b: LinearRgba, t: f32) -> LinearRgba {
    let k = t.clamp(0.0, 1.0);
    LinearRgba::new(
        a.red + (b.red - a.red) * k,
        a.green + (b.green - a.green) * k,
        a.blue + (b.blue - a.blue) * k,
        1.0,
    )
}

/// Updates emissive status indicators on all articulated restraints in lockstep with `LockInSequence`,
/// `AwakeningSequence`, and `SleepFadeOut` luminance scaling (strictly non-strobing).
pub fn update_restraint_status_leds(
    state: Res<State<SessionState>>,
    progress: Res<LifecycleProgress>,
    mut materials: Option<ResMut<Assets<StandardMaterial>>>,
    leds: Query<&RestraintStatusLed>,
) {
    let Some(mats) = materials.as_deref_mut() else {
        return;
    };
    let current = *state.get();
    let lum = progress.luminance_scale.clamp(0.0, 1.0);

    for led in &leds {
        let slot = (led.sequence_order as f32) * 0.14;
        let local_t = match current {
            SessionState::LockInSequence => {
                smoothstep(0.10 + slot, 0.34 + slot, progress.lock_in_progress)
            }
            SessionState::ConditioningActive
            | SessionState::PausedSafeOverlay
            | SessionState::SleepFadeOut => 1.0,
            SessionState::AwakeningSequence => {
                let rev_slot = (3u8.saturating_sub(led.sequence_order) as f32) * 0.11;
                1.0 - smoothstep(
                    0.05 + rev_slot,
                    0.28 + rev_slot,
                    progress.awakening_progress,
                )
            }
            _ => 0.0,
        };

        let raw = if local_t < 0.5 {
            lerp_linear(led.standby_emissive, led.locking_emissive, local_t * 2.0)
        } else {
            lerp_linear(
                led.locking_emissive,
                led.locked_emissive,
                (local_t - 0.5) * 2.0,
            )
        };
        let scaled = LinearRgba::new(raw.red * lum, raw.green * lum, raw.blue * lum, 1.0);
        let changed = mats.get(&led.material).is_some_and(|cur| {
            (cur.emissive.red - scaled.red).abs() > 1e-4
                || (cur.emissive.green - scaled.green).abs() > 1e-4
                || (cur.emissive.blue - scaled.blue).abs() > 1e-4
        });
        if changed && let Some(mut mat) = mats.get_mut(&led.material) {
            mat.emissive = scaled;
        }
    }
}

/// Resolved parametric armrest alignment geometry derived from [`ComfortConfig`] (`FEAT-41`).
///
/// Guarantees that the chair armrests, angled support struts, elastic tether anchor reels, and
/// Active Resistance 3D release button stay mathematically locked together across all 6 chambers.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ArmrestLayout {
    pub half_width_m: f32,
    pub top_y: f32,
    pub anchor_z: f32,
}

impl Default for ArmrestLayout {
    fn default() -> Self {
        Self {
            half_width_m: DEFAULT_ARMREST_HALF_WIDTH_M,
            top_y: DEFAULT_ARMREST_HEIGHT_M,
            anchor_z: DEFAULT_ARMREST_FORWARD_Z_M,
        }
    }
}

impl ArmrestLayout {
    pub fn from_comfort(comfort: &ComfortConfig) -> Self {
        let clean = comfort.clone().sanitized();
        Self {
            half_width_m: clean.armrest_half_width_m,
            top_y: clean.armrest_height_m,
            anchor_z: clean.armrest_forward_z_m,
        }
    }

    /// Computes a symmetric [`ArmrestLayout`] from calibrated world-space left/right wrist socket
    /// positions (`FEAT-41`). Gracefully mirrors a single tracked hand if only one is present.
    pub fn from_wrist_sockets(left: Option<Vec3>, right: Option<Vec3>) -> Option<Self> {
        let (half_w, avg_y, avg_z) = match (left, right) {
            (Some(l), Some(r)) => (
                (r.x - l.x).abs() * 0.5,
                (l.y + r.y) * 0.5,
                (l.z + r.z) * 0.5,
            ),
            (Some(h), None) | (None, Some(h)) => (h.x.abs(), h.y, h.z),
            (None, None) => return None,
        };
        if !half_w.is_finite() || !avg_y.is_finite() || !avg_z.is_finite() {
            return None;
        }
        Some(Self {
            half_width_m: half_w.clamp(MIN_ARMREST_HALF_WIDTH_M, MAX_ARMREST_HALF_WIDTH_M),
            // Seat padded armrest surface directly beneath the underside of the resting wrists.
            top_y: (avg_y - 0.038).clamp(MIN_ARMREST_HEIGHT_M, MAX_ARMREST_HEIGHT_M),
            anchor_z: avg_z.clamp(MIN_ARMREST_FORWARD_Z_M, MAX_ARMREST_FORWARD_Z_M),
        })
    }

    /// World-space position of the armrest elastic-tether swivel eyelet for `side`.
    pub fn anchor_eyelet(&self, side: HandSide) -> Vec3 {
        let sx = match side {
            HandSide::Left => -1.0_f32,
            HandSide::Right => 1.0_f32,
        };
        Vec3::new(sx * self.half_width_m, self.top_y + 0.033, self.anchor_z)
    }

    /// World-space position of the Active Resistance 3D `"RELEASE / ABORT"` button on the right armrest.
    pub fn release_button_world_pos(&self) -> Vec3 {
        Vec3::new(self.half_width_m, self.top_y + 0.040, self.anchor_z - 0.10)
    }
}

/// Spawns the detailed ergonomic reclining conditioning chair with bolstered cushions, chamfered
/// composite exoskeleton backing, temple-cradle headrest wings, parametrically aligned armrests
/// (`FEAT-41`), dynamically angled support struts, and hydraulic pedestal.
///
/// Batches same-material static parts into 4 draw calls (`mount_dark`, `shell_metal`, `inner_padding`,
/// `accent_chrome`) to keep PCVR stereo draw calls well below budget.
pub fn spawn_detailed_conditioning_chair(
    commands: &mut Commands,
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<StandardMaterial>,
    tex: Option<&ProceduralSurfaceTextures>,
    theme: RestraintTheme,
    armrests: ArmrestLayout,
) {
    let palette = RestraintMaterialSet::build(theme, materials, tex);

    let mut dark_parts: Vec<(Mesh, Transform)> = Vec::new();
    let mut shell_parts: Vec<(Mesh, Transform)> = Vec::new();
    let mut pad_parts: Vec<(Mesh, Transform)> = Vec::new();

    // 1. Pedestal base, seat chassis, column collar & chrome lift column
    dark_parts.push((
        build_beveled_cuboid(Vec3::new(0.74, 0.06, 0.94), 0.018),
        Transform::from_xyz(0.0, 0.03, 0.02),
    ));
    dark_parts.push((
        build_beveled_cuboid(Vec3::new(0.80, 0.075, 0.88), 0.018),
        Transform::from_xyz(0.0, 0.40, -0.04),
    ));
    shell_parts.push((
        build_knurled_collar(0.112, 0.138, 0.055, 16),
        Transform::from_xyz(0.0, 0.11, 0.04),
    ));

    // 2. Sculpted seat cushion, reclined backrest cushion + exoskeleton shell
    pad_parts.push((
        build_contoured_cushion(0.74, 0.13, 0.82, 0.042, 5),
        Transform::from_xyz(0.0, 0.49, -0.04),
    ));
    let backrest_tf =
        Transform::from_xyz(0.0, 0.95, 0.40).with_rotation(Quat::from_rotation_x(0.32));
    pad_parts.push((
        build_contoured_cushion(0.68, 0.12, 0.88, 0.048, 6),
        backrest_tf
            * Transform::from_xyz(0.0, 0.0, -0.04).with_rotation(Quat::from_rotation_x(-FRAC_PI_2)),
    ));
    shell_parts.push((
        build_beveled_cuboid(Vec3::new(0.74, 0.92, 0.075), 0.022),
        backrest_tf * Transform::from_xyz(0.0, 0.0, 0.045),
    ));

    // 3. Padded headrest cradle + rigid shell + angled temple support wings
    let head_tf = Transform::from_xyz(0.0, 1.40, 0.50).with_rotation(Quat::from_rotation_x(0.18));
    pad_parts.push((
        build_contoured_cushion(0.34, 0.09, 0.22, 0.028, 3),
        head_tf
            * Transform::from_xyz(0.0, 0.0, -0.03).with_rotation(Quat::from_rotation_x(-FRAC_PI_2)),
    ));
    shell_parts.push((
        build_beveled_cuboid(Vec3::new(0.38, 0.25, 0.065), 0.018),
        head_tf * Transform::from_xyz(0.0, 0.0, 0.035),
    ));
    for side in [-1.0_f32, 1.0] {
        dark_parts.push((
            build_beveled_cuboid(Vec3::new(0.055, 0.21, 0.16), 0.014),
            head_tf
                * Transform::from_xyz(side * 0.205, 0.0, -0.045)
                    .with_rotation(Quat::from_rotation_y(-side * 0.34)),
        ));
    }

    // 4. Parametrically aligned left & right armrests, padded cushions, front consoles & dynamic struts (`FEAT-41`).
    let bar_y = armrests.top_y - 0.045;
    let bar_z = armrests.anchor_z + 0.20;
    let pad_z = armrests.anchor_z + 0.35;
    let console_z = armrests.anchor_z - 0.11;
    for side in [-1.0_f32, 1.0] {
        let arm_x = side * armrests.half_width_m;
        shell_parts.push((
            build_beveled_cuboid(Vec3::new(0.16, 0.075, 0.84), 0.018),
            Transform::from_xyz(arm_x, bar_y, bar_z),
        ));
        pad_parts.push((
            build_contoured_cushion(0.135, 0.036, 0.52, 0.010, 4),
            Transform::from_xyz(arm_x, armrests.top_y, pad_z),
        ));
        dark_parts.push((
            build_beveled_cuboid(Vec3::new(0.155, 0.068, 0.22), 0.016),
            Transform::from_xyz(arm_x, bar_y + 0.015, console_z),
        ));
        for strut_dz in [-0.22_f32, 0.28_f32] {
            let strut_z = bar_z + strut_dz;
            let p0 = Vec3::new(side * 0.36, 0.40, strut_z.clamp(-0.42, 0.28));
            let p1 = Vec3::new(arm_x, bar_y - 0.02, strut_z);
            let delta = p1 - p0;
            let len = delta.length().max(0.08);
            let dir = delta / len;
            let mid = (p0 + p1) * 0.5;
            let rot = Quat::from_rotation_arc(Vec3::Y, dir);
            dark_parts.push((
                build_beveled_cuboid(Vec3::new(0.065, len, 0.11), 0.014),
                Transform::from_translation(mid).with_rotation(rot),
            ));
        }
    }

    commands.spawn((
        ChamberEntity,
        Mesh3d(meshes.add(merge_meshes(&dark_parts))),
        MeshMaterial3d(palette.mount_dark),
        Transform::IDENTITY,
    ));
    commands.spawn((
        ChamberEntity,
        Mesh3d(meshes.add(merge_meshes(&shell_parts))),
        MeshMaterial3d(palette.shell_metal),
        Transform::IDENTITY,
    ));
    commands.spawn((
        ChamberEntity,
        Mesh3d(meshes.add(merge_meshes(&pad_parts))),
        MeshMaterial3d(palette.inner_padding),
        Transform::IDENTITY,
    ));
    commands.spawn((
        ChamberEntity,
        Mesh3d(meshes.add(Cylinder::new(0.11, 0.36).mesh().resolution(16))),
        MeshMaterial3d(palette.accent_chrome),
        Transform::from_xyz(0.0, 0.22, 0.04),
    ));
}

/// Chair armrest elastic-tether anchor reel marker (`FEAT-39`).
#[derive(Component, Debug, Clone, Copy)]
pub struct RestraintAnchorPost {
    pub side: HandSide,
    pub eyelet_world_pos: Vec3,
}

/// Hand-mounted themed elastic wrist cuff that follows the tracked VR hand's wrist socket (`FEAT-39`).
#[derive(Component, Debug, Clone)]
pub struct ElasticWristCuff {
    pub side: HandSide,
    pub sequence_order: u8,
}

/// Dynamic stretching elastic restraint tether connecting an armrest anchor reel directly to
/// the corresponding hand's [`ElasticWristCuff`] D-ring (`FEAT-39`).
#[derive(Component, Debug, Clone)]
pub struct ElasticRestraintTether {
    pub side: HandSide,
    pub sequence_order: u8,
    pub anchor_pos: Vec3,
    pub mesh_handle: Handle<Mesh>,
    pub material: Handle<StandardMaterial>,
    pub base_color: Color,
    pub base_emissive: LinearRgba,
    pub strain_emissive: LinearRgba,
    pub rest_radius: f32,
    pub last_start: Vec3,
    pub last_end: Vec3,
    pub last_tension: f32,
    pub last_lum: f32,
}

/// Number of axial rings and radial segments in each real-time elastic tether mesh (`1` draw call/hand).
const ELASTIC_TETHER_RINGS: usize = 12;
const ELASTIC_TETHER_SIDES: usize = 8;

/// Computes the world-space resting armrest reel eyelet position for left or right hand.
pub const fn armrest_anchor_eyelet_pos(side: HandSide) -> Vec3 {
    match side {
        HandSide::Left => Vec3::new(-0.44, 0.778, -0.34),
        HandSide::Right => Vec3::new(0.44, 0.778, -0.34),
    }
}

/// Builds a smooth segmented tubular elastic band mesh from `start` to `end` with natural
/// catenary sag when relaxed (`tension == 0.0`) that pulls taut and narrows subtly under stretch.
pub fn build_elastic_tether_mesh(start: Vec3, end: Vec3, tension: f32, rest_radius: f32) -> Mesh {
    let t = tension.clamp(0.0, 1.0);
    let chord = end - start;
    let chord_len = chord.length().max(1e-4);
    let forward = chord / chord_len;
    let ref_up = if forward.y.abs() > 0.92 {
        Vec3::Z
    } else {
        Vec3::Y
    };
    let right = forward.cross(ref_up).normalize_or(Vec3::X);
    let up = right.cross(forward).normalize_or(Vec3::Y);

    // Volume-preserving Poisson necking as the elastic band stretches outward.
    let stretch_ratio = (chord_len / 0.14).clamp(1.0, 4.0) - 1.0;
    let radius = (rest_radius / (1.0 + 0.55 * stretch_ratio + 0.45 * t).sqrt()).max(0.0045);

    // Natural catenary downward sag when slack, flattening smoothly to 0.0 as band pulls taut.
    let slack = 1.0 - t;
    let sag_m = 0.048 * slack * slack * (chord_len / 0.24).clamp(0.35, 1.25);

    let ring_count = ELASTIC_TETHER_RINGS + 1;
    let vert_count = ring_count * ELASTIC_TETHER_SIDES;
    let mut positions = Vec::with_capacity(vert_count);
    let mut normals = Vec::with_capacity(vert_count);
    let mut uvs = Vec::with_capacity(vert_count);

    // Precompute centerline curve points & local tangents.
    let mut centers = [Vec3::ZERO; ELASTIC_TETHER_RINGS + 1];
    for (i, c) in centers.iter_mut().enumerate() {
        let u = i as f32 / ELASTIC_TETHER_RINGS as f32;
        let sag = 4.0 * u * (1.0 - u) * sag_m;
        *c = start.lerp(end, u) - Vec3::Y * sag;
    }

    for (i, &center) in centers.iter().enumerate() {
        let u = i as f32 / ELASTIC_TETHER_RINGS as f32;
        let tangent = if i == 0 {
            (centers[1] - centers[0]).normalize_or(forward)
        } else if i == ELASTIC_TETHER_RINGS {
            (centers[i] - centers[i - 1]).normalize_or(forward)
        } else {
            (centers[i + 1] - centers[i - 1]).normalize_or(forward)
        };
        let local_right = tangent.cross(ref_up).normalize_or(right);
        let local_up = local_right.cross(tangent).normalize_or(up);

        // Slightly flare ends near the anchor/cuff grommets for crisp mechanical seating.
        let end_flare = 1.0
            + 0.18 * (1.0 - (2.0 * u - 1.0).abs().min(1.0) * 0.0 + (2.0 * u - 1.0).abs().powi(6));
        let r = radius * end_flare;

        for s in 0..ELASTIC_TETHER_SIDES {
            let v = s as f32 / ELASTIC_TETHER_SIDES as f32;
            let theta = v * TAU;
            let (st, ct) = theta.sin_cos();
            let normal = (local_right * ct + local_up * st).normalize_or(Vec3::Y);
            let pos = center + normal * r;
            positions.push([pos.x, pos.y, pos.z]);
            normals.push([normal.x, normal.y, normal.z]);
            uvs.push([u * 4.0, v]);
        }
    }

    let mut indices = Vec::with_capacity(ELASTIC_TETHER_RINGS * ELASTIC_TETHER_SIDES * 6);
    for i in 0..ELASTIC_TETHER_RINGS {
        let row0 = (i * ELASTIC_TETHER_SIDES) as u32;
        let row1 = ((i + 1) * ELASTIC_TETHER_SIDES) as u32;
        for s in 0..ELASTIC_TETHER_SIDES {
            let s_next = ((s + 1) % ELASTIC_TETHER_SIDES) as u32;
            let s0 = s as u32;
            let a = row0 + s0;
            let b = row0 + s_next;
            let c = row1 + s0;
            let d = row1 + s_next;
            indices.extend_from_slice(&[a, b, d, a, d, c]);
        }
    }

    let mut mesh = Mesh::new(
        PrimitiveTopology::TriangleList,
        RenderAssetUsages::MAIN_WORLD | RenderAssetUsages::RENDER_WORLD,
    );
    mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, positions);
    mesh.insert_attribute(Mesh::ATTRIBUTE_NORMAL, normals);
    mesh.insert_attribute(Mesh::ATTRIBUTE_UV_0, uvs);
    mesh.insert_indices(Indices::U32(indices));
    mesh
}

fn elastic_tether_style(theme: RestraintTheme) -> (Color, LinearRgba, LinearRgba, f32, f32) {
    // Returns `(base_color, base_emissive, strain_emissive, roughness, metallic)` — zero saturated red.
    let (base, base_em, raw_strain, rough, metal) = match theme {
        RestraintTheme::ClinicalGunmetal => (
            Color::srgb(0.14, 0.24, 0.30),
            LinearRgba::new(0.015, 0.045, 0.065, 1.0),
            [0.14, 0.68, 0.88],
            0.72,
            0.08,
        ),
        RestraintTheme::RetroBrassSteel => (
            Color::srgb(0.28, 0.25, 0.18),
            LinearRgba::new(0.025, 0.018, 0.008, 1.0),
            [0.82, 0.56, 0.18],
            0.84,
            0.05,
        ),
        RestraintTheme::MonolithObsidian => (
            Color::srgb(0.12, 0.12, 0.20),
            LinearRgba::new(0.022, 0.018, 0.055, 1.0),
            [0.42, 0.36, 0.88],
            0.46,
            0.16,
        ),
        RestraintTheme::VelvetRoseGold => (
            Color::srgb(0.62, 0.34, 0.48),
            LinearRgba::new(0.055, 0.022, 0.042, 1.0),
            [0.86, 0.46, 0.72],
            0.52,
            0.10,
        ),
        RestraintTheme::LatexHiveChrome => (
            Color::srgb(0.07, 0.08, 0.10),
            LinearRgba::new(0.008, 0.042, 0.046, 1.0),
            [0.12, 0.82, 0.86],
            0.16,
            0.18,
        ),
        RestraintTheme::SterileMedical => (
            Color::srgb(0.56, 0.76, 0.76),
            LinearRgba::new(0.018, 0.052, 0.056, 1.0),
            [0.24, 0.86, 0.82],
            0.28,
            0.04,
        ),
        RestraintTheme::PaddedCellVinyl => (
            Color::srgb(0.74, 0.72, 0.66),
            LinearRgba::new(0.014, 0.028, 0.024, 1.0),
            [0.24, 0.72, 0.60],
            0.62,
            0.02,
        ),
        RestraintTheme::KennelLeatherBrass => (
            Color::srgb(0.26, 0.18, 0.12),
            LinearRgba::new(0.024, 0.016, 0.005, 1.0),
            [0.86, 0.62, 0.18],
            0.78,
            0.04,
        ),
        RestraintTheme::SpaTeakBronze => (
            Color::srgb(0.76, 0.68, 0.56),
            LinearRgba::new(0.024, 0.015, 0.008, 1.0),
            [0.90, 0.58, 0.30],
            0.74,
            0.03,
        ),
    };
    let safe_strain = apply_saturated_red_guard(raw_strain);
    (
        base,
        base_em,
        LinearRgba::new(safe_strain[0], safe_strain[1], safe_strain[2], 1.0),
        rough,
        metal,
    )
}

/// Updates hand-mounted [`ElasticWristCuff`] poses and dynamically stretching
/// [`ElasticRestraintTether`] meshes every frame in lockstep with `XrInputSnapshot`,
/// `ElasticRestraintState`, `LockInSequence`, `AwakeningSequence`, and `SleepFadeOut` (`FEAT-39`).
#[allow(clippy::too_many_arguments)]
pub fn update_elastic_restraint_tethers(
    state: Res<State<SessionState>>,
    progress: Res<LifecycleProgress>,
    snapshot: Option<Res<XrInputSnapshot>>,
    elastic: Option<Res<ElasticRestraintState>>,
    mut meshes: Option<ResMut<Assets<Mesh>>>,
    mut materials: Option<ResMut<Assets<StandardMaterial>>>,
    mut cuffs: Query<
        (&ElasticWristCuff, &mut Transform, &mut Visibility),
        Without<ElasticRestraintTether>,
    >,
    mut tethers: Query<(&mut ElasticRestraintTether, &mut Visibility), Without<ElasticWristCuff>>,
) {
    let current = *state.get();
    let hide_sleep_idle = current == SessionState::SleepFadeOut && progress.sleep_low_power_idle;
    let lum = progress.luminance_scale.clamp(0.0, 1.0);

    let stage_t = |order: u8| -> f32 {
        let slot = (order as f32) * 0.14;
        match current {
            SessionState::LockInSequence => {
                smoothstep(0.10 + slot, 0.34 + slot, progress.lock_in_progress)
            }
            SessionState::ConditioningActive
            | SessionState::PausedSafeOverlay
            | SessionState::SleepFadeOut => 1.0,
            SessionState::AwakeningSequence => {
                let rev_slot = (3u8.saturating_sub(order)) as f32 * 0.11;
                1.0 - smoothstep(
                    0.05 + rev_slot,
                    0.28 + rev_slot,
                    progress.awakening_progress,
                )
            }
            _ => 0.0,
        }
    };

    let mut cuff_d_ring_world = [None::<Vec3>; 2];

    for (cuff, mut tf, mut vis) in &mut cuffs {
        let attach_t = stage_t(cuff.sequence_order);
        let ctrl = snapshot.as_deref().map(|s| s.controller(cuff.side));
        let tracked = ctrl.is_some_and(|c| c.tracked);
        let show = !hide_sleep_idle && tracked && attach_t > 0.02;

        let desired_vis = if show {
            Visibility::Inherited
        } else {
            Visibility::Hidden
        };
        if *vis != desired_vis {
            *vis = desired_vis;
        }
        if !show {
            continue;
        }
        let Some(ctrl) = ctrl else {
            continue;
        };

        let wrist_tf = ctrl
            .world_pose
            .mul_transform(Transform::from_translation(WRIST_CUFF_LOCAL_OFFSET));
        // Smooth clasp scale-in during LockInSequence / scale-out during AwakeningSequence.
        let s = 0.65 + 0.35 * attach_t;
        tf.translation = wrist_tf.translation;
        tf.rotation = wrist_tf.rotation;
        tf.scale = Vec3::splat(s);

        let d_ring_pos = wrist_tf.transform_point(Vec3::new(0.0, -0.036, 0.0));
        cuff_d_ring_world[usize::from(cuff.side == HandSide::Right)] = Some(d_ring_pos);
    }

    for (mut tether, mut vis) in &mut tethers {
        let attach_t = stage_t(tether.sequence_order);
        let idx = usize::from(tether.side == HandSide::Right);
        let end_opt = cuff_d_ring_world[idx];
        let show = !hide_sleep_idle && attach_t > 0.02 && end_opt.is_some();

        let desired_vis = if show {
            Visibility::Inherited
        } else {
            Visibility::Hidden
        };
        if *vis != desired_vis {
            *vis = desired_vis;
        }
        if !show {
            continue;
        }
        let Some(cuff_pos) = end_opt else {
            continue;
        };

        let start = tether.anchor_pos;
        // During LockIn / Awakening, smoothly extend from / retract into the armrest reel.
        let end = start.lerp(cuff_pos, attach_t);
        let tension = elastic
            .as_deref()
            .filter(|e| e.active)
            .map(|e| e.hand(tether.side).normalized_tension.clamp(0.0, 1.0))
            .unwrap_or(0.0);

        let geometry_changed = (end - tether.last_end).length_squared() > 1e-6
            || (start - tether.last_start).length_squared() > 1e-6
            || (tension - tether.last_tension).abs() > 1e-3;
        if geometry_changed
            && let Some(mesh_assets) = meshes.as_deref_mut()
            && let Some(mut mesh) = mesh_assets.get_mut(&tether.mesh_handle)
        {
            *mesh = build_elastic_tether_mesh(start, end, tension, tether.rest_radius);
            tether.last_start = start;
            tether.last_end = end;
        }

        let mat_changed =
            (tension - tether.last_tension).abs() > 2e-3 || (lum - tether.last_lum).abs() > 2e-3;
        if mat_changed
            && let Some(mat_assets) = materials.as_deref_mut()
            && let Some(mut mat) = mat_assets.get_mut(&tether.material)
        {
            let base_lin = tether.base_color.to_linear();
            mat.base_color = Color::LinearRgba(LinearRgba::new(
                base_lin.red * lum,
                base_lin.green * lum,
                base_lin.blue * lum,
                1.0,
            ));
            let em = lerp_linear(tether.base_emissive, tether.strain_emissive, tension * 0.85);
            mat.emissive = LinearRgba::new(em.red * lum, em.green * lum, em.blue * lum, 1.0);
            tether.last_lum = lum;
        }
        tether.last_tension = tension;
    }
}

/// Spawns detailed chair restraints styled by `theme`:
/// - `0 & 1`: Low-profile armrest **Elastic Tether Anchor Reels** (`RestraintAnchorPost` +
///   articulated swivel lock collar `RestraintPart` `0..1`), hand-mounted padded
///   [`ElasticWristCuff`]s worn on the visible VR hands, and real-time stretching
///   [`ElasticRestraintTether`] cords connecting chair armrests directly to each wrist (`FEAT-39`).
/// - `2 & 3`: Backrest rotary servo drums + swept S-curved ergonomic over-the-shoulder harness yokes
///   with padded inner chest bolsters, tapered chest-latch clasps, and status LED pips.
///
/// Same-material static sub-parts are batched via [`merge_meshes`] to stay at `17` draw calls total.
pub fn spawn_detailed_restraints(
    commands: &mut Commands,
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<StandardMaterial>,
    tex: Option<&ProceduralSurfaceTextures>,
    theme: RestraintTheme,
    compact_monolith: bool,
    armrests: ArmrestLayout,
) {
    let palette = RestraintMaterialSet::build(theme, materials, tex);
    let cuff_segs = if compact_monolith { 12 } else { 16 };

    // Batch fixed armrest tether reel housings, anchor pads & backrest servo drums (3 draw calls).
    let mut static_dark: Vec<(Mesh, Transform)> = Vec::new();
    let mut static_pad: Vec<(Mesh, Transform)> = Vec::new();
    let mut static_chrome: Vec<(Mesh, Transform)> = Vec::new();

    for (side_enum, side) in [(HandSide::Left, -1.0_f32), (HandSide::Right, 1.0_f32)] {
        let eyelet_pos = armrests.anchor_eyelet(side_enum);
        let reel_base = Transform::from_xyz(eyelet_pos.x, armrests.top_y, eyelet_pos.z);

        // Low-profile cylindrical tension reel housing seated flush on the front armrest.
        static_dark.push((build_knurled_collar(0.024, 0.044, 0.036, 14), reel_base));
        static_pad.push((
            build_beveled_cuboid(Vec3::new(0.115, 0.016, 0.130), 0.005),
            reel_base * Transform::from_xyz(0.0, -0.012, 0.0),
        ));
        // Recessed chrome tension spool & swivel D-ring eyelet on top of the reel.
        static_chrome.push((
            Cylinder::new(0.018, 0.042).mesh().resolution(12).into(),
            reel_base * Transform::from_xyz(0.0, 0.012, 0.0),
        ));
        static_chrome.push((
            Torus::new(0.0045, 0.016)
                .mesh()
                .minor_resolution(8)
                .major_resolution(14)
                .into(),
            Transform::from_translation(eyelet_pos).with_rotation(Quat::from_rotation_x(FRAC_PI_2)),
        ));

        commands.spawn((
            ChamberEntity,
            RestraintAnchorPost {
                side: side_enum,
                eyelet_world_pos: eyelet_pos,
            },
            Transform::from_translation(eyelet_pos),
            Visibility::Inherited,
        ));

        // Fixed rotary servo drums at backrest shoulder sockets
        let servo_tf = Transform::from_xyz(side * 0.27, 1.30, 0.24)
            .with_rotation(Quat::from_rotation_z(FRAC_PI_2));
        static_dark.push((build_knurled_collar(0.022, 0.046, 0.062, 14), servo_tf));
        static_chrome.push((
            Cylinder::new(0.020, 0.078).mesh().resolution(12).into(),
            servo_tf,
        ));
    }

    commands.spawn((
        ChamberEntity,
        Mesh3d(meshes.add(merge_meshes(&static_dark))),
        MeshMaterial3d(palette.mount_dark.clone()),
        Transform::IDENTITY,
    ));
    commands.spawn((
        ChamberEntity,
        Mesh3d(meshes.add(merge_meshes(&static_pad))),
        MeshMaterial3d(palette.inner_padding.clone()),
        Transform::IDENTITY,
    ));
    commands.spawn((
        ChamberEntity,
        Mesh3d(meshes.add(merge_meshes(&static_chrome))),
        MeshMaterial3d(palette.accent_chrome.clone()),
        Transform::IDENTITY,
    ));

    // --- Armrest Reel Swivel Lock Collars (`RestraintPart` 0 Left & 1 Right) + Hand Cuffs + Elastic Tethers ---
    let lock_collar_mesh = meshes.add(build_knurled_collar(0.020, 0.036, 0.022, 12));
    let wrist_cuff_mesh = meshes.add(merge_meshes(&[
        // Contoured padded wrap-around wrist cuff (full 360° ergonomic band around wrist socket).
        (
            build_clamshell_cuff_half(0.030, 0.040, 0.062, 3.05, cuff_segs),
            Transform::IDENTITY,
        ),
        (
            build_clamshell_cuff_half(0.030, 0.040, 0.062, 3.05, cuff_segs),
            Transform::from_rotation(Quat::from_rotation_z(PI)),
        ),
        // Underside D-ring tether attachment loop.
        (
            Torus::new(0.004, 0.013)
                .mesh()
                .minor_resolution(8)
                .major_resolution(12)
                .into(),
            Transform::from_xyz(0.0, -0.042, 0.0).with_rotation(Quat::from_rotation_y(FRAC_PI_2)),
        ),
    ]));
    let cuff_led_mesh = meshes.add(build_beveled_cuboid(Vec3::new(0.026, 0.006, 0.038), 0.002));
    let (tether_color, tether_base_em, tether_strain_em, tether_rough, tether_metal) =
        elastic_tether_style(theme);

    for (order, side_enum, side) in [
        (0u8, HandSide::Left, -1.0_f32),
        (1u8, HandSide::Right, 1.0_f32),
    ] {
        let eyelet_pos = armrests.anchor_eyelet(side_enum);
        let open_pos = Vec3::new(eyelet_pos.x, armrests.top_y + 0.027, eyelet_pos.z);
        let closed_pos = Vec3::new(eyelet_pos.x, armrests.top_y + 0.013, eyelet_pos.z);
        let open_rot = Quat::IDENTITY;
        let closed_rot = Quat::from_rotation_y(side * 1.05);

        // Articulated armrest reel tension lock collar (`RestraintPart` 0 & 1).
        commands.spawn((
            ChamberEntity,
            RestraintPart {
                sequence_order: order,
                open_pos,
                closed_pos,
                open_rot,
                closed_rot,
            },
            Mesh3d(lock_collar_mesh.clone()),
            MeshMaterial3d(palette.shell_metal.clone()),
            Transform::from_translation(open_pos).with_rotation(open_rot),
        ));

        let led_mat = materials.add(StandardMaterial {
            base_color: Color::srgb(0.18, 0.34, 0.42),
            emissive: palette.led_standby_emissive,
            perceptual_roughness: 0.20,
            metallic: 0.10,
            ..Default::default()
        });

        // Hand-mounted elastic wrist cuff worn directly on the visible VR hand's wrist socket.
        let cuff_root = commands
            .spawn((
                ChamberEntity,
                ElasticWristCuff {
                    side: side_enum,
                    sequence_order: order,
                },
                Mesh3d(wrist_cuff_mesh.clone()),
                MeshMaterial3d(palette.shell_metal.clone()),
                Transform::from_translation(eyelet_pos + Vec3::new(0.0, 0.08, 0.0)),
                Visibility::Hidden,
            ))
            .id();

        commands.spawn((
            ChamberEntity,
            ChildOf(cuff_root),
            RestraintStatusLed {
                sequence_order: order,
                material: led_mat.clone(),
                standby_emissive: palette.led_standby_emissive,
                locking_emissive: palette.led_locking_emissive,
                locked_emissive: palette.led_locked_emissive,
            },
            Mesh3d(cuff_led_mesh.clone()),
            MeshMaterial3d(led_mat),
            Transform::from_xyz(0.0, 0.041, 0.0),
        ));

        // Real-time stretching elastic restraint tether from chair armrest eyelet to wrist cuff D-ring.
        let rest_radius = 0.0105_f32;
        let initial_end = eyelet_pos + Vec3::new(0.0, 0.08, 0.0);
        let tether_mesh = meshes.add(build_elastic_tether_mesh(
            eyelet_pos,
            initial_end,
            0.0,
            rest_radius,
        ));
        let tether_mat = materials.add(StandardMaterial {
            base_color: tether_color,
            emissive: tether_base_em,
            perceptual_roughness: tether_rough,
            metallic: tether_metal,
            ..Default::default()
        });

        commands.spawn((
            ChamberEntity,
            ElasticRestraintTether {
                side: side_enum,
                sequence_order: order,
                anchor_pos: eyelet_pos,
                mesh_handle: tether_mesh.clone(),
                material: tether_mat.clone(),
                base_color: tether_color,
                base_emissive: tether_base_em,
                strain_emissive: tether_strain_em,
                rest_radius,
                last_start: eyelet_pos,
                last_end: initial_end,
                last_tension: 0.0,
                last_lum: 1.0,
            },
            Mesh3d(tether_mesh),
            MeshMaterial3d(tether_mat),
            Transform::IDENTITY,
            Visibility::Hidden,
        ));
    }

    // --- Articulated Swept Over-the-Shoulder Harness Yokes (`RestraintPart` 2 Left & 3 Right) ---
    let outer_spine = [
        Vec3::new(0.0, 0.12, 0.26),
        Vec3::new(0.0, 0.22, 0.16),
        Vec3::new(0.0, 0.23, 0.04),
        Vec3::new(0.0, 0.16, -0.07),
        Vec3::new(0.0, 0.03, -0.13),
        Vec3::new(0.0, -0.11, -0.15),
        Vec3::new(0.0, -0.22, -0.12),
    ];
    let inner_pad_spine = [
        Vec3::new(0.0, 0.16, 0.16),
        Vec3::new(0.0, 0.195, 0.05),
        Vec3::new(0.0, 0.135, -0.045),
        Vec3::new(0.0, 0.02, -0.105),
        Vec3::new(0.0, -0.11, -0.125),
        Vec3::new(0.0, -0.19, -0.10),
    ];
    let outer_profile = chamfered_rect_profile(0.072, 0.034, 0.009);
    let inner_profile = chamfered_rect_profile(0.084, 0.024, 0.008);

    let yoke_outer_merged = meshes.add(merge_meshes(&[
        (
            build_swept_profile(&outer_spine, &outer_profile, true, 3.5),
            Transform::IDENTITY,
        ),
        (
            build_beveled_cuboid(Vec3::new(0.086, 0.068, 0.036), 0.008),
            Transform::from_xyz(0.0, -0.22, -0.125).with_rotation(Quat::from_rotation_x(0.22)),
        ),
    ]));
    let yoke_pad_mesh = meshes.add(build_swept_profile(
        &inner_pad_spine,
        &inner_profile,
        true,
        4.0,
    ));
    let chest_led_mesh = meshes.add(build_beveled_cuboid(Vec3::new(0.048, 0.008, 0.010), 0.002));

    for (order, side) in [(2u8, -1.0_f32), (3u8, 1.0_f32)] {
        // Derive harness yoke positions from the customizable armrest layout
        // (FEAT-41) so the closed harness aligns with the subject's chest relative
        // to the armrests, preventing overlap with the armrest reel restraints
        // while still appearing to restrain the subject. Factors preserve the
        // default geometry when using default armrest values.
        const HARNESS_OPEN_X_FACTOR: f32 = 0.886; // ~0.39 / 0.44
        const HARNESS_OPEN_Y_OFFSET: f32 = 0.735; // ~1.48 - 0.745
        const HARNESS_OPEN_Z_OFFSET: f32 = 0.48; // ~0.14 - (-0.34)
        const HARNESS_CLOSED_X_FACTOR: f32 = 0.568; // ~0.25 / 0.44
        const HARNESS_CLOSED_Y_OFFSET: f32 = 0.385; // ~1.13 - 0.745
        const HARNESS_CLOSED_Z_OFFSET: f32 = 0.32; // ~-0.02 - (-0.34)
        let open_pos = Vec3::new(
            side * armrests.half_width_m * HARNESS_OPEN_X_FACTOR,
            armrests.top_y + HARNESS_OPEN_Y_OFFSET,
            armrests.anchor_z + HARNESS_OPEN_Z_OFFSET,
        );
        let closed_pos = Vec3::new(
            side * armrests.half_width_m * HARNESS_CLOSED_X_FACTOR,
            armrests.top_y + HARNESS_CLOSED_Y_OFFSET,
            armrests.anchor_z + HARNESS_CLOSED_Z_OFFSET,
        );
        let open_rot = Quat::from_euler(EulerRot::XYZ, -0.78, 0.0, -side * 0.26);
        let closed_rot = Quat::from_euler(EulerRot::XYZ, 0.04, 0.0, -side * 0.06);

        let led_mat = materials.add(StandardMaterial {
            base_color: Color::srgb(0.18, 0.34, 0.42),
            emissive: palette.led_standby_emissive,
            perceptual_roughness: 0.20,
            metallic: 0.10,
            ..Default::default()
        });

        let yoke_root = commands
            .spawn((
                ChamberEntity,
                RestraintPart {
                    sequence_order: order,
                    open_pos,
                    closed_pos,
                    open_rot,
                    closed_rot,
                },
                Transform::from_translation(open_pos).with_rotation(open_rot),
                Visibility::Inherited,
            ))
            .id();

        commands.spawn((
            ChamberEntity,
            ChildOf(yoke_root),
            Mesh3d(yoke_outer_merged.clone()),
            MeshMaterial3d(palette.shell_metal.clone()),
            Transform::IDENTITY,
        ));
        commands.spawn((
            ChamberEntity,
            ChildOf(yoke_root),
            Mesh3d(yoke_pad_mesh.clone()),
            MeshMaterial3d(palette.inner_padding.clone()),
            Transform::IDENTITY,
        ));
        commands.spawn((
            ChamberEntity,
            ChildOf(yoke_root),
            RestraintStatusLed {
                sequence_order: order,
                material: led_mat.clone(),
                standby_emissive: palette.led_standby_emissive,
                locking_emissive: palette.led_locking_emissive,
                locked_emissive: palette.led_locked_emissive,
            },
            Mesh3d(chest_led_mesh.clone()),
            MeshMaterial3d(led_mat),
            Transform::from_xyz(0.0, -0.215, -0.145),
        ));
    }
}

/// Spawns the detailed articulated overhead `ConditioningVisorRig` with dual-rail telescoping
/// hydraulic gantry struts, knurled piston collars, braided flex conduits, chamfered optical
/// brow/side shrouds, corner sensor pods, and thin peripheral rim glass (`4–5` batched draw calls).
pub fn spawn_detailed_visor_gantry(
    commands: &mut Commands,
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<StandardMaterial>,
    tex: Option<&ProceduralSurfaceTextures>,
    theme: RestraintTheme,
    eye: Vec3,
    visor_dist: f32,
    retracted_offset_y: f32,
    compact_monolith: bool,
) {
    let palette = RestraintMaterialSet::build(theme, materials, tex);
    let visor_glass_mat = materials.add(StandardMaterial {
        base_color: Color::srgba(0.04, 0.11, 0.18, 0.18),
        alpha_mode: bevy::material::AlphaMode::Blend,
        perceptual_roughness: 0.08,
        metallic: 0.12,
        ..Default::default()
    });

    let retracted_y = eye.y + retracted_offset_y;
    let visor_root = commands
        .spawn((
            ChamberEntity,
            ConditioningVisorRig {
                retracted_y,
                lowered_y: eye.y,
            },
            Transform::from_xyz(eye.x, retracted_y, eye.z - visor_dist),
            Visibility::Inherited,
        ))
        .id();

    let mut shell_parts: Vec<(Mesh, Transform)> = Vec::new();
    let mut dark_parts: Vec<(Mesh, Transform)> = Vec::new();
    let mut chrome_parts: Vec<(Mesh, Transform)> = Vec::new();
    let mut glass_parts: Vec<(Mesh, Transform)> = Vec::new();

    dark_parts.push((
        build_beveled_cuboid(Vec3::new(0.42, 0.24, 0.18), 0.025),
        Transform::from_xyz(0.0, 1.12, -0.02),
    ));
    shell_parts.push((
        build_beveled_cuboid(Vec3::new(0.56, 0.075, 0.14), 0.015),
        Transform::from_xyz(0.0, 0.69, 0.0),
    ));
    for side in [-1.0_f32, 1.0] {
        let rod_x = side * 0.145;
        chrome_parts.push((
            Cylinder::new(0.026, 0.56).mesh().resolution(14).into(),
            Transform::from_xyz(rod_x, 0.92, 0.0),
        ));
        shell_parts.push((
            build_knurled_collar(0.028, 0.042, 0.036, 12),
            Transform::from_xyz(rod_x, 0.99, 0.0),
        ));
    }

    for sy in [-1.0_f32, 1.0] {
        shell_parts.push((
            build_beveled_cuboid(Vec3::new(2.14, 0.064, 0.085), 0.015),
            Transform::from_xyz(0.0, sy * 0.645, 0.0),
        ));
        glass_parts.push((
            build_beveled_cuboid(Vec3::new(2.04, 0.082, 0.016), 0.004),
            Transform::from_xyz(0.0, sy * 0.565, 0.022),
        ));
    }
    for sx in [-1.0_f32, 1.0] {
        shell_parts.push((
            build_beveled_cuboid(Vec3::new(0.064, 1.24, 0.085), 0.015),
            Transform::from_xyz(sx * 1.085, 0.0, 0.02)
                .with_rotation(Quat::from_rotation_y(-sx * 0.14)),
        ));
    }
    for sx in [-1.0_f32, 1.0] {
        for sy in [-1.0_f32, 1.0] {
            dark_parts.push((
                build_beveled_cuboid(Vec3::new(0.115, 0.115, 0.105), 0.022),
                Transform::from_xyz(sx * 1.07, sy * 0.635, 0.015),
            ));
        }
    }

    commands.spawn((
        ChamberEntity,
        ChildOf(visor_root),
        Mesh3d(meshes.add(merge_meshes(&shell_parts))),
        MeshMaterial3d(palette.shell_metal),
        Transform::IDENTITY,
    ));
    commands.spawn((
        ChamberEntity,
        ChildOf(visor_root),
        Mesh3d(meshes.add(merge_meshes(&dark_parts))),
        MeshMaterial3d(palette.mount_dark),
        Transform::IDENTITY,
    ));
    commands.spawn((
        ChamberEntity,
        ChildOf(visor_root),
        Mesh3d(meshes.add(merge_meshes(&chrome_parts))),
        MeshMaterial3d(palette.accent_chrome),
        Transform::IDENTITY,
    ));
    commands.spawn((
        ChamberEntity,
        ChildOf(visor_root),
        Mesh3d(meshes.add(merge_meshes(&glass_parts))),
        MeshMaterial3d(visor_glass_mat),
        Transform::IDENTITY,
    ));

    if !compact_monolith {
        let cable_profile = chamfered_rect_profile(0.022, 0.022, 0.006);
        let mut cable_parts: Vec<(Mesh, Transform)> = Vec::new();
        for side in [-1.0_f32, 1.0] {
            let cable_spine = [
                Vec3::new(side * 0.20, 1.12, -0.04),
                Vec3::new(side * 0.34, 1.00, -0.09),
                Vec3::new(side * 0.36, 0.84, -0.07),
                Vec3::new(side * 0.26, 0.70, -0.02),
            ];
            cable_parts.push((
                build_swept_profile(&cable_spine, &cable_profile, true, 5.0),
                Transform::IDENTITY,
            ));
        }
        commands.spawn((
            ChamberEntity,
            ChildOf(visor_root),
            Mesh3d(meshes.add(merge_meshes(&cable_parts))),
            MeshMaterial3d(palette.inner_padding),
            Transform::IDENTITY,
        ));
    }
}

/// Spawns the sculpted head-mounted 3D **AVE Flashing Entrainment Headset / Visor** (`FEAT-31`)
/// as a top-level chamber rig (tracked to `RigHead` every frame in `sync_entrainment_headset_rig`),
/// matching the active chamber's [`RestraintTheme`].
///
/// Positioned at `z = -0.26m` in head-local space when lowered so its contoured brow hood, sculpted
/// cheek rims, nose bridge, wrap-around temple shields, overhead chrome lowering rails, fiber-optic
/// inner trim, and 10 recessed Left/Right LED diffuser pods are unmistakably visible framing the
/// peripheral view across 2D Desktop, SBS 3D Glasses, and OpenXR VR while keeping the center clear.
pub fn spawn_entrainment_headset_rig(
    commands: &mut Commands,
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<StandardMaterial>,
    tex: Option<&ProceduralSurfaceTextures>,
    theme: RestraintTheme,
    initial_eye: Vec3,
    visor_style: EntrainmentVisorStyle,
) -> Entity {
    let left_led_material = materials.add(StandardMaterial {
        base_color: Color::srgb(0.88, 0.95, 1.0),
        emissive: LinearRgba::BLACK,
        perceptual_roughness: 0.16,
        ..Default::default()
    });
    let right_led_material = materials.add(StandardMaterial {
        base_color: Color::srgb(0.88, 0.95, 1.0),
        emissive: LinearRgba::BLACK,
        perceptual_roughness: 0.16,
        ..Default::default()
    });
    let trim_emissive_material = materials.add(StandardMaterial {
        base_color: Color::srgb(0.70, 0.85, 0.95),
        emissive: LinearRgba::BLACK,
        perceptual_roughness: 0.25,
        metallic: 0.35,
        ..Default::default()
    });

    let retracted_offset = Vec3::new(0.0, 0.28, -0.26);
    let lowered_offset = Vec3::new(0.0, 0.0, -0.26);
    let retracted_pitch_rad = 0.36_f32;
    let lowered_pitch_rad = 0.0_f32;

    let rig_root = commands
        .spawn((
            ChamberEntity,
            EntrainmentHeadsetRig {
                retracted_offset,
                lowered_offset,
                retracted_pitch_rad,
                lowered_pitch_rad,
                left_led_material: left_led_material.clone(),
                right_led_material: right_led_material.clone(),
                trim_emissive_material: trim_emissive_material.clone(),
                theme,
                active_style: visor_style,
            },
            Transform::from_translation(initial_eye + retracted_offset)
                .with_rotation(Quat::from_rotation_x(retracted_pitch_rad)),
            Visibility::Hidden,
        ))
        .id();

    populate_entrainment_visor_geometry(
        commands,
        rig_root,
        meshes,
        materials,
        tex,
        theme,
        visor_style,
        &left_led_material,
        &right_led_material,
        &trim_emissive_material,
        false,
    );

    rig_root
}

/// Builds and attaches the procedural 3D geometry children for `visor_style` under `rig_root`.
/// Shared across initial chamber spawn and live mid-session style switching (`FEAT-60`).
#[allow(clippy::too_many_arguments)]
pub(crate) fn populate_entrainment_visor_geometry(
    commands: &mut Commands,
    rig_root: Entity,
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<StandardMaterial>,
    tex: Option<&ProceduralSurfaceTextures>,
    theme: RestraintTheme,
    visor_style: EntrainmentVisorStyle,
    left_led_material: &Handle<StandardMaterial>,
    right_led_material: &Handle<StandardMaterial>,
    trim_emissive_material: &Handle<StandardMaterial>,
    cowl_visible: bool,
) {
    let palette = RestraintMaterialSet::build(theme, materials, tex);

    match visor_style {
        EntrainmentVisorStyle::ClinicalVisor => {
            let (
                shell_parts,
                dark_parts,
                chrome_parts,
                trim_parts,
                left_led_parts,
                right_led_parts,
            ) = build_clinical_visor_geometry();
            spawn_visor_mesh_bucket(
                commands,
                rig_root,
                meshes,
                &shell_parts,
                palette.shell_metal,
            );
            spawn_visor_mesh_bucket(commands, rig_root, meshes, &dark_parts, palette.mount_dark);
            spawn_visor_mesh_bucket(
                commands,
                rig_root,
                meshes,
                &chrome_parts,
                palette.accent_chrome,
            );
            spawn_visor_mesh_bucket(
                commands,
                rig_root,
                meshes,
                &trim_parts,
                trim_emissive_material.clone(),
            );
            spawn_visor_mesh_bucket(
                commands,
                rig_root,
                meshes,
                &left_led_parts,
                left_led_material.clone(),
            );
            spawn_visor_mesh_bucket(
                commands,
                rig_root,
                meshes,
                &right_led_parts,
                right_led_material.clone(),
            );
        }
        EntrainmentVisorStyle::GasMaskRespirator => {
            let rubber_mat = materials.add(StandardMaterial {
                base_color: Color::srgb(0.035, 0.038, 0.042),
                perceptual_roughness: 0.86,
                metallic: 0.05,
                normal_map_texture: tex.map(|t| t.perforated_pad_normal.clone()),
                metallic_roughness_texture: tex.map(|t| t.perforated_pad_mr.clone()),
                ..Default::default()
            });
            let (
                rubber_parts,
                shell_parts,
                chrome_parts,
                trim_parts,
                left_led_parts,
                right_led_parts,
            ) = build_gas_mask_visor_geometry();
            spawn_visor_mesh_bucket(commands, rig_root, meshes, &rubber_parts, rubber_mat);
            spawn_visor_mesh_bucket(
                commands,
                rig_root,
                meshes,
                &shell_parts,
                palette.shell_metal,
            );
            spawn_visor_mesh_bucket(
                commands,
                rig_root,
                meshes,
                &chrome_parts,
                palette.accent_chrome,
            );
            spawn_visor_mesh_bucket(
                commands,
                rig_root,
                meshes,
                &trim_parts,
                trim_emissive_material.clone(),
            );
            spawn_visor_mesh_bucket(
                commands,
                rig_root,
                meshes,
                &left_led_parts,
                left_led_material.clone(),
            );
            spawn_visor_mesh_bucket(
                commands,
                rig_root,
                meshes,
                &right_led_parts,
                right_led_material.clone(),
            );
        }
    }

    // Light-tight matte black face gasket / peripheral hood cowl (`FEAT-59`) enclosing
    // the brow, cheeks, temples, and behind-eye periphery so zero chamber light leaks around the frame.
    let cowl_material = materials.add(StandardMaterial {
        base_color: Color::srgba(0.010, 0.012, 0.016, 0.0),
        alpha_mode: bevy::material::AlphaMode::Blend,
        perceptual_roughness: 0.96,
        metallic: 0.0,
        unlit: true,
        double_sided: true,
        cull_mode: None,
        ..Default::default()
    });
    let cowl_parts = build_light_seal_cowl_parts();
    commands.spawn((
        ChamberEntity,
        EntrainmentVisorPart(rig_root),
        EntrainmentLightSealCowl,
        ChildOf(rig_root),
        Mesh3d(meshes.add(merge_meshes(&cowl_parts))),
        MeshMaterial3d(cowl_material),
        Transform::IDENTITY,
        if cowl_visible {
            Visibility::Inherited
        } else {
            Visibility::Hidden
        },
    ));
}

fn spawn_visor_mesh_bucket(
    commands: &mut Commands,
    rig_root: Entity,
    meshes: &mut Assets<Mesh>,
    parts: &[(Mesh, Transform)],
    material: Handle<StandardMaterial>,
) {
    if parts.is_empty() {
        return;
    }
    commands.spawn((
        ChamberEntity,
        EntrainmentVisorPart(rig_root),
        ChildOf(rig_root),
        Mesh3d(meshes.add(merge_meshes(parts))),
        MeshMaterial3d(material),
        Transform::IDENTITY,
        Visibility::Inherited,
    ));
}

fn build_light_seal_cowl_parts() -> Vec<(Mesh, Transform)> {
    let mut cowl_parts: Vec<(Mesh, Transform)> = Vec::new();
    // Top brow hood & bottom cheek skirt flaring smoothly from visor edge (z=0.01) behind eye plane (z=0.34).
    cowl_parts.push((
        build_beveled_cuboid(Vec3::new(0.70, 0.022, 0.375), 0.004),
        Transform::from_xyz(0.0, 0.182, 0.175).with_rotation(Quat::from_rotation_x(-0.451)),
    ));
    cowl_parts.push((
        build_beveled_cuboid(Vec3::new(0.70, 0.022, 0.375), 0.004),
        Transform::from_xyz(0.0, -0.182, 0.175).with_rotation(Quat::from_rotation_x(0.451)),
    ));
    // Left & right wrap-around temple blinders + rear light-trap enclosure behind eye origin (+Z).
    for side in [-1.0_f32, 1.0] {
        cowl_parts.push((
            build_beveled_cuboid(Vec3::new(0.022, 0.54, 0.385), 0.004),
            Transform::from_xyz(side * 0.261, 0.0, 0.175)
                .with_rotation(Quat::from_rotation_y(side * 0.495)),
        ));
    }
    cowl_parts.push((
        build_beveled_cuboid(Vec3::new(0.72, 0.54, 0.018), 0.004),
        Transform::from_xyz(0.0, 0.0, 0.340),
    ));
    cowl_parts
}

#[allow(clippy::type_complexity)]
fn build_clinical_visor_geometry() -> (
    Vec<(Mesh, Transform)>,
    Vec<(Mesh, Transform)>,
    Vec<(Mesh, Transform)>,
    Vec<(Mesh, Transform)>,
    Vec<(Mesh, Transform)>,
    Vec<(Mesh, Transform)>,
) {
    let mut shell_parts: Vec<(Mesh, Transform)> = Vec::new();
    let mut dark_parts: Vec<(Mesh, Transform)> = Vec::new();
    let mut chrome_parts: Vec<(Mesh, Transform)> = Vec::new();
    let mut trim_parts: Vec<(Mesh, Transform)> = Vec::new();
    let mut left_led_parts: Vec<(Mesh, Transform)> = Vec::new();
    let mut right_led_parts: Vec<(Mesh, Transform)> = Vec::new();

    // 1. Sculpted outer visor shell (brow hood, swept brow wings, cheek rims, nose bridge, temples).
    shell_parts.push((
        build_beveled_cuboid(Vec3::new(0.24, 0.036, 0.072), 0.008),
        Transform::from_xyz(0.0, 0.106, 0.006).with_rotation(Quat::from_rotation_x(-0.14)),
    ));
    shell_parts.push((
        build_beveled_cuboid(Vec3::new(0.056, 0.024, 0.050), 0.006),
        Transform::from_xyz(0.0, -0.080, 0.006).with_rotation(Quat::from_rotation_x(0.18)),
    ));
    for side in [-1.0_f32, 1.0] {
        // Swept upper brow wings
        shell_parts.push((
            build_beveled_cuboid(Vec3::new(0.118, 0.034, 0.076), 0.008),
            Transform::from_xyz(side * 0.148, 0.098, 0.022).with_rotation(Quat::from_euler(
                EulerRot::YXZ,
                -side * 0.28,
                -0.12,
                -side * 0.10,
            )),
        ));
        // Lower cheek rims angling cleanly into the nose-bridge arch
        shell_parts.push((
            build_beveled_cuboid(Vec3::new(0.148, 0.028, 0.060), 0.007),
            Transform::from_xyz(side * 0.104, -0.098, 0.014).with_rotation(Quat::from_euler(
                EulerRot::YXZ,
                -side * 0.16,
                0.12,
                side * 0.08,
            )),
        ));
        // Wrap-around temple shields framing the left/right peripheral field
        shell_parts.push((
            build_beveled_cuboid(Vec3::new(0.034, 0.194, 0.098), 0.008),
            Transform::from_xyz(side * 0.184, 0.0, 0.040)
                .with_rotation(Quat::from_rotation_y(-side * 0.22)),
        ));
    }

    // 2. Matte-dark inner optical baffle housing + central overhead hinge yoke + corner sensor pods.
    dark_parts.push((
        build_beveled_cuboid(Vec3::new(0.098, 0.044, 0.070), 0.009),
        Transform::from_xyz(0.0, 0.134, 0.014),
    ));
    for sy in [-1.0_f32, 1.0] {
        dark_parts.push((
            build_beveled_cuboid(Vec3::new(0.325, 0.014, 0.028), 0.003),
            Transform::from_xyz(0.0, sy * 0.091, 0.012),
        ));
    }
    for sx in [-1.0_f32, 1.0] {
        dark_parts.push((
            build_beveled_cuboid(Vec3::new(0.016, 0.172, 0.036), 0.003),
            Transform::from_xyz(sx * 0.168, 0.0, 0.016),
        ));
        for sy in [-1.0_f32, 1.0] {
            dark_parts.push((
                build_beveled_cuboid(Vec3::new(0.028, 0.028, 0.034), 0.006),
                Transform::from_xyz(sx * 0.166, sy * 0.088, 0.016),
            ));
        }
    }

    // 3. Dual overhead chrome telescoping lowering struts + knurled hinge collars + brow accent bar.
    chrome_parts.push((
        build_beveled_cuboid(Vec3::new(0.28, 0.007, 0.014), 0.002),
        Transform::from_xyz(0.0, 0.116, 0.038),
    ));
    for side in [-1.0_f32, 1.0] {
        let sx = side * 0.032;
        chrome_parts.push((
            Cylinder::new(0.008, 0.22).mesh().resolution(12).into(),
            Transform::from_xyz(sx, 0.238, 0.016),
        ));
        chrome_parts.push((
            build_knurled_collar(0.009, 0.014, 0.016, 12),
            Transform::from_xyz(sx, 0.168, 0.016),
        ));
    }

    // 4. Crisp fiber-optic hairline bezel trim outlining the eye-facing inner rim.
    for sy in [-1.0_f32, 1.0] {
        trim_parts.push((
            build_beveled_cuboid(Vec3::new(0.305, 0.004, 0.005), 0.001),
            Transform::from_xyz(0.0, sy * 0.086, 0.028),
        ));
    }
    for sx in [-1.0_f32, 1.0] {
        trim_parts.push((
            build_beveled_cuboid(Vec3::new(0.004, 0.164, 0.005), 0.001),
            Transform::from_xyz(sx * 0.161, 0.0, 0.028),
        ));
    }

    // 5. Ten recessed perimeter optical diffuser LED pods (5 Left-Eye + 5 Right-Eye) facing the eyes.
    let horiz_pod = build_beveled_cuboid(Vec3::new(0.040, 0.010, 0.012), 0.003);
    let vert_pod = build_beveled_cuboid(Vec3::new(0.010, 0.044, 0.012), 0.003);
    for (sign, bucket) in [
        (-1.0_f32, &mut left_led_parts),
        (1.0_f32, &mut right_led_parts),
    ] {
        bucket.push((
            horiz_pod.clone(),
            Transform::from_xyz(sign * 0.048, 0.083, 0.026),
        ));
        bucket.push((
            horiz_pod.clone(),
            Transform::from_xyz(sign * 0.116, 0.079, 0.028),
        ));
        bucket.push((
            vert_pod.clone(),
            Transform::from_xyz(sign * 0.160, 0.0, 0.028),
        ));
        bucket.push((
            horiz_pod.clone(),
            Transform::from_xyz(sign * 0.116, -0.080, 0.028),
        ));
        bucket.push((
            horiz_pod.clone(),
            Transform::from_xyz(sign * 0.048, -0.077, 0.026),
        ));
    }

    (
        shell_parts,
        dark_parts,
        chrome_parts,
        trim_parts,
        left_led_parts,
        right_led_parts,
    )
}

fn build_gas_mask_eyepiece_arc(
    side: f32,
    sep_x: f32,
    center_y: f32,
    radius: f32,
    z: f32,
    profile: &[[f32; 2]],
    segments: usize,
) -> Mesh {
    let theta_join = (sep_x / radius).clamp(-0.98, 0.98).acos();
    let (cx, a0, a1) = if side < 0.0 {
        (-sep_x, theta_join, TAU - theta_join)
    } else {
        (sep_x, -(PI - theta_join), PI - theta_join)
    };
    let steps = segments.max(8);
    let mut spine = Vec::with_capacity(steps + 1);
    for i in 0..=steps {
        let t = i as f32 / steps as f32;
        let a = a0 + (a1 - a0) * t;
        spine.push(Vec3::new(
            cx + radius * a.cos(),
            center_y + radius * a.sin(),
            z,
        ));
    }
    build_swept_profile(&spine, profile, true, 6.0)
}

#[allow(clippy::type_complexity)]
fn build_gas_mask_visor_geometry() -> (
    Vec<(Mesh, Transform)>,
    Vec<(Mesh, Transform)>,
    Vec<(Mesh, Transform)>,
    Vec<(Mesh, Transform)>,
    Vec<(Mesh, Transform)>,
    Vec<(Mesh, Transform)>,
) {
    let mut rubber_parts: Vec<(Mesh, Transform)> = Vec::new();
    let mut shell_parts: Vec<(Mesh, Transform)> = Vec::new();
    let mut chrome_parts: Vec<(Mesh, Transform)> = Vec::new();
    let mut trim_parts: Vec<(Mesh, Transform)> = Vec::new();
    let mut left_led_parts: Vec<(Mesh, Transform)> = Vec::new();
    let mut right_led_parts: Vec<(Mesh, Transform)> = Vec::new();

    // 1. Sculpted vulcanized-rubber full-face mask housing framing an open figure-8 binocular cutout.
    rubber_parts.push((
        build_beveled_cuboid(Vec3::new(0.24, 0.036, 0.072), 0.008),
        Transform::from_xyz(0.0, 0.120, 0.008).with_rotation(Quat::from_rotation_x(-0.14)),
    ));
    // Sculpted upper & lower nose-bridge pinches strictly outside the forward sightline (`|y| >= 0.078`).
    rubber_parts.push((
        build_beveled_cuboid(Vec3::new(0.044, 0.024, 0.056), 0.006),
        Transform::from_xyz(0.0, 0.098, 0.010).with_rotation(Quat::from_rotation_x(-0.10)),
    ));
    rubber_parts.push((
        build_beveled_cuboid(Vec3::new(0.048, 0.024, 0.056), 0.006),
        Transform::from_xyz(0.0, -0.092, 0.008).with_rotation(Quat::from_rotation_x(0.22)),
    ));
    // Overhead matte harness crown & yoke.
    rubber_parts.push((
        build_beveled_cuboid(Vec3::new(0.104, 0.034, 0.068), 0.008),
        Transform::from_xyz(0.0, 0.142, 0.014),
    ));

    // Hollow outer circular eyepiece arcs + brushed metallic clamp bezels + circumferential LED arcs.
    let sep_x = 0.064;
    let center_y = 0.002;
    let socket_profile = chamfered_rect_profile(0.014, 0.018, 0.004);
    let clamp_profile = chamfered_rect_profile(0.009, 0.012, 0.0025);
    let led_profile = chamfered_rect_profile(0.005, 0.006, 0.0015);

    for (side, led_bucket) in [
        (-1.0_f32, &mut left_led_parts),
        (1.0_f32, &mut right_led_parts),
    ] {
        rubber_parts.push((
            build_gas_mask_eyepiece_arc(side, sep_x, center_y, 0.120, 0.018, &socket_profile, 20),
            Transform::IDENTITY,
        ));
        chrome_parts.push((
            build_gas_mask_eyepiece_arc(side, sep_x, center_y, 0.112, 0.010, &clamp_profile, 22),
            Transform::IDENTITY,
        ));
        led_bucket.push((
            build_gas_mask_eyepiece_arc(side, sep_x, center_y, 0.106, 0.022, &led_profile, 22),
            Transform::IDENTITY,
        ));

        // Swept brow-temple wrap & cheek-to-snout fairing outside the unobstructed viewing window.
        rubber_parts.push((
            build_beveled_cuboid(Vec3::new(0.038, 0.215, 0.098), 0.009),
            Transform::from_xyz(side * 0.194, -0.004, 0.042)
                .with_rotation(Quat::from_rotation_y(-side * 0.24)),
        ));
        rubber_parts.push((
            build_beveled_cuboid(Vec3::new(0.115, 0.042, 0.064), 0.009),
            Transform::from_xyz(side * 0.086, -0.120, 0.004).with_rotation(Quat::from_euler(
                EulerRot::YXZ,
                -side * 0.22,
                0.24,
                side * 0.18,
            )),
        ));

        // Cheek-mounted twin respirator filter canisters strictly below the sightline.
        let canister_rot = Quat::from_euler(EulerRot::YXZ, -side * 0.56, 0.24, side * 0.34);
        let canister_pos = Vec3::new(side * 0.156, -0.140, -0.026);
        shell_parts.push((
            Cylinder::new(0.042, 0.054).mesh().resolution(16).into(),
            Transform::from_translation(canister_pos).with_rotation(canister_rot),
        ));
        chrome_parts.push((
            build_knurled_collar(0.034, 0.044, 0.014, 14),
            Transform::from_translation(canister_pos + canister_rot * Vec3::new(0.0, -0.028, 0.0))
                .with_rotation(canister_rot),
        ));
        rubber_parts.push((
            Cylinder::new(0.024, 0.046).mesh().resolution(12).into(),
            Transform::from_xyz(side * 0.088, -0.132, -0.022).with_rotation(Quat::from_euler(
                EulerRot::YXZ,
                -side * 0.36,
                0.20,
                side * FRAC_PI_2,
            )),
        ));
    }

    // 2. Lower oral/nasal snout cone, chin guard, exhalation valve grille & corrugated hose stub.
    rubber_parts.push((
        Cylinder::new(0.040, 0.064).mesh().resolution(16).into(),
        Transform::from_xyz(0.0, -0.128, -0.016)
            .with_rotation(Quat::from_rotation_x(FRAC_PI_2 + 0.34)),
    ));
    rubber_parts.push((
        build_beveled_cuboid(Vec3::new(0.110, 0.044, 0.064), 0.010),
        Transform::from_xyz(0.0, -0.160, 0.014).with_rotation(Quat::from_rotation_x(0.28)),
    ));
    shell_parts.push((
        Cylinder::new(0.026, 0.024).mesh().resolution(14).into(),
        Transform::from_xyz(0.0, -0.146, -0.044)
            .with_rotation(Quat::from_rotation_x(FRAC_PI_2 + 0.34)),
    ));
    chrome_parts.push((
        Torus::new(0.020, 0.026)
            .mesh()
            .minor_resolution(6)
            .major_resolution(16)
            .into(),
        Transform::from_xyz(0.0, -0.152, -0.044)
            .with_rotation(Quat::from_rotation_x(FRAC_PI_2 + 0.34)),
    ));
    for i in 0..3 {
        let y = -0.196 - i as f32 * 0.022;
        let z = -0.036 + i as f32 * 0.012;
        rubber_parts.push((
            Torus::new(0.015, 0.025)
                .mesh()
                .minor_resolution(6)
                .major_resolution(12)
                .into(),
            Transform::from_xyz(0.0, y, z).with_rotation(Quat::from_rotation_x(0.32)),
        ));
    }

    // 3. Dual overhead telescoping lowering struts matching ClinicalVisor mounting rail.
    chrome_parts.push((
        build_beveled_cuboid(Vec3::new(0.22, 0.007, 0.014), 0.002),
        Transform::from_xyz(0.0, 0.130, 0.036),
    ));
    for side in [-1.0_f32, 1.0] {
        let sx = side * 0.032;
        chrome_parts.push((
            Cylinder::new(0.008, 0.22).mesh().resolution(12).into(),
            Transform::from_xyz(sx, 0.246, 0.016),
        ));
        chrome_parts.push((
            build_knurled_collar(0.009, 0.014, 0.016, 12),
            Transform::from_xyz(sx, 0.176, 0.016),
        ));
    }

    // 4. Subtle emissive exhalation-valve trim & inner brow indicator bar.
    trim_parts.push((
        Torus::new(0.018, 0.022)
            .mesh()
            .minor_resolution(6)
            .major_resolution(16)
            .into(),
        Transform::from_xyz(0.0, -0.152, -0.040)
            .with_rotation(Quat::from_rotation_x(FRAC_PI_2 + 0.34)),
    ));
    trim_parts.push((
        build_beveled_cuboid(Vec3::new(0.14, 0.004, 0.005), 0.001),
        Transform::from_xyz(0.0, 0.100, 0.026),
    ));

    (
        rubber_parts,
        shell_parts,
        chrome_parts,
        trim_parts,
        left_led_parts,
        right_led_parts,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::app::{App, Update};
    use bevy::state::app::{AppExtStates, StatesPlugin};
    use bevy::state::state::NextState;

    #[test]
    fn restraint_status_leds_transition_standby_to_locked_and_fade_to_black() {
        let mut app = App::new();
        app.add_plugins(StatesPlugin)
            .init_state::<SessionState>()
            .init_resource::<LifecycleProgress>()
            .init_resource::<Assets<Mesh>>()
            .init_resource::<Assets<StandardMaterial>>()
            .add_systems(Update, update_restraint_status_leds);

        // Spawn detailed restraints into world.
        {
            let world = app.world_mut();
            let mut meshes = world.remove_resource::<Assets<Mesh>>().unwrap();
            let mut materials = world.remove_resource::<Assets<StandardMaterial>>().unwrap();
            let mut commands = world.commands();
            spawn_detailed_restraints(
                &mut commands,
                &mut meshes,
                &mut materials,
                None,
                RestraintTheme::ClinicalGunmetal,
                false,
                ArmrestLayout::default(),
            );
            world.flush();
            world.insert_resource(meshes);
            world.insert_resource(materials);
        }

        // Verify all 4 RestraintStatusLed entities exist (orders 0..3).
        let leds: Vec<RestraintStatusLed> = app
            .world_mut()
            .query::<&RestraintStatusLed>()
            .iter(app.world())
            .cloned()
            .collect();
        assert_eq!(leds.len(), 4);

        let led0 = leds.iter().find(|l| l.sequence_order == 0).unwrap();

        // 1. Standby in LockInSequence at progress = 0.0
        app.world_mut()
            .resource_mut::<NextState<SessionState>>()
            .set(SessionState::LockInSequence);
        app.world_mut()
            .resource_mut::<LifecycleProgress>()
            .lock_in_progress = 0.0;
        app.world_mut()
            .resource_mut::<LifecycleProgress>()
            .luminance_scale = 1.0;
        app.update();
        app.update();
        let standby_emissive = app
            .world()
            .resource::<Assets<StandardMaterial>>()
            .get(&led0.material)
            .unwrap()
            .emissive;
        assert!((standby_emissive.red - led0.standby_emissive.red).abs() < 1e-3);

        // 2. Locked in ConditioningActive
        app.world_mut()
            .resource_mut::<NextState<SessionState>>()
            .set(SessionState::ConditioningActive);
        app.update();
        app.update();
        let locked_emissive = app
            .world()
            .resource::<Assets<StandardMaterial>>()
            .get(&led0.material)
            .unwrap()
            .emissive;
        assert!((locked_emissive.blue - led0.locked_emissive.blue).abs() < 1e-3);

        // 3. Fades to pure OLED black when luminance_scale = 0.0 (SleepFadeOut)
        app.world_mut()
            .resource_mut::<LifecycleProgress>()
            .luminance_scale = 0.0;
        app.update();
        let black_emissive = app
            .world()
            .resource::<Assets<StandardMaterial>>()
            .get(&led0.material)
            .unwrap()
            .emissive;
        assert_eq!(black_emissive.red, 0.0);
        assert_eq!(black_emissive.green, 0.0);
        assert_eq!(black_emissive.blue, 0.0);
    }

    #[test]
    fn elastic_tethers_follow_hands_flatten_sag_and_hide_when_untracked() {
        let mut app = App::new();
        app.add_plugins(StatesPlugin)
            .init_state::<SessionState>()
            .init_resource::<LifecycleProgress>()
            .init_resource::<XrInputSnapshot>()
            .init_resource::<ElasticRestraintState>()
            .init_resource::<Assets<Mesh>>()
            .init_resource::<Assets<StandardMaterial>>()
            .add_systems(Update, update_elastic_restraint_tethers);

        {
            let world = app.world_mut();
            let mut meshes = world.remove_resource::<Assets<Mesh>>().unwrap();
            let mut materials = world.remove_resource::<Assets<StandardMaterial>>().unwrap();
            let mut commands = world.commands();
            spawn_detailed_restraints(
                &mut commands,
                &mut meshes,
                &mut materials,
                None,
                RestraintTheme::SterileMedical,
                false,
                ArmrestLayout::default(),
            );
            world.flush();
            world.insert_resource(meshes);
            world.insert_resource(materials);
        }

        app.world_mut()
            .resource_mut::<NextState<SessionState>>()
            .set(SessionState::ConditioningActive);
        app.update();
        app.update();

        // Untracked hands -> cuffs & tethers stay cleanly hidden.
        for (_, vis) in app
            .world_mut()
            .query::<(&ElasticRestraintTether, &Visibility)>()
            .iter(app.world())
        {
            assert_eq!(*vis, Visibility::Hidden);
        }

        // Track left hand at rest (tension = 0.0) -> left tether visible & sagging, right hidden.
        {
            let mut snap = app.world_mut().resource_mut::<XrInputSnapshot>();
            snap.left.tracked = true;
            snap.left.world_pose = Transform::from_xyz(-0.44, 0.90, -0.44);
        }
        app.update();
        let slack_mid_y = {
            let tether = app
                .world_mut()
                .query::<(&ElasticRestraintTether, &Visibility)>()
                .iter(app.world())
                .find(|(t, _)| t.side == HandSide::Left)
                .unwrap();
            assert_eq!(*tether.1, Visibility::Inherited);
            let meshes = app.world().resource::<Assets<Mesh>>();
            let mesh = meshes.get(&tether.0.mesh_handle).unwrap();
            let pos = mesh
                .attribute(Mesh::ATTRIBUTE_POSITION)
                .unwrap()
                .as_float3()
                .unwrap();
            let mid_ring = (ELASTIC_TETHER_RINGS / 2) * ELASTIC_TETHER_SIDES;
            let sum_y: f32 = (0..ELASTIC_TETHER_SIDES)
                .map(|s| pos[mid_ring + s][1])
                .sum();
            sum_y / ELASTIC_TETHER_SIDES as f32
        };

        // Pull left hand outward at full tension (1.0) -> catenary sag flattens upward toward chord midpoint!
        {
            let mut snap = app.world_mut().resource_mut::<XrInputSnapshot>();
            snap.left.world_pose = Transform::from_xyz(-0.78, 0.90, -0.44);
            let mut elastic = app.world_mut().resource_mut::<ElasticRestraintState>();
            elastic.active = true;
            elastic.left.tracked = true;
            elastic.left.normalized_tension = 1.0;
        }
        app.update();
        let taut_mid_y = {
            let tether = app
                .world_mut()
                .query::<&ElasticRestraintTether>()
                .iter(app.world())
                .find(|t| t.side == HandSide::Left)
                .unwrap();
            let meshes = app.world().resource::<Assets<Mesh>>();
            let mesh = meshes.get(&tether.mesh_handle).unwrap();
            let pos = mesh
                .attribute(Mesh::ATTRIBUTE_POSITION)
                .unwrap()
                .as_float3()
                .unwrap();
            let mid_ring = (ELASTIC_TETHER_RINGS / 2) * ELASTIC_TETHER_SIDES;
            let sum_y: f32 = (0..ELASTIC_TETHER_SIDES)
                .map(|s| pos[mid_ring + s][1])
                .sum();
            sum_y / ELASTIC_TETHER_SIDES as f32
        };
        assert!(
            taut_mid_y > slack_mid_y + 0.01,
            "stretched elastic tether must flatten catenary sag (slack_y={slack_mid_y}, taut_y={taut_mid_y})"
        );
    }

    #[test]
    fn armrest_layout_computes_symmetric_and_single_hand_alignment_and_clamps_bounds() {
        let both = ArmrestLayout::from_wrist_sockets(
            Some(Vec3::new(-0.54, 0.86, -0.42)),
            Some(Vec3::new(0.58, 0.82, -0.38)),
        )
        .expect("both hands capture");
        assert!((both.half_width_m - 0.56).abs() < 1e-4);
        assert!((both.top_y - (0.84 - 0.038)).abs() < 1e-4);
        assert!((both.anchor_z - (-0.40)).abs() < 1e-4);

        let single = ArmrestLayout::from_wrist_sockets(None, Some(Vec3::new(0.62, 0.90, -0.30)))
            .expect("single hand mirror");
        assert!((single.half_width_m - 0.62).abs() < 1e-4);
        assert!((single.top_y - (0.90 - 0.038)).abs() < 1e-4);

        let extreme = ArmrestLayout::from_wrist_sockets(
            Some(Vec3::new(-3.0, 4.0, -5.0)),
            Some(Vec3::new(3.0, 4.0, -5.0)),
        )
        .expect("extreme clamped");
        assert_eq!(extreme.half_width_m, MAX_ARMREST_HALF_WIDTH_M);
        assert_eq!(extreme.top_y, MAX_ARMREST_HEIGHT_M);
        assert_eq!(extreme.anchor_z, MIN_ARMREST_FORWARD_Z_M);

        assert!(ArmrestLayout::from_wrist_sockets(None, None).is_none());
    }

    #[test]
    fn gas_mask_visor_geometry_keeps_central_optical_sightline_unobstructed() {
        let (rubber, shell, chrome, trim, left_led, right_led) = build_gas_mask_visor_geometry();
        let all_buckets = [rubber, shell, chrome, trim, left_led, right_led];
        let mut total_verts = 0usize;

        for (bucket_idx, bucket) in all_buckets.iter().enumerate() {
            for (mesh, tf) in bucket {
                let positions = mesh
                    .attribute(Mesh::ATTRIBUTE_POSITION)
                    .and_then(|a| a.as_float3())
                    .expect("gas mask mesh positions");
                for &raw in positions {
                    let p = tf.transform_point(Vec3::from_array(raw));
                    total_verts += 1;
                    assert!(
                        !(p.x.abs() < 0.145 && p.y.abs() < 0.072 && p.z < 0.15),
                        "gas mask geometry bucket {bucket_idx} vertex {p:?} intrudes into central optical sightline"
                    );
                }
            }
        }
        assert!(
            total_verts > 500,
            "gas mask should have rich peripheral geometry"
        );
    }
}
