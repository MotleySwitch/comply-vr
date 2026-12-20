use bevy::asset::Assets;
use bevy::camera::ClearColor;
use bevy::camera::visibility::Visibility;
use bevy::color::{Color, LinearRgba};
use bevy::ecs::component::Component;
use bevy::ecs::entity::Entity;
use bevy::ecs::hierarchy::ChildOf;
use bevy::ecs::message::{MessageReader, MessageWriter};
use bevy::ecs::query::{Changed, With};
use bevy::ecs::resource::Resource;
use bevy::ecs::system::{Commands, Query, Res, ResMut};
use bevy::image::Image;
use bevy::input::ButtonInput;
use bevy::input::keyboard::KeyCode;
use bevy::light::{DirectionalLight, PointLight};
use bevy::math::primitives::Plane3d;
use bevy::math::{Quat, Vec3};
use bevy::mesh::{Mesh, Mesh3d, Meshable};
use bevy::pbr::{MeshMaterial3d, StandardMaterial};
use bevy::state::state::State;
use bevy::text::{FontSize, TextColor, TextFont};
use bevy::time::Time;
use bevy::transform::components::Transform;
use bevy::ui::widget::{Button, Text};
use bevy::ui::{
    AlignItems, BackgroundColor, BorderColor, FlexDirection, GlobalZIndex, Interaction,
    JustifyContent, Node, PositionType, UiRect, Val,
};
use comply_director::{
    ActiveResistanceState, ActiveSidecarState, CognitiveOverloadState, ConditioningState,
    ENV_DOLLHOUSE_SALON, ENV_DRONE_HIVE, FractionationDropEvent, FractionationState,
    GazeCaptureState, GazePunishmentState, GazeZone, LifecycleProgress, LockInConfig,
    PhantomLatchEvent, SLEEP_FADE_SUPPRESS_LUMINANCE, SessionState, SkipSequenceEvent,
    UnreliableRealityState,
};
use comply_dsp::{AudioTelemetry, ChamberAmbienceConfig, ChamberSfxEvent, ChamberSfxKind};
use comply_media::{
    AudioAuxBusHandle, BORDER_LIGHT_ZONE_COUNT, BorderLightZone, MediaSessionHandle,
};
use comply_safety::{SafetyConfig, SessionDefaults};
use comply_xr::{DEFAULT_WORLD_EYE_ORIGIN, PostureCalibration};
use tracing::info;

use crate::aftercare::AFTERCARE_CLEAR_COLOR;
use crate::conditioning_stage::CONDITIONING_CLEAR_COLOR;
use crate::environments::{EnvironmentRegistry, EnvironmentSpawnContext};
use crate::mesh_kit::{build_beveled_cuboid, build_chamfered_arch_leg, merge_meshes};
use crate::procedural_materials::{ProceduralSurfaceTextures, RestraintTheme};
use crate::restraint_models::{
    ArmrestLayout, ElasticRestraintTether, ElasticWristCuff, EntrainmentHeadsetRig,
    restraint_theme_for_environment, spawn_detailed_conditioning_chair, spawn_detailed_restraints,
    spawn_detailed_visor_gantry, spawn_entrainment_headset_rig,
};
use crate::video_projection::{ReactiveChamberLight, VideoBorderColorState, VideoProjectionConfig};
use crate::visualizer::{
    CrtOscilloscopeMaterial, MAX_FOCAL_CONVERGENCE_M, MIN_FOCAL_CONVERGENCE_M, VisualizerConfig,
};

/// Maximum PCVR triangle budget for the Clinical Conditioning Chamber (FEAT-13).
pub const MAX_CHAMBER_TRIANGLE_BUDGET: usize = 80_000;

/// Maximum comfort-safe inward peripheral prop creep distance during opt-in Unreliable Reality (`<= 0.25m`).
pub const MAX_SPATIAL_CREEP_M: f32 = 0.24;

/// Sub-perceptual spatial creep rate (`0.75 mm/s` = `<= 0.0008 m/s`, zero VR motion sickness).
pub const SPATIAL_CREEP_SPEED_M_S: f32 = 0.00075;

/// Maximum ambient reactive-light hue drift blend (`25%`) during deep Unreliable Reality conditioning.
pub const MAX_HUE_DRIFT_BLEND: f32 = 0.25;

/// Rate limit for ambient hue drift (`< 0.02 / sec`, imperceptible multi-minute mood shift).
pub const HUE_DRIFT_RATE_PER_SEC: f32 = 0.014;

/// Marker on every 3D entity belonging to the Clinical Conditioning Chamber scene.
#[derive(Component, Debug, Clone, Copy)]
pub struct ChamberEntity;

/// Structural chamber wall/rib/ceiling piece that can smoothly retract for 180°/360° VR domes.
#[derive(Component, Debug, Clone, Copy)]
pub struct ChamberWallSegment {
    pub closed_pos: Vec3,
    pub retracted_pos: Vec3,
    pub retract_when_dome: bool,
}

/// Articulated mechanical restraint latch animated sequentially during `LockInSequence` and
/// unlocked in reverse order during `AwakeningSequence`.
#[derive(Component, Debug, Clone, Copy)]
pub struct RestraintPart {
    pub sequence_order: u8,
    pub open_pos: Vec3,
    pub closed_pos: Vec3,
    pub open_rot: Quat,
    pub closed_rot: Quat,
}

/// Overhead descending optical visor rig that lowers to `PostureCalibration.visor_distance_m`
/// during `LockInSequence` and retracts upward during `AwakeningSequence`.
#[derive(Component, Debug, Clone, Copy)]
pub struct ConditioningVisorRig {
    pub retracted_y: f32,
    pub lowered_y: f32,
}

/// Overhead chamber lighting scaled smoothly across Lock-In, Awakening, and SleepFadeOut.
#[derive(Component, Debug, Clone, Copy)]
pub struct ChamberKeyLight {
    pub conditioning_illuminance: f32,
    pub awakening_illuminance: f32,
    pub base_color: Color,
}

/// Tracks smooth dome wall retraction and one-shot mechanical SFX triggers across chamber lifecycle.
#[derive(Resource, Debug, Default, Clone, Copy)]
pub struct ChamberAnimationState {
    pub wall_retract_t: f32,
    pub lock_latches_fired: [bool; 4],
    pub lock_visor_servo_fired: bool,
    pub unlock_latches_fired: [bool; 4],
    pub unlock_visor_servo_fired: bool,
    /// Gaze-gated sub-perceptual peripheral prop creep offset in meters (`0.0..=MAX_SPATIAL_CREEP_M`).
    pub spatial_creep_m: f32,
    /// Slow multi-minute ambient hue drift blend (`0.0..=MAX_HUE_DRIFT_BLEND`).
    pub hue_drift_t: f32,
}

impl ChamberAnimationState {
    pub fn reset_for_new_session(&mut self) {
        *self = Self::default();
    }
}

/// Marker on the diegetic Lock-In status HUD overlay (`SessionState::LockInSequence`).
#[derive(Component, Debug, Clone, Copy)]
pub struct LockInHudEntity;

#[derive(Component, Debug, Clone, Copy)]
pub struct LockInStatusLabel;

#[derive(Component, Debug, Clone, Copy)]
pub struct LockInProgressFill;

#[derive(Component, Debug, Clone, Copy)]
pub struct LockInSkipButton;

