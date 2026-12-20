use std::f32::consts::{FRAC_PI_2, PI};
use std::path::Path;

use bevy::asset::{AssetServer, Assets, RenderAssetUsages};
use bevy::color::{Color, LinearRgba};
use bevy::ecs::component::Component;
use bevy::ecs::entity::Entity;
use bevy::ecs::resource::Resource;
use bevy::ecs::system::{Commands, Query, Res, ResMut};
use bevy::light::PointLight;
use bevy::math::Vec3;
use bevy::math::primitives::Cuboid;
use bevy::mesh::{Indices, Mesh, Mesh3d, PrimitiveTopology};
use bevy::pbr::{MeshMaterial3d, StandardMaterial};
use bevy::time::Time;
use bevy::transform::components::Transform;
use comply_director::LifecycleProgress;
use comply_media::{
    BORDER_LIGHT_ZONE_COUNT, BorderLightZone, VideoBorderPalette, VideoProjectionMode,
    VideoProjectionSpec, detect_video_projection_from_path,
};
use comply_safety::SafetyConfig;
use comply_xr::DEFAULT_WORLD_EYE_ORIGIN;

use crate::visualizer::{MAX_FOCAL_CONVERGENCE_M, MIN_FOCAL_CONVERGENCE_M};

/// Default radius (meters) of 180° and 360° VR projection domes.
pub const DEFAULT_VR_DOME_RADIUS_M: f32 = 12.0;

/// Live video projection & stereoscopic configuration (auto-detected from filename, overridable in Intake Lobby).
#[derive(Resource, Debug, Clone, Copy, PartialEq)]
pub struct VideoProjectionConfig {
    pub spec: VideoProjectionSpec,
    /// `true` when `spec` was auto-detected from the selected filename; `false` after manual user override.
    pub auto_detected: bool,
    pub dome_radius_m: f32,
    pub curved_arc_deg: f32,
    pub visor_arc_deg: f32,
}

impl Default for VideoProjectionConfig {
    fn default() -> Self {
        Self {
            spec: VideoProjectionSpec::default(),
            auto_detected: true,
            dome_radius_m: DEFAULT_VR_DOME_RADIUS_M,
            curved_arc_deg: 58.0,
            visor_arc_deg: 72.0,
        }
    }
}

impl VideoProjectionConfig {
    /// Updates projection & stereo settings using filename conventions (e.g. `_180_SBS`, `_360_TB`).
    pub fn apply_auto_detected(&mut self, path: &Path) {
        self.spec = detect_video_projection_from_path(path);
        self.auto_detected = true;
    }

    pub fn cycle_projection(&mut self) {
        self.spec.projection = self.spec.projection.next();
        self.auto_detected = false;
    }

    pub fn cycle_stereo(&mut self) {
        self.spec.stereo = self.spec.stereo.next();
        self.auto_detected = false;
    }

    pub fn toggle_swap_eyes(&mut self) {
        self.spec.swap_eyes = !self.spec.swap_eyes;
        self.auto_detected = false;
    }
}

