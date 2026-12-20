use std::f32::consts::{FRAC_PI_2, PI, TAU};

use bevy::asset::{Assets, Handle, RenderAssetUsages};
use bevy::camera::visibility::Visibility;
use bevy::color::{Color, LinearRgba};
use bevy::ecs::component::Component;
use bevy::ecs::hierarchy::ChildOf;
use bevy::ecs::query::Without;
use bevy::ecs::resource::Resource;
use bevy::ecs::system::{Commands, Query, Res, ResMut};
use bevy::light::{DirectionalLight, PointLight};
use bevy::math::primitives::{Cylinder, Plane3d, Sphere, Torus};
use bevy::math::{Quat, Vec3, Vec4};
use bevy::mesh::{Indices, Mesh, Mesh3d, MeshBuilder, Meshable, PrimitiveTopology};
use bevy::pbr::{MeshMaterial3d, StandardMaterial};
use bevy::time::Time;
use bevy::transform::components::Transform;
use comply_director::{
    ActiveSidecarState, BUILTIN_ENVIRONMENTS, ConditioningState, ENV_CLINICAL_CHAMBER,
    ENV_DOLLHOUSE_SALON, ENV_DRONE_HIVE, ENV_KENNEL_CAGE, ENV_MASSAGE_PARLOR, ENV_MEDICAL_SUITE,
    ENV_PADDED_CELL, EnvironmentDescriptor, FractionationState, LifecycleProgress, SessionState,
    UnreliableRealityState, resolve_environment_descriptor,
};
use comply_dsp::AudioTelemetry;
use comply_media::{BORDER_LIGHT_ZONE_COUNT, BorderLightZone, MediaClock, PlaybackState};
use comply_safety::SafetyConfig;
use comply_xr::DEFAULT_WORLD_EYE_ORIGIN;
use tracing::info;

use crate::chamber::{
    ChamberEntity, ChamberKeyLight, ChamberWallSegment, spawn_clinical_chamber_geometry,
};
use crate::mesh_kit::{build_beveled_cuboid, build_knurled_collar, merge_meshes};
use crate::procedural_materials::{ProceduralSurfaceTextures, RestraintTheme};
use crate::restraint_models::{
    ArmrestLayout, spawn_detailed_conditioning_chair, spawn_detailed_restraints,
    spawn_detailed_visor_gantry,
};
use crate::video_projection::ReactiveChamberLight;
use crate::visualizer::{
    CrtOscilloscopeMaterial, CrtOscilloscopeUniform, MAX_FOCAL_CONVERGENCE_M,
    MIN_FOCAL_CONVERGENCE_M, VisualizerConfig, pack_waveform_lr,
};

/// Context passed into [`EnvironmentFactory::spawn`] to build a chamber scene cleanly.
pub struct EnvironmentSpawnContext<'a, 'w, 's> {
    pub commands: &'a mut Commands<'w, 's>,
    pub meshes: &'a mut Assets<Mesh>,
    pub materials: &'a mut Assets<StandardMaterial>,
    pub crt_materials: Option<&'a mut Assets<CrtOscilloscopeMaterial>>,
    pub procedural_textures: Option<&'a ProceduralSurfaceTextures>,
    pub visor_distance_m: f32,
    pub armrest_layout: ArmrestLayout,
}

/// Extensible factory trait for selectable conditioning chamber environments.
pub trait EnvironmentFactory: Send + Sync + 'static {
    fn descriptor(&self) -> EnvironmentDescriptor;
    fn spawn(&self, ctx: &mut EnvironmentSpawnContext<'_, '_, '_>);
}

/// Registry holding all built-in and plugin-registered conditioning environments.
#[derive(Resource)]
pub struct EnvironmentRegistry {
    factories: Vec<Box<dyn EnvironmentFactory>>,
}

impl Default for EnvironmentRegistry {
    fn default() -> Self {
        Self::with_builtin_environments()
    }
}

impl EnvironmentRegistry {
    pub fn empty() -> Self {
        Self {
            factories: Vec::new(),
        }
    }

    pub fn with_builtin_environments() -> Self {
        let mut reg = Self::empty();
        reg.register(ClinicalChamberEnvironment);
        reg.register(RetroCrtLabEnvironment);
        reg.register(MonolithVoidEnvironment);
        reg.register(DollhouseSalonEnvironment);
        reg.register(DroneHiveEnvironment);
        reg.register(MedicalSuiteEnvironment);
        reg.register(PaddedCellEnvironment);
        reg.register(KennelCageEnvironment);
        reg.register(MassageParlorEnvironment);
        reg
    }

    /// Registers a new [`EnvironmentFactory`] (replacing any existing entry with the same ID).
    pub fn register(&mut self, factory: impl EnvironmentFactory) {
        let id = factory.descriptor().id;
        if let Some(pos) = self.factories.iter().position(|f| f.descriptor().id == id) {
            self.factories[pos] = Box::new(factory);
        } else {
            self.factories.push(Box::new(factory));
        }
    }

    pub fn get(&self, id: &str) -> Option<&dyn EnvironmentFactory> {
        self.factories
            .iter()
            .find(|f| f.descriptor().id == id)
            .map(|b| b.as_ref())
    }

    /// Resolves `id` to its registered factory, falling back cleanly to `clinical_chamber` (or index 0).
    pub fn resolve(&self, id: &str) -> Option<&dyn EnvironmentFactory> {
        self.get(id)
            .or_else(|| self.get(ENV_CLINICAL_CHAMBER))
            .or_else(|| self.factories.first().map(|b| b.as_ref()))
    }

    pub fn descriptors(&self) -> Vec<EnvironmentDescriptor> {
        self.factories.iter().map(|f| f.descriptor()).collect()
    }

    pub fn next_environment_id(&self, current: &str) -> &'static str {
        if self.factories.is_empty() {
            return ENV_CLINICAL_CHAMBER;
        }
        let idx = self
            .factories
            .iter()
            .position(|f| f.descriptor().id == current)
            .unwrap_or(0);
        self.factories[(idx + 1) % self.factories.len()]
            .descriptor()
            .id
    }

    pub fn display_name(&self, id: &str) -> &'static str {
        self.get(id)
            .map(|f| f.descriptor().display_name)
            .unwrap_or_else(|| resolve_environment_descriptor(id).display_name)
    }
}

/// Secondary decorative CRT screen inside **Retro-CRT Mind Lab** rendered with `crt_oscilloscope.wgsl`.
#[derive(Component, Debug, Clone)]
pub struct AuxCrtMonitorSurface {
    pub crt_handle: Handle<CrtOscilloscopeMaterial>,
    /// Subtle per-monitor phosphor tint multiplier (e.g., teal, emerald, warm amber).
    pub phosphor_tint: [f32; 3],
    pub phase_offset: f32,
}

/// Spinning reel-to-reel aluminum tape wheel driven by `MediaClock` playback state.
#[derive(Component, Debug, Clone, Copy)]
pub struct TapeReelWheel {
    pub spin_direction: f32,
    pub target_speed_rad_s: f32,
    pub current_speed_rad_s: f32,
}

/// Channel selector for live analog VU meter needles in **Retro-CRT Mind Lab**.
#[derive(Debug, Clone, Copy, Eq, PartialEq, Hash)]
pub enum VuChannel {
    Left,
    Right,
}

/// Pivoting analog VU meter needle driven by live FFT `AudioTelemetry`.
#[derive(Component, Debug, Clone, Copy)]
pub struct AnalogVuNeedle {
    pub channel: VuChannel,
    /// Angle (radians around Z) when signal is silent (`-0.68 rad`, resting left).
    pub rest_angle_rad: f32,
    /// Full-scale clockwise sweep span (`1.36 rad` across the calibrated VU arc).
    pub sweep_span_rad: f32,
    /// Smoothed normalized meter deflection (`0.0..=1.0`).
    pub current_level: f32,
}

/// Gently levitating obsidian monolith in **Monolith Void**.
#[derive(Component, Debug, Clone, Copy)]
pub struct MonolithSlab {
    pub base_y: f32,
    pub float_amp: f32,
}

/// Delicate concentric acoustic ring in **Monolith Void** breathing with audio & pacing.
#[derive(Component, Debug, Clone, Copy)]
pub struct AcousticRing {
    pub index: u8,
    pub base_scale: f32,
    pub spin_rad_s: f32,
}

/// Batched frosted Hollywood vanity globe bulbs in **Dollhouse Salon** softly pulsing with audio.
#[derive(Component, Debug, Clone)]
pub struct VanityGlobeBulb {
    pub side: f32,
    pub material: Handle<StandardMaterial>,
    pub base_emissive: LinearRgba,
}

/// Levitating stylized neon heart sconce in **Dollhouse Salon** gently bobbing with breathing phase.
#[derive(Component, Debug, Clone)]
pub struct DollhouseHeartSconce {
    pub base_y: f32,
    pub phase_offset: f32,
    pub material: Handle<StandardMaterial>,
    pub base_emissive: LinearRgba,
}

/// Recessed glowing hexagonal bulkhead ring in **Drone Assembly Hive** rippling with depth & bass.
#[derive(Component, Debug, Clone)]
pub struct HiveHexCellStrip {
    pub ring_index: u8,
    pub material: Handle<StandardMaterial>,
    pub base_emissive: LinearRgba,
}

/// Articulated overhead calibration arm in **Drone Assembly Hive** pivoting cleanly during Lock-In.
#[derive(Component, Debug, Clone, Copy)]
pub struct DroneCalibrationArm {
    pub open_angle_z: f32,
    pub locked_angle_z: f32,
}

/// Segmented audio & depth-reactive Unit-Sync telemetry bar on flanking pylons in **Drone Assembly Hive**.
#[derive(Component, Debug, Clone)]
pub struct DroneTelemetryBar {
    pub tier_index: u8,
    pub side: f32,
    pub material: Handle<StandardMaterial>,
    pub base_emissive: LinearRgba,
}

/// Flagship Clinical Conditioning Chamber (`clinical_chamber`, `< 80k` tris).
pub struct ClinicalChamberEnvironment;

impl EnvironmentFactory for ClinicalChamberEnvironment {
    fn descriptor(&self) -> EnvironmentDescriptor {
        BUILTIN_ENVIRONMENTS[0]
    }

    fn spawn(&self, ctx: &mut EnvironmentSpawnContext<'_, '_, '_>) {
        spawn_clinical_chamber_geometry(
            ctx.commands,
            ctx.meshes,
            ctx.materials,
            ctx.procedural_textures,
            ctx.visor_distance_m,
            ctx.armrest_layout,
        );
    }
}

/// Retro-CRT Mind Lab (`retro_crt_lab`, `< 45k` tris):
/// stacked curved CRT monitor wall, reel-to-reel tape transport, and live analog VU meters.
pub struct RetroCrtLabEnvironment;

impl EnvironmentFactory for RetroCrtLabEnvironment {
    fn descriptor(&self) -> EnvironmentDescriptor {
        BUILTIN_ENVIRONMENTS[1]
    }

    fn spawn(&self, ctx: &mut EnvironmentSpawnContext<'_, '_, '_>) {
        spawn_retro_crt_lab_geometry(ctx);
    }
}

/// Monolith Void (`monolith_void`, `< 15k` tris):
/// ultra-lightweight obsidian void with floating luminous monolith and delicate acoustic rings.
pub struct MonolithVoidEnvironment;

impl EnvironmentFactory for MonolithVoidEnvironment {
    fn descriptor(&self) -> EnvironmentDescriptor {
        BUILTIN_ENVIRONMENTS[2]
    }

    fn spawn(&self, ctx: &mut EnvironmentSpawnContext<'_, '_, '_>) {
        spawn_monolith_void_geometry(ctx);
    }
}