#[inline]
fn smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    let t = ((x - edge0) / (edge1 - edge0).max(1e-5)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

#[inline]
fn lerp_color(a: Color, b: Color, t: f32) -> Color {
    let la = a.to_linear();
    let lb = b.to_linear();
    let k = t.clamp(0.0, 1.0);
    Color::LinearRgba(LinearRgba::new(
        la.red + (lb.red - la.red) * k,
        la.green + (lb.green - la.green) * k,
        la.blue + (lb.blue - la.blue) * k,
        1.0,
    ))
}

/// Spawns the active conditioning chamber resolved from `SessionDefaults.environment` via
/// [`EnvironmentRegistry`] once upon entering `LockInSequence`.
/// Persists seamlessly across `LockInSequence -> ConditioningActive -> PausedSafeOverlay ->
/// AwakeningSequence / SleepFadeOut` until the session returns to `IntakeLobby`, `AftercareRoom`,
/// or `EmergencySafeRoom`.
#[allow(clippy::too_many_arguments)]
pub fn enter_clinical_chamber(
    mut commands: Commands,
    existing_chamber: Query<Entity, With<ChamberEntity>>,
    mut meshes: Option<ResMut<Assets<Mesh>>>,
    mut materials: Option<ResMut<Assets<StandardMaterial>>>,
    mut images: Option<ResMut<Assets<Image>>>,
    mut crt_materials: Option<ResMut<Assets<CrtOscilloscopeMaterial>>>,
    proc_tex: Option<Res<ProceduralSurfaceTextures>>,
    mut anim_state: ResMut<ChamberAnimationState>,
    calibration: Option<Res<PostureCalibration>>,
    comfort: Option<Res<comply_safety::ComfortConfig>>,
    session_defaults: Option<Res<SessionDefaults>>,
    photic_cfg: Option<Res<comply_safety::EntrainmentHeadsetConfig>>,
    registry: Option<Res<EnvironmentRegistry>>,
    lock_in_cfg: Res<LockInConfig>,
) {
    anim_state.reset_for_new_session();

    // Spawn diegetic Lock-In status display HUD.
    spawn_lock_in_hud(&mut commands, lock_in_cfg.skippable);

    // Avoid duplicating the 3D chamber if already spawned.
    if !existing_chamber.is_empty() {
        return;
    }

    let (Some(meshes), Some(materials)) = (meshes.as_deref_mut(), materials.as_deref_mut()) else {
        return;
    };

    // Lazily generate & cache seamless procedural PBR detail maps once per run when `Assets<Image>` exists.
    let owned_tex = if proc_tex.is_none() {
        images.as_deref_mut().map(|imgs| {
            let generated = ProceduralSurfaceTextures::generate(imgs);
            commands.insert_resource(generated.clone());
            generated
        })
    } else {
        None
    };
    let tex_ref = proc_tex.as_deref().or(owned_tex.as_ref());

    let visor_dist = calibration
        .map(|c| c.visor_distance_m)
        .unwrap_or(2.1)
        .clamp(MIN_FOCAL_CONVERGENCE_M, MAX_FOCAL_CONVERGENCE_M);
    let armrest_layout = comfort
        .as_deref()
        .map(ArmrestLayout::from_comfort)
        .unwrap_or_default();

    let env_id = session_defaults
        .as_deref()
        .map(|d| d.environment.as_str())
        .unwrap_or(comply_director::ENV_CLINICAL_CHAMBER);

    if let Some(reg) = registry.as_deref()
        && let Some(factory) = reg.resolve(env_id)
    {
        let mut ctx = EnvironmentSpawnContext {
            commands: &mut commands,
            meshes,
            materials,
            crt_materials: crt_materials.as_deref_mut(),
            procedural_textures: tex_ref,
            visor_distance_m: visor_dist,
            armrest_layout,
        };
        factory.spawn(&mut ctx);
    } else {
        spawn_clinical_chamber_geometry(
            &mut commands,
            meshes,
            materials,
            tex_ref,
            visor_dist,
            armrest_layout,
        );
    }

    // Spawn the head-mounted sculpted 3D AVE Flashing Entrainment Headset / Visor rig (`FEAT-31`),
    // themed to the active chamber (hidden by default unless session-unlocked & armed).
    let visor_style = photic_cfg
        .as_deref()
        .map(|c| c.visor_style)
        .unwrap_or_default();
    spawn_entrainment_headset_rig(
        &mut commands,
        meshes,
        materials,
        tex_ref,
        restraint_theme_for_environment(env_id),
        DEFAULT_WORLD_EYE_ORIGIN,
        visor_style,
    );
}

/// Spawns the flagship **Clinical Conditioning Chamber** geometry (`clinical_chamber`, `< 80k` tris).
pub(crate) fn spawn_clinical_chamber_geometry(
    commands: &mut Commands,
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<StandardMaterial>,
    tex: Option<&ProceduralSurfaceTextures>,
    visor_distance_m: f32,
    armrests: ArmrestLayout,
) {
    let eye = DEFAULT_WORLD_EYE_ORIGIN;
    let visor_dist = visor_distance_m.clamp(MIN_FOCAL_CONVERGENCE_M, MAX_FOCAL_CONVERGENCE_M);

    let metal_n = tex.map(|t| t.brushed_metal_normal.clone());
    let metal_mr = tex.map(|t| t.brushed_metal_mr.clone());
    let slat_n = tex.map(|t| t.acoustic_slat_normal.clone());

    // Shared PBR materials for sleek dark clinical gunmetal aesthetic.
    let floor_mat = materials.add(StandardMaterial {
        base_color: Color::srgb(0.055, 0.065, 0.080),
        perceptual_roughness: 0.58,
        metallic: 0.28,
        normal_map_texture: metal_n.clone(),
        ..Default::default()
    });
    let rib_mat = materials.add(StandardMaterial {
        base_color: Color::srgb(0.095, 0.112, 0.140),
        perceptual_roughness: 0.36,
        metallic: 0.68,
        normal_map_texture: metal_n.clone(),
        metallic_roughness_texture: metal_mr.clone(),
        ..Default::default()
    });
    let trim_mat = materials.add(StandardMaterial {
        base_color: Color::srgb(0.070, 0.082, 0.102),
        perceptual_roughness: 0.44,
        metallic: 0.52,
        normal_map_texture: metal_n,
        metallic_roughness_texture: metal_mr,
        ..Default::default()
    });
    let wall_mat = materials.add(StandardMaterial {
        base_color: Color::srgb(0.042, 0.048, 0.062),
        perceptual_roughness: 0.82,
        metallic: 0.14,
        normal_map_texture: slat_n,
        ..Default::default()
    });

    // 1. Matte dark chamber floor deck + recessed floor trim rails (retract during 180/360 VR domes).
    let floor_pos = Vec3::new(0.0, 0.0, -1.2);
    commands.spawn((
        ChamberEntity,
        ChamberWallSegment {
            closed_pos: floor_pos,
            retracted_pos: floor_pos + Vec3::new(0.0, -5.5, 0.0),
            retract_when_dome: true,
        },
        Mesh3d(meshes.add(Plane3d::default().mesh().size(14.0, 14.0))),
        MeshMaterial3d(floor_mat),
        Transform::from_translation(floor_pos),
    ));
    let floor_rail_mesh = meshes.add(build_beveled_cuboid(Vec3::new(0.14, 0.04, 6.0), 0.014));
    for side in [-1.0_f32, 1.0] {
        let rail_pos = Vec3::new(side * 1.45, 0.02, -1.75);
        commands.spawn((
            ChamberEntity,
            ChamberWallSegment {
                closed_pos: rail_pos,
                retracted_pos: rail_pos + Vec3::new(side * 3.0, -4.5, 0.0),
                retract_when_dome: true,
            },
            Mesh3d(floor_rail_mesh.clone()),
            MeshMaterial3d(trim_mat.clone()),
            Transform::from_translation(rail_pos),
        ));
    }

    // 2. Five progressive chamfered gunmetal portal arch ribs with angled 45° knee gussets & anchor plates.
    // Batched per retraction axis (left / right / ceiling) so all 5 arches + anchors render in 5 draw calls.
    let rib_z_positions = [0.8_f32, -0.5, -1.8, -3.1, -4.3];
    let mut left_ribs = Vec::new();
    let mut right_ribs = Vec::new();
    let mut top_lintels = Vec::new();
    let mut left_anchors = Vec::new();
    let mut right_anchors = Vec::new();
    for z in rib_z_positions {
        left_ribs.push((
            build_chamfered_arch_leg(-1.0, 3.05, 0.54, 0.28),
            Transform::from_xyz(0.0, 0.0, z),
        ));
        left_anchors.push((
            build_beveled_cuboid(Vec3::new(0.36, 0.12, 0.42), 0.025),
            Transform::from_xyz(0.04, 0.06, z),
        ));
        right_ribs.push((
            build_chamfered_arch_leg(1.0, 3.05, 0.54, 0.28),
            Transform::from_xyz(0.0, 0.0, z),
        ));
        right_anchors.push((
            build_beveled_cuboid(Vec3::new(0.36, 0.12, 0.42), 0.025),
            Transform::from_xyz(-0.04, 0.06, z),
        ));
        top_lintels.push((
            build_beveled_cuboid(Vec3::new(3.76, 0.22, 0.28), 0.042),
            Transform::from_xyz(0.0, 0.0, z),
        ));
    }

    let left_rib_pos = Vec3::new(-2.35, 0.0, 0.0);
    let left_rib_root = commands
        .spawn((
            ChamberEntity,
            ChamberWallSegment {
                closed_pos: left_rib_pos,
                retracted_pos: left_rib_pos + Vec3::new(-4.5, 0.0, 0.0),
                retract_when_dome: true,
            },
            Mesh3d(meshes.add(merge_meshes(&left_ribs))),
            MeshMaterial3d(rib_mat.clone()),
            Transform::from_translation(left_rib_pos),
        ))
        .id();
    commands.spawn((
        ChamberEntity,
        ChildOf(left_rib_root),
        Mesh3d(meshes.add(merge_meshes(&left_anchors))),
        MeshMaterial3d(trim_mat.clone()),
        Transform::IDENTITY,
    ));

    let right_rib_pos = Vec3::new(2.35, 0.0, 0.0);
    let right_rib_root = commands
        .spawn((
            ChamberEntity,
            ChamberWallSegment {
                closed_pos: right_rib_pos,
                retracted_pos: right_rib_pos + Vec3::new(4.5, 0.0, 0.0),
                retract_when_dome: true,
            },
            Mesh3d(meshes.add(merge_meshes(&right_ribs))),
            MeshMaterial3d(rib_mat.clone()),
            Transform::from_translation(right_rib_pos),
        ))
        .id();
    commands.spawn((
        ChamberEntity,
        ChildOf(right_rib_root),
        Mesh3d(meshes.add(merge_meshes(&right_anchors))),
        MeshMaterial3d(trim_mat.clone()),
        Transform::IDENTITY,
    ));

    let top_pos = Vec3::new(0.0, 3.05, 0.0);
    commands.spawn((
        ChamberEntity,
        ChamberWallSegment {
            closed_pos: top_pos,
            retracted_pos: top_pos + Vec3::new(0.0, 4.5, 0.0),
            retract_when_dome: true,
        },
        Mesh3d(meshes.add(merge_meshes(&top_lintels))),
        MeshMaterial3d(rib_mat),
        Transform::from_translation(top_pos),
    ));

    // Matte acoustic side bulkheads with batched beveled vertical acoustic slat baffles + front bulkhead.
    let wall_panel_mesh = meshes.add(build_beveled_cuboid(Vec3::new(0.09, 3.0, 6.4), 0.02));
    let back_wall_mesh = meshes.add(build_beveled_cuboid(Vec3::new(5.0, 3.2, 0.12), 0.025));

    for side in [-1.0_f32, 1.0] {
        let wall_pos = Vec3::new(side * 2.55, 1.55, -1.75);
        let wall_root = commands
            .spawn((
                ChamberEntity,
                ChamberWallSegment {
                    closed_pos: wall_pos,
                    retracted_pos: wall_pos + Vec3::new(side * 5.0, 0.0, 0.0),
                    retract_when_dome: true,
                },
                Mesh3d(wall_panel_mesh.clone()),
                MeshMaterial3d(wall_mat.clone()),
                Transform::from_translation(wall_pos),
            ))
            .id();
        let mut baffles = Vec::new();
        for bay_z in [-2.05_f32, -0.75, 0.55, 1.85] {
            for slat_off in [-0.24_f32, 0.0, 0.24] {
                baffles.push((
                    build_beveled_cuboid(Vec3::new(0.055, 2.45, 0.14), 0.015),
                    Transform::from_xyz(-side * 0.06, -0.08, bay_z + slat_off),
                ));
            }
        }
        commands.spawn((
            ChamberEntity,
            ChildOf(wall_root),
            Mesh3d(meshes.add(merge_meshes(&baffles))),
            MeshMaterial3d(trim_mat.clone()),
            Transform::IDENTITY,
        ));
    }
    let front_wall = Vec3::new(0.0, 1.6, -4.65);
    commands.spawn((
        ChamberEntity,
        ChamberWallSegment {
            closed_pos: front_wall,
            retracted_pos: front_wall + Vec3::new(0.0, 0.0, -5.0),
            retract_when_dome: true,
        },
        Mesh3d(back_wall_mesh),
        MeshMaterial3d(wall_mat),
        Transform::from_translation(front_wall),
    ));

    // 3. Detailed ergonomic reclining chair (bolstered cushions, temple headrest, configurable armrests, pedestal).
    spawn_detailed_conditioning_chair(
        commands,
        meshes,
        materials,
        tex,
        RestraintTheme::ClinicalGunmetal,
        armrests,
    );

    // 4. Four articulated restraint assemblies (`RestraintPart` 0..3) + elastic chair-to-hand tethers.
    spawn_detailed_restraints(
        commands,
        meshes,
        materials,
        tex,
        RestraintTheme::ClinicalGunmetal,
        false,
        armrests,
    );

    // 5. Detailed dual-rail telescoping overhead `ConditioningVisorRig`.
    spawn_detailed_visor_gantry(
        commands,
        meshes,
        materials,
        tex,
        RestraintTheme::ClinicalGunmetal,
        eye,
        visor_dist,
        1.15,
        false,
    );

    // 6. Recessed 8-zone `ReactiveChamberLight` chamfered strips & accent emitters integrated into the ribs.
    let horiz_strip = meshes.add(build_beveled_cuboid(Vec3::new(1.25, 0.048, 0.048), 0.012));
    let vert_strip = meshes.add(build_beveled_cuboid(Vec3::new(0.048, 1.45, 0.048), 0.012));

    let strip_specs: [(BorderLightZone, Vec3, Vec3, bool, bool); BORDER_LIGHT_ZONE_COUNT] = [
        (
            BorderLightZone::TopLeft,
            Vec3::new(-1.45, 2.86, -1.8),
            Vec3::new(-3.5, 3.0, 0.0),
            false,
            true,
        ),
        (
            BorderLightZone::TopCenter,
            Vec3::new(0.0, 2.92, -3.1),
            Vec3::new(0.0, 4.0, 0.0),
            false,
            false,
        ),
        (
            BorderLightZone::TopRight,
            Vec3::new(1.45, 2.86, -1.8),
            Vec3::new(3.5, 3.0, 0.0),
            false,
            true,
        ),
        (
            BorderLightZone::RightCenter,
            Vec3::new(2.20, 1.45, -1.8),
            Vec3::new(4.5, 0.0, 0.0),
            true,
            true,
        ),
        (
            BorderLightZone::BottomRight,
            Vec3::new(1.45, 0.14, -1.8),
            Vec3::new(3.5, -3.0, 0.0),
            false,
            false,
        ),
        (
            BorderLightZone::BottomCenter,
            Vec3::new(0.0, 0.12, -3.1),
            Vec3::new(0.0, -3.5, 0.0),
            false,
            true,
        ),
        (
            BorderLightZone::BottomLeft,
            Vec3::new(-1.45, 0.14, -1.8),
            Vec3::new(-3.5, -3.0, 0.0),
            false,
            false,
        ),
        (
            BorderLightZone::LeftCenter,
            Vec3::new(-2.20, 1.45, -1.8),
            Vec3::new(-4.5, 0.0, 0.0),
            true,
            true,
        ),
    ];

    for (zone, pos, retract_delta, is_vert, has_point_light) in strip_specs {
        let strip_mat = materials.add(StandardMaterial {
            base_color: Color::srgb(0.08, 0.10, 0.13),
            emissive: LinearRgba::new(0.05, 0.12, 0.18, 1.0),
            perceptual_roughness: 0.35,
            ..Default::default()
        });
        let mut cmds = commands.spawn((
            ChamberEntity,
            ChamberWallSegment {
                closed_pos: pos,
                retracted_pos: pos + retract_delta,
                retract_when_dome: true,
            },
            ReactiveChamberLight::new(zone, 4_800.0, 2.4),
            Mesh3d(if is_vert {
                vert_strip.clone()
            } else {
                horiz_strip.clone()
            }),
            MeshMaterial3d(strip_mat),
            Transform::from_translation(pos),
        ));
        if has_point_light {
            cmds.insert(PointLight {
                color: Color::srgb(0.22, 0.48, 0.68),
                intensity: 4_800.0,
                range: 10.0,
                shadow_maps_enabled: false,
                ..Default::default()
            });
        }
    }

    // 7. Subtle overhead chamber key light (dims during conditioning, warms during Awakening, 0 in SleepFade).
    commands.spawn((
        ChamberEntity,
        ChamberKeyLight {
            conditioning_illuminance: 1_250.0,
            awakening_illuminance: 11_000.0,
            base_color: Color::srgb(0.68, 0.80, 0.94),
        },
        DirectionalLight {
            color: Color::srgb(0.75, 0.85, 0.96),
            illuminance: 3_500.0,
            shadow_maps_enabled: false,
            ..Default::default()
        },
        Transform::from_xyz(0.0, 4.5, 1.0).looking_at(Vec3::new(0.0, 1.0, -2.0), Vec3::Y),
    ));

    info!(
        target: "comply::visuals",
        visor_distance_m = visor_dist,
        "Spawned Flagship Clinical Conditioning Chamber"
    );
}

fn spawn_lock_in_hud(commands: &mut Commands, skippable: bool) {
    let root = commands
        .spawn((
            LockInHudEntity,
            GlobalZIndex(50),
            Node {
                position_type: PositionType::Absolute,
                width: Val::Percent(100.0),
                height: Val::Percent(100.0),
                align_items: AlignItems::Center,
                justify_content: JustifyContent::FlexEnd,
                padding: UiRect::bottom(Val::Px(44.0)),
                flex_direction: FlexDirection::Column,
                ..Default::default()
            },
        ))
        .id();

    let panel = commands
        .spawn((
            LockInHudEntity,
            ChildOf(root),
            Node {
                width: Val::Px(560.0),
                max_width: Val::Percent(92.0),
                padding: UiRect::all(Val::Px(18.0)),
                row_gap: Val::Px(10.0),
                flex_direction: FlexDirection::Column,
                align_items: AlignItems::Center,
                border: UiRect::all(Val::Px(1.5)),
                ..Default::default()
            },
            BackgroundColor(Color::srgba(0.04, 0.06, 0.09, 0.86)),
            BorderColor::all(Color::srgb(0.16, 0.56, 0.72)),
        ))
        .id();

    commands.spawn((
        LockInHudEntity,
        ChildOf(panel),
        Text::new("CLINICAL CONDITIONING CHAMBER // LOCK-IN SEQUENCE"),
        TextFont {
            font_size: FontSize::Px(13.0),
            ..Default::default()
        },
        TextColor(Color::srgb(0.45, 0.84, 0.96)),
    ));

    commands.spawn((
        LockInHudEntity,
        ChildOf(panel),
        LockInStatusLabel,
        Text::new("SUBJECT DETECTED"),
        TextFont {
            font_size: FontSize::Px(22.0),
            ..Default::default()
        },
        TextColor(Color::srgb(0.92, 0.97, 1.0)),
    ));

    // Progress bar track + fill
    let bar_track = commands
        .spawn((
            LockInHudEntity,
            ChildOf(panel),
            Node {
                width: Val::Percent(100.0),
                height: Val::Px(8.0),
                ..Default::default()
            },
            BackgroundColor(Color::srgb(0.10, 0.14, 0.19)),
        ))
        .id();

    commands.spawn((
        LockInHudEntity,
        ChildOf(bar_track),
        LockInProgressFill,
        Node {
            width: Val::Percent(0.0),
            height: Val::Percent(100.0),
            ..Default::default()
        },
        BackgroundColor(Color::srgb(0.12, 0.78, 0.94)),
    ));

    if skippable {
        let skip_btn = commands
            .spawn((
                LockInHudEntity,
                ChildOf(panel),
                Button,
                LockInSkipButton,
                Node {
                    padding: UiRect::axes(Val::Px(14.0), Val::Px(6.0)),
                    margin: UiRect::top(Val::Px(4.0)),
                    ..Default::default()
                },
                BackgroundColor(Color::srgb(0.14, 0.22, 0.30)),
            ))
            .id();

        commands.spawn((
            LockInHudEntity,
            ChildOf(skip_btn),
            Text::new("Skip Lock-In [Enter]"),
            TextFont {
                font_size: FontSize::Px(12.0),
                ..Default::default()
            },
            TextColor(Color::srgb(0.85, 0.92, 0.98)),
        ));
    }
}

/// Despawns the diegetic Lock-In HUD when exiting `LockInSequence`.
pub fn exit_lock_in_hud(mut commands: Commands, hud: Query<Entity, With<LockInHudEntity>>) {
    for entity in &hud {
        commands.entity(entity).try_despawn();
    }
}

/// Despawns the Clinical Conditioning Chamber when returning to non-session states
/// (`IntakeLobby`, `AftercareRoom`, `EmergencySafeRoom`) and silences session ambience.
pub fn despawn_clinical_chamber(
    mut commands: Commands,
    chamber: Query<Entity, With<ChamberEntity>>,
    mut ambience: Option<ResMut<ChamberAmbienceConfig>>,
    mut anim_state: Option<ResMut<ChamberAnimationState>>,
    mut border_colors: Option<ResMut<crate::video_projection::VideoBorderColorState>>,
) {
    if let Some(cfg) = ambience.as_deref_mut() {
        cfg.session_ambience_active = false;
        cfg.session_gain_scale = 1.0;
        cfg.whisper_echo_enabled = false;
        cfg.cognitive_overload_level = 0;
        cfg.hum_gain = ChamberAmbienceConfig::default().hum_gain;
    }
    if let Some(anim) = anim_state.as_deref_mut() {
        anim.spatial_creep_m = 0.0;
        anim.hue_drift_t = 0.0;
        anim.wall_retract_t = 0.0;
    }
    if let Some(border) = border_colors.as_deref_mut() {
        border.clear_active();
    }
    if !chamber.is_empty() {
        for entity in &chamber {
            commands.entity(entity).try_despawn();
        }
        info!(target: "comply::visuals", "Despawned Clinical Conditioning Chamber");
    }
}

/// Updates the diegetic Lock-In HUD text/progress bar and handles Skip button / `[Enter]` key.
pub fn update_lock_in_hud(
    progress: Res<LifecycleProgress>,
    keys: Option<Res<ButtonInput<KeyCode>>>,
    mut skip_buttons: Query<
        (&Interaction, &mut BackgroundColor),
        (Changed<Interaction>, With<LockInSkipButton>),
    >,
    mut labels: Query<&mut Text, With<LockInStatusLabel>>,
    mut fills: Query<&mut Node, With<LockInProgressFill>>,
    mut skip_writer: MessageWriter<SkipSequenceEvent>,
) {
    let status = progress.lock_in_stage.status_text();
    for mut text in &mut labels {
        if text.0 != status {
            text.0 = status.to_string();
        }
    }

    let pct = (progress.lock_in_progress * 100.0).clamp(0.0, 100.0);
    for mut node in &mut fills {
        node.width = Val::Percent(pct);
    }

    let mut trigger_skip = false;
    if keys
        .as_ref()
        .is_some_and(|k| k.just_pressed(KeyCode::Enter))
    {
        trigger_skip = true;
    }
    for (interaction, mut bg) in &mut skip_buttons {
        match *interaction {
            Interaction::Pressed => {
                trigger_skip = true;
                bg.0 = Color::srgb(0.24, 0.38, 0.52);
            }
            Interaction::Hovered => {
                bg.0 = Color::srgb(0.20, 0.32, 0.44);
            }
            Interaction::None => {
                bg.0 = Color::srgb(0.14, 0.22, 0.30);
            }
        }
    }
    if trigger_skip {
        skip_writer.write(SkipSequenceEvent);
    }
}

/// Syncs chamber ambience gain and fires mechanical hydraulic/servo SFX timed to Lock-In
/// and Awakening animations.
#[allow(clippy::too_many_arguments)]
pub fn sync_chamber_audio_and_sfx(
    state: Res<State<SessionState>>,
    progress: Res<LifecycleProgress>,
    gaze_capture: Option<Res<GazeCaptureState>>,
    sidecar: Option<Res<ActiveSidecarState>>,
    reality: Option<Res<UnreliableRealityState>>,
    fractionation: Option<Res<FractionationState>>,
    cognitive_overload: Option<Res<CognitiveOverloadState>>,
    mut phantom_latches: Option<MessageReader<PhantomLatchEvent>>,
    mut frac_drops: Option<MessageReader<FractionationDropEvent>>,
    mut anim_state: ResMut<ChamberAnimationState>,
    mut ambience: Option<ResMut<ChamberAmbienceConfig>>,
    mut sfx_writer: Option<MessageWriter<ChamberSfxEvent>>,
) {
    let current = *state.get();
    let gaze_attenuation = gaze_capture
        .as_deref()
        .map(|g| g.ambient_attenuation.clamp(0.35, 1.0))
        .unwrap_or(1.0);
    let reality_active = reality.as_deref().is_some_and(|r| r.active);

    if let Some(cfg) = ambience.as_deref_mut() {
        cfg.session_ambience_active = matches!(
            current,
            SessionState::LockInSequence
                | SessionState::ConditioningActive
                | SessionState::AwakeningSequence
                | SessionState::SleepFadeOut
        );
        cfg.whisper_echo_enabled = current == SessionState::ConditioningActive
            && progress.luminance_scale > 0.25
            && reality_active;
        cfg.cognitive_overload_level =
            if current == SessionState::ConditioningActive && progress.luminance_scale >= 0.85 {
                cognitive_overload
                    .as_deref()
                    .filter(|c| c.active)
                    .map(|c| c.audio_dual_tap_level)
                    .unwrap_or(0)
            } else {
                0
            };
        if current == SessionState::ConditioningActive
            && let Some(hum) = sidecar.as_deref().and_then(|s| s.clamped_ambient_hum_gain)
        {
            cfg.hum_gain = hum.clamp(0.0, 0.50);
        }
        let base_scale = match current {
            SessionState::AwakeningSequence => (1.0 - progress.awakening_progress).clamp(0.0, 1.0),
            SessionState::SleepFadeOut => progress.luminance_scale.clamp(0.0, 1.0),
            _ => progress.luminance_scale.clamp(0.0, 1.0),
        };
        let frac_presence = fractionation
            .as_deref()
            .filter(|f| f.active)
            .map(|f| f.audio_presence_mul.clamp(0.45, 1.25))
            .unwrap_or(1.0);
        cfg.session_gain_scale = (base_scale * gaze_attenuation * frac_presence).clamp(0.0, 1.0);
    }

    // Emit warm sub-bass dive on Fractionation Drops (FEAT-34, suppressed in SleepFade).
    if let Some(reader) = frac_drops.as_mut() {
        for _ in reader.read() {
            if current == SessionState::ConditioningActive
                && progress.luminance_scale >= 0.85
                && let Some(writer) = sfx_writer.as_mut()
            {
                writer.write(ChamberSfxEvent::new(ChamberSfxKind::FractionationDrop));
            }
        }
    }

    // Emit quiet (-14 dB) spatial phantom latch clicks strictly during deep non-sleep conditioning.
    if let Some(reader) = phantom_latches.as_mut() {
        for ev in reader.read() {
            if current == SessionState::ConditioningActive
                && progress.luminance_scale > 0.25
                && reality_active
                && let Some(writer) = sfx_writer.as_mut()
            {
                writer.write(ChamberSfxEvent::new(ChamberSfxKind::PhantomLatchClick {
                    pan: ev.pan,
                }));
            }
        }
    }

    if let Some(writer) = sfx_writer.as_mut() {
        const LATCH_PANS: [f32; 4] = [-0.55, 0.55, -0.35, 0.35];
        match current {
            SessionState::LockInSequence => {
                let p = progress.lock_in_progress;
                for i in 0..4usize {
                    let threshold = 0.12 + (i as f32) * 0.14;
                    if p >= threshold && !anim_state.lock_latches_fired[i] {
                        anim_state.lock_latches_fired[i] = true;
                        writer.write(ChamberSfxEvent::new(ChamberSfxKind::HydraulicLatch {
                            pan: LATCH_PANS[i],
                        }));
                    }
                }
                if p >= 0.38 && !anim_state.lock_visor_servo_fired {
                    anim_state.lock_visor_servo_fired = true;
                    writer.write(ChamberSfxEvent::new(ChamberSfxKind::VisorServo));
                }
            }
            SessionState::AwakeningSequence => {
                let a = progress.awakening_progress;
                for i in 0..4usize {
                    let rev = 3 - i;
                    let threshold = 0.05 + (i as f32) * 0.11;
                    if a >= threshold && !anim_state.unlock_latches_fired[rev] {
                        anim_state.unlock_latches_fired[rev] = true;
                        writer.write(ChamberSfxEvent::new(ChamberSfxKind::HydraulicRelease {
                            pan: LATCH_PANS[rev],
                        }));
                    }
                }
                if a >= 0.35 && !anim_state.unlock_visor_servo_fired {
                    anim_state.unlock_visor_servo_fired = true;
                    writer.write(ChamberSfxEvent::new(ChamberSfxKind::VisorServo));
                }
            }
            _ => {}
        }
    }
}

/// Synchronizes FEAT-45/FEAT-52 look-away primary voice muffling (`18 kHz -> 450/260 Hz`),
/// comfort-starvation ducking (`-12 dB`), and directional friction / harsh aversion bus intensity,
/// always resetting cleanly on Pause, SleepFade, Awakening, EmergencyEject, and IntakeLobby.
pub fn sync_gaze_punishment_audio(
    state: Res<State<SessionState>>,
    safety: Res<SafetyConfig>,
    progress: Option<Res<LifecycleProgress>>,
    gaze_punishment: Option<Res<GazePunishmentState>>,
    mut ambience: Option<ResMut<ChamberAmbienceConfig>>,
    aux_bus: Option<Res<AudioAuxBusHandle>>,
) {
    let lum_ok = progress
        .as_deref()
        .map(|p| p.luminance_scale >= SLEEP_FADE_SUPPRESS_LUMINANCE)
        .unwrap_or(true);
    let active = *state.get() == SessionState::ConditioningActive
        && !safety.emergency_triggered
        && lum_ok
        && gaze_punishment.as_deref().is_some_and(|g| g.active);

    let (cutoff_hz, friction_level, friction_pan, harsh_aversion, comfort_duck) =
        if active && let Some(gp) = gaze_punishment.as_deref() {
            (
                gp.muffle_cutoff_hz,
                gp.friction_level,
                gp.directional_pan,
                gp.harsh_aversion_active,
                gp.comfort_duck_gain,
            )
        } else {
            (
                comply_director::GAZE_PUNISHMENT_MUFFLE_OPEN_HZ,
                0.0,
                0.0,
                false,
                1.0,
            )
        };

    if let Some(cfg) = ambience.as_deref_mut() {
        cfg.gaze_friction_level = friction_level;
        cfg.gaze_friction_pan = friction_pan;
        cfg.gaze_harsh_aversion = harsh_aversion;
        cfg.gaze_comfort_duck_gain = comfort_duck;
    }
    if let Some(bus) = aux_bus {
        bus.0.set_muffle_cutoff_hz(cutoff_hz);
        bus.0.set_comfort_duck_gain(comfort_duck);
    }
}

/// Animates Clinical Chamber restraints, descending/retracting `ConditioningVisorRig`,
/// 180°/360° dome wall retraction, lighting fades, and OLED black SleepFade low-power idle.
#[allow(clippy::too_many_arguments)]
pub fn animate_clinical_chamber(
    time: Option<Res<Time>>,
    state: Res<State<SessionState>>,
    progress: Res<LifecycleProgress>,
    calibration: Option<Res<PostureCalibration>>,
    media_session: Option<Res<MediaSessionHandle>>,
    video_projection: Option<Res<VideoProjectionConfig>>,
    visualizer_config: Option<Res<VisualizerConfig>>,
    telemetry: Option<Res<AudioTelemetry>>,
    mut border_colors: Option<ResMut<VideoBorderColorState>>,
    mut clear_color: Option<ResMut<ClearColor>>,
    mut anim_state: ResMut<ChamberAnimationState>,
    mut walls: Query<
        (&ChamberWallSegment, &mut Transform),
        bevy::ecs::query::Without<RestraintPart>,
    >,
    mut restraints: Query<
        (&RestraintPart, &mut Transform),
        (
            bevy::ecs::query::Without<ChamberWallSegment>,
            bevy::ecs::query::Without<ConditioningVisorRig>,
        ),
    >,
    mut visors: Query<
        (&ConditioningVisorRig, &mut Transform),
        (
            bevy::ecs::query::Without<ChamberWallSegment>,
            bevy::ecs::query::Without<RestraintPart>,
        ),
    >,
    mut key_lights: Query<(&ChamberKeyLight, &mut DirectionalLight)>,
    mut chamber_visibility: Query<
        &mut Visibility,
        (
            With<ChamberEntity>,
            bevy::ecs::query::Without<EntrainmentHeadsetRig>,
            bevy::ecs::query::Without<ElasticWristCuff>,
            bevy::ecs::query::Without<ElasticRestraintTether>,
        ),
    >,
) {
    let dt = time
        .map(|t| t.delta_secs())
        .unwrap_or(1.0 / 60.0)
        .clamp(0.0, 0.1);
    let current = *state.get();

    // 1. SleepFadeOut low-power idle: hide chamber geometry once OLED black is reached.
    let hide_for_sleep_idle =
        current == SessionState::SleepFadeOut && progress.sleep_low_power_idle;
    for mut vis in &mut chamber_visibility {
        let desired = if hide_for_sleep_idle {
            Visibility::Hidden
        } else {
            Visibility::Inherited
        };
        if *vis != desired {
            *vis = desired;
        }
    }

    // 2. Compute restraint latch factor (`0.0 = open`, `1.0 = closed`) & visor descent factor (`0.0 = up`, `1.0 = lowered`).
    let (restraint_phase, visor_t) = match current {
        SessionState::LockInSequence => {
            let p = progress.lock_in_progress;
            (p, smoothstep(0.38, 0.95, p))
        }
        SessionState::ConditioningActive
        | SessionState::PausedSafeOverlay
        | SessionState::SleepFadeOut => (1.0, 1.0),
        SessionState::AwakeningSequence => {
            let a = progress.awakening_progress;
            (1.0 - a, 1.0 - smoothstep(0.35, 0.90, a))
        }
        _ => (0.0, 0.0),
    };

    // Animate sequential mechanical restraint latches (staggered by `sequence_order`).
    for (part, mut tf) in &mut restraints {
        let slot = (part.sequence_order as f32) * 0.14;
        let local_t = match current {
            SessionState::LockInSequence => smoothstep(0.10 + slot, 0.34 + slot, restraint_phase),
            SessionState::AwakeningSequence => {
                // Unlock in reverse order (3 -> 2 -> 1 -> 0)
                let rev_slot = (3u8.saturating_sub(part.sequence_order) as f32) * 0.11;
                1.0 - smoothstep(
                    0.05 + rev_slot,
                    0.28 + rev_slot,
                    progress.awakening_progress,
                )
            }
            _ => restraint_phase,
        };
        tf.translation = part.open_pos.lerp(part.closed_pos, local_t);
        tf.rotation = part.open_rot.slerp(part.closed_rot, local_t);
    }

    // Animate overhead ConditioningVisorRig descending smoothly to `PostureCalibration.visor_distance_m`.
    let visor_dist = calibration
        .map(|c| c.visor_distance_m)
        .unwrap_or(2.1)
        .clamp(MIN_FOCAL_CONVERGENCE_M, MAX_FOCAL_CONVERGENCE_M);
    for (rig, mut tf) in &mut visors {
        tf.translation.x = DEFAULT_WORLD_EYE_ORIGIN.x;
        tf.translation.y = rig.retracted_y + (rig.lowered_y - rig.retracted_y) * visor_t;
        tf.translation.z = DEFAULT_WORLD_EYE_ORIGIN.z - visor_dist;
    }

    // 3. Smoothly retract chamber walls & ribs during 180°/360° VR dome video playback.
    let should_retract_walls = current == SessionState::ConditioningActive
        && media_session.as_ref().is_some_and(|m| m.kind.is_video())
        && video_projection
            .as_ref()
            .is_some_and(|vp| vp.spec.projection.is_dome());
    let target_retract = if should_retract_walls { 1.0 } else { 0.0 };
    let retract_rate = 1.2; // ~0.85s smooth wall retraction
    if anim_state.wall_retract_t < target_retract {
        anim_state.wall_retract_t = (anim_state.wall_retract_t + dt * retract_rate).min(1.0);
    } else if anim_state.wall_retract_t > target_retract {
        anim_state.wall_retract_t = (anim_state.wall_retract_t - dt * retract_rate).max(0.0);
    }
    let wall_ease = smoothstep(0.0, 1.0, anim_state.wall_retract_t);
    for (seg, mut tf) in &mut walls {
        if seg.retract_when_dome {
            tf.translation = seg.closed_pos.lerp(seg.retracted_pos, wall_ease);
        }
    }

    // 4. Drive audio-reactive rib tinting when playing audio-only media inside the chamber.
    let is_video = media_session.as_ref().is_some_and(|m| m.kind.is_video());
    if !is_video && let Some(border) = border_colors.as_deref_mut() {
        let vis = visualizer_config.as_deref().copied().unwrap_or_default();
        let audio = telemetry.as_deref().copied().unwrap_or_default();
        let lum = progress.luminance_scale.clamp(0.0, 1.0);
        let energy = (0.28 + audio.sub_bass * 0.42 + audio.vocal_energy * 0.30).clamp(0.0, 1.0);
        let pan = audio.stereo_pan.clamp(-1.0, 1.0);

        for zone in BorderLightZone::ALL {
            let side_bias = match zone {
                BorderLightZone::LeftCenter
                | BorderLightZone::TopLeft
                | BorderLightZone::BottomLeft => (1.0 - pan * 0.45).clamp(0.35, 1.35),
                BorderLightZone::RightCenter
                | BorderLightZone::TopRight
                | BorderLightZone::BottomRight => (1.0 + pan * 0.45).clamp(0.35, 1.35),
                _ => 1.0,
            };
            let base = if matches!(
                zone,
                BorderLightZone::TopCenter | BorderLightZone::BottomCenter
            ) {
                vis.primary_color
            } else {
                vis.accent_color
            };
            let scale = energy * side_bias * lum * 0.55;
            border.target_zones[zone.index()] = LinearRgba::new(
                (base.red * scale).clamp(0.0, 1.0),
                (base.green * scale).clamp(0.0, 1.0),
                (base.blue * scale).clamp(0.0, 1.0),
                1.0,
            );
        }
        border.active = lum > 0.001;
    }

    // 5. Coordinate ClearColor & overhead key light across Lock-In, Conditioning, Awakening, and SleepFade.
    let lum = progress.luminance_scale.clamp(0.0, 1.0);
    if let Some(clear) = clear_color.as_deref_mut() {
        clear.0 = match current {
            SessionState::LockInSequence => lerp_color(
                Color::srgb(0.11, 0.13, 0.16),
                CONDITIONING_CLEAR_COLOR,
                progress.lock_in_progress,
            ),
            SessionState::ConditioningActive | SessionState::PausedSafeOverlay => {
                lerp_color(Color::BLACK, CONDITIONING_CLEAR_COLOR, lum)
            }
            SessionState::AwakeningSequence => lerp_color(
                CONDITIONING_CLEAR_COLOR,
                AFTERCARE_CLEAR_COLOR,
                progress.awakening_progress,
            ),
            SessionState::SleepFadeOut => lerp_color(Color::BLACK, CONDITIONING_CLEAR_COLOR, lum),
            _ => clear.0,
        };
    }

    for (cfg, mut light) in &mut key_lights {
        match current {
            SessionState::LockInSequence => {
                let t = progress.lock_in_progress;
                light.illuminance = 4_200.0 + (cfg.conditioning_illuminance - 4_200.0) * t;
                light.color = lerp_color(Color::srgb(0.86, 0.90, 0.96), cfg.base_color, t);
            }
            SessionState::ConditioningActive | SessionState::PausedSafeOverlay => {
                light.illuminance = cfg.conditioning_illuminance * lum;
                light.color = cfg.base_color;
            }
            SessionState::AwakeningSequence => {
                let a = progress.awakening_progress;
                light.illuminance = cfg.conditioning_illuminance
                    + (cfg.awakening_illuminance - cfg.conditioning_illuminance) * a;
                light.color = lerp_color(cfg.base_color, Color::srgb(1.0, 0.95, 0.86), a);
            }
            SessionState::SleepFadeOut => {
                light.illuminance = cfg.conditioning_illuminance * lum;
            }
            _ => {}
        }
    }
}

/// Applies opt-in gaze-gated sub-perceptual peripheral prop creep (`<= 0.24m`, `<= 0.00075 m/s`)
/// and slow multi-minute ambient hue drift (`< 0.02 / sec`) strictly during `ConditioningActive`
/// when `UnreliableRealityMode != Off` (`FEAT-30`). Zero camera movement; resets cleanly on
/// dome video retraction, Awakening, Pause, or Emergency Eject.
#[allow(clippy::too_many_arguments)]
pub fn apply_unreliable_spatial_creep_and_hue_drift(
    time: Option<Res<Time>>,
    state: Res<State<SessionState>>,
    safety: Option<Res<SafetyConfig>>,
    defaults: Option<Res<SessionDefaults>>,
    progress: Res<LifecycleProgress>,
    conditioning: Option<Res<ConditioningState>>,
    gaze: Option<Res<GazeCaptureState>>,
    reality: Option<Res<UnreliableRealityState>>,
    mut anim_state: ResMut<ChamberAnimationState>,
    mut border_colors: Option<ResMut<VideoBorderColorState>>,
    mut walls: Query<(&ChamberWallSegment, &mut Transform)>,
) {
    let dt = time
        .map(|t| t.delta_secs())
        .unwrap_or(1.0 / 60.0)
        .clamp(0.0, 0.25);
    let current = *state.get();
    let emergency = safety.as_deref().is_some_and(|s| s.emergency_triggered);
    let reality_active = !emergency && reality.as_deref().is_some_and(|r| r.active);

    if emergency {
        anim_state.spatial_creep_m = 0.0;
        anim_state.hue_drift_t = 0.0;
        for (seg, mut tf) in &mut walls {
            if seg.retract_when_dome {
                tf.translation = seg.closed_pos;
            }
        }
        return;
    }

    // 1. Gaze-gated sub-perceptual spatial creep (pauses off-center; restores on dome/Awakening/Pause).
    let dome_active = anim_state.wall_retract_t >= 0.01;
    let gaze_centered = gaze
        .as_deref()
        .map(|g| g.zone == GazeZone::Deadzone)
        .unwrap_or(true);

    if current == SessionState::ConditioningActive && reality_active && !dome_active {
        if gaze_centered {
            anim_state.spatial_creep_m = (anim_state.spatial_creep_m
                + SPATIAL_CREEP_SPEED_M_S * dt)
                .min(MAX_SPATIAL_CREEP_M);
        }
    } else {
        anim_state.spatial_creep_m = (anim_state.spatial_creep_m - 0.45 * dt).max(0.0);
    }

    let creep = anim_state.spatial_creep_m;
    if !dome_active && creep > 1e-6 {
        for (seg, mut tf) in &mut walls {
            if !seg.retract_when_dome {
                continue;
            }
            let offset = if seg.closed_pos.x.abs() > 0.25 {
                Vec3::new(-seg.closed_pos.x.signum() * creep, 0.0, creep * 0.45)
            } else {
                Vec3::new(0.0, 0.0, creep * 0.50)
            };
            tf.translation = seg.closed_pos + offset;
        }
    }

    // 2. Slow multi-minute ambient hue drift (< 0.02/sec, strictly bounded <= 25% mood tint).
    let depth = conditioning
        .as_deref()
        .map(|c| c.shader_depth.clamp(0.0, 1.0))
        .unwrap_or(0.0);
    let target_hue = if current == SessionState::ConditioningActive && reality_active {
        (depth * MAX_HUE_DRIFT_BLEND).clamp(0.0, MAX_HUE_DRIFT_BLEND)
    } else {
        0.0
    };
    let max_step = HUE_DRIFT_RATE_PER_SEC * dt;
    if anim_state.hue_drift_t < target_hue {
        anim_state.hue_drift_t = (anim_state.hue_drift_t + max_step).min(target_hue);
    } else if anim_state.hue_drift_t > target_hue {
        anim_state.hue_drift_t = (anim_state.hue_drift_t - max_step * 4.0).max(target_hue);
    }

    if anim_state.hue_drift_t > 1e-4
        && let Some(border) = border_colors.as_deref_mut()
    {
        let env_id = defaults
            .as_deref()
            .map(|d| d.environment.as_str())
            .unwrap_or("clinical_chamber");
        let mood = match env_id {
            ENV_DOLLHOUSE_SALON => LinearRgba::new(0.95, 0.28, 0.72, 1.0),
            ENV_DRONE_HIVE => LinearRgba::new(0.04, 0.90, 0.66, 1.0),
            _ => LinearRgba::new(0.72, 0.30, 0.88, 1.0),
        };
        let lum = progress.luminance_scale.clamp(0.0, 1.0);
        let k = anim_state.hue_drift_t.clamp(0.0, MAX_HUE_DRIFT_BLEND);
        for zone in &mut border.target_zones {
            zone.red = (zone.red + (mood.red * lum * 0.50 - zone.red) * k).clamp(0.0, 1.0);
            zone.green = (zone.green + (mood.green * lum * 0.50 - zone.green) * k).clamp(0.0, 1.0);
            zone.blue = (zone.blue + (mood.blue * lum * 0.50 - zone.blue) * k).clamp(0.0, 1.0);
        }
    }
}

/// Modulates Clinical Chamber lighting warmth, sidecar visor focal depth, and gentle
/// breathing-pacer glow from [`ConditioningState`] and [`ActiveSidecarState`] during
/// `SessionState::ConditioningActive`.
#[allow(clippy::too_many_arguments)]
pub fn apply_chamber_pacing_lighting(
    state: Res<State<SessionState>>,
    progress: Res<LifecycleProgress>,
    calibration: Option<Res<PostureCalibration>>,
    conditioning: Option<Res<ConditioningState>>,
    resistance: Option<Res<ActiveResistanceState>>,
    sidecar: Option<Res<ActiveSidecarState>>,
    fractionation: Option<Res<FractionationState>>,
    media_session: Option<Res<MediaSessionHandle>>,
    mut border_colors: Option<ResMut<VideoBorderColorState>>,
    mut key_lights: Query<(&ChamberKeyLight, &mut DirectionalLight)>,
    mut visors: Query<&mut Transform, With<ConditioningVisorRig>>,
) {
    if *state.get() != SessionState::ConditioningActive {
        return;
    }

    // Apply safety-clamped sidecar visor distance + Fractionation focal pull (`FEAT-34`).
    let frac_pull = fractionation
        .as_deref()
        .filter(|f| f.active)
        .map(|f| f.focal_pull_offset_m)
        .unwrap_or(0.0);
    let sidecar_dist = sidecar.as_deref().and_then(|s| s.clamped_visor_distance_m);
    if sidecar_dist.is_some() || frac_pull.abs() > 1e-4 {
        let base_dist = sidecar_dist.unwrap_or_else(|| {
            calibration
                .as_deref()
                .map(|c| c.visor_distance_m)
                .unwrap_or(2.1)
        });
        let clamped_dist =
            (base_dist + frac_pull).clamp(MIN_FOCAL_CONVERGENCE_M, MAX_FOCAL_CONVERGENCE_M);
        for mut tf in &mut visors {
            tf.translation.z = DEFAULT_WORLD_EYE_ORIGIN.z - clamped_dist;
        }
    }

    let Some(pacing) = conditioning.as_deref() else {
        return;
    };

    let lum = progress.luminance_scale.clamp(0.0, 1.0);
    let breath = 0.86 + 0.14 * pacing.breathing_pacer_value.clamp(0.0, 1.0);
    let warmth = pacing.lighting_warmth.clamp(0.0, 1.0);
    let surge = resistance
        .as_deref()
        .map(|r| r.surge_intensity.clamp(0.0, 1.0))
        .unwrap_or(0.0);

    // Smooth palette across macro-phases: cool clinical cyan -> deep indigo -> warm gold,
    // optionally tinted by sidecar primary color and Active Resistance warning accent.
    let cool = Color::srgb(0.62, 0.80, 0.96);
    let deep = Color::srgb(0.56, 0.44, 0.88);
    let warm = Color::srgb(1.0, 0.86, 0.64);
    let mut base_tinted = if warmth < 0.5 {
        lerp_color(cool, deep, warmth * 2.0)
    } else {
        lerp_color(deep, warm, (warmth - 0.5) * 2.0)
    };
    if let Some(sc_rgb) = sidecar.as_deref().and_then(|s| s.primary_color) {
        base_tinted = lerp_color(
            base_tinted,
            Color::srgb(sc_rgb[0], sc_rgb[1], sc_rgb[2]),
            0.45,
        );
    }
    let tinted = lerp_color(base_tinted, Color::srgb(0.95, 0.28, 0.20), surge * 0.55);

    let frac_lift = fractionation
        .as_deref()
        .filter(|f| f.active)
        .map(|f| f.lighting_lift.clamp(0.0, 0.50))
        .unwrap_or(0.0);
    for (cfg, mut light) in &mut key_lights {
        light.color = tinted;
        light.illuminance =
            cfg.conditioning_illuminance * lum * breath * (1.0 + 0.25 * surge + frac_lift * 2.2);
    }

    // Gently breathe chamber rib strips in audio-only sessions (video mode preserves edge-color accuracy).
    let is_video = media_session.as_ref().is_some_and(|m| m.kind.is_video());
    if !is_video && let Some(border) = border_colors.as_deref_mut() {
        for zone in &mut border.target_zones {
            zone.red = (zone.red * breath + 0.40 * surge * lum).clamp(0.0, 1.0);
            zone.green = (zone.green * breath * (1.0 - 0.35 * surge)).clamp(0.0, 1.0);
            zone.blue = (zone.blue * breath * (1.0 - 0.45 * surge)).clamp(0.0, 1.0);
        }
    }
}

/// Computes total triangle count across all spawned `ChamberEntity` meshes for PCVR budget checks.
pub fn compute_chamber_triangle_count(
    meshes: &Assets<Mesh>,
    query: &Query<&Mesh3d, With<ChamberEntity>>,
) -> usize {
    let mut total = 0usize;
    for mesh3d in query {
        if let Some(mesh) = meshes.get(&mesh3d.0) {
            if let Some(indices) = mesh.indices() {
                total += indices.len() / 3;
            } else {
                total += mesh.count_vertices() / 3;
            }
        }
    }
    total
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::app::{App, Update};
    use bevy::state::app::{AppExtStates, StatesPlugin};
    use bevy::time::{TimePlugin, TimeUpdateStrategy};
    use std::time::Duration;

    #[test]
    fn spatial_creep_respects_velocity_and_distance_caps_pauses_off_gaze_and_resets_on_emergency() {
        let mut app = App::new();
        app.insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_millis(
            250,
        )))
        .init_resource::<SafetyConfig>()
        .init_resource::<SessionDefaults>()
        .init_resource::<LifecycleProgress>()
        .init_resource::<ConditioningState>()
        .init_resource::<GazeCaptureState>()
        .init_resource::<UnreliableRealityState>()
        .init_resource::<ChamberAnimationState>()
        .init_resource::<VideoBorderColorState>()
        .add_plugins((TimePlugin, StatesPlugin))
        .init_state::<SessionState>()
        .add_systems(Update, apply_unreliable_spatial_creep_and_hue_drift);

        let closed_pos = Vec3::new(-2.0, 1.4, -2.3);
        let wall_e = app
            .world_mut()
            .spawn((
                ChamberEntity,
                ChamberWallSegment {
                    closed_pos,
                    retracted_pos: closed_pos + Vec3::new(-3.5, 0.0, -3.0),
                    retract_when_dome: true,
                },
                Transform::from_translation(closed_pos),
            ))
            .id();

        app.world_mut()
            .resource_mut::<bevy::state::state::NextState<SessionState>>()
            .set(SessionState::ConditioningActive);
        app.world_mut()
            .resource_mut::<UnreliableRealityState>()
            .active = true;
        app.world_mut()
            .resource_mut::<ConditioningState>()
            .shader_depth = 0.85;
        app.update();
        app.update();

        // Advance 40s (160 ticks * 0.25s) with centered gaze -> creep advances strictly <= 0.001 m/s.
        let before = app
            .world()
            .resource::<ChamberAnimationState>()
            .spatial_creep_m;
        for _ in 0..160 {
            app.update();
        }
        let after_40s = app
            .world()
            .resource::<ChamberAnimationState>()
            .spatial_creep_m;
        assert!(after_40s > before + 0.02);
        assert!(
            (after_40s - before) / 40.0 <= 0.001,
            "spatial creep velocity exceeded 0.001 m/s cap"
        );
        let wall_x = app
            .world()
            .entity(wall_e)
            .get::<Transform>()
            .unwrap()
            .translation
            .x;
        assert!(
            wall_x > closed_pos.x,
            "left prop should creep inward toward +X"
        );

        // Glance away -> spatial creep MUST pause completely (zero drift while looking sideways).
        app.world_mut().resource_mut::<GazeCaptureState>().zone = GazeZone::LookAway;
        for _ in 0..40 {
            app.update();
        }
        let after_look_away = app
            .world()
            .resource::<ChamberAnimationState>()
            .spatial_creep_m;
        assert!(
            (after_look_away - after_40s).abs() < 1e-6,
            "spatial creep must pause while gaze is off-center"
        );

        // Long centered session -> creep MUST never exceed 0.25m cap.
        app.world_mut().resource_mut::<GazeCaptureState>().zone = GazeZone::Deadzone;
        for _ in 0..2000 {
            app.update();
        }
        let max_creep = app
            .world()
            .resource::<ChamberAnimationState>()
            .spatial_creep_m;
        assert!(
            max_creep <= 0.25,
            "spatial creep exceeded 0.25m cap: {max_creep}"
        );

        // Emergency Eject -> immediate snap back to 0.0 and original wall position!
        app.world_mut()
            .resource_mut::<SafetyConfig>()
            .emergency_triggered = true;
        app.update();
        assert_eq!(
            app.world()
                .resource::<ChamberAnimationState>()
                .spatial_creep_m,
            0.0
        );
        assert_eq!(
            app.world()
                .entity(wall_e)
                .get::<Transform>()
                .unwrap()
                .translation,
            closed_pos
        );
    }
}