/// Builds a flat cinema quad mesh facing `+Z` (toward viewer at origin looking along `-Z`).
pub fn build_flat_screen_mesh(width: f32, height: f32) -> Mesh {
    let hw = width.max(0.2) * 0.5;
    let hh = height.max(0.2) * 0.5;

    let positions = vec![
        [-hw, hh, 0.0],  // 0: top-left
        [hw, hh, 0.0],   // 1: top-right
        [-hw, -hh, 0.0], // 2: bottom-left
        [hw, -hh, 0.0],  // 3: bottom-right
    ];
    let normals = vec![[0.0, 0.0, 1.0]; 4];
    let uvs = vec![[0.0, 0.0], [1.0, 0.0], [0.0, 1.0], [1.0, 1.0]];
    let indices = vec![0u32, 2, 1, 1, 2, 3];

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

/// Builds an inward-facing concave cylindrical arc screen centered around the viewer at `(0, 0, 0)`
/// with its center vertex at `(0, 0, -radius)`. Normals point inward toward `(0, y, 0)`.
pub fn build_curved_screen_mesh(
    radius: f32,
    arc_radians: f32,
    height: f32,
    cols: u32,
    rows: u32,
) -> Mesh {
    let r = radius.max(0.5);
    let arc = arc_radians.clamp(0.15, PI);
    let hh = height.max(0.2) * 0.5;
    let c = cols.max(4);
    let rw = rows.max(2);

    let vert_count = ((c + 1) * (rw + 1)) as usize;
    let mut positions = Vec::with_capacity(vert_count);
    let mut normals = Vec::with_capacity(vert_count);
    let mut uvs = Vec::with_capacity(vert_count);

    for row in 0..=rw {
        let v = row as f32 / rw as f32; // 0 = top (+Y), 1 = bottom (-Y)
        let y = hh * (1.0 - 2.0 * v);

        for col in 0..=c {
            let u = col as f32 / c as f32; // 0 = left (-X), 1 = right (+X)
            let yaw = (u - 0.5) * arc;
            let sin_y = yaw.sin();
            let cos_y = yaw.cos();

            positions.push([r * sin_y, y, -r * cos_y]);
            normals.push([-sin_y, 0.0, cos_y]);
            uvs.push([u, v]);
        }
    }

    let stride = c + 1;
    let mut indices = Vec::with_capacity((c * rw * 6) as usize);
    for row in 0..rw {
        for col in 0..c {
            let tl = row * stride + col;
            let tr = tl + 1;
            let bl = (row + 1) * stride + col;
            let br = bl + 1;
            // CCW when viewed from inside (origin looking down -Z).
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

/// Builds an inward-facing spherical projection dome centered on `(0, 0, 0)`.
/// - `horizontal_span_rad = PI` -> 180° VR hemisphere (`-Z` dead ahead at `uv = (0.5, 0.5)`).
/// - `horizontal_span_rad = TAU` -> 360° equirectangular sphere (`-Z` dead ahead at `uv = (0.5, 0.5)`).
pub fn build_spherical_dome_mesh(
    radius: f32,
    horizontal_span_rad: f32,
    lon_segments: u32,
    lat_segments: u32,
) -> Mesh {
    let r = radius.max(1.0);
    let span = horizontal_span_rad.clamp(0.5, PI * 2.0);
    let cols = lon_segments.max(8);
    let rows = lat_segments.max(6);

    let vert_count = ((cols + 1) * (rows + 1)) as usize;
    let mut positions = Vec::with_capacity(vert_count);
    let mut normals = Vec::with_capacity(vert_count);
    let mut uvs = Vec::with_capacity(vert_count);

    for row in 0..=rows {
        let v = row as f32 / rows as f32; // 0 = zenith (+Y), 0.5 = horizon, 1 = nadir (-Y)
        let elev = FRAC_PI_2 - v * PI;
        let cos_e = elev.cos();
        let sin_e = elev.sin();

        for col in 0..=cols {
            let u = col as f32 / cols as f32; // 0.5 = dead ahead (-Z)
            let yaw = (u - 0.5) * span;
            let sin_y = yaw.sin();
            let cos_y = yaw.cos();

            let dir = Vec3::new(cos_e * sin_y, sin_e, -cos_e * cos_y);
            positions.push((dir * r).to_array());
            normals.push((-dir).to_array());
            uvs.push([u, v]);
        }
    }

    let stride = cols + 1;
    let mut indices = Vec::with_capacity((cols * rows * 6) as usize);
    for row in 0..rows {
        for col in 0..cols {
            let tl = row * stride + col;
            let tr = tl + 1;
            let bl = (row + 1) * stride + col;
            let br = bl + 1;
            // CCW when viewed from inside the dome looking outward from the origin.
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

/// Builds the appropriate projection mesh and world-space transform for the selected
/// [`VideoProjectionMode`], aspect ratio, and convergence distance.
pub fn build_video_projection_mesh_and_transform(
    config: &VideoProjectionConfig,
    aspect_ratio: f32,
    convergence_distance_m: f32,
) -> (Mesh, Transform) {
    let aspect = aspect_ratio.clamp(0.75, 2.8);
    let dist = convergence_distance_m.clamp(MIN_FOCAL_CONVERGENCE_M, MAX_FOCAL_CONVERGENCE_M);
    let eye = DEFAULT_WORLD_EYE_ORIGIN;

    match config.spec.projection {
        VideoProjectionMode::Flat => {
            let width = 2.15;
            let height = width / aspect;
            let mesh = build_flat_screen_mesh(width, height);
            let tf = Transform::from_xyz(eye.x, eye.y, eye.z - dist);
            (mesh, tf)
        }
        VideoProjectionMode::CurvedMonolith => {
            let arc_rad = config.curved_arc_deg.clamp(25.0, 110.0).to_radians();
            let arc_length = dist * arc_rad;
            let height = arc_length / aspect;
            let mesh = build_curved_screen_mesh(dist, arc_rad, height, 32, 4);
            let tf = Transform::from_translation(eye);
            (mesh, tf)
        }
        VideoProjectionMode::OpticalVisor => {
            let visor_dist = MIN_FOCAL_CONVERGENCE_M;
            let arc_rad = config.visor_arc_deg.clamp(40.0, 125.0).to_radians();
            let arc_length = visor_dist * arc_rad;
            let height = arc_length / aspect;
            let mesh = build_curved_screen_mesh(visor_dist, arc_rad, height, 36, 4);
            let tf = Transform::from_translation(eye);
            (mesh, tf)
        }
        VideoProjectionMode::Dome180 => {
            let mesh = build_spherical_dome_mesh(config.dome_radius_m, PI, 48, 24);
            let tf = Transform::from_translation(eye);
            (mesh, tf)
        }
        VideoProjectionMode::Dome360 => {
            let mesh = build_spherical_dome_mesh(config.dome_radius_m, PI * 2.0, 64, 32);
            let tf = Transform::from_translation(eye);
            (mesh, tf)
        }
    }
}

/// Local `-Z` offset from a projected video entity's origin to the forward center of its visible screen.
///
/// For `Flat`, the video entity itself sits at `(eye.x, eye.y, eye.z - dist)` so the local offset is `0.0`.
/// For `CurvedMonolith`, `OpticalVisor`, `Dome180`, and `Dome360`, the entity sits at `eye` while the
/// forward center of the curved/dome screen sits in front of the viewer along `-Z`.
pub fn focal_anchor_local_z_for_projection(
    config: &VideoProjectionConfig,
    convergence_distance_m: f32,
) -> f32 {
    let dist = convergence_distance_m.clamp(MIN_FOCAL_CONVERGENCE_M, MAX_FOCAL_CONVERGENCE_M);
    match config.spec.projection {
        VideoProjectionMode::Flat => 0.0,
        VideoProjectionMode::CurvedMonolith => -dist,
        VideoProjectionMode::OpticalVisor => -MIN_FOCAL_CONVERGENCE_M,
        VideoProjectionMode::Dome180 | VideoProjectionMode::Dome360 => {
            -config.dome_radius_m.max(1.0)
        }
    }
}

/// Temporally smoothed 8-zone border colors extracted from active video frames.
#[derive(Resource, Debug, Clone, Copy)]
pub struct VideoBorderColorState {
    pub target_zones: [LinearRgba; BORDER_LIGHT_ZONE_COUNT],
    pub smoothed_zones: [LinearRgba; BORDER_LIGHT_ZONE_COUNT],
    pub dominant_color: LinearRgba,
    pub active: bool,
}

impl Default for VideoBorderColorState {
    fn default() -> Self {
        let base = LinearRgba::new(0.03, 0.06, 0.10, 1.0);
        Self {
            target_zones: [base; BORDER_LIGHT_ZONE_COUNT],
            smoothed_zones: [base; BORDER_LIGHT_ZONE_COUNT],
            dominant_color: base,
            active: false,
        }
    }
}

impl VideoBorderColorState {
    pub fn set_target_palette(&mut self, palette: &VideoBorderPalette) {
        for (dst, srgb) in self.target_zones.iter_mut().zip(palette.zones_srgb.iter()) {
            *dst = Color::srgb(srgb[0], srgb[1], srgb[2]).to_linear();
        }
        self.active = true;
    }

    pub fn clear_active(&mut self) {
        let idle = LinearRgba::new(0.03, 0.06, 0.10, 1.0);
        self.target_zones = [idle; BORDER_LIGHT_ZONE_COUNT];
        self.active = false;
    }
}

/// Tag component for chamber emissive strips and accent point lights that mirror video edge colors.
#[derive(Component, Debug, Clone, Copy)]
pub struct ReactiveChamberLight {
    pub zone: BorderLightZone,
    pub point_light_intensity: f32,
    pub emissive_gain: f32,
    pub base_tint: LinearRgba,
}

impl ReactiveChamberLight {
    pub const fn new(
        zone: BorderLightZone,
        point_light_intensity: f32,
        emissive_gain: f32,
    ) -> Self {
        Self {
            zone,
            point_light_intensity,
            emissive_gain,
            base_tint: LinearRgba::new(0.04, 0.09, 0.14, 1.0),
        }
    }
}

/// Smoothly blends [`VideoBorderColorState`] and updates all [`ReactiveChamberLight`] emissive
/// strips and point lights while honoring the active [`SafetyConfig`] PSE temporal smoothing rate.
pub fn update_reactive_chamber_lights(
    time: Option<Res<Time>>,
    safety: Option<Res<SafetyConfig>>,
    lifecycle: Option<Res<LifecycleProgress>>,
    mut border_state: ResMut<VideoBorderColorState>,
    mut materials: Option<ResMut<Assets<StandardMaterial>>>,
    mut lights: Query<(
        &ReactiveChamberLight,
        Option<&mut PointLight>,
        Option<&MeshMaterial3d<StandardMaterial>>,
    )>,
) {
    let dt = time
        .map(|t| t.delta_secs())
        .unwrap_or(1.0 / 60.0)
        .clamp(1.0 / 240.0, 0.10);
    let lum = lifecycle
        .as_deref()
        .map(|l| l.luminance_scale.clamp(0.0, 1.0))
        .unwrap_or(1.0);

    // Derive temporal smoothing time constant from the active PSE safety tier so accent lights
    // never flash or strobe even when an external video cuts abruptly.
    let min_tau = safety
        .map(|s| s.pse_limiter_profile().history_blend_tau_secs * 0.45)
        .unwrap_or(0.28)
        .max(0.12);
    let alpha = (1.0 - (-dt / min_tau).exp()).clamp(0.01, 0.5);

    let mut dom = [0.0_f32; 3];
    for idx in 0..BORDER_LIGHT_ZONE_COUNT {
        let cur = border_state.smoothed_zones[idx];
        let tgt = border_state.target_zones[idx];
        let next = LinearRgba::new(
            cur.red + (tgt.red - cur.red) * alpha,
            cur.green + (tgt.green - cur.green) * alpha,
            cur.blue + (tgt.blue - cur.blue) * alpha,
            1.0,
        );
        border_state.smoothed_zones[idx] = next;
        dom[0] += next.red;
        dom[1] += next.green;
        dom[2] += next.blue;
    }
    let inv = 1.0 / BORDER_LIGHT_ZONE_COUNT as f32;
    border_state.dominant_color = LinearRgba::new(dom[0] * inv, dom[1] * inv, dom[2] * inv, 1.0);

    for (reactive, maybe_light, maybe_mat) in &mut lights {
        let sampled = if border_state.active {
            border_state.smoothed_zones[reactive.zone.index()]
        } else {
            reactive.base_tint
        };

        if let Some(mut point) = maybe_light {
            let target_color = Color::LinearRgba(LinearRgba::new(
                (sampled.red * lum).clamp(0.0, 1.0),
                (sampled.green * lum).clamp(0.0, 1.0),
                (sampled.blue * lum).clamp(0.0, 1.0),
                1.0,
            ));
            let target_intensity = reactive.point_light_intensity * lum;
            if (point.intensity - target_intensity).abs() > 1e-2 || point.color != target_color {
                point.color = target_color;
                point.intensity = target_intensity;
            }
        }

        if let (Some(mat_handle), Some(mats)) = (maybe_mat, materials.as_deref_mut()) {
            let target_emissive = LinearRgba::new(
                sampled.red * reactive.emissive_gain * lum,
                sampled.green * reactive.emissive_gain * lum,
                sampled.blue * reactive.emissive_gain * lum,
                1.0,
            );
            let changed = mats.get(&mat_handle.0).is_some_and(|cur| {
                (cur.emissive.red - target_emissive.red).abs() > 1e-4
                    || (cur.emissive.green - target_emissive.green).abs() > 1e-4
                    || (cur.emissive.blue - target_emissive.blue).abs() > 1e-4
            });
            if changed && let Some(mut mat) = mats.get_mut(&mat_handle.0) {
                mat.emissive = target_emissive;
            }
        }
    }
}

/// Spawns 8 lightweight perimeter emissive accent ribs + soft chamber point lights tied to
/// [`BorderLightZone`]s around the conditioning stage (for flat/curved/visor playback).
pub fn spawn_video_chamber_accent_lights(
    commands: &mut Commands,
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<StandardMaterial>,
    _asset_server: Option<&AssetServer>,
) -> Vec<Entity> {
    let eye = DEFAULT_WORLD_EYE_ORIGIN;
    let strip_mesh = meshes.add(Cuboid::new(0.95, 0.045, 0.045));
    let side_strip_mesh = meshes.add(Cuboid::new(0.045, 0.95, 0.045));

    // 8 perimeter positions framing the focal screen at comfortable peripheral depth.
    let placements: [(BorderLightZone, Vec3, bool, bool); BORDER_LIGHT_ZONE_COUNT] = [
        (
            BorderLightZone::TopLeft,
            Vec3::new(-1.35, eye.y + 0.95, -2.35),
            false,
            true,
        ),
        (
            BorderLightZone::TopCenter,
            Vec3::new(0.0, eye.y + 1.02, -2.40),
            false,
            false,
        ),
        (
            BorderLightZone::TopRight,
            Vec3::new(1.35, eye.y + 0.95, -2.35),
            false,
            true,
        ),
        (
            BorderLightZone::RightCenter,
            Vec3::new(1.68, eye.y, -2.15),
            true,
            true,
        ),
        (
            BorderLightZone::BottomRight,
            Vec3::new(1.35, eye.y - 0.92, -2.35),
            false,
            false,
        ),
        (
            BorderLightZone::BottomCenter,
            Vec3::new(0.0, eye.y - 0.98, -2.40),
            false,
            true,
        ),
        (
            BorderLightZone::BottomLeft,
            Vec3::new(-1.35, eye.y - 0.92, -2.35),
            false,
            false,
        ),
        (
            BorderLightZone::LeftCenter,
            Vec3::new(-1.68, eye.y, -2.15),
            true,
            true,
        ),
    ];

    let mut spawned = Vec::with_capacity(BORDER_LIGHT_ZONE_COUNT);
    for (zone, pos, is_vertical, has_point_light) in placements {
        let mat = materials.add(StandardMaterial {
            base_color: Color::srgb(0.08, 0.10, 0.13),
            emissive: LinearRgba::new(0.06, 0.12, 0.18, 1.0),
            perceptual_roughness: 0.4,
            ..Default::default()
        });
        let mesh = if is_vertical {
            side_strip_mesh.clone()
        } else {
            strip_mesh.clone()
        };

        let mut entity_cmds = commands.spawn((
            ReactiveChamberLight::new(zone, 4_200.0, 2.2),
            Mesh3d(mesh),
            MeshMaterial3d(mat),
            Transform::from_translation(pos),
        ));

        if has_point_light {
            entity_cmds.insert(PointLight {
                color: Color::srgb(0.25, 0.45, 0.65),
                intensity: 4_200.0,
                range: 9.0,
                shadow_maps_enabled: false,
                ..Default::default()
            });
        }

        spawned.push(entity_cmds.id());
    }

    spawned
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::mesh::VertexAttributeValues;
    use comply_media::VideoStereoLayout;

    fn extract_positions_and_normals(
        mesh: &Mesh,
    ) -> (Vec<Vec3>, Vec<Vec3>, Vec<[f32; 2]>, Vec<u32>) {
        let VertexAttributeValues::Float32x3(pos) =
            mesh.attribute(Mesh::ATTRIBUTE_POSITION).unwrap()
        else {
            panic!("expected Float32x3 positions");
        };
        let VertexAttributeValues::Float32x3(nrm) = mesh.attribute(Mesh::ATTRIBUTE_NORMAL).unwrap()
        else {
            panic!("expected Float32x3 normals");
        };
        let VertexAttributeValues::Float32x2(uv) = mesh.attribute(Mesh::ATTRIBUTE_UV_0).unwrap()
        else {
            panic!("expected Float32x2 uvs");
        };
        let Indices::U32(idx) = mesh.indices().unwrap() else {
            panic!("expected U32 indices");
        };
        (
            pos.iter().copied().map(Vec3::from_array).collect(),
            nrm.iter().copied().map(Vec3::from_array).collect(),
            uv.clone(),
            idx.clone(),
        )
    }

    #[test]
    fn all_projection_meshes_have_inward_normals_ccw_winding_and_valid_uvs() {
        let modes = [
            VideoProjectionMode::Flat,
            VideoProjectionMode::CurvedMonolith,
            VideoProjectionMode::OpticalVisor,
            VideoProjectionMode::Dome180,
            VideoProjectionMode::Dome360,
        ];

        for mode in modes {
            let cfg = VideoProjectionConfig {
                spec: VideoProjectionSpec {
                    projection: mode,
                    stereo: VideoStereoLayout::Mono,
                    swap_eyes: false,
                },
                ..Default::default()
            };
            let (mesh, tf) = build_video_projection_mesh_and_transform(&cfg, 16.0 / 9.0, 2.1);
            let (positions, normals, uvs, indices) = extract_positions_and_normals(&mesh);

            assert!(!positions.is_empty(), "{mode:?} has no vertices");
            assert_eq!(indices.len() % 3, 0);

            for uv in &uvs {
                assert!(
                    (0.0..=1.0).contains(&uv[0]) && (0.0..=1.0).contains(&uv[1]),
                    "{mode:?} UV out of [0,1]: {uv:?}"
                );
            }

            // Transform vertices into world space relative to viewer eye origin and verify
            // every non-degenerate triangle faces INWARD toward the eye origin.
            let eye = DEFAULT_WORLD_EYE_ORIGIN;
            let mut checked_tris = 0usize;
            for tri in indices.chunks_exact(3) {
                let p0 = tf.transform_point(positions[tri[0] as usize]) - eye;
                let p1 = tf.transform_point(positions[tri[1] as usize]) - eye;
                let p2 = tf.transform_point(positions[tri[2] as usize]) - eye;
                let face_n = (p1 - p0).cross(p2 - p0);
                if face_n.length_squared() < 1e-10 {
                    // Polar degenerate cap triangle on spherical domes
                    continue;
                }
                let center = (p0 + p1 + p2) / 3.0;
                let inward_dot = face_n.dot(-center);
                assert!(
                    inward_dot > 0.0,
                    "{mode:?} triangle faces outward (dot={inward_dot}, center={center:?}, face_n={face_n:?})"
                );
                checked_tris += 1;
            }
            assert!(
                checked_tris > 0,
                "{mode:?} had zero non-degenerate triangles"
            );

            // Verify vertex normals also point inward toward eye origin.
            for (pos, nrm) in positions.iter().zip(normals.iter()) {
                let rel = tf.transform_point(*pos) - eye;
                let dot = nrm.dot(-rel.normalize());
                assert!(
                    dot > 0.5,
                    "{mode:?} vertex normal does not face inward (dot={dot}, rel={rel:?}, nrm={nrm:?})"
                );
            }
        }
    }

    #[test]
    fn reactive_chamber_lights_smoothly_mirror_video_border_colors() {
        let mut app = bevy::app::App::new();
        app.insert_resource(bevy::time::TimeUpdateStrategy::ManualDuration(
            std::time::Duration::from_millis(33),
        ))
        .add_plugins(bevy::time::TimePlugin)
        .init_resource::<SafetyConfig>()
        .init_resource::<VideoBorderColorState>()
        .init_resource::<Assets<StandardMaterial>>()
        .add_systems(bevy::app::Update, update_reactive_chamber_lights);

        // Spawn two reactive chamber lights (LeftCenter & RightCenter).
        let (left_entity, right_entity, left_mat, right_mat) = {
            let world = app.world_mut();
            let mut mats = world.remove_resource::<Assets<StandardMaterial>>().unwrap();
            let lm = mats.add(StandardMaterial::default());
            let rm = mats.add(StandardMaterial::default());
            world.insert_resource(mats);

            let le = world
                .spawn((
                    ReactiveChamberLight::new(BorderLightZone::LeftCenter, 4_000.0, 2.0),
                    PointLight::default(),
                    MeshMaterial3d(lm.clone()),
                ))
                .id();
            let re = world
                .spawn((
                    ReactiveChamberLight::new(BorderLightZone::RightCenter, 4_000.0, 2.0),
                    PointLight::default(),
                    MeshMaterial3d(rm.clone()),
                ))
                .id();
            (le, re, lm, rm)
        };

        // Feed a border palette with Red on LeftCenter and Cyan on RightCenter.
        let mut palette = VideoBorderPalette::default();
        palette.zones_srgb[BorderLightZone::LeftCenter.index()] = [1.0, 0.0, 0.0];
        palette.zones_srgb[BorderLightZone::RightCenter.index()] = [0.0, 1.0, 1.0];
        app.world_mut()
            .resource_mut::<VideoBorderColorState>()
            .set_target_palette(&palette);

        // Advance ~1.5 seconds smoothly (45 frames @ 33ms) so PSE-safe EMA settles cleanly.
        for _ in 0..45 {
            app.update();
        }

        let left_light = app.world().get::<PointLight>(left_entity).unwrap();
        let right_light = app.world().get::<PointLight>(right_entity).unwrap();
        let ll = left_light.color.to_linear();
        let rl = right_light.color.to_linear();
        assert!(
            ll.red > 0.7 && ll.blue < 0.15,
            "left chamber light should shift to red, got {ll:?}"
        );
        assert!(
            rl.green > 0.7 && rl.blue > 0.7 && rl.red < 0.15,
            "right chamber light should shift to cyan, got {rl:?}"
        );

        let mats = app.world().resource::<Assets<StandardMaterial>>();
        let lm_emissive = mats.get(&left_mat).unwrap().emissive;
        let rm_emissive = mats.get(&right_mat).unwrap().emissive;
        assert!(lm_emissive.red > 1.2 && lm_emissive.blue < 0.3);
        assert!(rm_emissive.green > 1.2 && rm_emissive.blue > 1.2);
    }

    #[test]
    fn focal_anchor_for_every_projection_sits_forward_of_eye_origin() {
        for mode in [
            VideoProjectionMode::Flat,
            VideoProjectionMode::CurvedMonolith,
            VideoProjectionMode::OpticalVisor,
            VideoProjectionMode::Dome180,
            VideoProjectionMode::Dome360,
        ] {
            let mut cfg = VideoProjectionConfig::default();
            cfg.spec.projection = mode;
            let (_mesh, root_tf) = build_video_projection_mesh_and_transform(&cfg, 16.0 / 9.0, 2.1);
            let local_z = focal_anchor_local_z_for_projection(&cfg, 2.1);
            let world_anchor = root_tf.translation + Vec3::new(0.0, 0.0, local_z);
            assert!(
                world_anchor.z < DEFAULT_WORLD_EYE_ORIGIN.z - 1.0,
                "{mode:?} focal anchor must sit strictly in front of eye origin along -Z (got {world_anchor:?})"
            );
            assert!((world_anchor.x - DEFAULT_WORLD_EYE_ORIGIN.x).abs() < 1e-4);
            assert!((world_anchor.y - DEFAULT_WORLD_EYE_ORIGIN.y).abs() < 1e-4);
        }
    }
}