/// Builds a gently convex curved CRT glass screen mesh facing `+Z` (`8×6` grid = `96` tris).
fn build_curved_crt_glass_mesh(width: f32, height: f32, bulge: f32) -> Mesh {
    let cols = 8u32;
    let rows = 6u32;
    let mut positions = Vec::with_capacity(((cols + 1) * (rows + 1)) as usize);
    let mut normals = Vec::with_capacity(((cols + 1) * (rows + 1)) as usize);
    let mut uvs = Vec::with_capacity(((cols + 1) * (rows + 1)) as usize);

    for r in 0..=rows {
        let v = r as f32 / rows as f32;
        let ny = 1.0 - 2.0 * v; // +1 top -> -1 bottom
        let y = ny * height * 0.5;
        for c in 0..=cols {
            let u = c as f32 / cols as f32;
            let nx = 2.0 * u - 1.0; // -1 left -> +1 right
            let x = nx * width * 0.5;
            let dome = (1.0 - 0.5 * (nx * nx + ny * ny)).max(0.0);
            let z = dome * bulge;
            let normal = Vec3::new(nx * bulge * 1.4, ny * bulge * 1.4, 1.0).normalize();
            positions.push([x, y, z]);
            normals.push(normal.to_array());
            uvs.push([u, v]);
        }
    }

    let stride = cols + 1;
    let mut indices = Vec::with_capacity((cols * rows * 6) as usize);
    for r in 0..rows {
        for c in 0..cols {
            let tl = r * stride + c;
            let tr = tl + 1;
            let bl = (r + 1) * stride + c;
            let br = bl + 1;
            indices.extend_from_slice(&[tl, bl, tr, tr, bl, br]);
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

fn spawn_retro_crt_lab_geometry(ctx: &mut EnvironmentSpawnContext<'_, '_, '_>) {
    let eye = DEFAULT_WORLD_EYE_ORIGIN;
    let visor_dist = ctx
        .visor_distance_m
        .clamp(MIN_FOCAL_CONVERGENCE_M, MAX_FOCAL_CONVERGENCE_M);

    let tex = ctx.procedural_textures;
    let metal_n = tex.map(|t| t.brushed_metal_normal.clone());
    let metal_mr = tex.map(|t| t.brushed_metal_mr.clone());

    let floor_mat = ctx.materials.add(StandardMaterial {
        base_color: Color::srgb(0.055, 0.058, 0.055),
        perceptual_roughness: 0.74,
        metallic: 0.18,
        normal_map_texture: metal_n.clone(),
        ..Default::default()
    });
    let rack_mat = ctx.materials.add(StandardMaterial {
        base_color: Color::srgb(0.11, 0.115, 0.105),
        perceptual_roughness: 0.46,
        metallic: 0.52,
        normal_map_texture: metal_n.clone(),
        metallic_roughness_texture: metal_mr.clone(),
        ..Default::default()
    });
    let casing_mat = ctx.materials.add(StandardMaterial {
        base_color: Color::srgb(0.15, 0.145, 0.13),
        perceptual_roughness: 0.52,
        metallic: 0.28,
        normal_map_texture: metal_n.clone(),
        ..Default::default()
    });
    let bezel_dark_mat = ctx.materials.add(StandardMaterial {
        base_color: Color::srgb(0.055, 0.058, 0.056),
        perceptual_roughness: 0.42,
        metallic: 0.35,
        ..Default::default()
    });
    let aluminum_mat = ctx.materials.add(StandardMaterial {
        base_color: Color::srgb(0.66, 0.69, 0.72),
        perceptual_roughness: 0.22,
        metallic: 0.90,
        normal_map_texture: metal_n.clone(),
        ..Default::default()
    });
    let brass_mat = ctx.materials.add(StandardMaterial {
        base_color: Color::srgb(0.74, 0.58, 0.30),
        perceptual_roughness: 0.24,
        metallic: 0.88,
        normal_map_texture: metal_n,
        ..Default::default()
    });
    let tape_dark_mat = ctx.materials.add(StandardMaterial {
        base_color: Color::srgb(0.08, 0.055, 0.04),
        perceptual_roughness: 0.45,
        metallic: 0.15,
        ..Default::default()
    });
    let vu_face_mat = ctx.materials.add(StandardMaterial {
        base_color: Color::srgb(0.95, 0.80, 0.48),
        emissive: LinearRgba::new(0.45, 0.28, 0.08, 1.0),
        perceptual_roughness: 0.40,
        ..Default::default()
    });
    let vu_needle_mat = ctx.materials.add(StandardMaterial {
        base_color: Color::srgb(0.92, 0.16, 0.10),
        emissive: LinearRgba::new(0.45, 0.06, 0.03, 1.0),
        ..Default::default()
    });
    let fallback_screen_mat = ctx.materials.add(StandardMaterial {
        base_color: Color::srgb(0.05, 0.22, 0.18),
        emissive: LinearRgba::new(0.08, 0.35, 0.28, 1.0),
        ..Default::default()
    });

    // 1. Matte industrial floor deck (retractable for 180/360 VR domes).
    let floor_pos = Vec3::new(0.0, 0.0, -1.2);
    ctx.commands.spawn((
        ChamberEntity,
        ChamberWallSegment {
            closed_pos: floor_pos,
            retracted_pos: floor_pos + Vec3::new(0.0, -5.5, 0.0),
            retract_when_dome: true,
        },
        Mesh3d(ctx.meshes.add(Plane3d::default().mesh().size(12.0, 12.0))),
        MeshMaterial3d(floor_mat),
        Transform::from_translation(floor_pos),
    ));

    // 2. Stacked Curved CRT Monitor Wall (6 chamfered CRT housings with recessed bezels & rear cathode necks).
    // Batch the rear cathode neck + 4 front bezel strips into 1 dark trim mesh per monitor (3 draw calls/CRT).
    let crt_chassis_mesh = ctx
        .meshes
        .add(build_beveled_cuboid(Vec3::new(0.92, 0.70, 0.44), 0.042));
    let crt_dark_trim_mesh = ctx.meshes.add(merge_meshes(&[
        (
            build_beveled_cuboid(Vec3::new(0.56, 0.44, 0.24), 0.038),
            Transform::from_xyz(0.0, 0.0, -0.30),
        ),
        (
            build_beveled_cuboid(Vec3::new(0.86, 0.048, 0.055), 0.010),
            Transform::from_xyz(0.0, -0.305, 0.225),
        ),
        (
            build_beveled_cuboid(Vec3::new(0.86, 0.048, 0.055), 0.010),
            Transform::from_xyz(0.0, 0.305, 0.225),
        ),
        (
            build_beveled_cuboid(Vec3::new(0.048, 0.62, 0.055), 0.010),
            Transform::from_xyz(-0.415, 0.0, 0.225),
        ),
        (
            build_beveled_cuboid(Vec3::new(0.048, 0.62, 0.055), 0.010),
            Transform::from_xyz(0.415, 0.0, 0.225),
        ),
    ]));
    let crt_screen_mesh = ctx
        .meshes
        .add(build_curved_crt_glass_mesh(0.80, 0.58, 0.055));

    // Arranged in a gentle curved amphitheater arc around the focal display (leaving center unobstructed).
    let crt_specs: [(Vec3, f32, [f32; 3], f32); 6] = [
        (Vec3::new(-1.82, 1.05, -2.55), 0.42, [0.15, 0.95, 0.68], 0.0),
        (Vec3::new(-1.82, 1.82, -2.55), 0.42, [0.95, 0.68, 0.18], 1.1),
        (Vec3::new(1.82, 1.05, -2.55), -0.42, [0.15, 0.95, 0.68], 2.2),
        (Vec3::new(1.82, 1.82, -2.55), -0.42, [0.95, 0.68, 0.18], 3.3),
        (Vec3::new(-0.56, 2.38, -2.95), 0.12, [0.18, 0.85, 0.95], 4.4),
        (Vec3::new(0.56, 2.38, -2.95), -0.12, [0.18, 0.85, 0.95], 5.5),
    ];

    for (pos, yaw, tint, phase_offset) in crt_specs {
        let retract_delta = Vec3::new(pos.x.signum() * 3.8, 2.6, -2.5);
        let root = ctx
            .commands
            .spawn((
                ChamberEntity,
                ChamberWallSegment {
                    closed_pos: pos,
                    retracted_pos: pos + retract_delta,
                    retract_when_dome: true,
                },
                Mesh3d(crt_chassis_mesh.clone()),
                MeshMaterial3d(casing_mat.clone()),
                Transform::from_translation(pos).with_rotation(Quat::from_rotation_y(yaw)),
            ))
            .id();

        ctx.commands.spawn((
            ChamberEntity,
            ChildOf(root),
            Mesh3d(crt_dark_trim_mesh.clone()),
            MeshMaterial3d(bezel_dark_mat.clone()),
            Transform::IDENTITY,
        ));

        if let Some(crt_mats) = ctx.crt_materials.as_deref_mut() {
            let crt_handle = crt_mats.add(CrtOscilloscopeMaterial {
                uniform: CrtOscilloscopeUniform {
                    phosphor_color: Vec4::new(tint[0], tint[1], tint[2], 1.0),
                    ..Default::default()
                },
            });
            ctx.commands.spawn((
                ChamberEntity,
                ChildOf(root),
                AuxCrtMonitorSurface {
                    crt_handle: crt_handle.clone(),
                    phosphor_tint: tint,
                    phase_offset,
                },
                Mesh3d(crt_screen_mesh.clone()),
                MeshMaterial3d(crt_handle),
                Transform::from_xyz(0.0, 0.0, 0.225),
            ));
        } else {
            ctx.commands.spawn((
                ChamberEntity,
                ChildOf(root),
                Mesh3d(crt_screen_mesh.clone()),
                MeshMaterial3d(fallback_screen_mat.clone()),
                Transform::from_xyz(0.0, 0.0, 0.225),
            ));
        }
    }

    // 3. Dual Analog Reel-to-Reel Tape Transport Decks (batched static trim/rollers + 2-part reels).
    let deck_body_mesh = ctx
        .meshes
        .add(build_beveled_cuboid(Vec3::new(0.76, 0.96, 0.34), 0.028));
    let deck_face_trim = ctx
        .meshes
        .add(build_beveled_cuboid(Vec3::new(0.68, 0.36, 0.035), 0.008));
    let deck_metal_trim = ctx.meshes.add(merge_meshes(&[
        (
            build_beveled_cuboid(Vec3::new(0.18, 0.095, 0.065), 0.012),
            Transform::from_xyz(0.0, -0.02, 0.185),
        ),
        (
            Cylinder::new(0.022, 0.048).mesh().resolution(14).into(),
            Transform::from_xyz(-0.21, -0.01, 0.188)
                .with_rotation(Quat::from_rotation_x(FRAC_PI_2)),
        ),
        (
            Cylinder::new(0.022, 0.048).mesh().resolution(14).into(),
            Transform::from_xyz(0.21, -0.01, 0.188).with_rotation(Quat::from_rotation_x(FRAC_PI_2)),
        ),
    ]));
    let reel_flange_mesh = ctx
        .meshes
        .add(Cylinder::new(0.145, 0.018).mesh().resolution(20));
    let reel_tape_and_spokes = ctx.meshes.add(merge_meshes(&[
        (
            Cylinder::new(0.095, 0.022).mesh().resolution(16).into(),
            Transform::from_xyz(0.0, 0.0, 0.004).with_rotation(Quat::from_rotation_x(FRAC_PI_2)),
        ),
        (
            build_beveled_cuboid(Vec3::new(0.24, 0.024, 0.022), 0.004),
            Transform::from_xyz(0.0, 0.0, 0.012),
        ),
        (
            build_beveled_cuboid(Vec3::new(0.24, 0.024, 0.022), 0.004),
            Transform::from_xyz(0.0, 0.0, 0.012).with_rotation(Quat::from_rotation_z(PI / 3.0)),
        ),
        (
            build_beveled_cuboid(Vec3::new(0.24, 0.024, 0.022), 0.004),
            Transform::from_xyz(0.0, 0.0, 0.012)
                .with_rotation(Quat::from_rotation_z(2.0 * PI / 3.0)),
        ),
    ]));

    for (side_x, yaw) in [(-1.38_f32, 0.55_f32), (1.38_f32, -0.55_f32)] {
        let deck_pos = Vec3::new(side_x, 0.92, -1.55);
        let deck_root = ctx
            .commands
            .spawn((
                ChamberEntity,
                ChamberWallSegment {
                    closed_pos: deck_pos,
                    retracted_pos: deck_pos + Vec3::new(side_x.signum() * 3.8, -1.2, 0.0),
                    retract_when_dome: true,
                },
                Mesh3d(deck_body_mesh.clone()),
                MeshMaterial3d(rack_mat.clone()),
                Transform::from_translation(deck_pos).with_rotation(Quat::from_rotation_y(yaw)),
            ))
            .id();

        ctx.commands.spawn((
            ChamberEntity,
            ChildOf(deck_root),
            Mesh3d(deck_face_trim.clone()),
            MeshMaterial3d(bezel_dark_mat.clone()),
            Transform::from_xyz(0.0, -0.22, 0.168),
        ));
        ctx.commands.spawn((
            ChamberEntity,
            ChildOf(deck_root),
            Mesh3d(deck_metal_trim.clone()),
            MeshMaterial3d(aluminum_mat.clone()),
            Transform::IDENTITY,
        ));

        for (reel_x, dir) in [(-0.18_f32, 1.0_f32), (0.18_f32, 1.0_f32)] {
            let reel_hub = ctx
                .commands
                .spawn((
                    ChamberEntity,
                    ChildOf(deck_root),
                    TapeReelWheel {
                        spin_direction: dir * side_x.signum().neg_or_pos(),
                        target_speed_rad_s: 1.85,
                        current_speed_rad_s: 0.0,
                    },
                    Transform::from_xyz(reel_x, 0.22, 0.185),
                    Visibility::Inherited,
                ))
                .id();

            ctx.commands.spawn((
                ChamberEntity,
                ChildOf(reel_hub),
                Mesh3d(reel_flange_mesh.clone()),
                MeshMaterial3d(aluminum_mat.clone()),
                Transform::from_rotation(Quat::from_rotation_x(FRAC_PI_2)),
            ));
            ctx.commands.spawn((
                ChamberEntity,
                ChildOf(reel_hub),
                Mesh3d(reel_tape_and_spokes.clone()),
                MeshMaterial3d(tape_dark_mat.clone()),
                Transform::IDENTITY,
            ));
        }
    }

    // 4. Live FFT Analog VU Meter Console (batched bezels, faces & knurled brass knobs + 2 pivoting needles).
    let vu_console_pos = Vec3::new(0.0, 0.58, -1.42);
    let vu_console = ctx
        .commands
        .spawn((
            ChamberEntity,
            ChamberWallSegment {
                closed_pos: vu_console_pos,
                retracted_pos: vu_console_pos + Vec3::new(0.0, -3.5, 0.0),
                retract_when_dome: true,
            },
            Mesh3d(
                ctx.meshes
                    .add(build_beveled_cuboid(Vec3::new(0.86, 0.26, 0.24), 0.022)),
            ),
            MeshMaterial3d(rack_mat),
            Transform::from_translation(vu_console_pos).with_rotation(Quat::from_rotation_x(-0.42)),
        ))
        .id();

    let vu_bezels_merged = ctx.meshes.add(merge_meshes(&[
        (
            build_beveled_cuboid(Vec3::new(0.35, 0.165, 0.022), 0.006),
            Transform::from_xyz(-0.20, 0.02, 0.115),
        ),
        (
            build_beveled_cuboid(Vec3::new(0.35, 0.165, 0.022), 0.006),
            Transform::from_xyz(0.20, 0.02, 0.115),
        ),
    ]));
    let vu_faces_merged = ctx.meshes.add(merge_meshes(&[
        (
            build_beveled_cuboid(Vec3::new(0.31, 0.132, 0.010), 0.002),
            Transform::from_xyz(-0.20, 0.02, 0.124),
        ),
        (
            build_beveled_cuboid(Vec3::new(0.31, 0.132, 0.010), 0.002),
            Transform::from_xyz(0.20, 0.02, 0.124),
        ),
    ]));
    let vu_knobs_merged = ctx
        .meshes
        .add(merge_meshes(&[-0.30_f32, -0.10, 0.10, 0.30].map(
            |knob_x| {
                (
                    build_knurled_collar(0.010, 0.022, 0.022, 12),
                    Transform::from_xyz(knob_x, -0.088, 0.125)
                        .with_rotation(Quat::from_rotation_x(FRAC_PI_2)),
                )
            },
        )));
    let vu_needle_mesh = ctx
        .meshes
        .add(build_beveled_cuboid(Vec3::new(0.009, 0.112, 0.007), 0.002));

    ctx.commands.spawn((
        ChamberEntity,
        ChildOf(vu_console),
        Mesh3d(vu_bezels_merged),
        MeshMaterial3d(bezel_dark_mat),
        Transform::IDENTITY,
    ));
    ctx.commands.spawn((
        ChamberEntity,
        ChildOf(vu_console),
        Mesh3d(vu_faces_merged),
        MeshMaterial3d(vu_face_mat),
        Transform::IDENTITY,
    ));
    ctx.commands.spawn((
        ChamberEntity,
        ChildOf(vu_console),
        Mesh3d(vu_knobs_merged),
        MeshMaterial3d(brass_mat),
        Transform::IDENTITY,
    ));

    for (x_off, channel) in [(-0.20_f32, VuChannel::Left), (0.20_f32, VuChannel::Right)] {
        let rest_angle = 0.68_f32;
        let pivot = ctx
            .commands
            .spawn((
                ChamberEntity,
                ChildOf(vu_console),
                AnalogVuNeedle {
                    channel,
                    rest_angle_rad: rest_angle,
                    sweep_span_rad: 1.36,
                    current_level: 0.0,
                },
                Transform::from_xyz(x_off, -0.04, 0.133)
                    .with_rotation(Quat::from_rotation_z(rest_angle)),
                Visibility::Inherited,
            ))
            .id();

        ctx.commands.spawn((
            ChamberEntity,
            ChildOf(pivot),
            Mesh3d(vu_needle_mesh.clone()),
            MeshMaterial3d(vu_needle_mat.clone()),
            Transform::from_xyz(0.0, 0.055, 0.0),
        ));
    }

    // 5. Ergonomic chair + brass/steel articulated restraints + dual-rail telescoping visor gantry.
    spawn_detailed_conditioning_chair(
        ctx.commands,
        ctx.meshes,
        ctx.materials,
        tex,
        RestraintTheme::RetroBrassSteel,
        ctx.armrest_layout,
    );
    spawn_detailed_restraints(
        ctx.commands,
        ctx.meshes,
        ctx.materials,
        tex,
        RestraintTheme::RetroBrassSteel,
        false,
        ctx.armrest_layout,
    );
    spawn_detailed_visor_gantry(
        ctx.commands,
        ctx.meshes,
        ctx.materials,
        tex,
        RestraintTheme::RetroBrassSteel,
        eye,
        visor_dist,
        1.55,
        false,
    );

    // 6. 8-zone ReactiveChamberLight strips & overhead key light.
    spawn_chamber_reactive_strips_and_key_light(
        ctx.commands,
        ctx.meshes,
        ctx.materials,
        Color::srgb(0.82, 0.72, 0.52),
        1_050.0,
    );

    info!(
        target: "comply::visuals",
        visor_distance_m = visor_dist,
        "Spawned Retro-CRT Mind Lab environment"
    );
}

fn spawn_monolith_void_geometry(ctx: &mut EnvironmentSpawnContext<'_, '_, '_>) {
    let eye = DEFAULT_WORLD_EYE_ORIGIN;
    let visor_dist = ctx
        .visor_distance_m
        .clamp(MIN_FOCAL_CONVERGENCE_M, MAX_FOCAL_CONVERGENCE_M);

    let tex = ctx.procedural_textures;
    let metal_n = tex.map(|t| t.brushed_metal_normal.clone());

    let obsidian_mat = ctx.materials.add(StandardMaterial {
        base_color: Color::srgb(0.025, 0.028, 0.036),
        perceptual_roughness: 0.18,
        metallic: 0.72,
        normal_map_texture: metal_n.clone(),
        ..Default::default()
    });
    let monolith_emissive = LinearRgba::new(0.02, 0.05, 0.09, 1.0);
    let monolith_mat = ctx.materials.add(StandardMaterial {
        base_color: Color::srgb(0.035, 0.042, 0.058),
        emissive: monolith_emissive,
        perceptual_roughness: 0.14,
        metallic: 0.85,
        normal_map_texture: metal_n,
        ..Default::default()
    });
    let ring_emissive = LinearRgba::new(0.12, 0.42, 0.62, 1.0);
    let ring_mat = ctx.materials.add(StandardMaterial {
        base_color: Color::srgb(0.16, 0.56, 0.78),
        emissive: ring_emissive,
        perceptual_roughness: 0.25,
        metallic: 0.50,
        ..Default::default()
    });

    // 1. Stepped chamfered obsidian plinth disc (retracts cleanly for 180°/360° VR domes).
    let plinth_pos = Vec3::new(0.0, -0.06, -0.2);
    let plinth_root = ctx
        .commands
        .spawn((
            ChamberEntity,
            ChamberWallSegment {
                closed_pos: plinth_pos,
                retracted_pos: plinth_pos + Vec3::new(0.0, -5.0, 0.0),
                retract_when_dome: true,
            },
            Mesh3d(
                ctx.meshes
                    .add(Cylinder::new(2.25, 0.08).mesh().resolution(24)),
            ),
            MeshMaterial3d(obsidian_mat.clone()),
            Transform::from_translation(plinth_pos),
        ))
        .id();
    ctx.commands.spawn((
        ChamberEntity,
        ChildOf(plinth_root),
        Mesh3d(
            ctx.meshes
                .add(Cylinder::new(1.75, 0.06).mesh().resolution(24)),
        ),
        MeshMaterial3d(obsidian_mat),
        Transform::from_xyz(0.0, 0.055, 0.0),
    ));

    // 2. Floating Beveled Obsidian Monolith with recessed luminous vertical seam inlay.
    let monolith_pos = Vec3::new(0.0, 1.95, -4.4);
    let monolith_root = ctx
        .commands
        .spawn((
            ChamberEntity,
            ChamberWallSegment {
                closed_pos: monolith_pos,
                retracted_pos: monolith_pos + Vec3::new(0.0, -7.5, -4.0),
                retract_when_dome: true,
            },
            MonolithSlab {
                base_y: monolith_pos.y,
                float_amp: 0.08,
            },
            SleepFadeEmissive {
                material: monolith_mat.clone(),
                base_emissive: monolith_emissive,
            },
            Mesh3d(
                ctx.meshes
                    .add(build_beveled_cuboid(Vec3::new(1.55, 3.6, 0.24), 0.055)),
            ),
            MeshMaterial3d(monolith_mat),
            Transform::from_translation(monolith_pos),
        ))
        .id();
    ctx.commands.spawn((
        ChamberEntity,
        ChildOf(monolith_root),
        SleepFadeEmissive {
            material: ring_mat.clone(),
            base_emissive: ring_emissive,
        },
        Mesh3d(
            ctx.meshes
                .add(build_beveled_cuboid(Vec3::new(0.028, 3.15, 0.020), 0.005)),
        ),
        MeshMaterial3d(ring_mat.clone()),
        Transform::from_xyz(0.0, 0.0, 0.122),
    ));

    // 3. Four delicate low-poly Acoustic Rings framing the monolith (minor=1.2cm, major=1.0m).
    let ring_mesh = ctx.meshes.add(
        Torus {
            minor_radius: 0.012,
            major_radius: 1.0,
        }
        .mesh()
        .major_resolution(28)
        .minor_resolution(8),
    );
    let ring_specs: [(f32, f32, f32); 4] = [
        (1.45, -3.55, 0.09),
        (1.95, -3.95, -0.065),
        (2.55, -4.35, 0.045),
        (3.20, -4.85, -0.03),
    ];
    for (idx, (radius_scale, z_pos, spin_rad_s)) in ring_specs.into_iter().enumerate() {
        let pos = Vec3::new(0.0, eye.y, z_pos);
        ctx.commands.spawn((
            ChamberEntity,
            ChamberWallSegment {
                closed_pos: pos,
                retracted_pos: pos + Vec3::new(0.0, 0.0, -8.0),
                retract_when_dome: true,
            },
            AcousticRing {
                index: idx as u8,
                base_scale: radius_scale,
                spin_rad_s,
            },
            Mesh3d(ring_mesh.clone()),
            MeshMaterial3d(ring_mat.clone()),
            Transform::from_translation(pos)
                .with_rotation(Quat::from_rotation_x(FRAC_PI_2))
                .with_scale(Vec3::splat(radius_scale)),
        ));
    }

    // 4. Sleek obsidian clamshell restraints (`RestraintPart` 0..3) & thin chamfered visor frame.
    spawn_detailed_restraints(
        ctx.commands,
        ctx.meshes,
        ctx.materials,
        tex,
        RestraintTheme::MonolithObsidian,
        true,
        ctx.armrest_layout,
    );
    spawn_detailed_visor_gantry(
        ctx.commands,
        ctx.meshes,
        ctx.materials,
        tex,
        RestraintTheme::MonolithObsidian,
        eye,
        visor_dist,
        1.55,
        true,
    );

    // 5. Minimal luminous edge accent strips (`ReactiveChamberLight`) & calm overhead key light.
    spawn_chamber_reactive_strips_and_key_light(
        ctx.commands,
        ctx.meshes,
        ctx.materials,
        Color::srgb(0.58, 0.78, 0.96),
        820.0,
    );

    info!(
        target: "comply::visuals",
        visor_distance_m = visor_dist,
        "Spawned Monolith Void ultra-lightweight environment"
    );
}

/// Dollhouse Salon environment (`dollhouse_salon`) — glossy rose-gold vanity alcove, quilted
/// velvet upholstery, softly glowing vanity bulbs, and breathing neon heart sconces (`< 55k` tris).
pub struct DollhouseSalonEnvironment;

impl EnvironmentFactory for DollhouseSalonEnvironment {
    fn descriptor(&self) -> EnvironmentDescriptor {
        resolve_environment_descriptor(ENV_DOLLHOUSE_SALON)
    }

    fn spawn(&self, ctx: &mut EnvironmentSpawnContext<'_, '_, '_>) {
        spawn_dollhouse_salon(ctx);
    }
}

/// Generates a clean extruded 3D heart sconce mesh (analytic parametric heart contour with
/// front/back caps and smooth side bevels, zero degenerate triangles, unit normals).
fn build_stylized_heart_mesh(scale: f32, depth: f32, segments: usize) -> Mesh {
    let segs = segments.max(16);
    let mut ring: Vec<[f32; 2]> = Vec::with_capacity(segs);
    for i in 0..segs {
        // Parametric heart curve sampled CCW so front cap (+Z) has outward normals.
        let t = -(i as f32) / (segs as f32) * TAU;
        let s = t.sin();
        let x = 16.0 * s * s * s;
        let y = 13.0 * t.cos() - 5.0 * (2.0 * t).cos() - 2.0 * (3.0 * t).cos() - (4.0 * t).cos();
        ring.push([x / 17.0 * scale, (y + 2.0) / 17.0 * scale]);
    }

    let hz = depth * 0.5;
    let mut positions: Vec<[f32; 3]> = Vec::new();
    let mut normals: Vec<[f32; 3]> = Vec::new();
    let mut uvs: Vec<[f32; 2]> = Vec::new();
    let mut indices: Vec<u32> = Vec::new();

    // Front cap (+Z)
    let front_center = positions.len() as u32;
    positions.push([0.0, 0.0, hz]);
    normals.push([0.0, 0.0, 1.0]);
    uvs.push([0.5, 0.5]);
    for &[px, py] in &ring {
        positions.push([px, py, hz]);
        normals.push([0.0, 0.0, 1.0]);
        uvs.push([0.5 + px / (2.0 * scale), 0.5 + py / (2.0 * scale)]);
    }
    for i in 0..segs {
        let a = front_center + 1 + i as u32;
        let b = front_center + 1 + ((i + 1) % segs) as u32;
        indices.extend_from_slice(&[front_center, a, b]);
    }

    // Back cap (-Z)
    let back_center = positions.len() as u32;
    positions.push([0.0, 0.0, -hz]);
    normals.push([0.0, 0.0, -1.0]);
    uvs.push([0.5, 0.5]);
    for &[px, py] in &ring {
        positions.push([px, py, -hz]);
        normals.push([0.0, 0.0, -1.0]);
        uvs.push([0.5 + px / (2.0 * scale), 0.5 + py / (2.0 * scale)]);
    }
    for i in 0..segs {
        let a = back_center + 1 + i as u32;
        let b = back_center + 1 + ((i + 1) % segs) as u32;
        indices.extend_from_slice(&[back_center, b, a]);
    }

    // Extruded perimeter walls
    for i in 0..segs {
        let p0 = ring[i];
        let p1 = ring[(i + 1) % segs];
        let edge = Vec3::new(p1[0] - p0[0], p1[1] - p0[1], 0.0);
        // Outward normal for CCW contour in XY plane is `(edge.y, -edge.x, 0)`.
        let n = Vec3::new(edge.y, -edge.x, 0.0).normalize_or_zero();
        let n_arr = [n.x, n.y, n.z];
        let base = positions.len() as u32;
        let u0 = i as f32 / segs as f32;
        let u1 = (i + 1) as f32 / segs as f32;
        positions.push([p0[0], p0[1], hz]);
        positions.push([p0[0], p0[1], -hz]);
        positions.push([p1[0], p1[1], -hz]);
        positions.push([p1[0], p1[1], hz]);
        normals.extend_from_slice(&[n_arr, n_arr, n_arr, n_arr]);
        uvs.extend_from_slice(&[[u0, 1.0], [u0, 0.0], [u1, 0.0], [u1, 1.0]]);
        indices.extend_from_slice(&[base, base + 1, base + 2, base, base + 2, base + 3]);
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

fn spawn_dollhouse_salon(ctx: &mut EnvironmentSpawnContext<'_, '_, '_>) {
    let eye = DEFAULT_WORLD_EYE_ORIGIN;
    let visor_dist = ctx
        .visor_distance_m
        .clamp(MIN_FOCAL_CONVERGENCE_M, MAX_FOCAL_CONVERGENCE_M);
    let tex = ctx.procedural_textures;

    let pearl_mat = ctx.materials.add(StandardMaterial {
        base_color: Color::srgb(0.30, 0.16, 0.26),
        perceptual_roughness: 0.22,
        metallic: 0.32,
        normal_map_texture: tex.map(|t| t.brushed_metal_normal.clone()),
        ..Default::default()
    });
    let rose_gold_mat = ctx.materials.add(StandardMaterial {
        base_color: Color::srgb(0.88, 0.62, 0.58),
        perceptual_roughness: 0.18,
        metallic: 0.88,
        normal_map_texture: tex.map(|t| t.brushed_metal_normal.clone()),
        metallic_roughness_texture: tex.map(|t| t.brushed_metal_mr.clone()),
        ..Default::default()
    });
    let quilted_wall_mat = ctx.materials.add(StandardMaterial {
        base_color: Color::srgb(0.18, 0.06, 0.14),
        perceptual_roughness: 0.68,
        metallic: 0.05,
        normal_map_texture: tex.map(|t| t.quilted_velvet_normal.clone()),
        metallic_roughness_texture: tex.map(|t| t.quilted_velvet_mr.clone()),
        ..Default::default()
    });
    let floor_mat = ctx.materials.add(StandardMaterial {
        base_color: Color::srgb(0.08, 0.03, 0.07),
        perceptual_roughness: 0.14,
        metallic: 0.26,
        ..Default::default()
    });
    let vanity_glass_mat = ctx.materials.add(StandardMaterial {
        base_color: Color::srgb(0.14, 0.07, 0.13),
        perceptual_roughness: 0.08,
        metallic: 0.52,
        ..Default::default()
    });

    // 1. Glossy dark berry-pearl floor & stepped circular rose-gold vanity dais.
    ctx.commands.spawn((
        ChamberEntity,
        Mesh3d(ctx.meshes.add(Plane3d::default().mesh().size(14.0, 14.0))),
        MeshMaterial3d(floor_mat),
        Transform::IDENTITY,
    ));

    let dais_parts = vec![
        (
            Cylinder::new(1.58, 0.045).mesh().resolution(36).build(),
            Transform::from_xyz(0.0, 0.022, 0.0),
        ),
        (
            Cylinder::new(1.36, 0.035).mesh().resolution(36).build(),
            Transform::from_xyz(0.0, 0.055, 0.0),
        ),
        (
            Torus {
                minor_radius: 0.014,
                major_radius: 1.56,
            }
            .mesh()
            .minor_resolution(10)
            .major_resolution(36)
            .build(),
            Transform::from_xyz(0.0, 0.046, 0.0),
        ),
    ];
    ctx.commands.spawn((
        ChamberEntity,
        Mesh3d(ctx.meshes.add(merge_meshes(&dais_parts))),
        MeshMaterial3d(rose_gold_mat.clone()),
        Transform::IDENTITY,
    ));

    // 2. Scalloped pearl & rose-gold vanity portal arches + quilted alcove backdrop (retractable for domes).
    let mut pearl_arch_parts: Vec<(Mesh, Transform)> = Vec::new();
    let mut gold_trim_parts: Vec<(Mesh, Transform)> = Vec::new();
    for &z in &[-1.65_f32, -2.55, -3.45] {
        // Curved arch segments forming a graceful scalloped vanity portal overhead.
        let seg_count = 9usize;
        let arch_rx = 2.65;
        let arch_ry = 2.15;
        let base_y = 0.85;
        for i in 0..seg_count {
            let a0 = (i as f32 / seg_count as f32) * PI;
            let a1 = ((i + 1) as f32 / seg_count as f32) * PI;
            let am = 0.5 * (a0 + a1);
            let p0 = Vec3::new(a0.cos() * arch_rx, base_y + a0.sin() * arch_ry, z);
            let p1 = Vec3::new(a1.cos() * arch_rx, base_y + a1.sin() * arch_ry, z);
            let mid = (p0 + p1) * 0.5;
            let span = (p1 - p0).length() + 0.04;
            let tangent_angle = (p1.y - p0.y).atan2(p1.x - p0.x);
            let tf = Transform::from_translation(mid)
                .with_rotation(Quat::from_rotation_z(tangent_angle));
            pearl_arch_parts.push((build_beveled_cuboid(Vec3::new(span, 0.16, 0.24), 0.028), tf));

            // Inner rose-gold scalloped molding edge.
            let inner = Vec3::new(
                am.cos() * (arch_rx - 0.11),
                base_y + am.sin() * (arch_ry - 0.11),
                z,
            );
            let trim_tf = Transform::from_translation(inner)
                .with_rotation(Quat::from_rotation_z(tangent_angle));
            gold_trim_parts.push((
                build_beveled_cuboid(Vec3::new(span, 0.045, 0.18), 0.012),
                trim_tf,
            ));
        }

        // Fluted pearl & rose-gold side column pilasters.
        for side in [-1.0_f32, 1.0] {
            pearl_arch_parts.push((
                build_beveled_cuboid(Vec3::new(0.20, 0.92, 0.24), 0.030),
                Transform::from_xyz(side * arch_rx, 0.46, z),
            ));
            gold_trim_parts.push((
                build_knurled_collar(0.11, 0.145, 0.06, 16),
                Transform::from_xyz(side * arch_rx, 0.86, z),
            ));
        }
    }

    let arch_retract = Vec3::new(0.0, 0.0, -5.5);
    ctx.commands.spawn((
        ChamberEntity,
        ChamberWallSegment {
            closed_pos: Vec3::ZERO,
            retracted_pos: arch_retract,
            retract_when_dome: true,
        },
        Mesh3d(ctx.meshes.add(merge_meshes(&pearl_arch_parts))),
        MeshMaterial3d(pearl_mat),
        Transform::IDENTITY,
    ));
    ctx.commands.spawn((
        ChamberEntity,
        ChamberWallSegment {
            closed_pos: Vec3::ZERO,
            retracted_pos: arch_retract,
            retract_when_dome: true,
        },
        Mesh3d(ctx.meshes.add(merge_meshes(&gold_trim_parts))),
        MeshMaterial3d(rose_gold_mat.clone()),
        Transform::IDENTITY,
    ));

    // Quilted velvet rear & flanking alcove panels (batched single draw call, dome-retractable).
    let alcove_parts = vec![
        (
            build_beveled_cuboid(Vec3::new(5.4, 3.1, 0.14), 0.03),
            Transform::from_xyz(0.0, 1.55, -4.15),
        ),
        (
            build_beveled_cuboid(Vec3::new(0.14, 3.1, 3.4), 0.03),
            Transform::from_xyz(-2.85, 1.55, -2.50),
        ),
        (
            build_beveled_cuboid(Vec3::new(0.14, 3.1, 3.4), 0.03),
            Transform::from_xyz(2.85, 1.55, -2.50),
        ),
    ];
    ctx.commands.spawn((
        ChamberEntity,
        ChamberWallSegment {
            closed_pos: Vec3::ZERO,
            retracted_pos: Vec3::new(0.0, 0.0, -6.5),
            retract_when_dome: true,
        },
        Mesh3d(ctx.meshes.add(merge_meshes(&alcove_parts))),
        MeshMaterial3d(quilted_wall_mat),
        Transform::IDENTITY,
    ));

    // 3. Flanking Hollywood Vanity Mirror Frames + Frosted Warm-Pink Vanity Globe Bulbs.
    for side in [-1.0_f32, 1.0] {
        let mirror_pos = Vec3::new(side * 2.02, 1.48, -2.30);
        let mirror_rot = Quat::from_rotation_y(-side * 0.50);
        let frame_root = ctx
            .commands
            .spawn((
                ChamberEntity,
                ChamberWallSegment {
                    closed_pos: mirror_pos,
                    retracted_pos: mirror_pos + Vec3::new(side * 3.8, 0.0, -3.2),
                    retract_when_dome: true,
                },
                Transform::from_translation(mirror_pos).with_rotation(mirror_rot),
                Visibility::default(),
            ))
            .id();

        let frame_parts = vec![
            (
                build_beveled_cuboid(Vec3::new(1.04, 0.08, 0.09), 0.018),
                Transform::from_xyz(0.0, 0.66, 0.0),
            ),
            (
                build_beveled_cuboid(Vec3::new(1.04, 0.08, 0.09), 0.018),
                Transform::from_xyz(0.0, -0.66, 0.0),
            ),
            (
                build_beveled_cuboid(Vec3::new(0.08, 1.28, 0.09), 0.018),
                Transform::from_xyz(-0.48, 0.0, 0.0),
            ),
            (
                build_beveled_cuboid(Vec3::new(0.08, 1.28, 0.09), 0.018),
                Transform::from_xyz(0.48, 0.0, 0.0),
            ),
        ];
        ctx.commands.spawn((
            ChamberEntity,
            ChildOf(frame_root),
            Mesh3d(ctx.meshes.add(merge_meshes(&frame_parts))),
            MeshMaterial3d(rose_gold_mat.clone()),
            Transform::IDENTITY,
        ));
        ctx.commands.spawn((
            ChamberEntity,
            ChildOf(frame_root),
            Mesh3d(
                ctx.meshes
                    .add(build_beveled_cuboid(Vec3::new(0.88, 1.22, 0.03), 0.008)),
            ),
            MeshMaterial3d(vanity_glass_mat.clone()),
            Transform::from_xyz(0.0, 0.0, -0.015),
        ));

        // 10 frosted warm-pink Hollywood bulbs per mirror batched into 1 mesh draw call.
        let mut bulb_parts: Vec<(Mesh, Transform)> = Vec::with_capacity(10);
        let bulb_mesh = Sphere::new(0.036).mesh().ico(2).unwrap();
        for &bx in &[-0.36_f32, -0.12, 0.12, 0.36] {
            bulb_parts.push((bulb_mesh.clone(), Transform::from_xyz(bx, 0.66, -0.015)));
        }
        for &by in &[-0.38_f32, 0.0, 0.38] {
            bulb_parts.push((bulb_mesh.clone(), Transform::from_xyz(-0.48, by, -0.015)));
            bulb_parts.push((bulb_mesh.clone(), Transform::from_xyz(0.48, by, -0.015)));
        }
        let bulb_emissive = LinearRgba::new(0.95, 0.44, 0.72, 1.0);
        let bulb_mat = ctx.materials.add(StandardMaterial {
            base_color: Color::srgb(0.98, 0.84, 0.92),
            emissive: bulb_emissive,
            perceptual_roughness: 0.25,
            ..Default::default()
        });
        ctx.commands.spawn((
            ChamberEntity,
            ChildOf(frame_root),
            VanityGlobeBulb {
                side,
                material: bulb_mat.clone(),
                base_emissive: bulb_emissive,
            },
            Mesh3d(ctx.meshes.add(merge_meshes(&bulb_parts))),
            MeshMaterial3d(bulb_mat),
            Transform::IDENTITY,
        ));
    }

    // 4. Levitating glossy neon heart sconces gently bobbing on breathing phase.
    let heart_mesh = ctx.meshes.add(build_stylized_heart_mesh(0.24, 0.055, 28));
    for (idx, side) in [-1.0_f32, 1.0].into_iter().enumerate() {
        let heart_pos = Vec3::new(side * 1.44, 1.92, -3.05);
        let heart_emissive = LinearRgba::new(0.96, 0.26, 0.66, 1.0);
        let heart_mat = ctx.materials.add(StandardMaterial {
            base_color: Color::srgb(0.98, 0.56, 0.80),
            emissive: heart_emissive,
            perceptual_roughness: 0.14,
            metallic: 0.22,
            ..Default::default()
        });
        ctx.commands.spawn((
            ChamberEntity,
            ChamberWallSegment {
                closed_pos: heart_pos,
                retracted_pos: heart_pos + Vec3::new(side * 3.5, 0.4, -4.0),
                retract_when_dome: true,
            },
            DollhouseHeartSconce {
                base_y: heart_pos.y,
                phase_offset: idx as f32 * PI,
                material: heart_mat.clone(),
                base_emissive: heart_emissive,
            },
            Mesh3d(heart_mesh.clone()),
            MeshMaterial3d(heart_mat),
            Transform::from_translation(heart_pos)
                .with_rotation(Quat::from_rotation_y(-side * 0.28)),
        ));
    }

    // 5. Quilted VelvetRoseGold reclining chair, articulated cuffs/harnesses, and optical visor gantry.
    spawn_detailed_conditioning_chair(
        ctx.commands,
        ctx.meshes,
        ctx.materials,
        tex,
        RestraintTheme::VelvetRoseGold,
        ctx.armrest_layout,
    );
    spawn_detailed_restraints(
        ctx.commands,
        ctx.meshes,
        ctx.materials,
        tex,
        RestraintTheme::VelvetRoseGold,
        false,
        ctx.armrest_layout,
    );
    spawn_detailed_visor_gantry(
        ctx.commands,
        ctx.meshes,
        ctx.materials,
        tex,
        RestraintTheme::VelvetRoseGold,
        eye,
        visor_dist,
        1.85,
        false,
    );

    // 6. Soft blush-pink 8-zone reactive accent strips & gentle rose-gold key light.
    spawn_chamber_reactive_strips_and_key_light(
        ctx.commands,
        ctx.meshes,
        ctx.materials,
        Color::srgb(0.98, 0.72, 0.88),
        960.0,
    );

    info!(
        target: "comply::visuals",
        visor_distance_m = visor_dist,
        "Spawned Dollhouse Salon chamber (rose-gold vanity arches, quilted velvet & heart sconces)"
    );
}

/// Drone Assembly Hive environment (`drone_hive`) — hexagonal matte-carbon honeycomb pod,
/// wet-gloss jet-black latex restraints, articulated overhead calibration arms, and flanking
/// Unit-Sync telemetry pylons (`< 65k` tris).
pub struct DroneHiveEnvironment;

impl EnvironmentFactory for DroneHiveEnvironment {
    fn descriptor(&self) -> EnvironmentDescriptor {
        resolve_environment_descriptor(ENV_DRONE_HIVE)
    }

    fn spawn(&self, ctx: &mut EnvironmentSpawnContext<'_, '_, '_>) {
        spawn_drone_hive(ctx);
    }
}

/// Appends a 6-sided chamfered hexagonal ring of beams lying in the XY plane centered at `center`.
fn push_hex_ring_beams(
    parts: &mut Vec<(Mesh, Transform)>,
    center: Vec3,
    radius: f32,
    beam_thickness: f32,
    beam_depth: f32,
    bevel: f32,
) {
    for i in 0..6 {
        let a0 = (i as f32) * (TAU / 6.0) + (PI / 6.0);
        let a1 = ((i + 1) as f32) * (TAU / 6.0) + (PI / 6.0);
        let p0 = Vec3::new(a0.cos() * radius, a0.sin() * radius, 0.0);
        let p1 = Vec3::new(a1.cos() * radius, a1.sin() * radius, 0.0);
        let mid = center + (p0 + p1) * 0.5;
        let len = (p1 - p0).length() + beam_thickness * 0.35;
        let ang = (p1.y - p0.y).atan2(p1.x - p0.x);
        parts.push((
            build_beveled_cuboid(Vec3::new(len, beam_thickness, beam_depth), bevel),
            Transform::from_translation(mid).with_rotation(Quat::from_rotation_z(ang)),
        ));
    }
}

fn spawn_drone_hive(ctx: &mut EnvironmentSpawnContext<'_, '_, '_>) {
    let eye = DEFAULT_WORLD_EYE_ORIGIN;
    let visor_dist = ctx
        .visor_distance_m
        .clamp(MIN_FOCAL_CONVERGENCE_M, MAX_FOCAL_CONVERGENCE_M);
    let tex = ctx.procedural_textures;

    let carbon_mat = ctx.materials.add(StandardMaterial {
        base_color: Color::srgb(0.055, 0.064, 0.074),
        perceptual_roughness: 0.32,
        metallic: 0.78,
        normal_map_texture: tex.map(|t| t.brushed_metal_normal.clone()),
        metallic_roughness_texture: tex.map(|t| t.brushed_metal_mr.clone()),
        ..Default::default()
    });
    let chrome_mat = ctx.materials.add(StandardMaterial {
        base_color: Color::srgb(0.80, 0.86, 0.90),
        perceptual_roughness: 0.11,
        metallic: 0.96,
        normal_map_texture: tex.map(|t| t.brushed_metal_normal.clone()),
        ..Default::default()
    });
    let latex_deck_mat = ctx.materials.add(StandardMaterial {
        base_color: Color::srgb(0.018, 0.022, 0.026),
        perceptual_roughness: 0.11,
        metallic: 0.30,
        normal_map_texture: tex.map(|t| t.wet_latex_normal.clone()),
        metallic_roughness_texture: tex.map(|t| t.wet_latex_mr.clone()),
        ..Default::default()
    });
    let dark_glass_mat = ctx.materials.add(StandardMaterial {
        base_color: Color::srgb(0.025, 0.045, 0.052),
        perceptual_roughness: 0.08,
        metallic: 0.58,
        ..Default::default()
    });
    let floor_seam_mat = ctx.materials.add(StandardMaterial {
        base_color: Color::srgb(0.04, 0.32, 0.28),
        emissive: LinearRgba::new(0.02, 0.42, 0.34, 1.0),
        perceptual_roughness: 0.22,
        ..Default::default()
    });

    // 1. Wet-gloss obsidian hex-tile deck + recessed glowing hex floor inlays.
    ctx.commands.spawn((
        ChamberEntity,
        Mesh3d(ctx.meshes.add(Plane3d::default().mesh().size(14.0, 14.0))),
        MeshMaterial3d(latex_deck_mat),
        Transform::IDENTITY,
    ));

    let mut hex_floor_parts: Vec<(Mesh, Transform)> = Vec::new();
    for &radius in &[1.25_f32, 1.95, 2.75] {
        for i in 0..6 {
            let a0 = (i as f32) * (TAU / 6.0);
            let a1 = ((i + 1) as f32) * (TAU / 6.0);
            let p0 = Vec3::new(a0.cos() * radius, 0.008, a0.sin() * radius - 0.8);
            let p1 = Vec3::new(a1.cos() * radius, 0.008, a1.sin() * radius - 0.8);
            let mid = (p0 + p1) * 0.5;
            let len = (p1 - p0).length() + 0.02;
            let yaw = -(p1.z - p0.z).atan2(p1.x - p0.x);
            hex_floor_parts.push((
                build_beveled_cuboid(Vec3::new(len, 0.014, 0.032), 0.004),
                Transform::from_translation(mid).with_rotation(Quat::from_rotation_y(yaw)),
            ));
        }
    }
    ctx.commands.spawn((
        ChamberEntity,
        Mesh3d(ctx.meshes.add(merge_meshes(&hex_floor_parts))),
        MeshMaterial3d(floor_seam_mat),
        Transform::IDENTITY,
    ));

    // 2. Interlocking 6-sided matte-carbon hexagonal bulkhead ribs + chrome vertex collars + glowing hex cells.
    let mut rib_parts: Vec<(Mesh, Transform)> = Vec::new();
    let mut collar_parts: Vec<(Mesh, Transform)> = Vec::new();
    let hex_center_y = 1.65;
    let ring_zs = [-1.60_f32, -2.55, -3.50];

    for (ring_idx, &z) in ring_zs.iter().enumerate() {
        let radius = 2.78 - (ring_idx as f32) * 0.14;
        let center = Vec3::new(0.0, hex_center_y, z);
        push_hex_ring_beams(&mut rib_parts, center, radius, 0.18, 0.26, 0.026);

        // Surgical-chrome machined hex-node collars at the 6 bulkhead vertices.
        for v in 0..6 {
            let ang = (v as f32) * (TAU / 6.0) + (PI / 6.0);
            let vp = Vec3::new(ang.cos() * radius, hex_center_y + ang.sin() * radius, z);
            collar_parts.push((
                build_knurled_collar(0.08, 0.115, 0.16, 12),
                Transform::from_translation(vp).with_rotation(Quat::from_rotation_x(FRAC_PI_2)),
            ));
        }

        // Recessed luminous inner hex-cell strip (animates with shader_depth & sub_bass).
        let mut cell_parts: Vec<(Mesh, Transform)> = Vec::new();
        push_hex_ring_beams(&mut cell_parts, center, radius - 0.14, 0.042, 0.08, 0.010);
        let cell_emissive = LinearRgba::new(0.03, 0.86, 0.64, 1.0);
        let cell_mat = ctx.materials.add(StandardMaterial {
            base_color: Color::srgb(0.06, 0.28, 0.24),
            emissive: cell_emissive,
            perceptual_roughness: 0.22,
            ..Default::default()
        });
        ctx.commands.spawn((
            ChamberEntity,
            ChamberWallSegment {
                closed_pos: Vec3::ZERO,
                retracted_pos: Vec3::new(0.0, 0.0, -6.2),
                retract_when_dome: true,
            },
            HiveHexCellStrip {
                ring_index: ring_idx as u8,
                material: cell_mat.clone(),
                base_emissive: cell_emissive,
            },
            Mesh3d(ctx.meshes.add(merge_meshes(&cell_parts))),
            MeshMaterial3d(cell_mat),
            Transform::IDENTITY,
        ));
    }

    // Rear hexagonal bulkhead wall slab (batched into carbon ribs for low draw calls).
    rib_parts.push((
        build_beveled_cuboid(Vec3::new(5.4, 3.4, 0.16), 0.03),
        Transform::from_xyz(0.0, 1.70, -4.25),
    ));

    let bulkhead_retract = Vec3::new(0.0, 0.0, -6.2);
    ctx.commands.spawn((
        ChamberEntity,
        ChamberWallSegment {
            closed_pos: Vec3::ZERO,
            retracted_pos: bulkhead_retract,
            retract_when_dome: true,
        },
        Mesh3d(ctx.meshes.add(merge_meshes(&rib_parts))),
        MeshMaterial3d(carbon_mat.clone()),
        Transform::IDENTITY,
    ));
    ctx.commands.spawn((
        ChamberEntity,
        ChamberWallSegment {
            closed_pos: Vec3::ZERO,
            retracted_pos: bulkhead_retract,
            retract_when_dome: true,
        },
        Mesh3d(ctx.meshes.add(merge_meshes(&collar_parts))),
        MeshMaterial3d(chrome_mat.clone()),
        Transform::IDENTITY,
    ));

    // 3. Dual articulated overhead calibration arms (pivot inward during LockInSequence).
    let scanner_emissive = LinearRgba::new(0.04, 0.96, 0.72, 1.0);
    let scanner_mat = ctx.materials.add(StandardMaterial {
        base_color: Color::srgb(0.10, 0.55, 0.45),
        emissive: scanner_emissive,
        perceptual_roughness: 0.14,
        ..Default::default()
    });
    for side in [-1.0_f32, 1.0] {
        let mount_pos = Vec3::new(side * 1.46, 2.42, -1.78);
        let open_z = side * 0.42;
        let locked_z = side * 0.08;
        let arm_root = ctx
            .commands
            .spawn((
                ChamberEntity,
                ChamberWallSegment {
                    closed_pos: mount_pos,
                    retracted_pos: mount_pos + Vec3::new(side * 2.8, 1.2, -3.5),
                    retract_when_dome: true,
                },
                DroneCalibrationArm {
                    open_angle_z: open_z,
                    locked_angle_z: locked_z,
                },
                Transform::from_translation(mount_pos).with_rotation(Quat::from_rotation_z(open_z)),
                Visibility::default(),
            ))
            .id();

        let arm_carbon = vec![
            (
                build_beveled_cuboid(Vec3::new(0.11, 0.56, 0.11), 0.018),
                Transform::from_xyz(0.0, -0.26, 0.0),
            ),
            (
                build_beveled_cuboid(Vec3::new(0.09, 0.42, 0.09), 0.016),
                Transform::from_xyz(-side * 0.16, -0.64, -0.06)
                    .with_rotation(Quat::from_rotation_z(-side * 0.58)),
            ),
        ];
        let arm_chrome = vec![
            (
                build_knurled_collar(0.065, 0.095, 0.12, 14),
                Transform::from_rotation(Quat::from_rotation_x(FRAC_PI_2)),
            ),
            (
                build_knurled_collar(0.052, 0.075, 0.11, 14),
                Transform::from_xyz(0.0, -0.52, 0.0)
                    .with_rotation(Quat::from_rotation_x(FRAC_PI_2)),
            ),
        ];
        ctx.commands.spawn((
            ChamberEntity,
            ChildOf(arm_root),
            Mesh3d(ctx.meshes.add(merge_meshes(&arm_carbon))),
            MeshMaterial3d(carbon_mat.clone()),
            Transform::IDENTITY,
        ));
        ctx.commands.spawn((
            ChamberEntity,
            ChildOf(arm_root),
            Mesh3d(ctx.meshes.add(merge_meshes(&arm_chrome))),
            MeshMaterial3d(chrome_mat.clone()),
            Transform::IDENTITY,
        ));
        ctx.commands.spawn((
            ChamberEntity,
            ChildOf(arm_root),
            SleepFadeEmissive {
                material: scanner_mat.clone(),
                base_emissive: scanner_emissive,
            },
            Mesh3d(
                ctx.meshes
                    .add(Cylinder::new(0.036, 0.055).mesh().resolution(16).build()),
            ),
            MeshMaterial3d(scanner_mat.clone()),
            Transform::from_xyz(-side * 0.30, -0.80, -0.10)
                .with_rotation(Quat::from_rotation_z(side * 0.95)),
        ));
    }

    // 4. Flanking Unit-Sync dark-glass telemetry pylons with 4 stacked audio/depth sync bars each.
    let bar_mesh = ctx
        .meshes
        .add(build_beveled_cuboid(Vec3::new(0.42, 0.09, 0.03), 0.008));
    for side in [-1.0_f32, 1.0] {
        let pylon_pos = Vec3::new(side * 2.04, 1.44, -2.30);
        let pylon_rot = Quat::from_rotation_y(-side * 0.48);
        let pylon_root = ctx
            .commands
            .spawn((
                ChamberEntity,
                ChamberWallSegment {
                    closed_pos: pylon_pos,
                    retracted_pos: pylon_pos + Vec3::new(side * 3.8, 0.0, -3.2),
                    retract_when_dome: true,
                },
                Transform::from_translation(pylon_pos).with_rotation(pylon_rot),
                Visibility::default(),
            ))
            .id();

        let pylon_shell = vec![
            (
                build_beveled_cuboid(Vec3::new(0.62, 1.54, 0.14), 0.022),
                Transform::IDENTITY,
            ),
            (
                build_beveled_cuboid(Vec3::new(0.70, 0.10, 0.22), 0.018),
                Transform::from_xyz(0.0, -0.78, 0.0),
            ),
            (
                build_beveled_cuboid(Vec3::new(0.70, 0.10, 0.22), 0.018),
                Transform::from_xyz(0.0, 0.78, 0.0),
            ),
        ];
        ctx.commands.spawn((
            ChamberEntity,
            ChildOf(pylon_root),
            Mesh3d(ctx.meshes.add(merge_meshes(&pylon_shell))),
            MeshMaterial3d(carbon_mat.clone()),
            Transform::IDENTITY,
        ));
        ctx.commands.spawn((
            ChamberEntity,
            ChildOf(pylon_root),
            Mesh3d(
                ctx.meshes
                    .add(build_beveled_cuboid(Vec3::new(0.52, 1.32, 0.04), 0.010)),
            ),
            MeshMaterial3d(dark_glass_mat.clone()),
            Transform::from_xyz(0.0, 0.0, 0.06),
        ));

        for tier in 0..4u8 {
            let y_off = -0.42 + (tier as f32) * 0.28;
            let bar_emissive = LinearRgba::new(0.02, 0.92, 0.68, 1.0);
            let bar_mat = ctx.materials.add(StandardMaterial {
                base_color: Color::srgb(0.06, 0.24, 0.20),
                emissive: bar_emissive,
                perceptual_roughness: 0.18,
                ..Default::default()
            });
            ctx.commands.spawn((
                ChamberEntity,
                ChildOf(pylon_root),
                DroneTelemetryBar {
                    tier_index: tier,
                    side,
                    material: bar_mat.clone(),
                    base_emissive: bar_emissive,
                },
                Mesh3d(bar_mesh.clone()),
                MeshMaterial3d(bar_mat),
                Transform::from_xyz(0.0, y_off, 0.09),
            ));
        }
    }

    // 5. Wet-gloss LatexHiveChrome chair, heavy chrome-bolted restraints & smoked-obsidian drone visor.
    spawn_detailed_conditioning_chair(
        ctx.commands,
        ctx.meshes,
        ctx.materials,
        tex,
        RestraintTheme::LatexHiveChrome,
        ctx.armrest_layout,
    );
    spawn_detailed_restraints(
        ctx.commands,
        ctx.meshes,
        ctx.materials,
        tex,
        RestraintTheme::LatexHiveChrome,
        false,
        ctx.armrest_layout,
    );
    spawn_detailed_visor_gantry(
        ctx.commands,
        ctx.meshes,
        ctx.materials,
        tex,
        RestraintTheme::LatexHiveChrome,
        eye,
        visor_dist,
        1.85,
        false,
    );

    // 6. Electric cyber-emerald/cyan 8-zone reactive accent strips & crisp clinical-cold key light.
    spawn_chamber_reactive_strips_and_key_light(
        ctx.commands,
        ctx.meshes,
        ctx.materials,
        Color::srgb(0.45, 0.94, 0.84),
        880.0,
    );

    info!(
        target: "comply::visuals",
        visor_distance_m = visor_dist,
        "Spawned Drone Assembly Hive chamber (hexagonal carbon pod, wet-gloss latex & unit-sync telemetry)"
    );
}

// ============================================================================
// FEAT-37: Neuro-Sedation Suite (Medical-Themed Conditioning Chamber)
// ============================================================================

/// Marks a static chamber emissive material that scales linearly with `LifecycleProgress.luminance_scale`
/// so every chamber prop reaches exact `#000000` OLED black during `SleepFadeOut`.
#[derive(Component, Debug, Clone)]
pub struct SleepFadeEmissive {
    pub material: Handle<StandardMaterial>,
    pub base_emissive: LinearRgba,
}

/// Circular overhead surgical exam lamp lens pod (`FEAT-37`).
#[derive(Component, Debug, Clone)]
pub struct MedicalSurgicalLampPod {
    pub material: Handle<StandardMaterial>,
    pub base_emissive: LinearRgba,
}

/// Frosted backlit privacy-glass observation bay behind the focal monitor (`FEAT-37`).
#[derive(Component, Debug, Clone)]
pub struct MedicalObservationGlass {
    pub material: Handle<StandardMaterial>,
    pub base_emissive: LinearRgba,
}

/// Translucent IV drip chamber pulsing calmly with `breath_phase` (`<= 0.25 Hz`).
#[derive(Component, Debug, Clone)]
pub struct MedicalIvDripChamber {
    pub material: Handle<StandardMaterial>,
    pub base_emissive: LinearRgba,
}

/// Animated sedative droplet falling smoothly inside the IV drip chamber.
#[derive(Component, Debug, Clone, Copy)]
pub struct MedicalIvDroplet {
    pub top_y: f32,
    pub bottom_y: f32,
}

/// Descending sedative fluid meniscus inside the translucent IV infusion bag.
#[derive(Component, Debug, Clone, Copy)]
pub struct MedicalIvMeniscus {
    pub full_y: f32,
    pub empty_y: f32,
}

/// Stacked bedside vital-signs sedation depth bar (`AWAKE -> ALPHA -> THETA -> DEEP SEDATION`).
#[derive(Component, Debug, Clone)]
pub struct MedicalSedationBar {
    pub tier_index: u8,
    pub material: Handle<StandardMaterial>,
    pub base_emissive: LinearRgba,
}

/// Floating glass-rotameter indicator bobbin on the anesthesia flowmeter console.
#[derive(Component, Debug, Clone, Copy)]
pub struct MedicalFlowBobbin {
    pub tube_index: u8,
    pub base_y: f32,
    pub travel_y: f32,
}

/// Rotating minimalist hospital wall clock hand synced to conditioning / reality-drift time.
#[derive(Component, Debug, Clone, Copy)]
pub struct MedicalWallClockHand {
    pub is_minute_hand: bool,
}

/// Built-in 6th environment: **Neuro-Sedation Suite** (`medical_suite`, `< 60k` tris).
pub struct MedicalSuiteEnvironment;

impl EnvironmentFactory for MedicalSuiteEnvironment {
    fn descriptor(&self) -> EnvironmentDescriptor {
        resolve_environment_descriptor(ENV_MEDICAL_SUITE)
    }

    fn spawn(&self, ctx: &mut EnvironmentSpawnContext<'_, '_, '_>) {
        spawn_medical_suite_geometry(ctx);
    }
}

fn spawn_medical_suite_geometry(ctx: &mut EnvironmentSpawnContext<'_, '_, '_>) {
    let eye = DEFAULT_WORLD_EYE_ORIGIN;
    let visor_dist = ctx
        .visor_distance_m
        .clamp(MIN_FOCAL_CONVERGENCE_M, MAX_FOCAL_CONVERGENCE_M);
    let tex = ctx.procedural_textures;
    let metal_n = tex.map(|t| t.brushed_metal_normal.clone());
    let metal_mr = tex.map(|t| t.brushed_metal_mr.clone());
    let slat_n = tex.map(|t| t.acoustic_slat_normal.clone());

    let floor_mat = ctx.materials.add(StandardMaterial {
        base_color: Color::srgb(0.14, 0.19, 0.21),
        perceptual_roughness: 0.42,
        metallic: 0.08,
        ..Default::default()
    });
    let wall_mat = ctx.materials.add(StandardMaterial {
        base_color: Color::srgb(0.22, 0.29, 0.31),
        perceptual_roughness: 0.68,
        metallic: 0.06,
        normal_map_texture: slat_n,
        ..Default::default()
    });
    let ceiling_mat = ctx.materials.add(StandardMaterial {
        base_color: Color::srgb(0.16, 0.21, 0.23),
        perceptual_roughness: 0.72,
        metallic: 0.06,
        ..Default::default()
    });
    let steel_mat = ctx.materials.add(StandardMaterial {
        base_color: Color::srgb(0.76, 0.84, 0.86),
        perceptual_roughness: 0.22,
        metallic: 0.88,
        normal_map_texture: metal_n.clone(),
        metallic_roughness_texture: metal_mr.clone(),
        ..Default::default()
    });
    let chrome_mat = ctx.materials.add(StandardMaterial {
        base_color: Color::srgb(0.88, 0.93, 0.95),
        perceptual_roughness: 0.12,
        metallic: 0.96,
        normal_map_texture: metal_n,
        ..Default::default()
    });
    let teal_trim_mat = ctx.materials.add(StandardMaterial {
        base_color: Color::srgb(0.16, 0.36, 0.40),
        perceptual_roughness: 0.46,
        metallic: 0.18,
        ..Default::default()
    });
    let dark_bezel_mat = ctx.materials.add(StandardMaterial {
        base_color: Color::srgb(0.06, 0.09, 0.11),
        perceptual_roughness: 0.28,
        metallic: 0.45,
        ..Default::default()
    });
    let clear_glass_mat = ctx.materials.add(StandardMaterial {
        base_color: Color::srgba(0.68, 0.94, 0.92, 0.28),
        perceptual_roughness: 0.08,
        metallic: 0.05,
        alpha_mode: bevy::material::AlphaMode::Blend,
        ..Default::default()
    });

    // 1. Hygienic matte hospital floor (retractable for VR180/360 domes) + walls & chrome bumper rails.
    let floor_pos = Vec3::new(0.0, 0.0, -0.5);
    ctx.commands.spawn((
        ChamberEntity,
        ChamberWallSegment {
            closed_pos: floor_pos,
            retracted_pos: floor_pos + Vec3::new(0.0, -5.5, 0.0),
            retract_when_dome: true,
        },
        Mesh3d(ctx.meshes.add(Plane3d::default().mesh().size(6.2, 6.2))),
        MeshMaterial3d(floor_mat),
        Transform::from_translation(floor_pos),
    ));

    let side_wall_mesh = ctx
        .meshes
        .add(build_beveled_cuboid(Vec3::new(0.14, 2.9, 6.0), 0.015));
    let front_wall_mesh = ctx
        .meshes
        .add(build_beveled_cuboid(Vec3::new(5.6, 2.9, 0.14), 0.015));
    let bumper_rail_side = ctx
        .meshes
        .add(build_beveled_cuboid(Vec3::new(0.05, 0.08, 5.4), 0.010));

    for (x, dir) in [(-2.65_f32, -1.0_f32), (2.65, 1.0)] {
        let base_pos = Vec3::new(x, 1.45, -0.6);
        let wall = ctx
            .commands
            .spawn((
                ChamberEntity,
                ChamberWallSegment {
                    closed_pos: base_pos,
                    retracted_pos: base_pos + Vec3::new(dir * 3.8, 0.0, 0.0),
                    retract_when_dome: true,
                },
                Mesh3d(side_wall_mesh.clone()),
                MeshMaterial3d(wall_mat.clone()),
                Transform::from_translation(base_pos),
            ))
            .id();
        // Brushed stainless hospital corridor bumper rail.
        ctx.commands.spawn((
            ChamberEntity,
            ChildOf(wall),
            Mesh3d(bumper_rail_side.clone()),
            MeshMaterial3d(steel_mat.clone()),
            Transform::from_xyz(-dir * 0.09, -0.52, 0.0),
        ));
    }

    // Back wall (behind focal display) & rear wall + ceiling.
    for (z, dir) in [(-3.25_f32, -1.0_f32), (2.15, 1.0)] {
        let base_pos = Vec3::new(0.0, 1.45, z);
        ctx.commands.spawn((
            ChamberEntity,
            ChamberWallSegment {
                closed_pos: base_pos,
                retracted_pos: base_pos + Vec3::new(0.0, 0.0, dir * 3.8),
                retract_when_dome: true,
            },
            Mesh3d(front_wall_mesh.clone()),
            MeshMaterial3d(wall_mat.clone()),
            Transform::from_translation(base_pos),
        ));
    }

    let ceil_pos = Vec3::new(0.0, 2.90, -0.6);
    ctx.commands.spawn((
        ChamberEntity,
        ChamberWallSegment {
            closed_pos: ceil_pos,
            retracted_pos: ceil_pos + Vec3::new(0.0, 3.2, 0.0),
            retract_when_dome: true,
        },
        Mesh3d(
            ctx.meshes
                .add(build_beveled_cuboid(Vec3::new(5.6, 0.12, 6.0), 0.012)),
        ),
        MeshMaterial3d(ceiling_mat),
        Transform::from_translation(ceil_pos),
    ));

    // Backlit frosted observation window bay behind the focal monitor (retractable for VR domes).
    let obs_pos = Vec3::new(0.0, 1.65, -3.12);
    let obs_emissive = LinearRgba::new(0.12, 0.42, 0.44, 1.0);
    let obs_mat = ctx.materials.add(StandardMaterial {
        base_color: Color::srgb(0.58, 0.78, 0.80),
        emissive: obs_emissive,
        perceptual_roughness: 0.32,
        metallic: 0.08,
        ..Default::default()
    });
    let obs_frame = ctx
        .commands
        .spawn((
            ChamberEntity,
            ChamberWallSegment {
                closed_pos: obs_pos,
                retracted_pos: obs_pos + Vec3::new(0.0, 0.0, -3.8),
                retract_when_dome: true,
            },
            Mesh3d(
                ctx.meshes
                    .add(build_beveled_cuboid(Vec3::new(2.86, 1.24, 0.06), 0.012)),
            ),
            MeshMaterial3d(steel_mat.clone()),
            Transform::from_translation(obs_pos),
        ))
        .id();
    ctx.commands.spawn((
        ChamberEntity,
        ChildOf(obs_frame),
        MedicalObservationGlass {
            material: obs_mat.clone(),
            base_emissive: obs_emissive,
        },
        Mesh3d(
            ctx.meshes
                .add(build_beveled_cuboid(Vec3::new(2.70, 1.08, 0.04), 0.006)),
        ),
        MeshMaterial3d(obs_mat),
        Transform::from_xyz(0.0, 0.0, 0.025),
    ));

    // 2. Articulated overhead surgical exam lamp boom & multi-pod ring head.
    let lamp_root_pos = Vec3::new(0.0, 2.34, -0.82);
    let lamp_root = ctx
        .commands
        .spawn((
            ChamberEntity,
            ChamberWallSegment {
                closed_pos: lamp_root_pos,
                retracted_pos: lamp_root_pos + Vec3::new(0.0, 2.8, 0.0),
                retract_when_dome: true,
            },
            Transform::from_translation(lamp_root_pos).with_rotation(Quat::from_rotation_x(0.24)),
            Visibility::default(),
        ))
        .id();

    // Ceiling mount column + articulated elbow strut + surgical lamp housing ring.
    ctx.commands.spawn((
        ChamberEntity,
        ChildOf(lamp_root),
        Mesh3d(
            ctx.meshes
                .add(Cylinder::new(0.032, 0.62).mesh().resolution(16)),
        ),
        MeshMaterial3d(chrome_mat.clone()),
        Transform::from_xyz(0.0, 0.34, -0.06),
    ));
    ctx.commands.spawn((
        ChamberEntity,
        ChildOf(lamp_root),
        Mesh3d(
            ctx.meshes.add(
                Torus::new(0.26, 0.34)
                    .mesh()
                    .minor_resolution(12)
                    .major_resolution(32),
            ),
        ),
        MeshMaterial3d(steel_mat.clone()),
        Transform::IDENTITY,
    ));
    // Batch all 6 circular surgical lamp lens pods into a single draw call for PCVR stereo efficiency.
    let mut pod_parts = Vec::with_capacity(6);
    for i in 0..6u32 {
        let angle = (i as f32 / 6.0) * TAU;
        pod_parts.push((
            Cylinder::new(0.048, 0.024).mesh().resolution(14).into(),
            Transform::from_xyz(angle.cos() * 0.24, -0.03, angle.sin() * 0.24),
        ));
    }
    let pod_emissive = LinearRgba::new(0.32, 0.92, 0.86, 1.0);
    let pod_mat = ctx.materials.add(StandardMaterial {
        base_color: Color::srgb(0.84, 0.98, 0.96),
        emissive: pod_emissive,
        perceptual_roughness: 0.14,
        ..Default::default()
    });
    ctx.commands.spawn((
        ChamberEntity,
        ChildOf(lamp_root),
        MedicalSurgicalLampPod {
            material: pod_mat.clone(),
            base_emissive: pod_emissive,
        },
        Mesh3d(ctx.meshes.add(merge_meshes(&pod_parts))),
        MeshMaterial3d(pod_mat),
        Transform::IDENTITY,
    ));

    // 3. IV / Sedative Infusion Stand (Right Periphery).
    let iv_root_pos = Vec3::new(1.18, 0.0, -1.28);
    let iv_root = ctx
        .commands
        .spawn((
            ChamberEntity,
            ChamberWallSegment {
                closed_pos: iv_root_pos,
                retracted_pos: iv_root_pos + Vec3::new(3.2, 0.0, 0.0),
                retract_when_dome: true,
            },
            Transform::from_translation(iv_root_pos).with_rotation(Quat::from_rotation_y(-0.42)),
            Visibility::default(),
        ))
        .id();

    // Rolling stainless base + batched chrome pole/cross-bar + batched twin IV bags.
    ctx.commands.spawn((
        ChamberEntity,
        ChildOf(iv_root),
        Mesh3d(
            ctx.meshes
                .add(Cylinder::new(0.22, 0.05).mesh().resolution(18)),
        ),
        MeshMaterial3d(steel_mat.clone()),
        Transform::from_xyz(0.0, 0.03, 0.0),
    ));
    let iv_pole_mesh = ctx.meshes.add(merge_meshes(&[
        (
            Cylinder::new(0.018, 2.02).mesh().resolution(14).into(),
            Transform::from_xyz(0.0, 1.04, 0.0),
        ),
        (
            build_beveled_cuboid(Vec3::new(0.36, 0.022, 0.022), 0.005),
            Transform::from_xyz(0.0, 2.02, 0.0),
        ),
    ]));
    ctx.commands.spawn((
        ChamberEntity,
        ChildOf(iv_root),
        Mesh3d(iv_pole_mesh),
        MeshMaterial3d(chrome_mat.clone()),
        Transform::IDENTITY,
    ));

    // Primary & secondary translucent sedative IV bags (batched) + descending glowing meniscus.
    let iv_bags_mesh = ctx.meshes.add(merge_meshes(&[
        (
            build_beveled_cuboid(Vec3::new(0.14, 0.24, 0.055), 0.018),
            Transform::from_xyz(-0.12, 1.84, 0.0),
        ),
        (
            build_beveled_cuboid(Vec3::new(0.14, 0.24, 0.055), 0.018),
            Transform::from_xyz(0.12, 1.84, 0.0),
        ),
    ]));
    ctx.commands.spawn((
        ChamberEntity,
        ChildOf(iv_root),
        Mesh3d(iv_bags_mesh),
        MeshMaterial3d(clear_glass_mat.clone()),
        Transform::IDENTITY,
    ));
    let meniscus_emissive = LinearRgba::new(0.14, 0.66, 0.60, 1.0);
    let meniscus_mat = ctx.materials.add(StandardMaterial {
        base_color: Color::srgba(0.24, 0.90, 0.82, 0.82),
        emissive: meniscus_emissive,
        perceptual_roughness: 0.18,
        alpha_mode: bevy::material::AlphaMode::Blend,
        ..Default::default()
    });
    ctx.commands.spawn((
        ChamberEntity,
        ChildOf(iv_root),
        MedicalIvMeniscus {
            full_y: 1.90,
            empty_y: 1.77,
        },
        SleepFadeEmissive {
            material: meniscus_mat.clone(),
            base_emissive: meniscus_emissive,
        },
        Mesh3d(
            ctx.meshes
                .add(build_beveled_cuboid(Vec3::new(0.115, 0.09, 0.042), 0.010)),
        ),
        MeshMaterial3d(meniscus_mat),
        Transform::from_xyz(-0.12, 1.88, 0.0),
    ));

    // Translucent drip chamber pulsing on breath_phase + animated falling sedative droplet.
    let drip_emissive = LinearRgba::new(0.16, 0.88, 0.78, 1.0);
    let drip_mat = ctx.materials.add(StandardMaterial {
        base_color: Color::srgba(0.36, 0.94, 0.88, 0.52),
        emissive: drip_emissive,
        perceptual_roughness: 0.12,
        alpha_mode: bevy::material::AlphaMode::Blend,
        ..Default::default()
    });
    ctx.commands.spawn((
        ChamberEntity,
        ChildOf(iv_root),
        MedicalIvDripChamber {
            material: drip_mat.clone(),
            base_emissive: drip_emissive,
        },
        Mesh3d(
            ctx.meshes
                .add(Cylinder::new(0.022, 0.12).mesh().resolution(14)),
        ),
        MeshMaterial3d(drip_mat),
        Transform::from_xyz(-0.12, 1.63, 0.0),
    ));
    let drop_emissive = LinearRgba::new(0.36, 1.0, 0.90, 1.0);
    let drop_mat = ctx.materials.add(StandardMaterial {
        base_color: Color::srgb(0.60, 1.0, 0.94),
        emissive: drop_emissive,
        perceptual_roughness: 0.10,
        ..Default::default()
    });
    ctx.commands.spawn((
        ChamberEntity,
        ChildOf(iv_root),
        MedicalIvDroplet {
            top_y: 1.675,
            bottom_y: 1.585,
        },
        SleepFadeEmissive {
            material: drop_mat.clone(),
            base_emissive: drop_emissive,
        },
        Mesh3d(ctx.meshes.add(Sphere::new(0.011).mesh().ico(1).unwrap())),
        MeshMaterial3d(drop_mat),
        Transform::from_xyz(-0.12, 1.675, 0.0),
    ));

    // 4. Bedside Vital Signs & Live EEG Monitor Cart (Left Periphery).
    let cart_pos = Vec3::new(-1.24, 0.0, -1.32);
    let cart_root = ctx
        .commands
        .spawn((
            ChamberEntity,
            ChamberWallSegment {
                closed_pos: cart_pos,
                retracted_pos: cart_pos + Vec3::new(-3.2, 0.0, 0.0),
                retract_when_dome: true,
            },
            Transform::from_translation(cart_pos).with_rotation(Quat::from_rotation_y(0.56)),
            Visibility::default(),
        ))
        .id();

    // Rolling cart pedestal + equipment shelf + monitor housing.
    ctx.commands.spawn((
        ChamberEntity,
        ChildOf(cart_root),
        Mesh3d(
            ctx.meshes
                .add(build_beveled_cuboid(Vec3::new(0.54, 0.86, 0.42), 0.018)),
        ),
        MeshMaterial3d(steel_mat.clone()),
        Transform::from_xyz(0.0, 0.45, 0.0),
    ));
    ctx.commands.spawn((
        ChamberEntity,
        ChildOf(cart_root),
        Mesh3d(
            ctx.meshes
                .add(build_beveled_cuboid(Vec3::new(0.48, 0.18, 0.04), 0.008)),
        ),
        MeshMaterial3d(teal_trim_mat.clone()),
        Transform::from_xyz(0.0, 0.66, 0.21),
    ));
    ctx.commands.spawn((
        ChamberEntity,
        ChildOf(cart_root),
        Mesh3d(
            ctx.meshes
                .add(build_beveled_cuboid(Vec3::new(0.58, 0.42, 0.12), 0.016)),
        ),
        MeshMaterial3d(dark_bezel_mat.clone()),
        Transform::from_xyz(0.0, 1.18, 0.02),
    ));

    // Live EEG / Vital-Signs Oscilloscope screen driven by AudioTelemetry (`CrtOscilloscopeMaterial`).
    // Use `build_curved_crt_glass_mesh` so `[0..1]` UVs are perfectly centered on the display glass.
    let eeg_screen_mesh = ctx
        .meshes
        .add(build_curved_crt_glass_mesh(0.42, 0.30, 0.012));
    if let Some(crt_mats) = ctx.crt_materials.as_deref_mut() {
        let eeg_tint = [0.24_f32, 0.94, 0.76];
        let eeg_mat = crt_mats.add(CrtOscilloscopeMaterial {
            uniform: CrtOscilloscopeUniform {
                phosphor_color: Vec4::new(eeg_tint[0], eeg_tint[1], eeg_tint[2], 1.0),
                ..Default::default()
            },
        });
        ctx.commands.spawn((
            ChamberEntity,
            ChildOf(cart_root),
            AuxCrtMonitorSurface {
                crt_handle: eeg_mat.clone(),
                phosphor_tint: eeg_tint,
                phase_offset: 0.25,
            },
            Mesh3d(eeg_screen_mesh),
            MeshMaterial3d(eeg_mat),
            Transform::from_xyz(-0.045, 1.18, 0.084),
        ));
    } else {
        let fallback_eeg = ctx.materials.add(StandardMaterial {
            base_color: Color::srgb(0.08, 0.34, 0.30),
            emissive: LinearRgba::new(0.16, 0.78, 0.64, 1.0),
            ..Default::default()
        });
        ctx.commands.spawn((
            ChamberEntity,
            ChildOf(cart_root),
            Mesh3d(eeg_screen_mesh),
            MeshMaterial3d(fallback_eeg),
            Transform::from_xyz(-0.045, 1.18, 0.084),
        ));
    }

    // 4 stacked Sedation Depth bars alongside the EEG display (`AWAKE -> DEEP SEDATION`).
    let sed_bar_mesh = ctx
        .meshes
        .add(build_beveled_cuboid(Vec3::new(0.075, 0.052, 0.018), 0.004));
    for tier in 0..4u8 {
        let y_bar = 1.06 + (tier as f32) * 0.078;
        let bar_emissive = LinearRgba::new(0.18, 0.92, 0.78, 1.0);
        let bar_mat = ctx.materials.add(StandardMaterial {
            base_color: Color::srgb(0.10, 0.32, 0.30),
            emissive: bar_emissive,
            perceptual_roughness: 0.18,
            ..Default::default()
        });
        ctx.commands.spawn((
            ChamberEntity,
            ChildOf(cart_root),
            MedicalSedationBar {
                tier_index: tier,
                material: bar_mat.clone(),
                base_emissive: bar_emissive,
            },
            Mesh3d(sed_bar_mesh.clone()),
            MeshMaterial3d(bar_mat),
            Transform::from_xyz(0.22, y_bar, 0.082),
        ));
    }

    // 5. Anesthesia Flowmeter & Vaporizer Console (Left-Rear).
    let gas_pos = Vec3::new(-1.42, 0.0, -2.12);
    let gas_root = ctx
        .commands
        .spawn((
            ChamberEntity,
            ChamberWallSegment {
                closed_pos: gas_pos,
                retracted_pos: gas_pos + Vec3::new(-3.2, 0.0, -1.5),
                retract_when_dome: true,
            },
            Transform::from_translation(gas_pos).with_rotation(Quat::from_rotation_y(0.45)),
            Visibility::default(),
        ))
        .id();

    ctx.commands.spawn((
        ChamberEntity,
        ChildOf(gas_root),
        Mesh3d(
            ctx.meshes
                .add(build_beveled_cuboid(Vec3::new(0.56, 1.02, 0.44), 0.016)),
        ),
        MeshMaterial3d(steel_mat.clone()),
        Transform::from_xyz(0.0, 0.52, 0.0),
    ));
    // Twin glass rotameter tubes (batched) + floating glowing bobbins synced to breath_phase & Fractionation.
    let tubes_mesh = ctx.meshes.add(merge_meshes(&[
        (
            Cylinder::new(0.024, 0.38).mesh().resolution(14).into(),
            Transform::from_xyz(-0.09, 1.24, 0.10),
        ),
        (
            Cylinder::new(0.024, 0.38).mesh().resolution(14).into(),
            Transform::from_xyz(0.09, 1.24, 0.10),
        ),
    ]));
    ctx.commands.spawn((
        ChamberEntity,
        ChildOf(gas_root),
        Mesh3d(tubes_mesh),
        MeshMaterial3d(clear_glass_mat.clone()),
        Transform::IDENTITY,
    ));
    let bobbin_mesh = ctx
        .meshes
        .add(Cylinder::new(0.015, 0.024).mesh().resolution(12));
    let bob_emissive = LinearRgba::new(0.22, 0.88, 0.78, 1.0);
    for (tube_idx, x_tube) in [(0u8, -0.09_f32), (1u8, 0.09)] {
        let bob_mat = ctx.materials.add(StandardMaterial {
            base_color: Color::srgb(0.42, 0.98, 0.88),
            emissive: bob_emissive,
            perceptual_roughness: 0.16,
            ..Default::default()
        });
        ctx.commands.spawn((
            ChamberEntity,
            ChildOf(gas_root),
            MedicalFlowBobbin {
                tube_index: tube_idx,
                base_y: 1.12,
                travel_y: 0.22,
            },
            SleepFadeEmissive {
                material: bob_mat.clone(),
                base_emissive: bob_emissive,
            },
            Mesh3d(bobbin_mesh.clone()),
            MeshMaterial3d(bob_mat),
            Transform::from_xyz(x_tube, 1.18, 0.10),
        ));
    }

    // 6. Minimalist Hospital Wall Clock (Upper Right).
    let clock_pos = Vec3::new(1.88, 2.08, -2.96);
    let clock_root = ctx
        .commands
        .spawn((
            ChamberEntity,
            ChamberWallSegment {
                closed_pos: clock_pos,
                retracted_pos: clock_pos + Vec3::new(0.0, 0.0, -3.8),
                retract_when_dome: true,
            },
            Transform::from_translation(clock_pos),
            Visibility::default(),
        ))
        .id();
    ctx.commands.spawn((
        ChamberEntity,
        ChildOf(clock_root),
        Mesh3d(
            ctx.meshes.add(
                Torus::new(0.19, 0.22)
                    .mesh()
                    .minor_resolution(10)
                    .major_resolution(28),
            ),
        ),
        MeshMaterial3d(chrome_mat),
        Transform::from_rotation(Quat::from_rotation_x(FRAC_PI_2)),
    ));
    let clock_face_mat = ctx.materials.add(StandardMaterial {
        base_color: Color::srgb(0.82, 0.88, 0.88),
        perceptual_roughness: 0.45,
        ..Default::default()
    });
    ctx.commands.spawn((
        ChamberEntity,
        ChildOf(clock_root),
        Mesh3d(
            ctx.meshes
                .add(Cylinder::new(0.19, 0.02).mesh().resolution(24)),
        ),
        MeshMaterial3d(clock_face_mat),
        Transform::from_xyz(0.0, 0.0, -0.01).with_rotation(Quat::from_rotation_x(FRAC_PI_2)),
    ));
    // Offset clock hand meshes from pivot base (+Y) so they sweep properly around the dial center.
    let minute_hand_mesh = ctx.meshes.add(merge_meshes(&[(
        build_beveled_cuboid(Vec3::new(0.012, 0.14, 0.008), 0.002),
        Transform::from_xyz(0.0, 0.058, 0.0),
    )]));
    let hour_hand_mesh = ctx.meshes.add(merge_meshes(&[(
        build_beveled_cuboid(Vec3::new(0.016, 0.095, 0.008), 0.002),
        Transform::from_xyz(0.0, 0.038, 0.0),
    )]));
    ctx.commands.spawn((
        ChamberEntity,
        ChildOf(clock_root),
        MedicalWallClockHand {
            is_minute_hand: true,
        },
        Mesh3d(minute_hand_mesh),
        MeshMaterial3d(dark_bezel_mat.clone()),
        Transform::from_xyz(0.0, 0.0, 0.014),
    ));
    ctx.commands.spawn((
        ChamberEntity,
        ChildOf(clock_root),
        MedicalWallClockHand {
            is_minute_hand: false,
        },
        Mesh3d(hour_hand_mesh),
        MeshMaterial3d(teal_trim_mat),
        Transform::from_xyz(0.0, 0.0, 0.018),
    ));

    // 7. SterileMedical reclining exam chair, wide padded medical straps & focal visor gantry.
    spawn_detailed_conditioning_chair(
        ctx.commands,
        ctx.meshes,
        ctx.materials,
        tex,
        RestraintTheme::SterileMedical,
        ctx.armrest_layout,
    );
    spawn_detailed_restraints(
        ctx.commands,
        ctx.meshes,
        ctx.materials,
        tex,
        RestraintTheme::SterileMedical,
        false,
        ctx.armrest_layout,
    );
    spawn_detailed_visor_gantry(
        ctx.commands,
        ctx.meshes,
        ctx.materials,
        tex,
        RestraintTheme::SterileMedical,
        eye,
        visor_dist,
        1.85,
        false,
    );

    // 8. Soft surgical mint/aqua 8-zone reactive border strips & dimmed clinical key light.
    spawn_chamber_reactive_strips_and_key_light(
        ctx.commands,
        ctx.meshes,
        ctx.materials,
        Color::srgb(0.46, 0.94, 0.86),
        860.0,
    );

    info!(
        target: "comply::visuals",
        visor_distance_m = visor_dist,
        "Spawned Neuro-Sedation Suite medical chamber (exam lamp, IV drip stand, live EEG cart & flowmeter)"
    );
}

/// Recessed overhead quiet-room skylight diffuser panel breathing softly in **Medical Padded Cell** (`FEAT-43`).
#[derive(Component, Debug, Clone)]
pub struct PaddedCellCeilingDiffuser {
    pub material: Handle<StandardMaterial>,
    pub base_emissive: LinearRgba,
}

/// Flush backlit frosted one-way polycarbonate observation slit / security seal in **Medical Padded Cell** (`FEAT-43`).
#[derive(Component, Debug, Clone)]
pub struct PaddedCellObservationSlit {
    pub material: Handle<StandardMaterial>,
    pub base_emissive: LinearRgba,
}

/// Flush 3-tier stillness/quietness indicator bar mounted behind clear acrylic in **Medical Padded Cell** (`FEAT-43`).
#[derive(Component, Debug, Clone)]
pub struct PaddedCellQuietnessBar {
    pub tier_index: u8,
    pub material: Handle<StandardMaterial>,
    pub base_emissive: LinearRgba,
}

/// Built-in 7th environment: **Medical Padded Cell** (`padded_cell`, `< 55k` tris).
pub struct PaddedCellEnvironment;

impl EnvironmentFactory for PaddedCellEnvironment {
    fn descriptor(&self) -> EnvironmentDescriptor {
        resolve_environment_descriptor(ENV_PADDED_CELL)
    }

    fn spawn(&self, ctx: &mut EnvironmentSpawnContext<'_, '_, '_>) {
        spawn_padded_cell_geometry(ctx);
    }
}

fn spawn_padded_cell_geometry(ctx: &mut EnvironmentSpawnContext<'_, '_, '_>) {
    let eye = DEFAULT_WORLD_EYE_ORIGIN;
    let visor_dist = ctx
        .visor_distance_m
        .clamp(MIN_FOCAL_CONVERGENCE_M, MAX_FOCAL_CONVERGENCE_M);
    let tex = ctx.procedural_textures;
    let vinyl_n = tex.map(|t| t.quilted_vinyl_normal.clone());
    let vinyl_mr = tex.map(|t| t.quilted_vinyl_mr.clone());
    let metal_n = tex.map(|t| t.brushed_metal_normal.clone());
    let metal_mr = tex.map(|t| t.brushed_metal_mr.clone());

    let padded_wall_mat = ctx.materials.add(StandardMaterial {
        base_color: Color::srgb(0.68, 0.67, 0.63),
        perceptual_roughness: 0.50,
        metallic: 0.02,
        normal_map_texture: vinyl_n.clone(),
        metallic_roughness_texture: vinyl_mr.clone(),
        ..Default::default()
    });
    let floor_mat = ctx.materials.add(StandardMaterial {
        base_color: Color::srgb(0.46, 0.48, 0.46),
        perceptual_roughness: 0.58,
        metallic: 0.02,
        normal_map_texture: vinyl_n,
        metallic_roughness_texture: vinyl_mr,
        ..Default::default()
    });
    let seam_trim_mat = ctx.materials.add(StandardMaterial {
        base_color: Color::srgb(0.32, 0.35, 0.36),
        perceptual_roughness: 0.54,
        metallic: 0.12,
        ..Default::default()
    });
    let satin_alu_mat = ctx.materials.add(StandardMaterial {
        base_color: Color::srgb(0.74, 0.75, 0.73),
        perceptual_roughness: 0.32,
        metallic: 0.78,
        normal_map_texture: metal_n,
        metallic_roughness_texture: metal_mr,
        ..Default::default()
    });
    let door_seal_mat = ctx.materials.add(StandardMaterial {
        base_color: Color::srgb(0.24, 0.27, 0.28),
        perceptual_roughness: 0.66,
        metallic: 0.06,
        ..Default::default()
    });

    // 1. Cushioned vinyl safety floor mat (retractable for VR180/360 dome playback).
    let floor_pos = Vec3::new(0.0, 0.0, -0.55);
    ctx.commands.spawn((
        ChamberEntity,
        ChamberWallSegment {
            closed_pos: floor_pos,
            retracted_pos: floor_pos + Vec3::new(0.0, -5.2, 0.0),
            retract_when_dome: true,
        },
        Mesh3d(ctx.meshes.add(Plane3d::default().mesh().size(4.8, 5.2))),
        MeshMaterial3d(floor_mat),
        Transform::from_translation(floor_pos),
        Visibility::Inherited,
    ));

    // 2. Diamond-quilted floor-to-ceiling soft walls (`x = ±2.15`, `z ∈ [-3.05, 1.95]`, `y ∈ [0, 2.85]`).
    let mut left_parts: Vec<(Mesh, Transform)> = Vec::new();
    for z in [-2.05_f32, -0.75, 0.65] {
        // Batched soft cushion bays on the left wall (framing the upper-mid observation window).
        let panel_h = if (z - (-0.75)).abs() < 0.1 {
            1.15
        } else {
            2.74
        };
        let panel_y = if (z - (-0.75)).abs() < 0.1 {
            -0.82
        } else {
            0.0
        };
        left_parts.push((
            build_beveled_cuboid(Vec3::new(0.16, panel_h, 1.24), 0.032),
            Transform::from_xyz(0.0, panel_y, z + 0.55),
        ));
    }
    // Cushion panel directly above the observation slit on the left wall (`y = 2.08..2.80`).
    left_parts.push((
        build_beveled_cuboid(Vec3::new(0.16, 0.72, 1.24), 0.028),
        Transform::from_xyz(0.0, 1.00, -0.20),
    ));

    let left_wall_pos = Vec3::new(-2.15, 1.42, -0.55);
    let left_wall = ctx
        .commands
        .spawn((
            ChamberEntity,
            ChamberWallSegment {
                closed_pos: left_wall_pos,
                retracted_pos: left_wall_pos + Vec3::new(-3.8, 0.0, 0.0),
                retract_when_dome: true,
            },
            Mesh3d(ctx.meshes.add(merge_meshes(&left_parts))),
            MeshMaterial3d(padded_wall_mat.clone()),
            Transform::from_translation(left_wall_pos),
            Visibility::Inherited,
        ))
        .id();

    // Recessed frosted polycarbonate one-way observation slit on left wall (`x = -2.07`, eye-level `1.62m`).
    let obs_emissive = LinearRgba::new(0.16, 0.30, 0.32, 1.0);
    let obs_mat = ctx.materials.add(StandardMaterial {
        base_color: Color::srgb(0.62, 0.76, 0.78),
        emissive: obs_emissive,
        perceptual_roughness: 0.30,
        metallic: 0.05,
        ..Default::default()
    });
    let mut obs_bezel_parts = Vec::new();
    for dy in [-0.26_f32, 0.26] {
        obs_bezel_parts.push((
            build_beveled_cuboid(Vec3::new(0.05, 0.045, 1.16), 0.008),
            Transform::from_xyz(0.06, 0.20 + dy, -0.20),
        ));
    }
    for dz in [-0.56_f32, 0.56] {
        obs_bezel_parts.push((
            build_beveled_cuboid(Vec3::new(0.05, 0.52, 0.045), 0.008),
            Transform::from_xyz(0.06, 0.20, -0.20 + dz),
        ));
    }
    ctx.commands.spawn((
        ChamberEntity,
        ChildOf(left_wall),
        Mesh3d(ctx.meshes.add(merge_meshes(&obs_bezel_parts))),
        MeshMaterial3d(satin_alu_mat.clone()),
        Transform::IDENTITY,
    ));
    ctx.commands.spawn((
        ChamberEntity,
        ChildOf(left_wall),
        PaddedCellObservationSlit {
            material: obs_mat.clone(),
            base_emissive: obs_emissive,
        },
        Mesh3d(
            ctx.meshes
                .add(build_beveled_cuboid(Vec3::new(0.024, 0.44, 1.04), 0.006)),
        ),
        MeshMaterial3d(obs_mat),
        Transform::from_xyz(0.05, 0.20, -0.20),
    ));

    // Right padded wall with flush cushioned security door & calm magnetic-seal indicator.
    let mut right_parts: Vec<(Mesh, Transform)> = Vec::new();
    for z in [-2.05_f32, -0.75, 0.65] {
        right_parts.push((
            build_beveled_cuboid(Vec3::new(0.16, 2.74, 1.24), 0.032),
            Transform::from_xyz(0.0, 0.0, z + 0.55),
        ));
    }
    let right_wall_pos = Vec3::new(2.15, 1.42, -0.55);
    let right_wall = ctx
        .commands
        .spawn((
            ChamberEntity,
            ChamberWallSegment {
                closed_pos: right_wall_pos,
                retracted_pos: right_wall_pos + Vec3::new(3.8, 0.0, 0.0),
                retract_when_dome: true,
            },
            Mesh3d(ctx.meshes.add(merge_meshes(&right_parts))),
            MeshMaterial3d(padded_wall_mat.clone()),
            Transform::from_translation(right_wall_pos),
            Visibility::Inherited,
        ))
        .id();

    let door_gasket_parts = [
        (
            build_beveled_cuboid(Vec3::new(0.025, 2.18, 0.035), 0.006),
            Transform::from_xyz(-0.085, -0.26, -0.68),
        ),
        (
            build_beveled_cuboid(Vec3::new(0.025, 2.18, 0.035), 0.006),
            Transform::from_xyz(-0.085, -0.26, 0.28),
        ),
        (
            build_beveled_cuboid(Vec3::new(0.025, 0.035, 1.00), 0.006),
            Transform::from_xyz(-0.085, 0.82, -0.20),
        ),
    ];
    ctx.commands.spawn((
        ChamberEntity,
        ChildOf(right_wall),
        Mesh3d(ctx.meshes.add(merge_meshes(&door_gasket_parts))),
        MeshMaterial3d(door_seal_mat),
        Transform::IDENTITY,
    ));
    let seal_led_emissive = LinearRgba::new(0.14, 0.42, 0.34, 1.0);
    let seal_led_mat = ctx.materials.add(StandardMaterial {
        base_color: Color::srgb(0.28, 0.62, 0.52),
        emissive: seal_led_emissive,
        perceptual_roughness: 0.28,
        ..Default::default()
    });
    ctx.commands.spawn((
        ChamberEntity,
        ChildOf(right_wall),
        PaddedCellObservationSlit {
            material: seal_led_mat.clone(),
            base_emissive: seal_led_emissive,
        },
        Mesh3d(
            ctx.meshes
                .add(build_beveled_cuboid(Vec3::new(0.02, 0.14, 0.035), 0.005)),
        ),
        MeshMaterial3d(seal_led_mat),
        Transform::from_xyz(-0.09, 0.18, -0.64),
    ));

    // 3. Front wall behind focal display (`z = -3.05`) with recessed beveled acrylic display bay + Rear wall (`z = 1.95`).
    let front_wall_pos = Vec3::new(0.0, 1.42, -3.05);
    let front_wall_parts = [
        // Four padded wall bolsters framing a clear central bay around the focal screen.
        (
            build_beveled_cuboid(Vec3::new(1.42, 2.80, 0.18), 0.032),
            Transform::from_xyz(-1.44, 0.0, 0.0),
        ),
        (
            build_beveled_cuboid(Vec3::new(1.42, 2.80, 0.18), 0.032),
            Transform::from_xyz(1.44, 0.0, 0.0),
        ),
        (
            build_beveled_cuboid(Vec3::new(1.52, 0.82, 0.18), 0.028),
            Transform::from_xyz(0.0, -0.99, 0.0),
        ),
        (
            build_beveled_cuboid(Vec3::new(1.52, 0.66, 0.18), 0.028),
            Transform::from_xyz(0.0, 1.07, 0.0),
        ),
    ];
    let front_wall = ctx
        .commands
        .spawn((
            ChamberEntity,
            ChamberWallSegment {
                closed_pos: front_wall_pos,
                retracted_pos: front_wall_pos + Vec3::new(0.0, 0.0, -3.8),
                retract_when_dome: true,
            },
            Mesh3d(ctx.meshes.add(merge_meshes(&front_wall_parts))),
            MeshMaterial3d(padded_wall_mat.clone()),
            Transform::from_translation(front_wall_pos),
            Visibility::Inherited,
        ))
        .id();

    let bay_frame_parts = [
        (
            build_beveled_cuboid(Vec3::new(2.06, 0.055, 0.06), 0.010),
            Transform::from_xyz(0.0, 0.72, 0.08),
        ),
        (
            build_beveled_cuboid(Vec3::new(2.06, 0.055, 0.06), 0.010),
            Transform::from_xyz(0.0, -0.58, 0.08),
        ),
        (
            build_beveled_cuboid(Vec3::new(0.055, 1.35, 0.06), 0.010),
            Transform::from_xyz(-1.00, 0.07, 0.08),
        ),
        (
            build_beveled_cuboid(Vec3::new(0.055, 1.35, 0.06), 0.010),
            Transform::from_xyz(1.00, 0.07, 0.08),
        ),
    ];
    ctx.commands.spawn((
        ChamberEntity,
        ChildOf(front_wall),
        Mesh3d(ctx.meshes.add(merge_meshes(&bay_frame_parts))),
        MeshMaterial3d(satin_alu_mat.clone()),
        Transform::IDENTITY,
    ));

    // Flush 3-tier stillness/quietness meter on front-left corner trim.
    let quiet_base_emissive = LinearRgba::new(0.18, 0.64, 0.56, 1.0);
    for tier in 0u8..3 {
        let q_mat = ctx.materials.add(StandardMaterial {
            base_color: Color::srgb(0.24, 0.58, 0.52),
            emissive: quiet_base_emissive,
            perceptual_roughness: 0.25,
            ..Default::default()
        });
        ctx.commands.spawn((
            ChamberEntity,
            ChildOf(front_wall),
            PaddedCellQuietnessBar {
                tier_index: tier,
                material: q_mat.clone(),
                base_emissive: quiet_base_emissive,
            },
            Mesh3d(
                ctx.meshes
                    .add(build_beveled_cuboid(Vec3::new(0.12, 0.032, 0.022), 0.005)),
            ),
            MeshMaterial3d(q_mat),
            Transform::from_xyz(-1.58, -0.10 + (tier as f32) * 0.07, 0.10),
        ));
    }

    let rear_wall_pos = Vec3::new(0.0, 1.42, 1.95);
    ctx.commands.spawn((
        ChamberEntity,
        ChamberWallSegment {
            closed_pos: rear_wall_pos,
            retracted_pos: rear_wall_pos + Vec3::new(0.0, 0.0, 3.8),
            retract_when_dome: true,
        },
        Mesh3d(
            ctx.meshes
                .add(build_beveled_cuboid(Vec3::new(4.4, 2.85, 0.18), 0.032)),
        ),
        MeshMaterial3d(padded_wall_mat.clone()),
        Transform::from_translation(rear_wall_pos),
        Visibility::Inherited,
    ));

    // Corner floor seam cove rails (`ChamberWallSegment`).
    let seam_pos = Vec3::new(0.0, 0.03, -0.55);
    let seam_parts = [
        (
            build_beveled_cuboid(Vec3::new(0.08, 0.06, 4.9), 0.012),
            Transform::from_xyz(-2.06, 0.0, 0.0),
        ),
        (
            build_beveled_cuboid(Vec3::new(0.08, 0.06, 4.9), 0.012),
            Transform::from_xyz(2.06, 0.0, 0.0),
        ),
        (
            build_beveled_cuboid(Vec3::new(4.2, 0.06, 0.08), 0.012),
            Transform::from_xyz(0.0, 0.0, -2.44),
        ),
    ];
    ctx.commands.spawn((
        ChamberEntity,
        ChamberWallSegment {
            closed_pos: seam_pos,
            retracted_pos: seam_pos + Vec3::new(0.0, -5.0, 0.0),
            retract_when_dome: true,
        },
        Mesh3d(ctx.meshes.add(merge_meshes(&seam_parts))),
        MeshMaterial3d(seam_trim_mat),
        Transform::from_translation(seam_pos),
        Visibility::Inherited,
    ));

    // 4. Padded ceiling & recessed twilight ceiling skylight diffuser.
    let ceil_pos = Vec3::new(0.0, 2.86, -0.55);
    let ceil = ctx
        .commands
        .spawn((
            ChamberEntity,
            ChamberWallSegment {
                closed_pos: ceil_pos,
                retracted_pos: ceil_pos + Vec3::new(0.0, 3.2, 0.0),
                retract_when_dome: true,
            },
            Mesh3d(
                ctx.meshes
                    .add(build_beveled_cuboid(Vec3::new(4.4, 0.14, 5.1), 0.025)),
            ),
            MeshMaterial3d(padded_wall_mat),
            Transform::from_translation(ceil_pos),
            Visibility::Inherited,
        ))
        .id();

    let diffuser_emissive = LinearRgba::new(0.32, 0.36, 0.34, 1.0);
    let diffuser_mat = ctx.materials.add(StandardMaterial {
        base_color: Color::srgb(0.84, 0.86, 0.84),
        emissive: diffuser_emissive,
        perceptual_roughness: 0.35,
        ..Default::default()
    });
    ctx.commands.spawn((
        ChamberEntity,
        ChildOf(ceil),
        Mesh3d(
            ctx.meshes
                .add(build_beveled_cuboid(Vec3::new(1.56, 0.04, 1.56), 0.012)),
        ),
        MeshMaterial3d(satin_alu_mat),
        Transform::from_xyz(0.0, -0.06, -0.25),
    ));
    ctx.commands.spawn((
        ChamberEntity,
        ChildOf(ceil),
        PaddedCellCeilingDiffuser {
            material: diffuser_mat.clone(),
            base_emissive: diffuser_emissive,
        },
        Mesh3d(
            ctx.meshes
                .add(build_beveled_cuboid(Vec3::new(1.42, 0.02, 1.42), 0.008)),
        ),
        MeshMaterial3d(diffuser_mat),
        Transform::from_xyz(0.0, -0.075, -0.25),
    ));

    // 5. Institutional padded chair, parametric armrests, soft vinyl elastic restraints & visor gantry.
    spawn_detailed_conditioning_chair(
        ctx.commands,
        ctx.meshes,
        ctx.materials,
        tex,
        RestraintTheme::PaddedCellVinyl,
        ctx.armrest_layout,
    );
    spawn_detailed_restraints(
        ctx.commands,
        ctx.meshes,
        ctx.materials,
        tex,
        RestraintTheme::PaddedCellVinyl,
        false,
        ctx.armrest_layout,
    );
    spawn_detailed_visor_gantry(
        ctx.commands,
        ctx.meshes,
        ctx.materials,
        tex,
        RestraintTheme::PaddedCellVinyl,
        eye,
        visor_dist,
        1.85,
        false,
    );

    // 6. Soft sage-ivory 8-zone reactive strips & calm twilight key light (`#000000` on SleepFadeOut).
    spawn_chamber_reactive_strips_and_key_light(
        ctx.commands,
        ctx.meshes,
        ctx.materials,
        Color::srgb(0.76, 0.90, 0.86),
        720.0,
    );

    info!(
        target: "comply::visuals",
        visor_distance_m = visor_dist,
        "Spawned Medical Padded Cell quiet room (diamond-quilted vinyl panels, observation slit, ceiling diffuser & elastic vinyl restraints)"
    );
}

/// Hanging antique-brass ID tag on the front-right post of **Pet Play Kennel** swaying gently with breath (`FEAT-44`).
#[derive(Component, Debug, Clone)]
pub struct KennelHangingTag {
    pub base_rot: Quat,
    pub material: Handle<StandardMaterial>,
    pub base_emissive: LinearRgba,
}

/// Exterior overhead warm-amber kennel lamp dimming cleanly with depth and SleepFadeOut (`FEAT-44`).
#[derive(Component, Debug, Clone)]
pub struct KennelOverheadLamp {
    pub material: Handle<StandardMaterial>,
    pub base_emissive: LinearRgba,
}

/// Warm-gold training progress pip outside the front-right rail of **Pet Play Kennel** (`FEAT-44`).
#[derive(Component, Debug, Clone)]
pub struct KennelProgressPip {
    pub tier_index: u8,
    pub material: Handle<StandardMaterial>,
    pub base_emissive: LinearRgba,
}

/// Built-in 8th environment: **Pet Play Kennel** (`kennel_cage`, `< 58k` tris).
pub struct KennelCageEnvironment;

impl EnvironmentFactory for KennelCageEnvironment {
    fn descriptor(&self) -> EnvironmentDescriptor {
        resolve_environment_descriptor(ENV_KENNEL_CAGE)
    }

    fn spawn(&self, ctx: &mut EnvironmentSpawnContext<'_, '_, '_>) {
        spawn_kennel_cage_geometry(ctx);
    }
}

fn spawn_kennel_cage_geometry(ctx: &mut EnvironmentSpawnContext<'_, '_, '_>) {
    let eye = DEFAULT_WORLD_EYE_ORIGIN;
    let visor_dist = ctx
        .visor_distance_m
        .clamp(MIN_FOCAL_CONVERGENCE_M, MAX_FOCAL_CONVERGENCE_M);
    let tex = ctx.procedural_textures;
    let metal_n = tex.map(|t| t.brushed_metal_normal.clone());
    let metal_mr = tex.map(|t| t.brushed_metal_mr.clone());
    let velvet_n = tex.map(|t| t.quilted_velvet_normal.clone());
    let velvet_mr = tex.map(|t| t.quilted_velvet_mr.clone());

    let outer_wall_mat = ctx.materials.add(StandardMaterial {
        base_color: Color::srgb(0.11, 0.095, 0.088),
        perceptual_roughness: 0.78,
        metallic: 0.04,
        ..Default::default()
    });
    let outer_floor_mat = ctx.materials.add(StandardMaterial {
        base_color: Color::srgb(0.14, 0.11, 0.09),
        perceptual_roughness: 0.62,
        metallic: 0.06,
        ..Default::default()
    });
    let cage_steel_mat = ctx.materials.add(StandardMaterial {
        base_color: Color::srgb(0.10, 0.105, 0.115),
        perceptual_roughness: 0.44,
        metallic: 0.78,
        normal_map_texture: metal_n.clone(),
        metallic_roughness_texture: metal_mr.clone(),
        ..Default::default()
    });
    let brass_mat = ctx.materials.add(StandardMaterial {
        base_color: Color::srgb(0.76, 0.58, 0.26),
        perceptual_roughness: 0.24,
        metallic: 0.90,
        normal_map_texture: metal_n.clone(),
        ..Default::default()
    });
    let steel_bowl_mat = ctx.materials.add(StandardMaterial {
        base_color: Color::srgb(0.78, 0.80, 0.82),
        perceptual_roughness: 0.18,
        metallic: 0.92,
        normal_map_texture: metal_n,
        metallic_roughness_texture: metal_mr,
        ..Default::default()
    });
    let plush_bed_mat = ctx.materials.add(StandardMaterial {
        base_color: Color::srgb(0.22, 0.15, 0.12),
        perceptual_roughness: 0.86,
        metallic: 0.02,
        normal_map_texture: velvet_n,
        metallic_roughness_texture: velvet_mr,
        ..Default::default()
    });
    let rubber_tray_mat = ctx.materials.add(StandardMaterial {
        base_color: Color::srgb(0.06, 0.06, 0.065),
        perceptual_roughness: 0.72,
        metallic: 0.05,
        ..Default::default()
    });

    // 1. Warm twilight outer room floor & walls (retractable for VR180/360 dome playback).
    let floor_pos = Vec3::new(0.0, 0.0, -0.45);
    ctx.commands.spawn((
        ChamberEntity,
        ChamberWallSegment {
            closed_pos: floor_pos,
            retracted_pos: floor_pos + Vec3::new(0.0, -5.4, 0.0),
            retract_when_dome: true,
        },
        Mesh3d(ctx.meshes.add(Plane3d::default().mesh().size(6.4, 6.4))),
        MeshMaterial3d(outer_floor_mat),
        Transform::from_translation(floor_pos),
        Visibility::Inherited,
    ));

    let side_outer_mesh = ctx
        .meshes
        .add(build_beveled_cuboid(Vec3::new(0.14, 3.15, 6.0), 0.015));
    let front_outer_mesh = ctx
        .meshes
        .add(build_beveled_cuboid(Vec3::new(6.0, 3.15, 0.14), 0.015));
    for (x, dir) in [(-2.95_f32, -1.0_f32), (2.95, 1.0)] {
        let pos = Vec3::new(x, 1.57, -0.45);
        ctx.commands.spawn((
            ChamberEntity,
            ChamberWallSegment {
                closed_pos: pos,
                retracted_pos: pos + Vec3::new(dir * 4.2, 0.0, 0.0),
                retract_when_dome: true,
            },
            Mesh3d(side_outer_mesh.clone()),
            MeshMaterial3d(outer_wall_mat.clone()),
            Transform::from_translation(pos),
            Visibility::Inherited,
        ));
    }
    for (z, dir) in [(-3.35_f32, -1.0_f32), (2.45, 1.0)] {
        let pos = Vec3::new(0.0, 1.57, z);
        ctx.commands.spawn((
            ChamberEntity,
            ChamberWallSegment {
                closed_pos: pos,
                retracted_pos: pos + Vec3::new(0.0, 0.0, dir * 4.2),
                retract_when_dome: true,
            },
            Mesh3d(front_outer_mesh.clone()),
            MeshMaterial3d(outer_wall_mat.clone()),
            Transform::from_translation(pos),
            Visibility::Inherited,
        ));
    }
    let ceil_pos = Vec3::new(0.0, 3.16, -0.45);
    ctx.commands.spawn((
        ChamberEntity,
        ChamberWallSegment {
            closed_pos: ceil_pos,
            retracted_pos: ceil_pos + Vec3::new(0.0, 3.4, 0.0),
            retract_when_dome: true,
        },
        Mesh3d(
            ctx.meshes
                .add(build_beveled_cuboid(Vec3::new(6.0, 0.14, 6.0), 0.015)),
        ),
        MeshMaterial3d(outer_wall_mat),
        Transform::from_translation(ceil_pos),
        Visibility::Inherited,
    ));

    // 2. Heavy-duty powder-coated steel wire kennel enclosure (`x = ±1.65`, `z ∈ [-1.65, 1.35]`, `h = 2.35m`).
    let vbar_mesh: Mesh = Cylinder::new(0.011, 2.26).mesh().resolution(8).into();
    let corner_post_mesh = build_beveled_cuboid(Vec3::new(0.055, 2.36, 0.055), 0.008);

    // Side kennel walls (batched per retractable side).
    for (x, dir) in [(-1.65_f32, -1.0_f32), (1.65, 1.0)] {
        let mut parts: Vec<(Mesh, Transform)> = Vec::new();
        for z_rel in [-1.50_f32, 1.50] {
            parts.push((
                corner_post_mesh.clone(),
                Transform::from_xyz(0.0, 0.0, z_rel),
            ));
        }
        for y_rel in [-1.12_f32, -0.35, 0.42, 1.14] {
            parts.push((
                build_beveled_cuboid(Vec3::new(0.032, 0.032, 3.04), 0.006),
                Transform::from_xyz(0.0, y_rel, 0.0),
            ));
        }
        for i in -6i32..=6 {
            let z_rel = (i as f32) * 0.22;
            parts.push((vbar_mesh.clone(), Transform::from_xyz(0.0, 0.0, z_rel)));
        }

        let pos = Vec3::new(x, 1.18, -0.15);
        let wall = ctx
            .commands
            .spawn((
                ChamberEntity,
                ChamberWallSegment {
                    closed_pos: pos,
                    retracted_pos: pos + Vec3::new(dir * 3.8, 0.0, 0.0),
                    retract_when_dome: true,
                },
                Mesh3d(ctx.meshes.add(merge_meshes(&parts))),
                MeshMaterial3d(cage_steel_mat.clone()),
                Transform::from_translation(pos),
                Visibility::Inherited,
            ))
            .id();

        if dir > 0.0 {
            // Brass slide-bolt gate latch on the right kennel rail.
            let latch_parts = [
                (
                    build_beveled_cuboid(Vec3::new(0.05, 0.055, 0.24), 0.008),
                    Transform::from_xyz(-0.02, -0.05, -0.52),
                ),
                (
                    Cylinder::new(0.012, 0.16).mesh().resolution(8).into(),
                    Transform::from_xyz(-0.04, -0.05, -0.50)
                        .with_rotation(Quat::from_rotation_x(FRAC_PI_2)),
                ),
            ];
            ctx.commands.spawn((
                ChamberEntity,
                ChildOf(wall),
                Mesh3d(ctx.meshes.add(merge_meshes(&latch_parts))),
                MeshMaterial3d(brass_mat.clone()),
                Transform::IDENTITY,
            ));

            // Hanging antique-brass collar & ID disc swaying gently with breath_phase.
            let tag_emissive = LinearRgba::new(0.18, 0.12, 0.04, 1.0);
            let tag_mat = ctx.materials.add(StandardMaterial {
                base_color: Color::srgb(0.84, 0.66, 0.28),
                emissive: tag_emissive,
                perceptual_roughness: 0.22,
                metallic: 0.88,
                ..Default::default()
            });
            let tag_mesh = merge_meshes(&[
                (
                    Torus::new(0.006, 0.022)
                        .mesh()
                        .minor_resolution(6)
                        .major_resolution(12)
                        .into(),
                    Transform::from_xyz(0.0, -0.018, 0.0),
                ),
                (
                    Cylinder::new(0.042, 0.010).mesh().resolution(14).into(),
                    Transform::from_xyz(0.0, -0.068, 0.0)
                        .with_rotation(Quat::from_rotation_x(FRAC_PI_2)),
                ),
            ]);
            let base_rot = Quat::from_rotation_y(-0.35);
            ctx.commands.spawn((
                ChamberEntity,
                ChildOf(wall),
                KennelHangingTag {
                    base_rot,
                    material: tag_mat.clone(),
                    base_emissive: tag_emissive,
                },
                Mesh3d(ctx.meshes.add(tag_mesh)),
                MeshMaterial3d(tag_mat),
                Transform::from_xyz(-0.06, 0.42, -1.32).with_rotation(base_rot),
            ));

            // Exterior 4-pip warm-gold training progress indicator outside right front cage post.
            let pip_base_emissive = LinearRgba::new(0.92, 0.66, 0.18, 1.0);
            let pip_mesh = ctx
                .meshes
                .add(build_beveled_cuboid(Vec3::new(0.024, 0.042, 0.085), 0.005));
            for tier in 0u8..4 {
                let p_mat = ctx.materials.add(StandardMaterial {
                    base_color: Color::srgb(0.42, 0.30, 0.12),
                    emissive: pip_base_emissive,
                    perceptual_roughness: 0.28,
                    ..Default::default()
                });
                ctx.commands.spawn((
                    ChamberEntity,
                    ChildOf(wall),
                    KennelProgressPip {
                        tier_index: tier,
                        material: p_mat.clone(),
                        base_emissive: pip_base_emissive,
                    },
                    Mesh3d(pip_mesh.clone()),
                    MeshMaterial3d(p_mat),
                    Transform::from_xyz(0.06, -0.18 + (tier as f32) * 0.075, -1.38),
                ));
            }
        }
    }

    // Front kennel perimeter frame (keeps central `x ∈ [-1.32, 1.32], y ∈ [0.22, 2.24]` 100% open & unobstructed!).
    let mut front_cage_parts: Vec<(Mesh, Transform)> = Vec::new();
    for y_rel in [-1.12_f32, 1.14] {
        front_cage_parts.push((
            build_beveled_cuboid(Vec3::new(3.32, 0.04, 0.04), 0.008),
            Transform::from_xyz(0.0, y_rel, 0.0),
        ));
    }
    for x_rel in [-1.52_f32, -1.36, 1.36, 1.52] {
        front_cage_parts.push((vbar_mesh.clone(), Transform::from_xyz(x_rel, 0.0, 0.0)));
    }
    let front_cage_pos = Vec3::new(0.0, 1.18, -1.65);
    ctx.commands.spawn((
        ChamberEntity,
        ChamberWallSegment {
            closed_pos: front_cage_pos,
            retracted_pos: front_cage_pos + Vec3::new(0.0, 0.0, -3.8),
            retract_when_dome: true,
        },
        Mesh3d(ctx.meshes.add(merge_meshes(&front_cage_parts))),
        MeshMaterial3d(cage_steel_mat.clone()),
        Transform::from_translation(front_cage_pos),
        Visibility::Inherited,
    ));

    // Rear kennel grille (`z = +1.35`).
    let mut rear_cage_parts: Vec<(Mesh, Transform)> = Vec::new();
    for y_rel in [-1.12_f32, -0.35, 0.42, 1.14] {
        rear_cage_parts.push((
            build_beveled_cuboid(Vec3::new(3.32, 0.036, 0.036), 0.006),
            Transform::from_xyz(0.0, y_rel, 0.0),
        ));
    }
    for i in -6i32..=6 {
        rear_cage_parts.push((
            vbar_mesh.clone(),
            Transform::from_xyz((i as f32) * 0.24, 0.0, 0.0),
        ));
    }
    let rear_cage_pos = Vec3::new(0.0, 1.18, 1.35);
    ctx.commands.spawn((
        ChamberEntity,
        ChamberWallSegment {
            closed_pos: rear_cage_pos,
            retracted_pos: rear_cage_pos + Vec3::new(0.0, 0.0, 3.8),
            retract_when_dome: true,
        },
        Mesh3d(ctx.meshes.add(merge_meshes(&rear_cage_parts))),
        MeshMaterial3d(cage_steel_mat.clone()),
        Transform::from_translation(rear_cage_pos),
        Visibility::Inherited,
    ));

    // Ceiling kennel wire grid + exterior warm amber lamp (`y = 2.36..2.58`).
    let mut roof_parts: Vec<(Mesh, Transform)> = Vec::new();
    let roof_bar: Mesh = Cylinder::new(0.010, 3.28).mesh().resolution(8).into();
    for z_rel in [-1.35_f32, -0.90, -0.45, 0.0, 0.45, 0.90, 1.35] {
        roof_parts.push((
            roof_bar.clone(),
            Transform::from_xyz(0.0, 0.0, z_rel).with_rotation(Quat::from_rotation_z(FRAC_PI_2)),
        ));
    }
    let roof_cage_pos = Vec3::new(0.0, 2.36, -0.15);
    let roof = ctx
        .commands
        .spawn((
            ChamberEntity,
            ChamberWallSegment {
                closed_pos: roof_cage_pos,
                retracted_pos: roof_cage_pos + Vec3::new(0.0, 3.2, 0.0),
                retract_when_dome: true,
            },
            Mesh3d(ctx.meshes.add(merge_meshes(&roof_parts))),
            MeshMaterial3d(cage_steel_mat),
            Transform::from_translation(roof_cage_pos),
            Visibility::Inherited,
        ))
        .id();

    let lamp_emissive = LinearRgba::new(0.90, 0.60, 0.22, 1.0);
    let lamp_mat = ctx.materials.add(StandardMaterial {
        base_color: Color::srgb(0.96, 0.80, 0.48),
        emissive: lamp_emissive,
        perceptual_roughness: 0.24,
        ..Default::default()
    });
    ctx.commands.spawn((
        ChamberEntity,
        ChildOf(roof),
        KennelOverheadLamp {
            material: lamp_mat.clone(),
            base_emissive: lamp_emissive,
        },
        Mesh3d(
            ctx.meshes
                .add(Cylinder::new(0.24, 0.04).mesh().resolution(14)),
        ),
        MeshMaterial3d(lamp_mat),
        Transform::from_xyz(0.0, 0.22, -0.25),
    ));

    // 3. Plush bolstered kennel floor bed & stainless water/treat bowls (retractable floor props).
    let bed_pos = Vec3::new(0.0, 0.045, -0.15);
    let bed_parts = [
        (
            build_beveled_cuboid(Vec3::new(3.08, 0.075, 2.82), 0.028),
            Transform::IDENTITY,
        ),
        (
            build_beveled_cuboid(Vec3::new(0.20, 0.14, 2.74), 0.055),
            Transform::from_xyz(-1.42, 0.055, 0.0),
        ),
        (
            build_beveled_cuboid(Vec3::new(0.20, 0.14, 2.74), 0.055),
            Transform::from_xyz(1.42, 0.055, 0.0),
        ),
        (
            build_beveled_cuboid(Vec3::new(2.88, 0.14, 0.20), 0.055),
            Transform::from_xyz(0.0, 0.055, 1.28),
        ),
    ];
    ctx.commands.spawn((
        ChamberEntity,
        ChamberWallSegment {
            closed_pos: bed_pos,
            retracted_pos: bed_pos + Vec3::new(0.0, -5.0, 0.0),
            retract_when_dome: true,
        },
        Mesh3d(ctx.meshes.add(merge_meshes(&bed_parts))),
        MeshMaterial3d(plush_bed_mat),
        Transform::from_translation(bed_pos),
        Visibility::Inherited,
    ));

    // Front-left non-slip rubber tray + twin brushed stainless bowls inside kennel.
    let bowls_pos = Vec3::new(-1.10, 0.085, -1.25);
    let bowls_root = ctx
        .commands
        .spawn((
            ChamberEntity,
            ChamberWallSegment {
                closed_pos: bowls_pos,
                retracted_pos: bowls_pos + Vec3::new(0.0, -5.0, 0.0),
                retract_when_dome: true,
            },
            Mesh3d(
                ctx.meshes
                    .add(build_beveled_cuboid(Vec3::new(0.56, 0.018, 0.28), 0.008)),
            ),
            MeshMaterial3d(rubber_tray_mat),
            Transform::from_translation(bowls_pos),
            Visibility::Inherited,
        ))
        .id();
    let mut bowl_parts: Vec<(Mesh, Transform)> = Vec::new();
    for bx in [-0.14_f32, 0.14] {
        bowl_parts.push((
            Cylinder::new(0.095, 0.068).mesh().resolution(14).into(),
            Transform::from_xyz(bx, 0.036, 0.0),
        ));
        bowl_parts.push((
            Torus::new(0.010, 0.094)
                .mesh()
                .minor_resolution(6)
                .major_resolution(14)
                .into(),
            Transform::from_xyz(bx, 0.068, 0.0),
        ));
    }
    ctx.commands.spawn((
        ChamberEntity,
        ChildOf(bowls_root),
        Mesh3d(ctx.meshes.add(merge_meshes(&bowl_parts))),
        MeshMaterial3d(steel_bowl_mat),
        Transform::IDENTITY,
    ));

    // 4. Cognac-leather & brushed-brass chair, parametric armrests, leash-cord elastic cuffs & visor.
    spawn_detailed_conditioning_chair(
        ctx.commands,
        ctx.meshes,
        ctx.materials,
        tex,
        RestraintTheme::KennelLeatherBrass,
        ctx.armrest_layout,
    );
    spawn_detailed_restraints(
        ctx.commands,
        ctx.meshes,
        ctx.materials,
        tex,
        RestraintTheme::KennelLeatherBrass,
        false,
        ctx.armrest_layout,
    );
    spawn_detailed_visor_gantry(
        ctx.commands,
        ctx.meshes,
        ctx.materials,
        tex,
        RestraintTheme::KennelLeatherBrass,
        eye,
        visor_dist,
        1.85,
        false,
    );

    // 5. Warm honey-amber 8-zone reactive strips & twilight kennel key light (`#000000` on SleepFadeOut).
    spawn_chamber_reactive_strips_and_key_light(
        ctx.commands,
        ctx.meshes,
        ctx.materials,
        Color::srgb(0.96, 0.78, 0.46),
        760.0,
    );

    info!(
        target: "comply::visuals",
        visor_distance_m = visor_dist,
        "Spawned Pet Play Kennel chamber (steel kennel bars, bolstered bed, bowls, brass ID tag & leather-brass restraints)"
    );
}

/// Backlit shoji alcove & recessed ceiling skylight glow in **Massage Parlor Sanctuary** (`FEAT-62`).
#[derive(Component, Debug, Clone)]
pub struct MassageShojiCoveLight {
    pub material: Handle<StandardMaterial>,
    pub base_emissive: LinearRgba,
}

/// Corner Himalayan salt lamp / shelf candle core pulsing gently on the breath cadence (`FEAT-62`).
#[derive(Component, Debug, Clone)]
pub struct MassageSaltLamp {
    pub material: Handle<StandardMaterial>,
    pub base_emissive: LinearRgba,
    pub phase_offset: f32,
}

/// Soft rising essential-oil aroma diffuser mist ring on the spa treatment credenza (`FEAT-62`).
#[derive(Component, Debug, Clone)]
pub struct MassageDiffuserMist {
    pub base_y: f32,
    pub ring_index: u8,
    pub material: Handle<StandardMaterial>,
    pub base_emissive: LinearRgba,
}

/// Hanging brass & oiled-teak sanctuary chimes swaying smoothly with breath (`FEAT-62`).
#[derive(Component, Debug, Clone)]
pub struct MassageTreatmentChime {
    pub base_rot: Quat,
    pub material: Handle<StandardMaterial>,
    pub base_emissive: LinearRgba,
}

/// Built-in 9th environment: **Massage Parlor Sanctuary** (`massage_parlor`, `<= 58k` tris).
pub struct MassageParlorEnvironment;

impl EnvironmentFactory for MassageParlorEnvironment {
    fn descriptor(&self) -> EnvironmentDescriptor {
        resolve_environment_descriptor(ENV_MASSAGE_PARLOR)
    }

    fn spawn(&self, ctx: &mut EnvironmentSpawnContext<'_, '_, '_>) {
        spawn_massage_parlor_geometry(ctx);
    }
}

fn spawn_massage_parlor_geometry(ctx: &mut EnvironmentSpawnContext<'_, '_, '_>) {
    let eye = DEFAULT_WORLD_EYE_ORIGIN;
    let visor_dist = ctx
        .visor_distance_m
        .clamp(MIN_FOCAL_CONVERGENCE_M, MAX_FOCAL_CONVERGENCE_M);
    let tex = ctx.procedural_textures;
    let metal_n = tex.map(|t| t.brushed_metal_normal.clone());
    let metal_mr = tex.map(|t| t.brushed_metal_mr.clone());
    let slat_n = tex.map(|t| t.acoustic_slat_normal.clone());
    let velvet_n = tex.map(|t| t.quilted_velvet_normal.clone());
    let velvet_mr = tex.map(|t| t.quilted_velvet_mr.clone());

    let basalt_floor_mat = ctx.materials.add(StandardMaterial {
        base_color: Color::srgb(0.085, 0.078, 0.075),
        perceptual_roughness: 0.72,
        metallic: 0.08,
        ..Default::default()
    });
    let tatami_rug_mat = ctx.materials.add(StandardMaterial {
        base_color: Color::srgb(0.36, 0.30, 0.21),
        perceptual_roughness: 0.88,
        metallic: 0.02,
        normal_map_texture: slat_n.clone(),
        ..Default::default()
    });
    let walnut_trim_mat = ctx.materials.add(StandardMaterial {
        base_color: Color::srgb(0.14, 0.09, 0.06),
        perceptual_roughness: 0.48,
        metallic: 0.08,
        normal_map_texture: slat_n.clone(),
        ..Default::default()
    });
    let cedar_wall_mat = ctx.materials.add(StandardMaterial {
        base_color: Color::srgb(0.24, 0.145, 0.092),
        perceptual_roughness: 0.58,
        metallic: 0.05,
        normal_map_texture: slat_n.clone(),
        ..Default::default()
    });
    let bronze_mat = ctx.materials.add(StandardMaterial {
        base_color: Color::srgb(0.76, 0.56, 0.32),
        perceptual_roughness: 0.28,
        metallic: 0.86,
        normal_map_texture: metal_n,
        metallic_roughness_texture: metal_mr,
        ..Default::default()
    });
    let linen_towel_mat = ctx.materials.add(StandardMaterial {
        base_color: Color::srgb(0.86, 0.81, 0.72),
        perceptual_roughness: 0.84,
        metallic: 0.01,
        normal_map_texture: velvet_n,
        metallic_roughness_texture: velvet_mr,
        ..Default::default()
    });
    let ceramic_mat = ctx.materials.add(StandardMaterial {
        base_color: Color::srgb(0.16, 0.14, 0.13),
        perceptual_roughness: 0.36,
        metallic: 0.06,
        ..Default::default()
    });
    let amber_glass_mat = ctx.materials.add(StandardMaterial {
        base_color: Color::srgb(0.62, 0.30, 0.10),
        perceptual_roughness: 0.14,
        metallic: 0.10,
        ..Default::default()
    });
    let bamboo_cane_mat = ctx.materials.add(StandardMaterial {
        base_color: Color::srgb(0.32, 0.44, 0.22),
        perceptual_roughness: 0.52,
        metallic: 0.04,
        ..Default::default()
    });
    let bamboo_leaf_mat = ctx.materials.add(StandardMaterial {
        base_color: Color::srgb(0.18, 0.34, 0.16),
        perceptual_roughness: 0.64,
        metallic: 0.02,
        ..Default::default()
    });

    // 1. Basalt perimeter floor & framed sisal/tatami treatment rug (retractable for dome playback).
    let floor_pos = Vec3::new(0.0, 0.0, -0.45);
    ctx.commands.spawn((
        ChamberEntity,
        ChamberWallSegment {
            closed_pos: floor_pos,
            retracted_pos: floor_pos + Vec3::new(0.0, -5.4, 0.0),
            retract_when_dome: true,
        },
        Mesh3d(ctx.meshes.add(Plane3d::default().mesh().size(6.6, 6.6))),
        MeshMaterial3d(basalt_floor_mat),
        Transform::from_translation(floor_pos),
        Visibility::Inherited,
    ));

    let rug_pos = Vec3::new(0.0, 0.014, -0.20);
    let rug_root = ctx
        .commands
        .spawn((
            ChamberEntity,
            ChamberWallSegment {
                closed_pos: rug_pos,
                retracted_pos: rug_pos + Vec3::new(0.0, -5.2, 0.0),
                retract_when_dome: true,
            },
            Mesh3d(
                ctx.meshes
                    .add(build_beveled_cuboid(Vec3::new(3.32, 0.024, 3.12), 0.008)),
            ),
            MeshMaterial3d(tatami_rug_mat),
            Transform::from_translation(rug_pos),
            Visibility::Inherited,
        ))
        .id();
    let rug_trim_parts = [
        (
            build_beveled_cuboid(Vec3::new(3.44, 0.018, 0.07), 0.004),
            Transform::from_xyz(0.0, -0.002, -1.58),
        ),
        (
            build_beveled_cuboid(Vec3::new(3.44, 0.018, 0.07), 0.004),
            Transform::from_xyz(0.0, -0.002, 1.58),
        ),
        (
            build_beveled_cuboid(Vec3::new(0.07, 0.018, 3.22), 0.004),
            Transform::from_xyz(-1.69, -0.002, 0.0),
        ),
        (
            build_beveled_cuboid(Vec3::new(0.07, 0.018, 3.22), 0.004),
            Transform::from_xyz(1.69, -0.002, 0.0),
        ),
    ];
    ctx.commands.spawn((
        ChamberEntity,
        ChildOf(rug_root),
        Mesh3d(ctx.meshes.add(merge_meshes(&rug_trim_parts))),
        MeshMaterial3d(walnut_trim_mat.clone()),
        Transform::IDENTITY,
    ));

    // 2. Slatted cedar walls with warm backlit shoji screen alcoves (`x = ±2.75`, `z ∈ [-3.35, 2.45]`).
    let shoji_base_emissive = LinearRgba::new(0.86, 0.54, 0.28, 1.0);
    let shoji_screen_mesh = ctx
        .meshes
        .add(build_beveled_cuboid(Vec3::new(0.028, 2.15, 1.50), 0.006));
    let candle_emissive = LinearRgba::new(0.95, 0.56, 0.24, 1.0);
    let candle_cluster_mesh = ctx.meshes.add(merge_meshes(&[
        (
            Cylinder::new(0.036, 0.14).mesh().resolution(10).into(),
            Transform::from_xyz(0.0, 0.005, -0.24),
        ),
        (
            Cylinder::new(0.040, 0.18).mesh().resolution(10).into(),
            Transform::from_xyz(0.0, 0.025, 0.0),
        ),
        (
            Cylinder::new(0.034, 0.12).mesh().resolution(10).into(),
            Transform::from_xyz(0.0, -0.005, 0.24),
        ),
    ]));

    for (x, dir) in [(-2.75_f32, -1.0_f32), (2.75, 1.0)] {
        let mut wall_parts: Vec<(Mesh, Transform)> = vec![(
            build_beveled_cuboid(Vec3::new(0.12, 3.15, 5.85), 0.015),
            Transform::IDENTITY,
        )];
        // Cedar vertical decorative slats & shoji lattice mullions.
        for i in -9i32..=9 {
            let z_rel = (i as f32) * 0.28;
            if z_rel.abs() < 0.80 {
                continue;
            }
            wall_parts.push((
                build_beveled_cuboid(Vec3::new(0.032, 2.86, 0.055), 0.005),
                Transform::from_xyz(-dir * 0.065, 0.0, z_rel),
            ));
        }
        // Shoji screen frame + lattice bars.
        for y_rel in [-1.08_f32, -0.36, 0.36, 1.08] {
            wall_parts.push((
                build_beveled_cuboid(Vec3::new(0.038, 0.036, 1.56), 0.005),
                Transform::from_xyz(-dir * 0.072, y_rel, 0.0),
            ));
        }
        for z_bar in [-0.76_f32, -0.38, 0.0, 0.38, 0.76] {
            wall_parts.push((
                build_beveled_cuboid(Vec3::new(0.038, 2.18, 0.032), 0.005),
                Transform::from_xyz(-dir * 0.072, 0.0, z_bar),
            ));
        }
        // Recessed wall shelf holding warm pillar candles.
        wall_parts.push((
            build_beveled_cuboid(Vec3::new(0.22, 0.04, 0.88), 0.008),
            Transform::from_xyz(-dir * 0.14, -0.32, -1.68),
        ));

        let wall_pos = Vec3::new(x, 1.57, -0.45);
        let wall_ent = ctx
            .commands
            .spawn((
                ChamberEntity,
                ChamberWallSegment {
                    closed_pos: wall_pos,
                    retracted_pos: wall_pos + Vec3::new(dir * 4.2, 0.0, 0.0),
                    retract_when_dome: true,
                },
                Mesh3d(ctx.meshes.add(merge_meshes(&wall_parts))),
                MeshMaterial3d(cedar_wall_mat.clone()),
                Transform::from_translation(wall_pos),
                Visibility::Inherited,
            ))
            .id();

        let shoji_mat = ctx.materials.add(StandardMaterial {
            base_color: Color::srgb(0.95, 0.88, 0.74),
            emissive: shoji_base_emissive,
            perceptual_roughness: 0.78,
            ..Default::default()
        });
        ctx.commands.spawn((
            ChamberEntity,
            ChildOf(wall_ent),
            MassageShojiCoveLight {
                material: shoji_mat.clone(),
                base_emissive: shoji_base_emissive,
            },
            Mesh3d(shoji_screen_mesh.clone()),
            MeshMaterial3d(shoji_mat),
            Transform::from_xyz(-dir * 0.06, 0.0, 0.0),
        ));

        let c_mat = ctx.materials.add(StandardMaterial {
            base_color: Color::srgb(0.96, 0.86, 0.70),
            emissive: candle_emissive,
            perceptual_roughness: 0.58,
            ..Default::default()
        });
        ctx.commands.spawn((
            ChamberEntity,
            ChildOf(wall_ent),
            MassageSaltLamp {
                material: c_mat.clone(),
                base_emissive: candle_emissive,
                phase_offset: if dir > 0.0 { 0.4 } else { 0.0 },
            },
            Mesh3d(candle_cluster_mesh.clone()),
            MeshMaterial3d(c_mat),
            Transform::from_xyz(-dir * 0.15, -0.235, -1.68),
        ));

        // Hanging brass & teak spa treatment chimes on the right wall outside subject reach/sightline.
        if dir > 0.0 {
            let chime_emissive = LinearRgba::new(0.22, 0.14, 0.06, 1.0);
            let chime_mat = ctx.materials.add(StandardMaterial {
                base_color: Color::srgb(0.84, 0.64, 0.34),
                emissive: chime_emissive,
                perceptual_roughness: 0.24,
                metallic: 0.88,
                ..Default::default()
            });
            let mut chime_parts: Vec<(Mesh, Transform)> = vec![(
                Cylinder::new(0.085, 0.018).mesh().resolution(12).into(),
                Transform::IDENTITY,
            )];
            for (idx, len) in [0.24_f32, 0.29, 0.34, 0.27].into_iter().enumerate() {
                let angle = (idx as f32) * FRAC_PI_2;
                let cx = angle.cos() * 0.048;
                let cz = angle.sin() * 0.048;
                chime_parts.push((
                    Cylinder::new(0.008, len).mesh().resolution(8).into(),
                    Transform::from_xyz(cx, -0.02 - len * 0.5, cz),
                ));
            }
            let base_rot = Quat::from_rotation_y(-0.25);
            ctx.commands.spawn((
                ChamberEntity,
                ChildOf(wall_ent),
                MassageTreatmentChime {
                    base_rot,
                    material: chime_mat.clone(),
                    base_emissive: chime_emissive,
                },
                Mesh3d(ctx.meshes.add(merge_meshes(&chime_parts))),
                MeshMaterial3d(chime_mat),
                Transform::from_xyz(-0.70, 0.62, -1.25).with_rotation(base_rot),
            ));
        }
    }

    // Rear slatted cedar wall (`z = +2.45`).
    let mut rear_parts: Vec<(Mesh, Transform)> = vec![(
        build_beveled_cuboid(Vec3::new(5.65, 3.15, 0.14), 0.015),
        Transform::IDENTITY,
    )];
    for ix in -8i32..=8 {
        rear_parts.push((
            build_beveled_cuboid(Vec3::new(0.055, 2.86, 0.032), 0.005),
            Transform::from_xyz((ix as f32) * 0.31, 0.0, -0.075),
        ));
    }
    let rear_pos = Vec3::new(0.0, 1.57, 2.45);
    ctx.commands.spawn((
        ChamberEntity,
        ChamberWallSegment {
            closed_pos: rear_pos,
            retracted_pos: rear_pos + Vec3::new(0.0, 0.0, 4.2),
            retract_when_dome: true,
        },
        Mesh3d(ctx.meshes.add(merge_meshes(&rear_parts))),
        MeshMaterial3d(cedar_wall_mat.clone()),
        Transform::from_translation(rear_pos),
        Visibility::Inherited,
    ));

    // Front framing wall (`z = -3.35`) keeping the central `x ∈ [-1.65, 1.65], y ∈ [0.18, 2.38]` open for media/UI.
    let front_frame_parts = [
        (
            build_beveled_cuboid(Vec3::new(1.05, 3.15, 0.14), 0.014),
            Transform::from_xyz(-2.22, 0.0, 0.0),
        ),
        (
            build_beveled_cuboid(Vec3::new(1.05, 3.15, 0.14), 0.014),
            Transform::from_xyz(2.22, 0.0, 0.0),
        ),
        (
            build_beveled_cuboid(Vec3::new(3.40, 0.68, 0.14), 0.012),
            Transform::from_xyz(0.0, 1.24, 0.0),
        ),
        (
            build_beveled_cuboid(Vec3::new(3.40, 0.24, 0.14), 0.010),
            Transform::from_xyz(0.0, -1.45, 0.0),
        ),
    ];
    let front_pos = Vec3::new(0.0, 1.57, -3.35);
    let front_wall = ctx
        .commands
        .spawn((
            ChamberEntity,
            ChamberWallSegment {
                closed_pos: front_pos,
                retracted_pos: front_pos + Vec3::new(0.0, 0.0, -4.2),
                retract_when_dome: true,
            },
            Mesh3d(ctx.meshes.add(merge_meshes(&front_frame_parts))),
            MeshMaterial3d(cedar_wall_mat.clone()),
            Transform::from_translation(front_pos),
            Visibility::Inherited,
        ))
        .id();

    // Front-right teak & brushed-bronze suite plaque (`SANCTUARY SUITE 09`) outside forward media cone.
    let plaque_parts = [
        (
            build_beveled_cuboid(Vec3::new(0.54, 0.22, 0.024), 0.006),
            Transform::IDENTITY,
        ),
        (
            build_beveled_cuboid(Vec3::new(0.42, 0.024, 0.030), 0.004),
            Transform::from_xyz(0.0, 0.038, 0.006),
        ),
        (
            build_beveled_cuboid(Vec3::new(0.32, 0.016, 0.030), 0.004),
            Transform::from_xyz(0.0, -0.028, 0.006),
        ),
    ];
    ctx.commands.spawn((
        ChamberEntity,
        ChildOf(front_wall),
        Mesh3d(ctx.meshes.add(merge_meshes(&plaque_parts))),
        MeshMaterial3d(bronze_mat.clone()),
        Transform::from_xyz(2.14, 0.42, 0.085),
    ));

    // 3. Overhead cedar beam coffer ceiling & retractable backlit shoji skylight (`y = 3.16`).
    let mut ceiling_parts: Vec<(Mesh, Transform)> = vec![
        (
            build_beveled_cuboid(Vec3::new(5.70, 0.14, 1.85), 0.012),
            Transform::from_xyz(0.0, 0.0, -2.05),
        ),
        (
            build_beveled_cuboid(Vec3::new(5.70, 0.14, 1.85), 0.012),
            Transform::from_xyz(0.0, 0.0, 2.05),
        ),
        (
            build_beveled_cuboid(Vec3::new(1.60, 0.14, 2.25), 0.012),
            Transform::from_xyz(-2.05, 0.0, 0.0),
        ),
        (
            build_beveled_cuboid(Vec3::new(1.60, 0.14, 2.25), 0.012),
            Transform::from_xyz(2.05, 0.0, 0.0),
        ),
    ];
    for z_beam in [-1.10_f32, 0.0, 1.10] {
        ceiling_parts.push((
            build_beveled_cuboid(Vec3::new(2.50, 0.07, 0.055), 0.006),
            Transform::from_xyz(0.0, -0.05, z_beam),
        ));
    }
    let ceil_pos = Vec3::new(0.0, 3.16, -0.45);
    let ceil_ent = ctx
        .commands
        .spawn((
            ChamberEntity,
            ChamberWallSegment {
                closed_pos: ceil_pos,
                retracted_pos: ceil_pos + Vec3::new(0.0, 3.4, 0.0),
                retract_when_dome: true,
            },
            Mesh3d(ctx.meshes.add(merge_meshes(&ceiling_parts))),
            MeshMaterial3d(cedar_wall_mat.clone()),
            Transform::from_translation(ceil_pos),
            Visibility::Inherited,
        ))
        .id();

    let skylight_emissive = LinearRgba::new(0.84, 0.56, 0.30, 1.0);
    let skylight_mat = ctx.materials.add(StandardMaterial {
        base_color: Color::srgb(0.96, 0.88, 0.72),
        emissive: skylight_emissive,
        perceptual_roughness: 0.76,
        ..Default::default()
    });
    ctx.commands.spawn((
        ChamberEntity,
        ChildOf(ceil_ent),
        MassageShojiCoveLight {
            material: skylight_mat.clone(),
            base_emissive: skylight_emissive,
        },
        Mesh3d(
            ctx.meshes
                .add(build_beveled_cuboid(Vec3::new(2.45, 0.04, 2.20), 0.008)),
        ),
        MeshMaterial3d(skylight_mat),
        Transform::from_xyz(0.0, 0.03, 0.0),
    ));

    // 4. Corner Himalayan salt lamps on low teak pedestals (`x = ±2.10, z = -2.55`).
    let salt_emissive = LinearRgba::new(0.96, 0.48, 0.22, 1.0);
    let salt_rock_mesh = ctx.meshes.add(merge_meshes(&[
        (
            Sphere::new(0.115).mesh().ico(1).unwrap(),
            Transform::from_xyz(0.0, 0.14, 0.0).with_scale(Vec3::new(0.92, 1.28, 0.90)),
        ),
        (
            Cylinder::new(0.085, 0.04).mesh().resolution(10).into(),
            Transform::from_xyz(0.0, 0.02, 0.0),
        ),
    ]));
    for (idx, x) in [-2.10_f32, 2.10].into_iter().enumerate() {
        let ped_pos = Vec3::new(x, 0.24, -2.55);
        let ped = ctx
            .commands
            .spawn((
                ChamberEntity,
                ChamberWallSegment {
                    closed_pos: ped_pos,
                    retracted_pos: ped_pos + Vec3::new(x.signum() * 3.8, -1.5, -2.0),
                    retract_when_dome: true,
                },
                Mesh3d(
                    ctx.meshes
                        .add(build_beveled_cuboid(Vec3::new(0.32, 0.48, 0.32), 0.012)),
                ),
                MeshMaterial3d(walnut_trim_mat.clone()),
                Transform::from_translation(ped_pos),
                Visibility::Inherited,
            ))
            .id();
        let salt_mat = ctx.materials.add(StandardMaterial {
            base_color: Color::srgb(0.92, 0.56, 0.38),
            emissive: salt_emissive,
            perceptual_roughness: 0.68,
            ..Default::default()
        });
        ctx.commands.spawn((
            ChamberEntity,
            ChildOf(ped),
            MassageSaltLamp {
                material: salt_mat.clone(),
                base_emissive: salt_emissive,
                phase_offset: (idx as f32) * 0.5,
            },
            Mesh3d(salt_rock_mesh.clone()),
            MeshMaterial3d(salt_mat),
            Transform::from_xyz(0.0, 0.24, 0.0),
        ));
    }

    // 5. Right-side spa treatment credenza with oil bottles, rolled towels & breathing aroma diffuser.
    let credenza_pos = Vec3::new(1.98, 0.36, -0.68);
    let credenza = ctx
        .commands
        .spawn((
            ChamberEntity,
            ChamberWallSegment {
                closed_pos: credenza_pos,
                retracted_pos: credenza_pos + Vec3::new(3.8, 0.0, 0.0),
                retract_when_dome: true,
            },
            Mesh3d(ctx.meshes.add(merge_meshes(&[
                (
                    build_beveled_cuboid(Vec3::new(0.42, 0.68, 1.06), 0.015),
                    Transform::IDENTITY,
                ),
                (
                    build_beveled_cuboid(Vec3::new(0.46, 0.035, 1.10), 0.008),
                    Transform::from_xyz(0.0, 0.355, 0.0),
                ),
            ]))),
            MeshMaterial3d(cedar_wall_mat),
            Transform::from_translation(credenza_pos),
            Visibility::Inherited,
        ))
        .id();

    // Folded/rolled cream linen spa towels stacked in woven teak tray.
    let mut towel_parts: Vec<(Mesh, Transform)> = Vec::new();
    for (tx, ty) in [(-0.055_f32, 0.42), (0.055, 0.42), (0.0, 0.495)] {
        towel_parts.push((
            Cylinder::new(0.046, 0.26).mesh().resolution(10).into(),
            Transform::from_xyz(tx, ty, 0.26).with_rotation(Quat::from_rotation_x(FRAC_PI_2)),
        ));
    }
    ctx.commands.spawn((
        ChamberEntity,
        ChildOf(credenza),
        Mesh3d(ctx.meshes.add(merge_meshes(&towel_parts))),
        MeshMaterial3d(linen_towel_mat),
        Transform::IDENTITY,
    ));

    // Three amber glass massage oil bottles + brushed-bronze pump necks.
    let mut bottle_parts: Vec<(Mesh, Transform)> = Vec::new();
    let mut cap_parts: Vec<(Mesh, Transform)> = Vec::new();
    for (idx, (bx, bz, h)) in [
        (-0.06_f32, -0.02_f32, 0.14_f32),
        (0.06, -0.06, 0.12),
        (0.01, -0.14, 0.10),
    ]
    .into_iter()
    .enumerate()
    {
        let r = 0.028 - (idx as f32) * 0.002;
        bottle_parts.push((
            Cylinder::new(r, h).mesh().resolution(10).into(),
            Transform::from_xyz(bx, 0.373 + h * 0.5, bz),
        ));
        cap_parts.push((
            Cylinder::new(0.011, 0.032).mesh().resolution(8).into(),
            Transform::from_xyz(bx, 0.373 + h + 0.014, bz),
        ));
    }
    ctx.commands.spawn((
        ChamberEntity,
        ChildOf(credenza),
        Mesh3d(ctx.meshes.add(merge_meshes(&bottle_parts))),
        MeshMaterial3d(amber_glass_mat),
        Transform::IDENTITY,
    ));
    ctx.commands.spawn((
        ChamberEntity,
        ChildOf(credenza),
        Mesh3d(ctx.meshes.add(merge_meshes(&cap_parts))),
        MeshMaterial3d(bronze_mat),
        Transform::IDENTITY,
    ));

    // Ceramic aroma diffuser cone + warm glow ring + 3 breath-synced rising vapor mist rings.
    ctx.commands.spawn((
        ChamberEntity,
        ChildOf(credenza),
        Mesh3d(ctx.meshes.add(merge_meshes(&[
            (
                Cylinder::new(0.075, 0.13).mesh().resolution(12).into(),
                Transform::from_xyz(0.0, 0.438, -0.34),
            ),
            (
                Cylinder::new(0.038, 0.055).mesh().resolution(10).into(),
                Transform::from_xyz(0.0, 0.525, -0.34),
            ),
        ]))),
        MeshMaterial3d(ceramic_mat.clone()),
        Transform::IDENTITY,
    ));
    let diffuser_ring_emissive = LinearRgba::new(0.92, 0.58, 0.30, 1.0);
    let diffuser_ring_mat = ctx.materials.add(StandardMaterial {
        base_color: Color::srgb(0.96, 0.80, 0.58),
        emissive: diffuser_ring_emissive,
        perceptual_roughness: 0.32,
        ..Default::default()
    });
    ctx.commands.spawn((
        ChamberEntity,
        ChildOf(credenza),
        MassageShojiCoveLight {
            material: diffuser_ring_mat.clone(),
            base_emissive: diffuser_ring_emissive,
        },
        Mesh3d(
            ctx.meshes.add(
                Torus::new(0.008, 0.076)
                    .mesh()
                    .minor_resolution(6)
                    .major_resolution(14),
            ),
        ),
        MeshMaterial3d(diffuser_ring_mat),
        Transform::from_xyz(0.0, 0.435, -0.34),
    ));

    let mist_emissive = LinearRgba::new(0.68, 0.52, 0.38, 1.0);
    let mist_mesh = ctx.meshes.add(
        Torus::new(0.007, 0.028)
            .mesh()
            .minor_resolution(6)
            .major_resolution(12),
    );
    for ring_idx in 0u8..3 {
        let mist_mat = ctx.materials.add(StandardMaterial {
            base_color: Color::srgba(0.96, 0.90, 0.82, 0.55),
            emissive: mist_emissive,
            perceptual_roughness: 0.90,
            alpha_mode: bevy::material::AlphaMode::Blend,
            ..Default::default()
        });
        ctx.commands.spawn((
            ChamberEntity,
            ChildOf(credenza),
            MassageDiffuserMist {
                base_y: 0.57,
                ring_index: ring_idx,
                material: mist_mat.clone(),
                base_emissive: mist_emissive,
            },
            Mesh3d(mist_mesh.clone()),
            MeshMaterial3d(mist_mat),
            Transform::from_xyz(0.0, 0.57 + (ring_idx as f32) * 0.075, -0.34),
        ));
    }

    // 6. Potted bamboo corner planters (front-left, rear-left, rear-right; zero sightline occlusion).
    let bamboo_pot_mesh = ctx.meshes.add(merge_meshes(&[
        (
            Cylinder::new(0.16, 0.34).mesh().resolution(10).into(),
            Transform::from_xyz(0.0, 0.17, 0.0),
        ),
        (
            Torus::new(0.018, 0.155)
                .mesh()
                .minor_resolution(6)
                .major_resolution(12)
                .into(),
            Transform::from_xyz(0.0, 0.34, 0.0),
        ),
    ]));
    let mut stalk_parts: Vec<(Mesh, Transform)> = Vec::new();
    let mut leaf_parts: Vec<(Mesh, Transform)> = Vec::new();
    for (sx, sz, h) in [
        (-0.045_f32, -0.03_f32, 1.38_f32),
        (0.04, 0.035, 1.18),
        (0.0, -0.05, 1.54),
    ] {
        stalk_parts.push((
            Cylinder::new(0.016, h).mesh().resolution(6).into(),
            Transform::from_xyz(sx, 0.30 + h * 0.5, sz),
        ));
        for side in [-1.0_f32, 1.0] {
            leaf_parts.push((
                build_beveled_cuboid(Vec3::new(0.16, 0.008, 0.035), 0.002),
                Transform::from_xyz(sx + side * 0.075, 0.30 + h * 0.82, sz)
                    .with_rotation(Quat::from_rotation_z(side * 0.38)),
            ));
        }
    }
    let bamboo_stalk_mesh = ctx.meshes.add(merge_meshes(&stalk_parts));
    let bamboo_leaf_mesh = ctx.meshes.add(merge_meshes(&leaf_parts));

    for pos in [Vec3::new(-2.16, 0.0, -1.60), Vec3::new(2.16, 0.0, 1.15)] {
        let planter = ctx
            .commands
            .spawn((
                ChamberEntity,
                ChamberWallSegment {
                    closed_pos: pos,
                    retracted_pos: pos + Vec3::new(pos.x.signum() * 3.8, -2.5, 0.0),
                    retract_when_dome: true,
                },
                Mesh3d(bamboo_pot_mesh.clone()),
                MeshMaterial3d(ceramic_mat.clone()),
                Transform::from_translation(pos),
                Visibility::Inherited,
            ))
            .id();
        ctx.commands.spawn((
            ChamberEntity,
            ChildOf(planter),
            Mesh3d(bamboo_stalk_mesh.clone()),
            MeshMaterial3d(bamboo_cane_mat.clone()),
            Transform::IDENTITY,
        ));
        ctx.commands.spawn((
            ChamberEntity,
            ChildOf(planter),
            Mesh3d(bamboo_leaf_mesh.clone()),
            MeshMaterial3d(bamboo_leaf_mat.clone()),
            Transform::IDENTITY,
        ));
    }

    // 7. Oiled teak & quilted cream-linen chair, parametric armrests, elastic cuffs & visor.
    spawn_detailed_conditioning_chair(
        ctx.commands,
        ctx.meshes,
        ctx.materials,
        tex,
        RestraintTheme::SpaTeakBronze,
        ctx.armrest_layout,
    );
    spawn_detailed_restraints(
        ctx.commands,
        ctx.meshes,
        ctx.materials,
        tex,
        RestraintTheme::SpaTeakBronze,
        false,
        ctx.armrest_layout,
    );
    spawn_detailed_visor_gantry(
        ctx.commands,
        ctx.meshes,
        ctx.materials,
        tex,
        RestraintTheme::SpaTeakBronze,
        eye,
        visor_dist,
        1.85,
        false,
    );

    // 8. Warm candlelight-amber 8-zone reactive strips & sanctuary key light (`#000000` on SleepFadeOut).
    spawn_chamber_reactive_strips_and_key_light(
        ctx.commands,
        ctx.meshes,
        ctx.materials,
        Color::srgb(0.98, 0.78, 0.54),
        720.0,
    );

    info!(
        target: "comply::visuals",
        visor_distance_m = visor_dist,
        "Spawned Massage Parlor Sanctuary chamber (cedar slats, shoji alcoves, Himalayan salt lamps, aroma diffuser & teak-bronze restraints)"
    );
}

fn spawn_chamber_reactive_strips_and_key_light(
    commands: &mut Commands,
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<StandardMaterial>,
    key_color: Color,
    conditioning_illuminance: f32,
) {
    let strip_mesh = meshes.add(build_beveled_cuboid(Vec3::new(1.10, 0.036, 0.036), 0.008));
    let zones: [(BorderLightZone, Vec3, bool); BORDER_LIGHT_ZONE_COUNT] = [
        (BorderLightZone::TopLeft, Vec3::new(-1.35, 2.75, -2.0), true),
        (
            BorderLightZone::TopCenter,
            Vec3::new(0.0, 2.85, -3.2),
            false,
        ),
        (BorderLightZone::TopRight, Vec3::new(1.35, 2.75, -2.0), true),
        (
            BorderLightZone::RightCenter,
            Vec3::new(2.15, 1.45, -2.0),
            false,
        ),
        (
            BorderLightZone::BottomRight,
            Vec3::new(1.35, 0.20, -2.0),
            false,
        ),
        (
            BorderLightZone::BottomCenter,
            Vec3::new(0.0, 0.16, -3.2),
            true,
        ),
        (
            BorderLightZone::BottomLeft,
            Vec3::new(-1.35, 0.20, -2.0),
            false,
        ),
        (
            BorderLightZone::LeftCenter,
            Vec3::new(-2.15, 1.45, -2.0),
            true,
        ),
    ];

    for (zone, pos, has_point_light) in zones {
        let strip_mat = materials.add(StandardMaterial {
            base_color: Color::srgb(0.06, 0.08, 0.10),
            emissive: LinearRgba::new(0.04, 0.10, 0.16, 1.0),
            perceptual_roughness: 0.30,
            ..Default::default()
        });
        let mut cmds = commands.spawn((
            ChamberEntity,
            ChamberWallSegment {
                closed_pos: pos,
                retracted_pos: pos + Vec3::new(pos.x.signum() * 3.5, 0.0, -3.0),
                retract_when_dome: true,
            },
            ReactiveChamberLight::new(zone, 3_600.0, 2.0),
            Mesh3d(strip_mesh.clone()),
            MeshMaterial3d(strip_mat),
            Transform::from_translation(pos),
        ));
        if has_point_light {
            cmds.insert(PointLight {
                color: key_color,
                intensity: 3_600.0,
                range: 9.0,
                shadow_maps_enabled: false,
                ..Default::default()
            });
        }
    }

    commands.spawn((
        ChamberEntity,
        ChamberKeyLight {
            conditioning_illuminance,
            awakening_illuminance: 10_500.0,
            base_color: key_color,
        },
        DirectionalLight {
            color: key_color,
            illuminance: 3_000.0,
            shadow_maps_enabled: false,
            ..Default::default()
        },
        Transform::from_xyz(0.0, 4.4, 1.0).looking_at(Vec3::new(0.0, 1.0, -2.0), Vec3::Y),
    ));
}

trait SignHelper {
    fn neg_or_pos(self) -> f32;
}

impl SignHelper for f32 {
    fn neg_or_pos(self) -> f32 {
        if self < 0.0 { -1.0 } else { 1.0 }
    }
}

/// Animates **Retro-CRT Mind Lab** props (spinning reel-to-reel tape wheels, live FFT analog VU
/// needles, curved CRT monitor wall uniforms) and **Monolith Void** props (levitating monolith
/// & breathing acoustic rings).
#[allow(clippy::too_many_arguments)]
pub fn animate_secondary_environments(
    time: Option<Res<Time>>,
    safety: Res<SafetyConfig>,
    progress: Res<LifecycleProgress>,
    clock: Option<Res<MediaClock>>,
    telemetry: Option<Res<AudioTelemetry>>,
    conditioning: Option<Res<ConditioningState>>,
    sidecar: Option<Res<ActiveSidecarState>>,
    vis_config: Option<Res<VisualizerConfig>>,
    mut crt_materials: Option<ResMut<Assets<CrtOscilloscopeMaterial>>>,
    mut std_materials: Option<ResMut<Assets<StandardMaterial>>>,
    sleep_emissives: Query<&SleepFadeEmissive>,
    mut reels: Query<(&mut TapeReelWheel, &mut Transform), Without<AnalogVuNeedle>>,
    mut vu_needles: Query<
        (&mut AnalogVuNeedle, &mut Transform),
        (
            Without<TapeReelWheel>,
            Without<MonolithSlab>,
            Without<AcousticRing>,
        ),
    >,
    mut monoliths: Query<
        (&MonolithSlab, &ChamberWallSegment, &mut Transform),
        (
            Without<TapeReelWheel>,
            Without<AnalogVuNeedle>,
            Without<AcousticRing>,
        ),
    >,
    mut rings: Query<
        (&AcousticRing, &mut Transform),
        (
            Without<TapeReelWheel>,
            Without<AnalogVuNeedle>,
            Without<MonolithSlab>,
        ),
    >,
    crt_surfaces: Query<&AuxCrtMonitorSurface>,
) {
    let dt = time
        .as_ref()
        .map(|t| t.delta_secs())
        .unwrap_or(1.0 / 60.0)
        .clamp(0.0, 0.10);
    let elapsed = time.as_ref().map(|t| t.elapsed_secs()).unwrap_or(0.0);
    let lum = progress.luminance_scale.clamp(0.0, 1.0);
    let vel = progress.shader_velocity_scale.clamp(0.0, 1.0);

    let is_playing = clock
        .as_deref()
        .is_some_and(|c| c.state() == PlaybackState::Playing);
    let audio = telemetry.as_deref().copied().unwrap_or_default();
    let breath = conditioning
        .as_deref()
        .map(|c| c.breathing_pacer_value.clamp(0.0, 1.0))
        .unwrap_or(0.5);

    // 1. Spin Retro-CRT reel-to-reel tape transport wheels smoothly from MediaClock state.
    for (mut reel, mut tf) in &mut reels {
        let desired_speed = if is_playing && vel > 0.01 {
            reel.target_speed_rad_s * vel
        } else {
            0.0
        };
        let accel = (dt * 4.5).clamp(0.0, 1.0);
        reel.current_speed_rad_s += (desired_speed - reel.current_speed_rad_s) * accel;
        if reel.current_speed_rad_s.abs() > 1e-4 {
            tf.rotate_z(-reel.spin_direction * reel.current_speed_rad_s * dt);
        }
    }

    // 2. Deflect live FFT Analog VU meter needles with realistic ballistic attack & gentle decay.
    let base_energy = (audio.rms_total * 0.55 + audio.bass * 0.30 + audio.vocal_energy * 0.45)
        .clamp(0.0, 1.0)
        * lum;
    let pan = audio.stereo_pan.clamp(-1.0, 1.0);
    let left_target = (base_energy * (1.0 - pan * 0.50)).clamp(0.0, 1.0);
    let right_target = (base_energy * (1.0 + pan * 0.50)).clamp(0.0, 1.0);

    for (mut needle, mut tf) in &mut vu_needles {
        let target = match needle.channel {
            VuChannel::Left => left_target,
            VuChannel::Right => right_target,
        };
        let rate = if target > needle.current_level {
            16.0
        } else {
            5.5
        };
        let k = (dt * rate).clamp(0.0, 1.0);
        needle.current_level += (target - needle.current_level) * k;
        let angle = needle.rest_angle_rad - needle.current_level * needle.sweep_span_rad;
        tf.rotation = Quat::from_rotation_z(angle);
    }

    // 3. Update stacked curved CRT wall uniforms (strictly clamped by SafetyConfig PSE tier).
    if let Some(crt_mats) = crt_materials.as_deref_mut() {
        let requested = vis_config
            .as_deref()
            .map(|c| c.requested_params)
            .unwrap_or_default();
        let clamped = safety.clamp_shader_params(requested);
        let accent_rgb = sidecar
            .as_deref()
            .and_then(|s| s.accent_color)
            .unwrap_or([0.08, 0.80, 0.92]);
        let voice_flag = if audio.voice_active { 1.0 } else { 0.0 };
        let packed_wave = pack_waveform_lr(&audio.waveform_left, &audio.waveform_right);

        for surf in &crt_surfaces {
            if let Some(mut mat) = crt_mats.get_mut(&surf.crt_handle) {
                mat.uniform = CrtOscilloscopeUniform {
                    phosphor_color: Vec4::new(
                        surf.phosphor_tint[0] * lum,
                        surf.phosphor_tint[1] * lum,
                        surf.phosphor_tint[2] * lum,
                        lum,
                    ),
                    accent_color: Vec4::new(
                        accent_rgb[0] * lum,
                        accent_rgb[1] * lum,
                        accent_rgb[2] * lum,
                        1.0,
                    ),
                    time_and_safety: Vec4::new(
                        elapsed + surf.phase_offset,
                        clamped.contrast_amp * lum,
                        clamped.pulse_hz * vel,
                        0.55 * lum,
                    ),
                    audio_bands: Vec4::new(
                        audio.sub_bass,
                        audio.bass,
                        audio.vocal_energy,
                        audio.highs,
                    ),
                    audio_meta: Vec4::new(
                        audio.rms_total,
                        voice_flag,
                        audio.stereo_pan,
                        audio.stereo_correlation,
                    ),
                    waveform_lr: packed_wave,
                };
            }
        }
    }

    // 4. Gently levitate Monolith Void slab when not retracted for a 180/360 VR dome.
    for (slab, seg, mut tf) in &mut monoliths {
        // Only apply subtle bobbing while near closed position (don't fight dome retraction).
        if (tf.translation.z - seg.closed_pos.z).abs() < 0.25 {
            let bob = (elapsed * TAU * 0.16).sin() * slab.float_amp * vel;
            tf.translation.y = slab.base_y + bob;
        }
    }

    // 5. Gently rotate & breathe Monolith Void concentric Acoustic Rings.
    for (ring, mut tf) in &mut rings {
        let phase = elapsed * 0.5 + (ring.index as f32) * 0.65;
        let pulse = 1.0 + (0.035 * breath + 0.05 * audio.sub_bass + 0.03 * phase.sin()) * vel;
        tf.scale = Vec3::splat(ring.base_scale * pulse);
        if vel > 0.01 {
            tf.rotate_y(ring.spin_rad_s * dt * vel);
        }
    }

    // 6. Scale static chamber emissive props cleanly to #000000 during SleepFadeOut (epsilon-gated).
    if let Some(mats) = std_materials.as_deref_mut() {
        for prop in &sleep_emissives {
            let target = LinearRgba::new(
                prop.base_emissive.red * lum,
                prop.base_emissive.green * lum,
                prop.base_emissive.blue * lum,
                1.0,
            );
            let changed = mats.get(&prop.material).is_some_and(|cur| {
                (cur.emissive.red - target.red).abs() > 1e-4
                    || (cur.emissive.green - target.green).abs() > 1e-4
                    || (cur.emissive.blue - target.blue).abs() > 1e-4
            });
            if changed && let Some(mut mat) = mats.get_mut(&prop.material) {
                mat.emissive = target;
            }
        }
    }
}

/// Animates themed chambers (**Dollhouse Salon** vanity globe bulbs & levitating neon heart sconces)
/// strictly honoring `LifecycleProgress::luminance_scale` (OLED black in `SleepFadeOut`) and
/// `SafetyConfig` non-strobing comfort bounds.
pub fn animate_themed_chambers(
    time: Option<Res<Time>>,
    progress: Res<LifecycleProgress>,
    telemetry: Option<Res<AudioTelemetry>>,
    conditioning: Option<Res<ConditioningState>>,
    mut materials: Option<ResMut<Assets<StandardMaterial>>>,
    vanity_globes: Query<&VanityGlobeBulb>,
    mut heart_sconces: Query<(&DollhouseHeartSconce, &ChamberWallSegment, &mut Transform)>,
) {
    let elapsed = time.as_ref().map(|t| t.elapsed_secs()).unwrap_or(0.0);
    let lum = progress.luminance_scale.clamp(0.0, 1.0);
    let vel = progress.shader_velocity_scale.clamp(0.0, 1.0);
    let audio = telemetry.as_deref().copied().unwrap_or_default();
    let breath_phase = conditioning
        .as_deref()
        .map(|c| c.breath_phase.rem_euclid(1.0))
        .unwrap_or((elapsed * 0.14).fract());
    let breath_wave = 0.5 - 0.5 * (breath_phase * TAU).cos();

    // 1. Softly warm Dollhouse Salon Hollywood vanity globes on bass/vocal energy (non-strobing).
    if let Some(mats) = materials.as_deref_mut() {
        let pan = audio.stereo_pan.clamp(-1.0, 1.0);
        let audio_swell = (audio.bass * 0.22 + audio.vocal_energy * 0.28).clamp(0.0, 0.45);
        for globe in &vanity_globes {
            let side_bias = (1.0 + globe.side * pan * 0.14).clamp(0.85, 1.15);
            let gain = (0.58 + 0.20 * breath_wave + audio_swell) * side_bias * lum;
            if let Some(mut mat) = mats.get_mut(&globe.material) {
                mat.emissive = LinearRgba::new(
                    globe.base_emissive.red * gain,
                    globe.base_emissive.green * gain,
                    globe.base_emissive.blue * gain,
                    1.0,
                );
            }
        }
    }

    // 2. Gently levitate & warm Dollhouse Salon neon heart sconces with breathing rhythm.
    for (sconce, seg, mut tf) in &mut heart_sconces {
        if (tf.translation.z - seg.closed_pos.z).abs() < 0.25 {
            let bob = (breath_phase * TAU + sconce.phase_offset).sin() * 0.055 * vel;
            tf.translation.y = sconce.base_y + bob;
        }
        let heart_scale = 1.0 + (0.045 * breath_wave + 0.04 * audio.sub_bass) * vel;
        tf.scale = Vec3::splat(heart_scale);

        if let Some(mats) = materials.as_deref_mut()
            && let Some(mut mat) = mats.get_mut(&sconce.material)
        {
            let gain = (0.62 + 0.30 * breath_wave + 0.25 * audio.vocal_energy) * lum;
            mat.emissive = LinearRgba::new(
                sconce.base_emissive.red * gain,
                sconce.base_emissive.green * gain,
                sconce.base_emissive.blue * gain,
                1.0,
            );
        }
    }
}

/// Animates **Drone Assembly Hive** props (hex-cell depth ripples, overhead calibration arm
/// Lock-In/Awakening kinematics, and flanking Unit-Sync telemetry bars) strictly honoring
/// `LifecycleProgress::luminance_scale` (true OLED black during `SleepFadeOut`).
pub fn animate_drone_hive(
    state: Res<bevy::state::state::State<SessionState>>,
    time: Option<Res<Time>>,
    progress: Res<LifecycleProgress>,
    telemetry: Option<Res<AudioTelemetry>>,
    conditioning: Option<Res<ConditioningState>>,
    mut ripple_phase: bevy::ecs::system::Local<f32>,
    mut materials: Option<ResMut<Assets<StandardMaterial>>>,
    hex_strips: Query<&HiveHexCellStrip>,
    telemetry_bars: Query<&DroneTelemetryBar>,
    mut calibration_arms: Query<(&DroneCalibrationArm, &mut Transform)>,
) {
    let dt = time
        .as_ref()
        .map(|t| t.delta_secs())
        .unwrap_or(1.0 / 60.0)
        .clamp(0.0, 0.25);
    let lum = progress.luminance_scale.clamp(0.0, 1.0);
    let vel = progress.shader_velocity_scale.clamp(0.0, 1.0);
    // Incremental phase accumulator prevents rapid reverse-strobing when `vel` ramps down on SleepFadeOut.
    *ripple_phase = (*ripple_phase + 1.15 * dt * vel).rem_euclid(TAU);
    let audio = telemetry.as_deref().copied().unwrap_or_default();
    let depth = conditioning
        .as_deref()
        .map(|c| c.shader_depth.clamp(0.0, 1.0))
        .unwrap_or(0.35);

    // 1. Pivot overhead calibration arms into alignment during LockInSequence and retract on Awakening.
    let lock_t = match *state.get() {
        SessionState::LockInSequence => {
            let t = progress.lock_in_progress.clamp(0.0, 1.0);
            t * t * (3.0 - 2.0 * t)
        }
        SessionState::ConditioningActive
        | SessionState::PausedSafeOverlay
        | SessionState::SleepFadeOut => 1.0,
        SessionState::AwakeningSequence => {
            let t = (1.0 - progress.awakening_progress.clamp(0.0, 1.0)).clamp(0.0, 1.0);
            t * t * (3.0 - 2.0 * t)
        }
        _ => 0.0,
    };
    for (arm, mut tf) in &mut calibration_arms {
        let angle = arm.open_angle_z + (arm.locked_angle_z - arm.open_angle_z) * lock_t;
        tf.rotation = Quat::from_rotation_z(angle);
    }

    // 2. Ripple hexagonal bulkhead cell strips smoothly with shader_depth & sub-bass (non-strobing).
    if let Some(mats) = materials.as_deref_mut() {
        for strip in &hex_strips {
            let wave = 0.5 + 0.5 * (*ripple_phase - (strip.ring_index as f32) * 1.1).sin();
            let gain = (0.28 + 0.34 * depth + 0.24 * wave + 0.22 * audio.sub_bass) * lum;
            if let Some(mut mat) = mats.get_mut(&strip.material) {
                mat.emissive = LinearRgba::new(
                    strip.base_emissive.red * gain,
                    strip.base_emissive.green * gain,
                    strip.base_emissive.blue * gain,
                    1.0,
                );
            }
        }

        // 3. Drive stacked Unit-Sync telemetry bars smoothly from trance depth + stereo RMS.
        let pan = audio.stereo_pan.clamp(-1.0, 1.0);
        for bar in &telemetry_bars {
            let side_bias = (1.0 + bar.side * pan * 0.20).clamp(0.75, 1.25);
            let level = ((depth * 0.62 + audio.rms_total * 0.45) * side_bias).clamp(0.0, 1.0);
            let threshold = (bar.tier_index as f32) * 0.24;
            let bar_fill = ((level - threshold) / 0.24).clamp(0.0, 1.0);
            let gain = (0.08 + 0.92 * bar_fill) * lum;
            if let Some(mut mat) = mats.get_mut(&bar.material) {
                mat.emissive = LinearRgba::new(
                    bar.base_emissive.red * gain,
                    bar.base_emissive.green * gain,
                    bar.base_emissive.blue * gain,
                    1.0,
                );
            }
        }
    }
}

/// Animates `FEAT-37` **Neuro-Sedation Suite** props (twilight surgical exam lamp, frosted
/// observation bay, breath-synced IV drip chamber & falling droplet, descending fluid meniscus,
/// sedation depth bars, anesthesia rotameter bobbins, and wall clock) while fading cleanly to
/// `#000000` OLED black during `SleepFadeOut`.
#[allow(clippy::too_many_arguments, clippy::type_complexity)]
pub fn animate_medical_suite(
    time: Option<Res<Time>>,
    state: Res<bevy::state::state::State<SessionState>>,
    progress: Res<LifecycleProgress>,
    conditioning: Option<Res<ConditioningState>>,
    fractionation: Option<Res<FractionationState>>,
    reality: Option<Res<UnreliableRealityState>>,
    mut drop_phase: bevy::ecs::system::Local<f32>,
    mut materials: Option<ResMut<Assets<StandardMaterial>>>,
    lamps: Query<&MedicalSurgicalLampPod>,
    obs_glass: Query<&MedicalObservationGlass>,
    drip_chambers: Query<&MedicalIvDripChamber>,
    sedation_bars: Query<&MedicalSedationBar>,
    mut droplets: Query<
        (&MedicalIvDroplet, &mut Transform),
        (
            Without<MedicalIvMeniscus>,
            Without<MedicalFlowBobbin>,
            Without<MedicalWallClockHand>,
        ),
    >,
    mut menisci: Query<
        (&MedicalIvMeniscus, &mut Transform),
        (
            Without<MedicalIvDroplet>,
            Without<MedicalFlowBobbin>,
            Without<MedicalWallClockHand>,
        ),
    >,
    mut bobbins: Query<
        (&MedicalFlowBobbin, &mut Transform),
        (
            Without<MedicalIvDroplet>,
            Without<MedicalIvMeniscus>,
            Without<MedicalWallClockHand>,
        ),
    >,
    mut clock_hands: Query<
        (&MedicalWallClockHand, &mut Transform),
        (
            Without<MedicalIvDroplet>,
            Without<MedicalIvMeniscus>,
            Without<MedicalFlowBobbin>,
        ),
    >,
) {
    let dt = time
        .as_ref()
        .map(|t| t.delta_secs())
        .unwrap_or(1.0 / 60.0)
        .clamp(0.0, 0.25);
    let elapsed = time.as_ref().map(|t| t.elapsed_secs()).unwrap_or(0.0);
    let lum = progress.luminance_scale.clamp(0.0, 1.0);
    let vel = progress.shader_velocity_scale.clamp(0.0, 1.0);
    *drop_phase = (*drop_phase + 0.55 * dt * vel).fract();
    let depth = conditioning
        .as_deref()
        .map(|c| c.trance_depth.clamp(0.0, 1.0))
        .unwrap_or(0.30);
    let norm_progress = conditioning
        .as_deref()
        .map(|c| c.normalized_progress.clamp(0.0, 1.0))
        .unwrap_or(0.0);
    let breath = conditioning
        .as_deref()
        .map(|c| c.breath_phase.clamp(0.0, 1.0))
        .unwrap_or(0.5);
    let frac_surge = fractionation
        .as_deref()
        .filter(|f| f.active)
        .map(|f| (f.tunnel_bonus / 0.18).clamp(0.0, 1.0))
        .unwrap_or(0.0);

    // 1. Overhead surgical lamp dims softly into twilight halo during conditioning; 0.0 on SleepFade.
    let lamp_scale = match *state.get() {
        SessionState::LockInSequence => 0.92 - 0.32 * progress.lock_in_progress.clamp(0.0, 1.0),
        SessionState::ConditioningActive => 0.56 - 0.24 * depth + 0.08 * breath,
        SessionState::AwakeningSequence => {
            0.42 + 0.50 * progress.awakening_progress.clamp(0.0, 1.0)
        }
        _ => 0.45,
    }
    .clamp(0.0, 1.0)
        * lum;

    if let Some(mats) = materials.as_deref_mut() {
        for pod in &lamps {
            if let Some(mut mat) = mats.get_mut(&pod.material) {
                mat.emissive = LinearRgba::new(
                    pod.base_emissive.red * lamp_scale,
                    pod.base_emissive.green * lamp_scale,
                    pod.base_emissive.blue * lamp_scale,
                    1.0,
                );
            }
        }
        let obs_gain = ((0.65 - 0.35 * depth + 0.12 * (1.0 - frac_surge)).clamp(0.12, 1.0)) * lum;
        for glass in &obs_glass {
            if let Some(mut mat) = mats.get_mut(&glass.material) {
                mat.emissive = LinearRgba::new(
                    glass.base_emissive.red * obs_gain,
                    glass.base_emissive.green * obs_gain,
                    glass.base_emissive.blue * obs_gain,
                    1.0,
                );
            }
        }
        let drip_gain = (0.35 + 0.45 * breath + 0.20 * frac_surge) * lum;
        for chamber in &drip_chambers {
            if let Some(mut mat) = mats.get_mut(&chamber.material) {
                mat.emissive = LinearRgba::new(
                    chamber.base_emissive.red * drip_gain,
                    chamber.base_emissive.green * drip_gain,
                    chamber.base_emissive.blue * drip_gain,
                    1.0,
                );
            }
        }
        for bar in &sedation_bars {
            let threshold = (bar.tier_index as f32) * 0.24;
            let fill = ((depth - threshold) / 0.24).clamp(0.0, 1.0);
            let gain = (0.10 + 0.90 * fill) * lum;
            if let Some(mut mat) = mats.get_mut(&bar.material) {
                mat.emissive = LinearRgba::new(
                    bar.base_emissive.red * gain,
                    bar.base_emissive.green * gain,
                    bar.base_emissive.blue * gain,
                    1.0,
                );
            }
        }
    }

    // 2. Smooth falling IV droplet (incremental phase prevents SleepFade reverse-flicker).
    let drop_u = *drop_phase;
    for (drop, mut tf) in &mut droplets {
        tf.translation.y = drop.top_y + (drop.bottom_y - drop.top_y) * drop_u;
    }

    // 3. Descending IV fluid meniscus tied to session progress & trance depth.
    let consumed = (norm_progress * 0.65 + depth * 0.35).clamp(0.0, 1.0);
    for (men, mut tf) in &mut menisci {
        tf.translation.y = men.full_y + (men.empty_y - men.full_y) * consumed;
    }

    // 4. Floating anesthesia rotameter bobbins responding to breath_phase + Fractionation Flood.
    for (bob, mut tf) in &mut bobbins {
        let phase_level = if bob.tube_index == 0 {
            0.25 + 0.55 * breath + 0.20 * frac_surge
        } else {
            0.20 + 0.45 * (1.0 - breath) + 0.35 * frac_surge
        }
        .clamp(0.0, 1.0);
        tf.translation.y = bob.base_y + bob.travel_y * phase_level;
    }

    // 5. Minimalist wall clock synced to UnreliableReality drifted clock when active.
    let clock_secs = reality
        .as_deref()
        .filter(|r| r.active)
        .map(|r| r.drifted_clock_secs as f32)
        .unwrap_or(elapsed);
    for (hand, mut tf) in &mut clock_hands {
        let angle = if hand.is_minute_hand {
            -(clock_secs / 60.0) * TAU
        } else {
            -(clock_secs / 3600.0) * TAU
        };
        tf.rotation = Quat::from_rotation_z(angle);
    }
}

/// Animates **Medical Padded Cell** props (`PaddedCellCeilingDiffuser`, `PaddedCellObservationSlit`,
/// and `PaddedCellQuietnessBar`) smoothly (`<= 0.25 Hz` breath-locked modulation) and fades all
/// emissives cleanly to `#000000` OLED black during `SleepFadeOut`.
pub fn animate_padded_cell(
    state: Res<bevy::state::state::State<SessionState>>,
    progress: Res<LifecycleProgress>,
    conditioning: Option<Res<ConditioningState>>,
    fractionation: Option<Res<FractionationState>>,
    telemetry: Option<Res<AudioTelemetry>>,
    mut materials: Option<ResMut<Assets<StandardMaterial>>>,
    diffusers: Query<&PaddedCellCeilingDiffuser>,
    slits: Query<&PaddedCellObservationSlit>,
    quiet_bars: Query<&PaddedCellQuietnessBar>,
) {
    let Some(mats) = materials.as_deref_mut() else {
        return;
    };

    let lum = progress.luminance_scale.clamp(0.0, 1.0);
    let depth = conditioning
        .as_deref()
        .map(|c| c.trance_depth.clamp(0.0, 1.0))
        .unwrap_or(0.30);
    let breath = conditioning
        .as_deref()
        .map(|c| c.breath_phase.clamp(0.0, 1.0))
        .unwrap_or(0.5);
    let frac_surge = fractionation
        .as_deref()
        .filter(|f| f.active)
        .map(|f| (f.tunnel_bonus / 0.18).clamp(0.0, 1.0))
        .unwrap_or(0.0);
    let rms = telemetry
        .as_deref()
        .map(|t| t.rms_total.clamp(0.0, 1.0))
        .unwrap_or(0.0);

    let diffuser_gain = match *state.get() {
        SessionState::LockInSequence => 0.88 - 0.30 * progress.lock_in_progress.clamp(0.0, 1.0),
        SessionState::ConditioningActive => 0.50 - 0.20 * depth + 0.10 * breath + 0.08 * frac_surge,
        SessionState::AwakeningSequence => {
            0.40 + 0.50 * progress.awakening_progress.clamp(0.0, 1.0)
        }
        _ => 0.42,
    }
    .clamp(0.0, 1.0)
        * lum;

    for diff in &diffusers {
        if let Some(mut mat) = mats.get_mut(&diff.material) {
            mat.emissive = LinearRgba::new(
                diff.base_emissive.red * diffuser_gain,
                diff.base_emissive.green * diffuser_gain,
                diff.base_emissive.blue * diffuser_gain,
                1.0,
            );
        }
    }

    let slit_gain = ((0.62 - 0.28 * depth + 0.08 * (1.0 - breath)).clamp(0.14, 1.0)) * lum;
    for slit in &slits {
        if let Some(mut mat) = mats.get_mut(&slit.material) {
            mat.emissive = LinearRgba::new(
                slit.base_emissive.red * slit_gain,
                slit.base_emissive.green * slit_gain,
                slit.base_emissive.blue * slit_gain,
                1.0,
            );
        }
    }

    let stillness = ((depth * 0.72 + (1.0 - rms) * 0.28).clamp(0.0, 1.0)) * (0.85 + 0.15 * breath);
    for bar in &quiet_bars {
        let threshold = (bar.tier_index as f32) * 0.28;
        let fill = ((stillness - threshold) / 0.28).clamp(0.0, 1.0);
        let gain = (0.12 + 0.88 * fill) * lum;
        if let Some(mut mat) = mats.get_mut(&bar.material) {
            mat.emissive = LinearRgba::new(
                bar.base_emissive.red * gain,
                bar.base_emissive.green * gain,
                bar.base_emissive.blue * gain,
                1.0,
            );
        }
    }
}

/// Animates **Pet Play Kennel** props (`KennelHangingTag` gentle breath sway,
/// `KennelOverheadLamp` cozy twilight dimming, and `KennelProgressPip` training progress)
/// while fading strictly to `#000000` OLED black during `SleepFadeOut`.
pub fn animate_kennel_cage(
    state: Res<bevy::state::state::State<SessionState>>,
    progress: Res<LifecycleProgress>,
    conditioning: Option<Res<ConditioningState>>,
    fractionation: Option<Res<FractionationState>>,
    mut materials: Option<ResMut<Assets<StandardMaterial>>>,
    mut tags: Query<(&KennelHangingTag, &mut Transform)>,
    lamps: Query<&KennelOverheadLamp>,
    pips: Query<&KennelProgressPip>,
) {
    let lum = progress.luminance_scale.clamp(0.0, 1.0);
    let vel = progress.shader_velocity_scale.clamp(0.0, 1.0);
    let depth = conditioning
        .as_deref()
        .map(|c| c.trance_depth.clamp(0.0, 1.0))
        .unwrap_or(0.30);
    let norm_progress = conditioning
        .as_deref()
        .map(|c| c.normalized_progress.clamp(0.0, 1.0))
        .unwrap_or(0.0);
    let breath = conditioning
        .as_deref()
        .map(|c| c.breath_phase.clamp(0.0, 1.0))
        .unwrap_or(0.5);
    let frac_surge = fractionation
        .as_deref()
        .filter(|f| f.active)
        .map(|f| (f.tunnel_bonus / 0.18).clamp(0.0, 1.0))
        .unwrap_or(0.0);

    // Gentle <= 0.25 Hz pendulum sway on hanging collar tag (freezes smoothly during sleep idle).
    let sway = (breath - 0.5) * 0.16 * vel;
    for (tag, mut tf) in &mut tags {
        tf.rotation = tag.base_rot * Quat::from_rotation_z(sway);
    }

    let Some(mats) = materials.as_deref_mut() else {
        return;
    };

    for (tag, _) in &tags {
        let tag_gain = (0.45 + 0.35 * depth + 0.15 * breath) * lum;
        if let Some(mut mat) = mats.get_mut(&tag.material) {
            mat.emissive = LinearRgba::new(
                tag.base_emissive.red * tag_gain,
                tag.base_emissive.green * tag_gain,
                tag.base_emissive.blue * tag_gain,
                1.0,
            );
        }
    }

    let lamp_gain = match *state.get() {
        SessionState::LockInSequence => 0.90 - 0.30 * progress.lock_in_progress.clamp(0.0, 1.0),
        SessionState::ConditioningActive => 0.58 - 0.22 * depth + 0.10 * breath + 0.10 * frac_surge,
        SessionState::AwakeningSequence => {
            0.45 + 0.45 * progress.awakening_progress.clamp(0.0, 1.0)
        }
        _ => 0.45,
    }
    .clamp(0.0, 1.0)
        * lum;
    for lamp in &lamps {
        if let Some(mut mat) = mats.get_mut(&lamp.material) {
            mat.emissive = LinearRgba::new(
                lamp.base_emissive.red * lamp_gain,
                lamp.base_emissive.green * lamp_gain,
                lamp.base_emissive.blue * lamp_gain,
                1.0,
            );
        }
    }

    let mastery = (depth * 0.65 + norm_progress * 0.35).clamp(0.0, 1.0);
    for pip in &pips {
        let threshold = (pip.tier_index as f32) * 0.23;
        let fill = ((mastery - threshold) / 0.23).clamp(0.0, 1.0);
        let gain = (0.10 + 0.90 * fill) * lum;
        if let Some(mut mat) = mats.get_mut(&pip.material) {
            mat.emissive = LinearRgba::new(
                pip.base_emissive.red * gain,
                pip.base_emissive.green * gain,
                pip.base_emissive.blue * gain,
                1.0,
            );
        }
    }
}

/// Animates **Massage Parlor Sanctuary** shoji cove panels, corner Himalayan salt lamps / candles,
/// essential-oil aroma diffuser mist rings, and brass treatment chimes smoothly along the breath cadence
/// (`<= 0.4 Hz`, zero flashing) while fading strictly to `#000000` OLED black during `SleepFadeOut` (`FEAT-62`).
#[allow(clippy::too_many_arguments)]
pub fn animate_massage_parlor(
    time: Res<Time>,
    state: Res<bevy::state::state::State<SessionState>>,
    progress: Res<LifecycleProgress>,
    conditioning: Option<Res<ConditioningState>>,
    fractionation: Option<Res<FractionationState>>,
    mut materials: Option<ResMut<Assets<StandardMaterial>>>,
    shoji: Query<&MassageShojiCoveLight>,
    lamps: Query<&MassageSaltLamp>,
    mut mists: Query<(&MassageDiffuserMist, &mut Transform)>,
    mut chimes: Query<(&MassageTreatmentChime, &mut Transform), Without<MassageDiffuserMist>>,
) {
    let lum = progress.luminance_scale.clamp(0.0, 1.0);
    let vel = progress.shader_velocity_scale.clamp(0.0, 1.0);
    let depth = conditioning
        .as_deref()
        .map(|c| c.trance_depth.clamp(0.0, 1.0))
        .unwrap_or(0.30);
    let breath = conditioning
        .as_deref()
        .map(|c| c.breath_phase.clamp(0.0, 1.0))
        .unwrap_or(0.5);
    let frac_surge = fractionation
        .as_deref()
        .filter(|f| f.active)
        .map(|f| (f.tunnel_bonus / 0.18).clamp(0.0, 1.0))
        .unwrap_or(0.0);

    // Gentle <= 0.25 Hz chime sway (freezes smoothly during sleep idle).
    let sway = (breath - 0.5) * 0.12 * vel;
    for (chime, mut tf) in &mut chimes {
        tf.rotation = chime.base_rot * Quat::from_rotation_z(sway);
    }

    // Smoothly rising aroma diffuser vapor rings (cycled slowly at ~0.18 Hz).
    let t = time.elapsed_secs();
    for (mist, mut tf) in &mut mists {
        let phase = ((t * 0.18 * vel) + (mist.ring_index as f32) * 0.333).fract();
        tf.translation.y = mist.base_y + phase * 0.22;
        let s = 0.72 + phase * 0.85;
        tf.scale = Vec3::new(s, 1.0, s);
    }

    let Some(mats) = materials.as_deref_mut() else {
        return;
    };

    let shoji_gain = match *state.get() {
        SessionState::LockInSequence => 0.88 - 0.28 * progress.lock_in_progress.clamp(0.0, 1.0),
        SessionState::ConditioningActive => 0.54 - 0.18 * depth + 0.16 * breath + 0.08 * frac_surge,
        SessionState::AwakeningSequence => {
            0.45 + 0.45 * progress.awakening_progress.clamp(0.0, 1.0)
        }
        _ => 0.42,
    }
    .clamp(0.0, 1.0)
        * lum;
    for panel in &shoji {
        if let Some(mut mat) = mats.get_mut(&panel.material) {
            mat.emissive = LinearRgba::new(
                panel.base_emissive.red * shoji_gain,
                panel.base_emissive.green * shoji_gain,
                panel.base_emissive.blue * shoji_gain,
                1.0,
            );
        }
    }

    for lamp in &lamps {
        // Gentle <= 0.30 Hz organic candle/salt-lamp warmth modulated along breath cadence.
        let ripple = ((breath + lamp.phase_offset) * TAU).sin() * 0.08 * vel;
        let gain = ((0.64 - 0.16 * depth + 0.14 * breath + ripple).clamp(0.0, 1.0)) * lum;
        if let Some(mut mat) = mats.get_mut(&lamp.material) {
            mat.emissive = LinearRgba::new(
                lamp.base_emissive.red * gain,
                lamp.base_emissive.green * gain,
                lamp.base_emissive.blue * gain,
                1.0,
            );
        }
    }

    for (chime, _) in &chimes {
        let gain = (0.45 + 0.30 * breath + 0.15 * depth) * lum;
        if let Some(mut mat) = mats.get_mut(&chime.material) {
            mat.emissive = LinearRgba::new(
                chime.base_emissive.red * gain,
                chime.base_emissive.green * gain,
                chime.base_emissive.blue * gain,
                1.0,
            );
        }
    }

    for (mist, tf) in &mists {
        let norm_h = ((tf.translation.y - mist.base_y) / 0.22).clamp(0.0, 1.0);
        let bell = (1.0 - (norm_h * 2.0 - 1.0).abs()).clamp(0.0, 1.0);
        let gain = bell * (0.48 + 0.32 * breath) * lum;
        if let Some(mut mat) = mats.get_mut(&mist.material) {
            mat.emissive = LinearRgba::new(
                mist.base_emissive.red * gain,
                mist.base_emissive.green * gain,
                mist.base_emissive.blue * gain,
                1.0,
            );
            mat.base_color = Color::srgba(0.96, 0.90, 0.82, 0.55 * bell * lum);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use bevy::app::{App, Update};
    use bevy::asset::Assets;
    use bevy::camera::ClearColor;
    use bevy::ecs::query::With;
    use bevy::ecs::schedule::IntoScheduleConfigs;
    use bevy::mesh::Mesh;
    use bevy::pbr::StandardMaterial;
    use bevy::state::app::StatesPlugin;
    use bevy::state::state::OnEnter;
    use bevy::time::{TimePlugin, TimeUpdateStrategy};
    use comply_director::{
        AwakeningConfig, ComplyDirectorPlugin, DOLLHOUSE_SALON_TRIANGLE_BUDGET,
        DRONE_HIVE_TRIANGLE_BUDGET, ENV_CLINICAL_CHAMBER, ENV_DOLLHOUSE_SALON, ENV_DRONE_HIVE,
        ENV_KENNEL_CAGE, ENV_MEDICAL_SUITE, ENV_MONOLITH_VOID, ENV_PADDED_CELL, ENV_RETRO_CRT_LAB,
        KENNEL_CAGE_TRIANGLE_BUDGET, LockInConfig, MASSAGE_PARLOR_TRIANGLE_BUDGET,
        MEDICAL_SUITE_TRIANGLE_BUDGET, MONOLITH_VOID_TRIANGLE_BUDGET, PADDED_CELL_TRIANGLE_BUDGET,
        RequestSessionTransition, SessionState, SkipSequenceEvent, SleepFadeConfig,
    };
    use comply_dsp::AudioTelemetry;
    use comply_media::{
        MediaClock, MediaKind, MediaPlaybackEndedEvent, MediaSessionHandle, PlaybackState,
    };
    use comply_safety::{ComplySafetyPlugin, ComplySet, EndBehavior, ProfilePath, SessionDefaults};
    use comply_xr::{PostureCalibration, XrInputSnapshot, XrTelemetry};

    use super::*;
    use crate::aftercare::{AftercareGroundingState, enter_aftercare_room};
    use crate::chamber::{
        ChamberAnimationState, ConditioningVisorRig, MAX_CHAMBER_TRIANGLE_BUDGET, RestraintPart,
        animate_clinical_chamber, apply_chamber_pacing_lighting, compute_chamber_triangle_count,
        despawn_clinical_chamber, enter_clinical_chamber, sync_chamber_audio_and_sfx,
    };
    use crate::video_projection::{VideoBorderColorState, VideoProjectionConfig};

    fn setup_env_app(env_id: &str) -> App {
        let mut app = App::new();
        app.insert_resource(ProfilePath(None))
            .insert_resource(ClearColor::default())
            .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_millis(
                50,
            )))
            .init_resource::<Assets<Mesh>>()
            .init_resource::<Assets<StandardMaterial>>()
            .init_resource::<Assets<CrtOscilloscopeMaterial>>()
            .init_resource::<EnvironmentRegistry>()
            .init_resource::<ChamberAnimationState>()
            .init_resource::<AftercareGroundingState>()
            .init_resource::<VideoProjectionConfig>()
            .init_resource::<VideoBorderColorState>()
            .init_resource::<VisualizerConfig>()
            .init_resource::<PostureCalibration>()
            .init_resource::<XrInputSnapshot>()
            .init_resource::<XrTelemetry>()
            .init_resource::<MediaSessionHandle>()
            .insert_resource(MediaClock::new(48_000))
            .init_resource::<AudioTelemetry>()
            .add_message::<MediaPlaybackEndedEvent>()
            .add_plugins((
                TimePlugin,
                StatesPlugin,
                ComplySafetyPlugin,
                ComplyDirectorPlugin,
            ))
            .add_systems(
                OnEnter(SessionState::LockInSequence),
                enter_clinical_chamber,
            )
            .add_systems(
                Update,
                (
                    sync_chamber_audio_and_sfx,
                    animate_clinical_chamber,
                    animate_secondary_environments,
                    animate_themed_chambers,
                    animate_drone_hive,
                    animate_medical_suite,
                    animate_padded_cell,
                    animate_kennel_cage,
                    animate_massage_parlor,
                    apply_chamber_pacing_lighting,
                )
                    .chain()
                    .in_set(ComplySet::VisualAndHaptics)
                    .run_if(crate::in_chamber_lifecycle),
            )
            .add_systems(
                OnEnter(SessionState::AftercareRoom),
                (despawn_clinical_chamber, enter_aftercare_room).chain(),
            );

        // Boot -> IntakeLobby
        app.update();
        app.update();

        app.world_mut()
            .resource_mut::<SessionDefaults>()
            .environment = env_id.to_string();
        app.world_mut().resource_mut::<LockInConfig>().duration_secs = 0.25;
        app.world_mut()
            .resource_mut::<AwakeningConfig>()
            .duration_secs = 0.30;
        app.world_mut()
            .resource_mut::<SleepFadeConfig>()
            .post_media_fade_secs = 0.25;
        app
    }

    #[test]
    fn environment_registry_spawns_all_three_environments_within_triangle_budgets() {
        for (env_id, budget) in [
            (ENV_CLINICAL_CHAMBER, MAX_CHAMBER_TRIANGLE_BUDGET),
            (ENV_RETRO_CRT_LAB, 45_000),
            (ENV_MONOLITH_VOID, MONOLITH_VOID_TRIANGLE_BUDGET),
            (ENV_DOLLHOUSE_SALON, DOLLHOUSE_SALON_TRIANGLE_BUDGET),
            (ENV_DRONE_HIVE, DRONE_HIVE_TRIANGLE_BUDGET),
            (ENV_MEDICAL_SUITE, MEDICAL_SUITE_TRIANGLE_BUDGET),
            (ENV_PADDED_CELL, PADDED_CELL_TRIANGLE_BUDGET),
            (ENV_KENNEL_CAGE, KENNEL_CAGE_TRIANGLE_BUDGET),
            (ENV_MASSAGE_PARLOR, MASSAGE_PARLOR_TRIANGLE_BUDGET),
        ] {
            let mut app = setup_env_app(env_id);
            app.world_mut()
                .write_message(RequestSessionTransition::to(SessionState::LockInSequence));
            app.update();
            app.update();

            let tris = {
                let mut q = app
                    .world_mut()
                    .query_filtered::<&Mesh3d, With<ChamberEntity>>();
                let meshes = app.world().resource::<Assets<Mesh>>();
                let mut total = 0usize;
                for m in q.iter(app.world()) {
                    if let Some(mesh) = meshes.get(&m.0) {
                        total += mesh
                            .indices()
                            .map(|i| i.len() / 3)
                            .unwrap_or_else(|| mesh.count_vertices() / 3);
                    }
                }
                total
            };
            assert!(tris > 0, "{env_id} must spawn chamber geometry");
            assert!(
                tris < budget,
                "{env_id} triangle count ({tris}) exceeded budget ({budget})"
            );

            // Verify every environment has 4 sequential RestraintParts and a ConditioningVisorRig.
            let restraint_count = app
                .world_mut()
                .query::<&RestraintPart>()
                .iter(app.world())
                .count();
            let visor_count = app
                .world_mut()
                .query::<&ConditioningVisorRig>()
                .iter(app.world())
                .count();
            assert_eq!(restraint_count, 4, "{env_id} must provide 4 RestraintParts");
            assert_eq!(
                visor_count, 1,
                "{env_id} must provide a ConditioningVisorRig"
            );

            // Verify zero B0004 hierarchy warnings: every visible or Mesh3d chamber child must have
            // a parent that carries Visibility (explicitly or via Mesh3d's required components).
            let children_with_vis: Vec<bevy::ecs::entity::Entity> = app
                .world_mut()
                .query_filtered::<&ChildOf, (
                    With<ChamberEntity>,
                    bevy::ecs::query::Or<(With<Visibility>, With<Mesh3d>)>,
                )>()
                .iter(app.world())
                .map(|c| c.parent())
                .collect();
            for parent in children_with_vis {
                let ent = app.world().entity(parent);
                assert!(
                    ent.contains::<Visibility>() || ent.contains::<Mesh3d>(),
                    "{env_id}: parent entity {parent:?} of a visible chamber child is missing Visibility (B0004)"
                );
            }

            if env_id == ENV_RETRO_CRT_LAB {
                let crts = app
                    .world_mut()
                    .query::<&AuxCrtMonitorSurface>()
                    .iter(app.world())
                    .count();
                let reels = app
                    .world_mut()
                    .query::<&TapeReelWheel>()
                    .iter(app.world())
                    .count();
                let vus = app
                    .world_mut()
                    .query::<&AnalogVuNeedle>()
                    .iter(app.world())
                    .count();
                assert_eq!(crts, 6, "Retro-CRT Lab must spawn 6 curved CRT monitors");
                assert_eq!(reels, 4, "Retro-CRT Lab must spawn 4 spinning tape reels");
                assert_eq!(vus, 2, "Retro-CRT Lab must spawn L/R analog VU meters");
            }

            if env_id == ENV_MONOLITH_VOID {
                let slabs = app
                    .world_mut()
                    .query::<&MonolithSlab>()
                    .iter(app.world())
                    .count();
                let rings = app
                    .world_mut()
                    .query::<&AcousticRing>()
                    .iter(app.world())
                    .count();
                assert_eq!(slabs, 1, "Monolith Void must spawn floating monolith slab");
                assert_eq!(rings, 4, "Monolith Void must spawn 4 acoustic rings");
            }

            if env_id == ENV_DOLLHOUSE_SALON {
                let globes = app
                    .world_mut()
                    .query::<&VanityGlobeBulb>()
                    .iter(app.world())
                    .count();
                let hearts = app
                    .world_mut()
                    .query::<&DollhouseHeartSconce>()
                    .iter(app.world())
                    .count();
                assert_eq!(
                    globes, 2,
                    "Dollhouse Salon must spawn L/R Hollywood vanity bulb batches"
                );
                assert_eq!(
                    hearts, 2,
                    "Dollhouse Salon must spawn L/R levitating neon heart sconces"
                );
            }

            if env_id == ENV_DRONE_HIVE {
                let strips = app
                    .world_mut()
                    .query::<&HiveHexCellStrip>()
                    .iter(app.world())
                    .count();
                let arms = app
                    .world_mut()
                    .query::<&DroneCalibrationArm>()
                    .iter(app.world())
                    .count();
                let bars = app
                    .world_mut()
                    .query::<&DroneTelemetryBar>()
                    .iter(app.world())
                    .count();
                assert_eq!(
                    strips, 3,
                    "Drone Hive must spawn 3 glowing hex-cell bulkhead strips"
                );
                assert_eq!(
                    arms, 2,
                    "Drone Hive must spawn L/R overhead calibration arms"
                );
                assert_eq!(
                    bars, 8,
                    "Drone Hive must spawn 8 Unit-Sync telemetry bars (4 per side)"
                );
            }
        }
    }

    #[test]
    fn retro_crt_lab_reels_spin_with_media_clock_and_vu_needles_track_audio_telemetry() {
        let mut app = setup_env_app(ENV_RETRO_CRT_LAB);
        app.world_mut()
            .write_message(RequestSessionTransition::to(SessionState::LockInSequence));
        app.update();
        app.update();
        app.world_mut().write_message(SkipSequenceEvent);
        app.update();
        app.update();

        // While MediaClock is Idle/Paused, reels stay stationary.
        app.world()
            .resource::<MediaClock>()
            .set_state(PlaybackState::Paused);
        for _ in 0..4 {
            app.update();
        }
        let speed_paused = app
            .world_mut()
            .query::<&TapeReelWheel>()
            .iter(app.world())
            .next()
            .unwrap()
            .current_speed_rad_s;
        assert!(speed_paused.abs() < 0.05);

        // Start playback + drive strong left-panned audio telemetry -> reels spin & L VU > R VU.
        app.world()
            .resource::<MediaClock>()
            .set_state(PlaybackState::Playing);
        {
            let mut audio = app.world_mut().resource_mut::<AudioTelemetry>();
            audio.rms_total = 0.85;
            audio.bass = 0.70;
            audio.vocal_energy = 0.65;
            audio.stereo_pan = -0.75;
        }
        for _ in 0..8 {
            app.update();
        }
        let speed_playing = app
            .world_mut()
            .query::<&TapeReelWheel>()
            .iter(app.world())
            .next()
            .unwrap()
            .current_speed_rad_s;
        assert!(
            speed_playing > 1.0,
            "tape reels should spin during Playing state; speed={speed_playing}"
        );

        let mut left_level = 0.0;
        let mut right_level = 0.0;
        for needle in app.world_mut().query::<&AnalogVuNeedle>().iter(app.world()) {
            match needle.channel {
                VuChannel::Left => left_level = needle.current_level,
                VuChannel::Right => right_level = needle.current_level,
            }
        }
        assert!(
            left_level > right_level + 0.15,
            "left-panned audio should deflect L VU ({left_level}) higher than R VU ({right_level})"
        );
    }

    #[test]
    fn all_three_environments_support_lock_in_dome_retraction_aftercare_and_sleep_fade() {
        for env_id in [
            ENV_CLINICAL_CHAMBER,
            ENV_RETRO_CRT_LAB,
            ENV_MONOLITH_VOID,
            ENV_DOLLHOUSE_SALON,
            ENV_DRONE_HIVE,
            ENV_MEDICAL_SUITE,
            ENV_PADDED_CELL,
            ENV_KENNEL_CAGE,
            ENV_MASSAGE_PARLOR,
        ] {
            // Part A: Full Aftercare lifecycle + VR180 dome wall retraction.
            let mut app = setup_env_app(env_id);
            app.world_mut()
                .resource_mut::<SessionDefaults>()
                .end_behavior = EndBehavior::Aftercare;
            app.world_mut()
                .write_message(RequestSessionTransition::to(SessionState::LockInSequence));
            app.update();
            app.update();
            app.world_mut().write_message(SkipSequenceEvent);
            app.update();
            app.update();
            assert_eq!(
                *app.world()
                    .resource::<bevy::state::state::State<SessionState>>()
                    .get(),
                SessionState::ConditioningActive
            );

            // Simulate 180° VR dome video playback -> walls/monitors/monolith must retract cleanly.
            app.world_mut().resource_mut::<MediaSessionHandle>().kind =
                MediaKind::from_path(std::path::Path::new("demo_180_SBS.mp4"));
            app.world_mut()
                .resource_mut::<VideoProjectionConfig>()
                .apply_auto_detected(std::path::Path::new("demo_180_SBS.mp4"));
            for _ in 0..25 {
                app.update();
            }
            let retract_t = app
                .world()
                .resource::<crate::ChamberAnimationState>()
                .wall_retract_t;
            assert!(
                retract_t > 0.95,
                "{env_id} must smoothly retract chamber walls for 180/360 VR domes"
            );

            // Media EOF -> Awakening -> AftercareRoom despawns chamber cleanly.
            app.world_mut().write_message(MediaPlaybackEndedEvent);
            for _ in 0..140 {
                app.update();
            }
            assert_eq!(
                *app.world()
                    .resource::<bevy::state::state::State<SessionState>>()
                    .get(),
                SessionState::AftercareRoom
            );
            let remaining = app
                .world_mut()
                .query_filtered::<bevy::ecs::entity::Entity, With<ChamberEntity>>()
                .iter(app.world())
                .count();
            assert_eq!(
                remaining, 0,
                "{env_id} must clean up chamber in AftercareRoom"
            );

            // Part B: SleepFadeOut -> OLED #000000 black low-power idle.
            let mut sleep_app = setup_env_app(env_id);
            sleep_app
                .world_mut()
                .resource_mut::<SessionDefaults>()
                .end_behavior = EndBehavior::SleepFade;
            sleep_app
                .world_mut()
                .write_message(RequestSessionTransition::to(SessionState::LockInSequence));
            sleep_app.update();
            sleep_app.update();
            sleep_app.world_mut().write_message(SkipSequenceEvent);
            sleep_app.update();
            sleep_app.update();
            sleep_app.world_mut().write_message(MediaPlaybackEndedEvent);
            for _ in 0..12 {
                sleep_app.update();
            }
            let progress = *sleep_app.world().resource::<LifecycleProgress>();
            assert!(
                progress.sleep_low_power_idle && progress.luminance_scale <= 0.001,
                "{env_id} must reach OLED black low-power idle in SleepFadeOut"
            );
            let _ = compute_chamber_triangle_count; // keep helper exercised
        }
    }

    #[test]
    fn dollhouse_salon_vanity_globes_and_hearts_animate_and_fade_to_black_on_sleep() {
        let mut app = setup_env_app(ENV_DOLLHOUSE_SALON);
        app.world_mut()
            .resource_mut::<SessionDefaults>()
            .end_behavior = EndBehavior::SleepFade;
        app.world_mut()
            .write_message(RequestSessionTransition::to(SessionState::LockInSequence));
        app.update();
        app.update();
        app.world_mut().write_message(SkipSequenceEvent);
        app.update();
        app.update();

        // Feed bass/vocal energy and confirm vanity globes & heart sconces emit luminous pink glow.
        {
            let mut audio = app.world_mut().resource_mut::<AudioTelemetry>();
            audio.bass = 0.75;
            audio.vocal_energy = 0.80;
            audio.sub_bass = 0.65;
        }
        app.update();

        let globe_mat_handle = app
            .world_mut()
            .query::<&VanityGlobeBulb>()
            .iter(app.world())
            .next()
            .expect("vanity globe bulb")
            .material
            .clone();
        let heart_mat_handle = app
            .world_mut()
            .query::<&DollhouseHeartSconce>()
            .iter(app.world())
            .next()
            .expect("heart sconce")
            .material
            .clone();

        {
            let mats = app.world().resource::<Assets<StandardMaterial>>();
            assert!(mats.get(&globe_mat_handle).unwrap().emissive.red > 0.3);
            assert!(mats.get(&heart_mat_handle).unwrap().emissive.red > 0.3);
        }

        // Trigger SleepFadeOut -> emissives must fade to exact OLED black (0.0).
        app.world_mut().write_message(MediaPlaybackEndedEvent);
        for _ in 0..14 {
            app.update();
        }
        let mats = app.world().resource::<Assets<StandardMaterial>>();
        assert!(
            mats.get(&globe_mat_handle).unwrap().emissive.red <= 0.001,
            "vanity globes must fade to OLED black during SleepFadeOut"
        );
        assert!(
            mats.get(&heart_mat_handle).unwrap().emissive.red <= 0.001,
            "heart sconces must fade to OLED black during SleepFadeOut"
        );
    }

    #[test]
    fn drone_hive_arms_lock_in_and_hex_telemetry_fade_to_black_on_sleep() {
        let mut app = setup_env_app(ENV_DRONE_HIVE);
        app.world_mut()
            .resource_mut::<SessionDefaults>()
            .end_behavior = EndBehavior::SleepFade;
        app.world_mut()
            .write_message(RequestSessionTransition::to(SessionState::LockInSequence));
        app.update();
        app.update();

        // Capture initial open calibration arm rotation before skipping Lock-In.
        let initial_rot = app
            .world_mut()
            .query::<(&DroneCalibrationArm, &Transform)>()
            .iter(app.world())
            .next()
            .expect("calibration arm")
            .1
            .rotation;

        app.world_mut().write_message(SkipSequenceEvent);
        app.update();
        app.update();

        {
            let mut audio = app.world_mut().resource_mut::<AudioTelemetry>();
            audio.sub_bass = 0.80;
            audio.rms_total = 0.85;
        }
        app.update();

        let locked_rot = app
            .world_mut()
            .query::<(&DroneCalibrationArm, &Transform)>()
            .iter(app.world())
            .next()
            .expect("calibration arm")
            .1
            .rotation;
        assert!(
            initial_rot.angle_between(locked_rot) > 0.20,
            "calibration arms must pivot cleanly from open to locked alignment"
        );

        let hex_mat = app
            .world_mut()
            .query::<&HiveHexCellStrip>()
            .iter(app.world())
            .next()
            .expect("hex strip")
            .material
            .clone();
        let bar_mat = app
            .world_mut()
            .query::<&DroneTelemetryBar>()
            .iter(app.world())
            .next()
            .expect("telemetry bar")
            .material
            .clone();
        {
            let mats = app.world().resource::<Assets<StandardMaterial>>();
            assert!(mats.get(&hex_mat).unwrap().emissive.green > 0.25);
            assert!(mats.get(&bar_mat).unwrap().emissive.green > 0.25);
        }

        // SleepFadeOut -> emissives must fade to exact OLED black (0.0).
        app.world_mut().write_message(MediaPlaybackEndedEvent);
        for _ in 0..14 {
            app.update();
        }
        let mats = app.world().resource::<Assets<StandardMaterial>>();
        assert!(
            mats.get(&hex_mat).unwrap().emissive.green <= 0.001,
            "hex cell strips must fade to OLED black during SleepFadeOut"
        );
        assert!(
            mats.get(&bar_mat).unwrap().emissive.green <= 0.001,
            "telemetry bars must fade to OLED black during SleepFadeOut"
        );
    }

    #[test]
    fn medical_suite_iv_drip_flowmeter_and_exam_lamp_animate_and_fade_to_black_on_sleep() {
        let mut app = setup_env_app(ENV_MEDICAL_SUITE);
        app.world_mut()
            .resource_mut::<SessionDefaults>()
            .end_behavior = EndBehavior::SleepFade;
        app.world_mut()
            .write_message(RequestSessionTransition::to(SessionState::LockInSequence));
        app.update();
        app.update();
        app.world_mut().write_message(SkipSequenceEvent);
        app.update();
        app.update();

        let initial_drop_y = app
            .world_mut()
            .query_filtered::<&Transform, With<MedicalIvDroplet>>()
            .single(app.world())
            .unwrap()
            .translation
            .y;

        // Advance conditioning & shift breath phase -> droplet moves and flowmeter bobbin shifts.
        app.world_mut()
            .resource_mut::<ConditioningState>()
            .breath_phase = 0.90;
        app.world_mut()
            .resource_mut::<ConditioningState>()
            .trance_depth = 0.72;
        for _ in 0..5 {
            app.update();
        }
        let moved_drop_y = app
            .world_mut()
            .query_filtered::<&Transform, With<MedicalIvDroplet>>()
            .single(app.world())
            .unwrap()
            .translation
            .y;
        assert!(
            (moved_drop_y - initial_drop_y).abs() > 0.005,
            "IV droplet must animate smoothly inside the drip chamber"
        );

        let lamp_mat = app
            .world_mut()
            .query::<&MedicalSurgicalLampPod>()
            .iter(app.world())
            .next()
            .expect("surgical exam lamp pod")
            .material
            .clone();
        let sed_mat = app
            .world_mut()
            .query::<&MedicalSedationBar>()
            .iter(app.world())
            .next()
            .expect("sedation depth bar")
            .material
            .clone();
        {
            let mats = app.world().resource::<Assets<StandardMaterial>>();
            assert!(mats.get(&lamp_mat).unwrap().emissive.green > 0.20);
            assert!(mats.get(&sed_mat).unwrap().emissive.green > 0.20);
        }

        // SleepFadeOut -> surgical lamp and sedation bars fade to exact OLED black (0.0).
        app.world_mut().write_message(MediaPlaybackEndedEvent);
        for _ in 0..14 {
            app.update();
        }
        let mats = app.world().resource::<Assets<StandardMaterial>>();
        assert!(
            mats.get(&lamp_mat).unwrap().emissive.green <= 0.001,
            "surgical exam lamp must fade to OLED black during SleepFadeOut"
        );
        assert!(
            mats.get(&sed_mat).unwrap().emissive.green <= 0.001,
            "sedation depth bars must fade to OLED black during SleepFadeOut"
        );
    }

    #[test]
    fn padded_cell_diffuser_observation_and_quietness_animate_and_fade_to_black_on_sleep() {
        let mut app = setup_env_app(ENV_PADDED_CELL);
        app.world_mut()
            .resource_mut::<SessionDefaults>()
            .end_behavior = EndBehavior::SleepFade;
        app.world_mut()
            .write_message(RequestSessionTransition::to(SessionState::LockInSequence));
        app.update();
        app.update();
        app.world_mut().write_message(SkipSequenceEvent);
        app.update();
        app.update();

        app.world_mut()
            .resource_mut::<ConditioningState>()
            .breath_phase = 0.95;
        app.world_mut()
            .resource_mut::<ConditioningState>()
            .trance_depth = 0.85;
        app.world_mut().resource_mut::<AudioTelemetry>().rms_total = 0.05;
        app.update();

        let diff_mat = app
            .world_mut()
            .query::<&PaddedCellCeilingDiffuser>()
            .single(app.world())
            .expect("ceiling diffuser")
            .material
            .clone();
        let obs_mat = app
            .world_mut()
            .query::<&PaddedCellObservationSlit>()
            .iter(app.world())
            .next()
            .expect("observation slit")
            .material
            .clone();
        let bar_mat = app
            .world_mut()
            .query::<&PaddedCellQuietnessBar>()
            .iter(app.world())
            .next()
            .expect("quietness bar")
            .material
            .clone();
        {
            let mats = app.world().resource::<Assets<StandardMaterial>>();
            assert!(mats.get(&diff_mat).unwrap().emissive.green > 0.05);
            assert!(mats.get(&obs_mat).unwrap().emissive.green > 0.05);
            assert!(mats.get(&bar_mat).unwrap().emissive.green > 0.25);
        }

        // SleepFadeOut -> ceiling diffuser, observation slit, and quietness bar fade to OLED black (0.0).
        app.world_mut().write_message(MediaPlaybackEndedEvent);
        for _ in 0..14 {
            app.update();
        }
        let mats = app.world().resource::<Assets<StandardMaterial>>();
        assert!(
            mats.get(&diff_mat).unwrap().emissive.green <= 0.001,
            "ceiling diffuser must fade to OLED black during SleepFadeOut"
        );
        assert!(
            mats.get(&obs_mat).unwrap().emissive.green <= 0.001,
            "observation slit must fade to OLED black during SleepFadeOut"
        );
        assert!(
            mats.get(&bar_mat).unwrap().emissive.green <= 0.001,
            "quietness bar must fade to OLED black during SleepFadeOut"
        );
    }

    #[test]
    fn kennel_cage_hanging_tag_lamp_and_progress_pips_animate_and_fade_to_black_on_sleep() {
        let mut app = setup_env_app(ENV_KENNEL_CAGE);
        app.world_mut()
            .resource_mut::<SessionDefaults>()
            .end_behavior = EndBehavior::SleepFade;
        app.world_mut()
            .write_message(RequestSessionTransition::to(SessionState::LockInSequence));
        app.update();
        app.update();
        app.world_mut().write_message(SkipSequenceEvent);
        app.update();
        app.update();

        app.world_mut()
            .resource_mut::<ConditioningState>()
            .trance_depth = 0.85;
        let rot_start = app
            .world_mut()
            .query_filtered::<&Transform, With<KennelHangingTag>>()
            .single(app.world())
            .unwrap()
            .rotation;

        let mut max_sway_delta = 0.0_f32;
        for _ in 0..40 {
            app.update();
            let rot_now = app
                .world_mut()
                .query_filtered::<&Transform, With<KennelHangingTag>>()
                .single(app.world())
                .unwrap()
                .rotation;
            max_sway_delta = max_sway_delta.max(rot_start.angle_between(rot_now));
        }
        assert!(
            max_sway_delta > 0.01,
            "hanging kennel ID tag must sway gently with breath phase (max delta: {max_sway_delta})"
        );

        let lamp_mat = app
            .world_mut()
            .query::<&KennelOverheadLamp>()
            .single(app.world())
            .expect("kennel overhead lamp")
            .material
            .clone();
        let pip_mat = app
            .world_mut()
            .query::<&KennelProgressPip>()
            .iter(app.world())
            .next()
            .expect("kennel progress pip")
            .material
            .clone();
        {
            let mats = app.world().resource::<Assets<StandardMaterial>>();
            assert!(mats.get(&lamp_mat).unwrap().emissive.red > 0.15);
            assert!(mats.get(&pip_mat).unwrap().emissive.red > 0.30);
        }

        // SleepFadeOut -> lamp and progress pips fade strictly to OLED black (0.0).
        app.world_mut().write_message(MediaPlaybackEndedEvent);
        for _ in 0..14 {
            app.update();
        }
        let mats = app.world().resource::<Assets<StandardMaterial>>();
        assert!(
            mats.get(&lamp_mat).unwrap().emissive.red <= 0.001,
            "kennel overhead lamp must fade to OLED black during SleepFadeOut"
        );
        assert!(
            mats.get(&pip_mat).unwrap().emissive.red <= 0.001,
            "kennel progress pips must fade to OLED black during SleepFadeOut"
        );
    }

    #[test]
    fn massage_parlor_shoji_salt_lamps_diffuser_and_chimes_animate_and_fade_to_black_on_sleep() {
        let mut app = setup_env_app(ENV_MASSAGE_PARLOR);
        app.world_mut()
            .resource_mut::<SessionDefaults>()
            .end_behavior = EndBehavior::SleepFade;
        app.world_mut()
            .write_message(RequestSessionTransition::to(SessionState::LockInSequence));
        app.update();
        app.update();
        app.world_mut().write_message(SkipSequenceEvent);
        app.update();
        app.update();

        let shoji_mat = app
            .world_mut()
            .query::<&MassageShojiCoveLight>()
            .iter(app.world())
            .next()
            .expect("shoji cove light")
            .material
            .clone();
        let lamp_mat = app
            .world_mut()
            .query::<&MassageSaltLamp>()
            .iter(app.world())
            .next()
            .expect("Himalayan salt lamp")
            .material
            .clone();
        let mist_mat = app
            .world_mut()
            .query::<&MassageDiffuserMist>()
            .iter(app.world())
            .next()
            .expect("diffuser mist ring")
            .material
            .clone();
        let chime_rot_start = app
            .world_mut()
            .query_filtered::<&Transform, With<MassageTreatmentChime>>()
            .single(app.world())
            .expect("chime tf")
            .rotation;
        let mist_y_start = app
            .world_mut()
            .query_filtered::<&Transform, With<MassageDiffuserMist>>()
            .iter(app.world())
            .next()
            .expect("mist tf")
            .translation
            .y;

        let mut max_sway_delta = 0.0_f32;
        let mut max_mist_delta = 0.0_f32;
        let mut shoji_samples = Vec::new();
        for _ in 0..50 {
            app.update();
            let tf = app
                .world_mut()
                .query_filtered::<&Transform, With<MassageTreatmentChime>>()
                .single(app.world())
                .expect("chime tf");
            max_sway_delta = max_sway_delta.max(chime_rot_start.angle_between(tf.rotation));
            let mist_y = app
                .world_mut()
                .query_filtered::<&Transform, With<MassageDiffuserMist>>()
                .iter(app.world())
                .next()
                .expect("mist tf")
                .translation
                .y;
            max_mist_delta = max_mist_delta.max((mist_y - mist_y_start).abs());
            let mats = app.world().resource::<Assets<StandardMaterial>>();
            shoji_samples.push(mats.get(&shoji_mat).unwrap().emissive.red);
        }
        assert!(
            max_sway_delta > 0.008,
            "hanging brass treatment chimes must sway gently with breath phase (max delta: {max_sway_delta})"
        );
        assert!(
            max_mist_delta > 0.02,
            "diffuser mist rings must rise smoothly (max delta: {max_mist_delta})"
        );
        let min_s = shoji_samples.iter().copied().fold(f32::INFINITY, f32::min);
        let max_s = shoji_samples
            .iter()
            .copied()
            .fold(f32::NEG_INFINITY, f32::max);
        assert!(
            max_s - min_s > 0.03,
            "shoji cove lighting must modulate smoothly with breath phase (range: {min_s}..={max_s})"
        );
        {
            let mats = app.world().resource::<Assets<StandardMaterial>>();
            assert!(mats.get(&lamp_mat).unwrap().emissive.red > 0.25);
        }

        // SleepFadeOut -> shoji, salt lamps, and diffuser mist fade strictly to OLED black (0.0).
        app.world_mut().write_message(MediaPlaybackEndedEvent);
        for _ in 0..14 {
            app.update();
        }
        let mats = app.world().resource::<Assets<StandardMaterial>>();
        assert!(
            mats.get(&shoji_mat).unwrap().emissive.red <= 0.001,
            "shoji cove lighting must fade to OLED black during SleepFadeOut"
        );
        assert!(
            mats.get(&lamp_mat).unwrap().emissive.red <= 0.001,
            "Himalayan salt lamps must fade to OLED black during SleepFadeOut"
        );
        assert!(
            mats.get(&mist_mat).unwrap().emissive.red <= 0.001,
            "diffuser mist rings must fade to OLED black during SleepFadeOut"
        );
    }
}
