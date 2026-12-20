use bevy::app::{App, Plugin, Update};
use bevy::asset::{Asset, AssetId, Assets, Handle, RenderAssetUsages};
use bevy::camera::visibility::{RenderLayers, Visibility};
use bevy::ecs::component::Component;
use bevy::ecs::entity::Entity;
use bevy::ecs::hierarchy::ChildOf;
use bevy::ecs::query::{With, Without};
use bevy::ecs::resource::Resource;
use bevy::ecs::schedule::IntoScheduleConfigs;
#[cfg(target_arch = "wasm32")]
use bevy::ecs::system::Local;
use bevy::ecs::system::{Commands, Query, Res, ResMut};
use bevy::image::{Image, ImageAddressMode, ImageFilterMode, ImageSampler, ImageSamplerDescriptor};
use bevy::math::Vec4;
use bevy::mesh::{Mesh, Mesh3d};
use bevy::pbr::{Material, MaterialPlugin, MeshMaterial3d};
use bevy::reflect::TypePath;
#[cfg(target_arch = "wasm32")]
use bevy::render::extract_resource::{ExtractResource, ExtractResourcePlugin};
#[cfg(target_arch = "wasm32")]
use bevy::render::render_asset::RenderAssets;
use bevy::render::render_resource::{
    AsBindGroup, Extent3d, ShaderType, TextureDimension, TextureFormat, TextureUsages,
};
#[cfg(target_arch = "wasm32")]
use bevy::render::render_resource::{Origin3d, TextureAspect};
#[cfg(target_arch = "wasm32")]
use bevy::render::renderer::RenderQueue;
#[cfg(target_arch = "wasm32")]
use bevy::render::texture::GpuImage;
#[cfg(target_arch = "wasm32")]
use bevy::render::{Render, RenderApp, RenderSystems};
use bevy::shader::ShaderRef;
use bevy::transform::components::Transform;
use comply_director::LifecycleProgress;
use comply_media::{
    MediaClock, Nv12Frame, PlaybackState, VideoColorRange, VideoFrameChannel, VideoProjectionSpec,
    VideoSyncPop, WebVideoFrameState, sample_nv12_border_palette, sample_rgba_border_palette,
};
use comply_safety::ComplySet;
use comply_xr::{FocalAnchor, RENDER_LAYER_LEFT_EYE, RENDER_LAYER_RIGHT_EYE, RENDER_LAYER_WORLD};
use tracing::{debug, info};

use crate::video_projection::{
    VideoBorderColorState, VideoProjectionConfig, build_video_projection_mesh_and_transform,
    focal_anchor_local_z_for_projection, update_reactive_chamber_lights,
};
use crate::visualizer::VisualizerConfig;

/// Embedded source of `assets/shaders/yuv_video.wgsl` for unit/GPU verification.
pub const YUV_VIDEO_WGSL: &str = include_str!("../../../assets/shaders/yuv_video.wgsl");

/// GPU uniform layout matching `assets/shaders/yuv_video.wgsl`.
#[derive(Debug, Clone, Copy, ShaderType, PartialEq)]
pub struct YuvVideoUniform {
    /// `xy = additional UV offset`, `zw = additional UV scale` (defaults to `(0, 0, 1, 1)`).
    pub uv_rect: Vec4,
    /// `x = color_range (0.0 Limited BT.709, 1.0 Full BT.709)`
    /// `y = has_frame (0.0 idle dark slate, 1.0 active frame)`
    /// `z = output_linear (1.0 sRGB->linear for Bevy PBR, 0.0 raw sRGB)`
    /// `w = brightness_scale (default 1.0)`
    pub params: Vec4,
    /// `x = stereo_layout (0.0 Mono, 1.0 SBS, 2.0 TB)`
    /// `y = eye_index (0.0 Left, 1.0 Right)`
    /// `z = swap_eyes (0.0 Normal, 1.0 Swapped)`
    /// `w = rgba_mode (0.0 NV12 planes, 1.0 Web RGBA external image)`
    pub stereo_params: Vec4,
}

impl Default for YuvVideoUniform {
    fn default() -> Self {
        Self::for_eye(VideoProjectionSpec::default(), 0)
    }
}

impl YuvVideoUniform {
    pub fn for_eye(spec: VideoProjectionSpec, eye_index: u8) -> Self {
        Self {
            uv_rect: Vec4::new(0.0, 0.0, 1.0, 1.0),
            params: Vec4::new(
                VideoColorRange::LimitedBt709.as_shader_flag(),
                0.0,
                1.0,
                1.0,
            ),
            stereo_params: Vec4::new(
                spec.stereo.as_shader_flag(),
                if eye_index == 0 { 0.0 } else { 1.0 },
                if spec.swap_eyes { 1.0 } else { 0.0 },
                0.0,
            ),
        }
    }

    pub fn apply_stereo(&mut self, spec: VideoProjectionSpec, eye_index: u8) {
        self.stereo_params.x = spec.stereo.as_shader_flag();
        self.stereo_params.y = if eye_index == 0 { 0.0 } else { 1.0 };
        self.stereo_params.z = if spec.swap_eyes { 1.0 } else { 0.0 };
    }
}

/// Custom Bevy PBR material performing GPU-side BT.709 `NV12 -> RGB` conversion with stereo UV routing.
#[derive(Asset, TypePath, AsBindGroup, Debug, Clone)]
pub struct YuvVideoMaterial {
    #[uniform(0)]
    pub uniform: YuvVideoUniform,
    #[texture(1)]
    #[sampler(2)]
    pub y_texture: Handle<Image>,
    #[texture(3)]
    #[sampler(4)]
    pub uv_texture: Handle<Image>,
}

impl Material for YuvVideoMaterial {
    fn fragment_shader() -> ShaderRef {
        ShaderRef::Path("shaders/yuv_video.wgsl".into())
    }
}

/// Pair of GPU textures representing one NV12 video frame (`Y = R8Unorm`, `UV = Rg8Unorm`).
#[derive(Debug, Clone)]
pub struct Nv12PlanePair {
    pub y_handle: Handle<Image>,
    pub uv_handle: Handle<Image>,
    pub width: u32,
    pub height: u32,
}

/// Double-buffered GPU texture ping-pong state for tear-free NV12 frame uploads across both VR eyes,
/// plus optional direct `Rgba8Unorm` GPU texture handle for browser `HtmlVideoElement` frames (`FEAT-49`).
#[derive(Component, Debug, Clone)]
pub struct DoubleBufferedNv12Surface {
    pub slots: [Nv12PlanePair; 2],
    pub active_slot: usize,
    /// Primary / Left-eye material handle.
    pub material: Handle<YuvVideoMaterial>,
    /// Secondary Right-eye material handle sharing the exact same texture planes.
    pub right_eye_material: Option<Handle<YuvVideoMaterial>>,
    /// Shared projection mesh handle (rebuilt cleanly if aspect ratio or projection mode changes).
    pub mesh_handle: Handle<Mesh>,
    pub applied_spec: VideoProjectionSpec,
    pub applied_aspect: f32,
    pub last_pts_secs: f64,
    pub uploaded_frames: u64,
    pub dropped_frames: u64,
    pub web_rgba_image: Option<Handle<Image>>,
    pub web_rgba_size: (u32, u32),
    pub last_border_seq: u64,
}

/// Request extracted to Bevy's `RenderApp` so `HtmlVideoElement` copies directly into the GPU texture.
#[cfg_attr(target_arch = "wasm32", derive(ExtractResource))]
#[derive(Resource, Debug, Clone, Default)]
pub struct WebVideoGpuUploadRequest {
    pub target_image_id: Option<AssetId<Image>>,
    pub width: u32,
    pub height: u32,
    pub frame_counter: u64,
}

impl DoubleBufferedNv12Surface {
    pub fn active_pair(&self) -> &Nv12PlanePair {
        &self.slots[self.active_slot]
    }
}

/// Marker component for the primary conditioning focal video screen (Mono or Left Eye).
#[derive(Component, Debug, Clone, Copy)]
pub struct FocalVideoSurface;

/// Marker component for the stereoscopic right-eye child mesh (visible only in SBS/TB modes).
#[derive(Component, Debug, Clone, Copy)]
pub struct RightEyeVideoSurface;

/// Child entity carrying [`FocalAnchor`] at the forward center of the active video screen
/// (so curved and dome projections centered on eye origin still report `~0°` gaze deviation
/// when looking forward in OpenXR VR).
#[derive(Component, Debug, Clone, Copy)]
pub struct FocalVideoAnchor;

/// Creates an `Image` configured for linear-sampled 2D video plane uploads (`R8Unorm` or `Rg8Unorm`).
fn create_plane_image(width: u32, height: u32, format: TextureFormat, fill: Vec<u8>) -> Image {
    let mut img = Image::new(
        Extent3d {
            width: width.max(1),
            height: height.max(1),
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        fill,
        format,
        RenderAssetUsages::MAIN_WORLD | RenderAssetUsages::RENDER_WORLD,
    );
    img.sampler = ImageSampler::Descriptor(ImageSamplerDescriptor {
        mag_filter: ImageFilterMode::Linear,
        min_filter: ImageFilterMode::Linear,
        mipmap_filter: ImageFilterMode::Linear,
        address_mode_u: ImageAddressMode::ClampToEdge,
        address_mode_v: ImageAddressMode::ClampToEdge,
        address_mode_w: ImageAddressMode::ClampToEdge,
        ..Default::default()
    });
    img
}

/// Allocates a paired `Y` (`R8Unorm`) + `UV` (`Rg8Unorm`) `Assets<Image>` slot initialized to BT.709 black.
pub fn create_nv12_plane_pair(
    images: &mut Assets<Image>,
    width: u32,
    height: u32,
) -> Nv12PlanePair {
    let w = (width & !1).max(2);
    let h = (height & !1).max(2);
    let uv_w = (w / 2).max(1);
    let uv_h = (h / 2).max(1);

    let y_img = create_plane_image(w, h, TextureFormat::R8Unorm, vec![16u8; (w * h) as usize]);
    let uv_img = create_plane_image(
        uv_w,
        uv_h,
        TextureFormat::Rg8Unorm,
        vec![128u8; (uv_w * uv_h * 2) as usize],
    );

    Nv12PlanePair {
        y_handle: images.add(y_img),
        uv_handle: images.add(uv_img),
        width: w,
        height: h,
    }
}

/// Copies a tightly packed plane into an existing `Image`, reusing its backing allocation when
/// dimensions match to keep per-frame heap allocations at zero during playback.
fn write_plane_bytes(image: &mut Image, width: u32, height: u32, bytes: &[u8]) {
    let target_size = Extent3d {
        width: width.max(1),
        height: height.max(1),
        depth_or_array_layers: 1,
    };

    if image.texture_descriptor.size != target_size {
        image.texture_descriptor.size = target_size;
    }

    match image.data.as_mut() {
        Some(buf) if buf.len() == bytes.len() => {
            buf.copy_from_slice(bytes);
        }
        Some(buf) => {
            buf.clear();
            buf.extend_from_slice(bytes);
        }
        None => {
            image.data = Some(bytes.to_vec());
        }
    }
}

/// Uploads an [`Nv12Frame`] into the inactive back-buffer texture pair of `surface`, then flips
/// `active_slot` and updates both Left and Right eye [`YuvVideoMaterial`] handles & uniforms.
pub fn upload_nv12_frame_to_back_buffer(
    surface: &mut DoubleBufferedNv12Surface,
    frame: &Nv12Frame,
    images: &mut Assets<Image>,
    materials: &mut Assets<YuvVideoMaterial>,
) -> bool {
    let back_slot = 1 - surface.active_slot;
    let uv_w = (frame.width / 2).max(1);
    let uv_h = (frame.height / 2).max(1);

    let (y_handle, uv_handle) = {
        let pair = &mut surface.slots[back_slot];
        pair.width = frame.width;
        pair.height = frame.height;
        (pair.y_handle.clone(), pair.uv_handle.clone())
    };

    {
        let Some(mut y_img) = images.get_mut(&y_handle) else {
            return false;
        };
        write_plane_bytes(&mut y_img, frame.width, frame.height, &frame.y_plane);
    }

    {
        let Some(mut uv_img) = images.get_mut(&uv_handle) else {
            return false;
        };
        write_plane_bytes(&mut uv_img, uv_w, uv_h, &frame.uv_plane);
    }

    surface.active_slot = back_slot;
    surface.last_pts_secs = frame.pts_secs;
    surface.uploaded_frames += 1;

    if let Some(mat) = materials.get_mut(&surface.material) {
        let mut mat_guard = mat;
        mat_guard.y_texture = y_handle.clone();
        mat_guard.uv_texture = uv_handle.clone();
        mat_guard.uniform.params.x = frame.color_range.as_shader_flag();
        mat_guard.uniform.params.y = 1.0;
        mat_guard.uniform.stereo_params.w = 0.0;
    }

    if let Some(right_handle) = surface.right_eye_material.as_ref()
        && let Some(mut right_mat) = materials.get_mut(right_handle)
    {
        right_mat.y_texture = y_handle;
        right_mat.uv_texture = uv_handle;
        right_mat.uniform.params.x = frame.color_range.as_shader_flag();
        right_mat.uniform.params.y = 1.0;
        right_mat.uniform.stereo_params.w = 0.0;
    }

    true
}

/// Spawns a focal video projection surface (Flat, Curved Monolith, Close Optical Visor,
/// 180° VR Hemisphere, or 360° Equirectangular Dome) backed by double-buffered NV12 planes
/// and stereoscopic Left/Right eye `RenderLayers`.
pub fn spawn_focal_video_surface(
    commands: &mut Commands,
    meshes: &mut Assets<Mesh>,
    images: &mut Assets<Image>,
    materials: &mut Assets<YuvVideoMaterial>,
    visualizer_config: &VisualizerConfig,
    projection_config: &VideoProjectionConfig,
) -> Entity {
    let default_aspect = 16.0 / 9.0;
    let (mesh, transform) = build_video_projection_mesh_and_transform(
        projection_config,
        default_aspect,
        visualizer_config.focal_distance_m,
    );
    let mesh_handle = meshes.add(mesh);

    let slot0 = create_nv12_plane_pair(images, 2, 2);
    let slot1 = create_nv12_plane_pair(images, 2, 2);

    let left_material = materials.add(YuvVideoMaterial {
        uniform: YuvVideoUniform::for_eye(projection_config.spec, 0),
        y_texture: slot0.y_handle.clone(),
        uv_texture: slot0.uv_handle.clone(),
    });
    let right_material = materials.add(YuvVideoMaterial {
        uniform: YuvVideoUniform::for_eye(projection_config.spec, 1),
        y_texture: slot0.y_handle.clone(),
        uv_texture: slot0.uv_handle.clone(),
    });

    let is_stereo = projection_config.spec.stereo.is_stereo();
    let primary_layers = if is_stereo {
        RenderLayers::layer(RENDER_LAYER_LEFT_EYE)
    } else {
        RenderLayers::layer(RENDER_LAYER_WORLD)
    };

    let primary = commands
        .spawn((
            FocalVideoSurface,
            DoubleBufferedNv12Surface {
                slots: [slot0, slot1],
                active_slot: 0,
                material: left_material.clone(),
                right_eye_material: Some(right_material.clone()),
                mesh_handle: mesh_handle.clone(),
                applied_spec: projection_config.spec,
                applied_aspect: default_aspect,
                last_pts_secs: 0.0,
                uploaded_frames: 0,
                dropped_frames: 0,
                web_rgba_image: None,
                web_rgba_size: (0, 0),
                last_border_seq: 0,
            },
            Mesh3d(mesh_handle.clone()),
            MeshMaterial3d(left_material),
            primary_layers,
            transform,
        ))
        .id();

    let anchor_local_z =
        focal_anchor_local_z_for_projection(projection_config, visualizer_config.focal_distance_m);
    commands.spawn((
        FocalVideoAnchor,
        FocalAnchor {
            priority: 10,
            active: true,
        },
        ChildOf(primary),
        Transform::from_xyz(0.0, 0.0, anchor_local_z),
        Visibility::default(),
    ));

    // Child right-eye mesh shares the exact same projection geometry & transform, rendered only
    // by OpenXR `XrCamera(1)` (`RENDER_LAYER_RIGHT_EYE`) whenever stereo SBS/TB is active.
    commands.spawn((
        RightEyeVideoSurface,
        ChildOf(primary),
        Mesh3d(mesh_handle),
        MeshMaterial3d(right_material),
        RenderLayers::layer(RENDER_LAYER_RIGHT_EYE),
        if is_stereo {
            Visibility::Inherited
        } else {
            Visibility::Hidden
        },
        Transform::IDENTITY,
    ));

    primary
}

/// Polls [`VideoFrameChannel`] against [`MediaClock`] in `ComplySet::MediaSync`, uploads the
/// due NV12 frame into every active [`DoubleBufferedNv12Surface`], updates display aspect ratio
/// if needed, and feeds 8-zone border colors into [`VideoBorderColorState`].
#[allow(clippy::too_many_arguments)]
pub fn sync_video_frames_to_gpu(
    media_clock: Option<Res<MediaClock>>,
    video_channel: Option<Res<VideoFrameChannel>>,
    projection_config: Option<Res<VideoProjectionConfig>>,
    visualizer_config: Option<Res<VisualizerConfig>>,
    lifecycle: Option<Res<LifecycleProgress>>,
    mut border_colors: Option<ResMut<VideoBorderColorState>>,
    mut meshes: Option<ResMut<Assets<Mesh>>>,
    mut images: Option<ResMut<Assets<Image>>>,
    mut materials: Option<ResMut<Assets<YuvVideoMaterial>>>,
    mut surfaces: Query<(&mut DoubleBufferedNv12Surface, &mut Transform)>,
) {
    let (Some(clock), Some(channel), Some(images), Some(materials)) = (
        media_clock,
        video_channel,
        images.as_deref_mut(),
        materials.as_deref_mut(),
    ) else {
        return;
    };

    if surfaces.is_empty() {
        return;
    }

    let lum = lifecycle
        .as_deref()
        .map(|l| l.luminance_scale.clamp(0.0, 1.0))
        .unwrap_or(1.0);

    // Apply lifecycle dimming (e.g., SleepFadeOut -> OLED black) only when luminance changed
    // so steady/paused frames emit zero redundant AssetEvent::Modified GPU re-uploads.
    for (surface, _) in &surfaces {
        if materials
            .get(&surface.material)
            .is_some_and(|m| (m.uniform.params.w - lum).abs() > 1e-4)
            && let Some(mut mat) = materials.get_mut(&surface.material)
        {
            mat.uniform.params.w = lum;
        }
        if let Some(right_handle) = surface.right_eye_material.as_ref()
            && materials
                .get(right_handle)
                .is_some_and(|m| (m.uniform.params.w - lum).abs() > 1e-4)
            && let Some(mut mat) = materials.get_mut(right_handle)
        {
            mat.uniform.params.w = lum;
        }
    }

    let state = clock.state();
    if state == PlaybackState::Stopped {
        for (surface, _) in &surfaces {
            if materials
                .get(&surface.material)
                .is_some_and(|m| m.uniform.params.y != 0.0)
                && let Some(mut mat) = materials.get_mut(&surface.material)
            {
                mat.uniform.params.y = 0.0;
            }
            if let Some(right_handle) = surface.right_eye_material.as_ref()
                && materials
                    .get(right_handle)
                    .is_some_and(|m| m.uniform.params.y != 0.0)
                && let Some(mut mat) = materials.get_mut(right_handle)
            {
                mat.uniform.params.y = 0.0;
            }
        }
        if let Some(border) = border_colors.as_deref()
            && border.active
            && let Some(border_mut) = border_colors.as_deref_mut()
        {
            border_mut.clear_active();
        }
        return;
    }

    let needs_initial_frame = surfaces.iter().any(|(s, _)| s.uploaded_frames == 0);
    if !matches!(state, PlaybackState::Playing | PlaybackState::Loading)
        && !(state == PlaybackState::Paused && needs_initial_frame)
    {
        return;
    }

    let pts = clock.position_secs();
    let generation = clock.generation();

    match channel.queue.pop_for_pts(pts, generation) {
        VideoSyncPop::Present {
            frame,
            dropped_frames,
        } => {
            let active_proj = projection_config.as_deref().copied().unwrap_or_default();
            let convergence_m = visualizer_config
                .as_deref()
                .map(|c| c.focal_distance_m)
                .unwrap_or(2.1);

            // Sample lightweight 8-zone border colors for surrounding ReactiveChamberLights.
            if let Some(border) = border_colors.as_deref_mut() {
                let palette = sample_nv12_border_palette(&frame, active_proj.spec.stereo);
                border.set_target_palette(&palette);
            }

            let target_aspect = active_proj
                .spec
                .display_aspect_ratio(frame.width, frame.height);

            for (mut surface, mut transform) in &mut surfaces {
                surface.dropped_frames += dropped_frames as u64;
                upload_nv12_frame_to_back_buffer(&mut surface, &frame, images, materials);

                // Rebuild non-dome screen mesh once if source aspect ratio changed.
                if !active_proj.spec.projection.is_dome()
                    && (surface.applied_aspect - target_aspect).abs() > 0.015
                    && let Some(mesh_assets) = meshes.as_deref_mut()
                    && let Some(mut mesh) = mesh_assets.get_mut(&surface.mesh_handle)
                {
                    let (new_mesh, new_tf) = build_video_projection_mesh_and_transform(
                        &active_proj,
                        target_aspect,
                        convergence_m,
                    );
                    *mesh = new_mesh;
                    *transform = new_tf;
                    surface.applied_aspect = target_aspect;
                }
            }

            if dropped_frames > 0 {
                debug!(
                    target: "comply::visuals::video",
                    pts = frame.pts_secs,
                    clock_pts = pts,
                    dropped_frames,
                    "Video frame catchup dropped stale frames"
                );
            }
        }
        VideoSyncPop::WaitForPts | VideoSyncPop::Empty => {}
    }
}

/// Applies runtime changes to [`VideoProjectionConfig`] (e.g., manual projection or stereo toggle)
/// onto any active video surface, updating its geometry, `RenderLayers`, and stereo uniforms live.
#[allow(clippy::too_many_arguments)]
pub fn sync_video_projection_overrides(
    projection_config: Option<Res<VideoProjectionConfig>>,
    visualizer_config: Option<Res<VisualizerConfig>>,
    mut meshes: Option<ResMut<Assets<Mesh>>>,
    mut materials: Option<ResMut<Assets<YuvVideoMaterial>>>,
    mut primary_surfaces: Query<
        (
            &mut DoubleBufferedNv12Surface,
            &mut Transform,
            &mut RenderLayers,
        ),
        (Without<RightEyeVideoSurface>, Without<FocalVideoAnchor>),
    >,
    mut right_eyes: Query<&mut Visibility, With<RightEyeVideoSurface>>,
    mut video_anchors: Query<&mut Transform, With<FocalVideoAnchor>>,
) {
    let Some(proj) = projection_config else {
        return;
    };
    let convergence_m = visualizer_config
        .as_deref()
        .map(|c| c.focal_distance_m)
        .unwrap_or(2.1);

    for (mut surface, mut transform, mut layers) in &mut primary_surfaces {
        if surface.applied_spec == proj.spec {
            continue;
        }

        if surface.applied_spec.projection != proj.spec.projection
            && let Some(mesh_assets) = meshes.as_deref_mut()
            && let Some(mut mesh) = mesh_assets.get_mut(&surface.mesh_handle)
        {
            let (new_mesh, new_tf) = build_video_projection_mesh_and_transform(
                &proj,
                surface.applied_aspect,
                convergence_m,
            );
            *mesh = new_mesh;
            *transform = new_tf;
            let anchor_z = focal_anchor_local_z_for_projection(&proj, convergence_m);
            for mut anchor_tf in &mut video_anchors {
                anchor_tf.translation.z = anchor_z;
            }
        }

        let is_stereo = proj.spec.stereo.is_stereo();
        *layers = if is_stereo {
            RenderLayers::layer(RENDER_LAYER_LEFT_EYE)
        } else {
            RenderLayers::layer(RENDER_LAYER_WORLD)
        };

        for mut vis in &mut right_eyes {
            *vis = if is_stereo {
                Visibility::Inherited
            } else {
                Visibility::Hidden
            };
        }

        if let Some(mats) = materials.as_deref_mut() {
            if let Some(mut left_mat) = mats.get_mut(&surface.material) {
                left_mat.uniform.apply_stereo(proj.spec, 0);
            }
            if let Some(right_handle) = surface.right_eye_material.as_ref()
                && let Some(mut right_mat) = mats.get_mut(right_handle)
            {
                right_mat.uniform.apply_stereo(proj.spec, 1);
            }
        }

        surface.applied_spec = proj.spec;
        info!(
            target: "comply::visuals::video",
            projection = proj.spec.projection.label(),
            stereo = proj.spec.stereo.label(),
            swap_eyes = proj.spec.swap_eyes,
            "Updated active video projection & stereo layout"
        );
    }
}

/// Creates an uninitialized linear `Rgba8Unorm` GPU texture compatible with
/// WebGPU/WebGL2 `copy_external_image_to_texture` (`COPY_DST | RENDER_ATTACHMENT | TEXTURE_BINDING`).
pub fn create_web_video_rgba_image(width: u32, height: u32) -> Image {
    let mut img = Image::new_uninit(
        Extent3d {
            width: width.max(2),
            height: height.max(2),
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        TextureFormat::Rgba8Unorm,
        RenderAssetUsages::MAIN_WORLD | RenderAssetUsages::RENDER_WORLD,
    );
    img.texture_descriptor.usage =
        TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_DST | TextureUsages::RENDER_ATTACHMENT;
    img.sampler = ImageSampler::Descriptor(ImageSamplerDescriptor {
        mag_filter: ImageFilterMode::Linear,
        min_filter: ImageFilterMode::Linear,
        mipmap_filter: ImageFilterMode::Linear,
        address_mode_u: ImageAddressMode::ClampToEdge,
        address_mode_v: ImageAddressMode::ClampToEdge,
        address_mode_w: ImageAddressMode::ClampToEdge,
        ..Default::default()
    });
    img
}

/// Synchronizes browser `HtmlVideoElement` dimensions, `Rgba8Unorm` texture handle, aspect ratio,
/// and 8-zone `16x16` offscreen canvas border colors into active focal video surfaces (`FEAT-49`).
#[allow(clippy::too_many_arguments)]
pub fn sync_web_video_frames_to_gpu(
    web_video: Option<Res<WebVideoFrameState>>,
    media_clock: Option<Res<MediaClock>>,
    projection_config: Option<Res<VideoProjectionConfig>>,
    visualizer_config: Option<Res<VisualizerConfig>>,
    mut upload_req: ResMut<WebVideoGpuUploadRequest>,
    mut border_colors: Option<ResMut<VideoBorderColorState>>,
    mut meshes: Option<ResMut<Assets<Mesh>>>,
    mut images: Option<ResMut<Assets<Image>>>,
    mut materials: Option<ResMut<Assets<YuvVideoMaterial>>>,
    mut surfaces: Query<(&mut DoubleBufferedNv12Surface, &mut Transform)>,
) {
    let Some(web_state) = web_video else {
        return;
    };
    let stopped = media_clock
        .as_deref()
        .is_some_and(|c| c.state() == PlaybackState::Stopped);
    if !web_state.active || stopped || surfaces.is_empty() {
        upload_req.target_image_id = None;
        upload_req.frame_counter = 0;
        return;
    }

    let (Some(images), Some(materials)) = (images.as_deref_mut(), materials.as_deref_mut()) else {
        return;
    };

    if web_state.width < 2 || web_state.height < 2 {
        return;
    }

    let active_proj = projection_config.as_deref().copied().unwrap_or_default();
    let convergence_m = visualizer_config
        .as_deref()
        .map(|c| c.focal_distance_m)
        .unwrap_or(2.1);
    let target_aspect = active_proj
        .spec
        .display_aspect_ratio(web_state.width, web_state.height);

    for (mut surface, mut transform) in &mut surfaces {
        let handle = match surface.web_rgba_image.clone() {
            Some(existing) if surface.web_rgba_size == (web_state.width, web_state.height) => {
                existing
            }
            Some(existing) => {
                if let Some(mut img) = images.get_mut(&existing) {
                    img.texture_descriptor.size = Extent3d {
                        width: web_state.width,
                        height: web_state.height,
                        depth_or_array_layers: 1,
                    };
                }
                surface.web_rgba_size = (web_state.width, web_state.height);
                existing
            }
            None => {
                let h = images.add(create_web_video_rgba_image(
                    web_state.width,
                    web_state.height,
                ));
                surface.web_rgba_image = Some(h.clone());
                surface.web_rgba_size = (web_state.width, web_state.height);
                h
            }
        };

        if let Some(mut mat) = materials.get_mut(&surface.material)
            && (mat.y_texture != handle
                || mat.uniform.stereo_params.w < 0.5
                || mat.uniform.params.y < 0.5)
        {
            mat.y_texture = handle.clone();
            mat.uniform.stereo_params.w = 1.0;
            mat.uniform.params.y = 1.0;
        }
        if let Some(right_handle) = surface.right_eye_material.as_ref()
            && let Some(mut right_mat) = materials.get_mut(right_handle)
            && (right_mat.y_texture != handle
                || right_mat.uniform.stereo_params.w < 0.5
                || right_mat.uniform.params.y < 0.5)
        {
            right_mat.y_texture = handle.clone();
            right_mat.uniform.stereo_params.w = 1.0;
            right_mat.uniform.params.y = 1.0;
        }

        if !active_proj.spec.projection.is_dome()
            && (surface.applied_aspect - target_aspect).abs() > 0.015
            && let Some(mesh_assets) = meshes.as_deref_mut()
            && let Some(mut mesh) = mesh_assets.get_mut(&surface.mesh_handle)
        {
            let (new_mesh, new_tf) = build_video_projection_mesh_and_transform(
                &active_proj,
                target_aspect,
                convergence_m,
            );
            *mesh = new_mesh;
            *transform = new_tf;
            surface.applied_aspect = target_aspect;
        }

        upload_req.target_image_id = Some(handle.id());
        upload_req.width = web_state.width;
        upload_req.height = web_state.height;
        upload_req.frame_counter = web_state.frame_counter;

        if web_state.border_seq != surface.last_border_seq
            && let Some(rgba) = web_state.border_rgba_16x16.as_deref()
        {
            if let Some(border) = border_colors.as_deref_mut() {
                let palette = sample_rgba_border_palette(rgba, 16, 16, active_proj.spec.stereo);
                border.set_target_palette(&palette);
            }
            surface.last_border_seq = web_state.border_seq;
        }
    }
}

#[cfg(target_arch = "wasm32")]
fn upload_web_video_frame_to_gpu_texture(
    req: Res<WebVideoGpuUploadRequest>,
    gpu_images: Res<RenderAssets<GpuImage>>,
    render_queue: Res<RenderQueue>,
    mut last_uploaded_frame: Local<u64>,
) {
    if req.frame_counter == 0 || req.frame_counter == *last_uploaded_frame {
        return;
    }
    let Some(img_id) = req.target_image_id else {
        return;
    };
    let Some(gpu_image) = gpu_images.get(img_id) else {
        return;
    };
    if gpu_image.texture_descriptor.size.width != req.width
        || gpu_image.texture_descriptor.size.height != req.height
    {
        return;
    }
    let Some(video) = comply_media::web_video::current_web_video_element() else {
        return;
    };
    if video.ready_state() < 2
        || video.video_width() != req.width
        || video.video_height() != req.height
    {
        return;
    }

    render_queue.0.copy_external_image_to_texture(
        &wgpu::CopyExternalImageSourceInfo {
            source: wgpu::ExternalImageSource::HTMLVideoElement(video),
            origin: wgpu::Origin2d::ZERO,
            flip_y: false,
        },
        wgpu::CopyExternalImageDestInfo {
            texture: &gpu_image.texture,
            mip_level: 0,
            origin: Origin3d::ZERO,
            aspect: TextureAspect::All,
            color_space: wgpu::PredefinedColorSpace::Srgb,
            premultiplied_alpha: false,
        },
        Extent3d {
            width: req.width,
            height: req.height,
            depth_or_array_layers: 1,
        },
    );
    *last_uploaded_frame = req.frame_counter;
}

/// Plugin registering [`YuvVideoMaterial`], projection config, `ComplySet::MediaSync` NV12/WebRGBA
/// uploaders, and 8-zone `ReactiveChamberLight` updates.
#[derive(Default)]
pub struct YuvVideoPlugin;

impl Plugin for YuvVideoPlugin {
    fn build(&self, app: &mut App) {
        app.add_plugins(MaterialPlugin::<YuvVideoMaterial>::default())
            .init_resource::<VideoProjectionConfig>()
            .init_resource::<VideoBorderColorState>()
            .init_resource::<WebVideoGpuUploadRequest>()
            .add_systems(
                Update,
                (
                    sync_video_frames_to_gpu,
                    sync_web_video_frames_to_gpu,
                    sync_video_projection_overrides,
                )
                    .chain()
                    .in_set(ComplySet::MediaSync),
            )
            .add_systems(
                Update,
                update_reactive_chamber_lights.in_set(ComplySet::VisualAndHaptics),
            );

        #[cfg(target_arch = "wasm32")]
        {
            app.add_plugins(ExtractResourcePlugin::<WebVideoGpuUploadRequest>::default());
            if let Some(render_app) = app.get_sub_app_mut(RenderApp) {
                render_app.add_systems(
                    Render,
                    upload_web_video_frame_to_gpu_texture.in_set(RenderSystems::PrepareResources),
                );
            }
        }

        info!(
            target: "comply::visuals",
            "Initialized YuvVideoPlugin (BT.709 NV12 & Web RGBA GPU path, VR projections & 8-zone chamber lighting)"
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::asset::{AssetApp, AssetPlugin};
    use comply_media::VideoStereoLayout;
    use comply_safety::ComplySafetyPlugin;
    use comply_safety::ProfilePath;

    /// Builds a standalone WGSL module from the production `assets/shaders/yuv_video.wgsl`
    /// source by replacing Bevy's `#import` & bind-group macro with a fullscreen-triangle vertex
    /// shader so tests execute the exact production BT.709 + Stereo UV shader on the GPU.
    fn build_standalone_yuv_wgsl() -> String {
        let stripped = YUV_VIDEO_WGSL
            .replace("#import bevy_pbr::forward_io::VertexOutput", "")
            .replace("@group(#{MATERIAL_BIND_GROUP})", "@group(0)");

        format!(
            r#"
struct VertexOutput {{
    @builtin(position) clip_position: vec4<f32>,
    @location(0) uv: vec2<f32>,
}}

@vertex
fn vertex(@builtin(vertex_index) idx: u32) -> VertexOutput {{
    var pos = array<vec2<f32>, 3>(
        vec2<f32>(-1.0, -1.0),
        vec2<f32>(3.0, -1.0),
        vec2<f32>(-1.0, 3.0),
    );
    var out: VertexOutput;
    let p = pos[idx];
    out.clip_position = vec4<f32>(p, 0.0, 1.0);
    out.uv = vec2<f32>(p.x * 0.5 + 0.5, 0.5 - p.y * 0.5);
    return out;
}}

{stripped}
"#
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn render_nv12_frame_on_gpu(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        pipeline: &wgpu::RenderPipeline,
        bgl: &wgpu::BindGroupLayout,
        sampler: &wgpu::Sampler,
        frame: &Nv12Frame,
        has_frame: bool,
        stereo: VideoStereoLayout,
        eye_index: u8,
        swap_eyes: bool,
    ) -> [u8; 4] {
        const ALIGN: u32 = 256;
        let out_w = 64u32;
        let out_h = 4u32;

        let y_row_stride = ((frame.width + ALIGN - 1) / ALIGN) * ALIGN;
        let mut y_padded = vec![0u8; (y_row_stride * frame.height) as usize];
        for row in 0..frame.height as usize {
            let src = row * frame.width as usize;
            let dst = row * y_row_stride as usize;
            y_padded[dst..dst + frame.width as usize]
                .copy_from_slice(&frame.y_plane[src..src + frame.width as usize]);
        }

        let uv_w = frame.width / 2;
        let uv_h = frame.height / 2;
        let uv_row_bytes = uv_w * 2;
        let uv_row_stride = ((uv_row_bytes + ALIGN - 1) / ALIGN) * ALIGN;
        let mut uv_padded = vec![0u8; (uv_row_stride * uv_h) as usize];
        for row in 0..uv_h as usize {
            let src = row * uv_row_bytes as usize;
            let dst = row * uv_row_stride as usize;
            uv_padded[dst..dst + uv_row_bytes as usize]
                .copy_from_slice(&frame.uv_plane[src..src + uv_row_bytes as usize]);
        }

        let y_tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("test_nv12_y"),
            size: wgpu::Extent3d {
                width: frame.width,
                height: frame.height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::R8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &y_tex,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            &y_padded,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(y_row_stride),
                rows_per_image: Some(frame.height),
            },
            wgpu::Extent3d {
                width: frame.width,
                height: frame.height,
                depth_or_array_layers: 1,
            },
        );

        let uv_tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("test_nv12_uv"),
            size: wgpu::Extent3d {
                width: uv_w,
                height: uv_h,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rg8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &uv_tex,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            &uv_padded,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(uv_row_stride),
                rows_per_image: Some(uv_h),
            },
            wgpu::Extent3d {
                width: uv_w,
                height: uv_h,
                depth_or_array_layers: 1,
            },
        );

        let uniform_floats: [f32; 12] = [
            0.0,
            0.0,
            1.0,
            1.0, // uv_rect
            frame.color_range.as_shader_flag(),
            if has_frame { 1.0 } else { 0.0 },
            0.0, // raw sRGB output into Rgba8Unorm for direct readback verification
            1.0, // brightness_scale
            stereo.as_shader_flag(),
            if eye_index == 0 { 0.0 } else { 1.0 },
            if swap_eyes { 1.0 } else { 0.0 },
            0.0,
        ];
        let uniform_bytes: Vec<u8> = uniform_floats
            .iter()
            .flat_map(|f| f.to_le_bytes())
            .collect();
        let uniform_buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("test_yuv_uniform"),
            size: uniform_bytes.len() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        queue.write_buffer(&uniform_buf, 0, &uniform_bytes);

        let y_view = y_tex.create_view(&wgpu::TextureViewDescriptor::default());
        let uv_view = uv_tex.create_view(&wgpu::TextureViewDescriptor::default());

        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("test_yuv_bg"),
            layout: bgl,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: uniform_buf.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(&y_view),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::Sampler(sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: wgpu::BindingResource::TextureView(&uv_view),
                },
                wgpu::BindGroupEntry {
                    binding: 4,
                    resource: wgpu::BindingResource::Sampler(sampler),
                },
            ],
        });

        let target_tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("test_yuv_out"),
            size: wgpu::Extent3d {
                width: out_w,
                height: out_h,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let target_view = target_tex.create_view(&wgpu::TextureViewDescriptor::default());

        let readback_buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("test_yuv_readback"),
            size: (ALIGN * out_h) as u64,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });

        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("test_yuv_encoder"),
        });
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("test_yuv_pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &target_view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_pipeline(pipeline);
            pass.set_bind_group(0, &bind_group, &[]);
            pass.draw(0..3, 0..1);
        }

        encoder.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo {
                texture: &target_tex,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::TexelCopyBufferInfo {
                buffer: &readback_buf,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(ALIGN),
                    rows_per_image: Some(out_h),
                },
            },
            wgpu::Extent3d {
                width: out_w,
                height: out_h,
                depth_or_array_layers: 1,
            },
        );
        queue.submit(Some(encoder.finish()));

        let slice = readback_buf.slice(..);
        let (tx, rx) = std::sync::mpsc::channel();
        slice.map_async(wgpu::MapMode::Read, move |res| {
            let _ = tx.send(res);
        });
        let _ = device.poll(wgpu::PollType::Wait {
            submission_index: None,
            timeout: None,
        });
        rx.recv().expect("map recv").expect("map ok");

        let mapped = slice.get_mapped_range();
        let idx = (2 * ALIGN + 32 * 4) as usize;
        let rgba = [
            mapped[idx],
            mapped[idx + 1],
            mapped[idx + 2],
            mapped[idx + 3],
        ];
        drop(mapped);
        readback_buf.unmap();
        rgba
    }

    fn setup_gpu_yuv_pipeline() -> (
        wgpu::Device,
        wgpu::Queue,
        wgpu::RenderPipeline,
        wgpu::BindGroupLayout,
        wgpu::Sampler,
    ) {
        let instance =
            wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle_from_env());
        let adapter = futures_lite::future::block_on(instance.request_adapter(
            &wgpu::RequestAdapterOptions {
                power_preference: wgpu::PowerPreference::HighPerformance,
                compatible_surface: None,
                force_fallback_adapter: false,
            },
        ))
        .expect("GPU adapter required for live NV12 shader test");

        let (device, queue) =
            futures_lite::future::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
                label: Some("nv12_shader_test_device"),
                ..Default::default()
            }))
            .expect("GPU device creation failed");

        let wgsl_src = build_standalone_yuv_wgsl();
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("yuv_video_wgsl_test"),
            source: wgpu::ShaderSource::Wgsl(wgsl_src.into()),
        });

        let bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("yuv_video_bgl"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 3,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 4,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });

        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("yuv_video_pl"),
            bind_group_layouts: &[Some(&bgl)],
            immediate_size: 0,
        });

        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("yuv_video_pipeline"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &module,
                entry_point: Some("vertex"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            fragment: Some(wgpu::FragmentState {
                module: &module,
                entry_point: Some("fragment"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: wgpu::TextureFormat::Rgba8Unorm,
                    blend: None,
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            multiview_mask: None,
            cache: None,
        });

        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("yuv_linear_sampler"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });

        (device, queue, pipeline, bgl, sampler)
    }

    #[test]
    fn gpu_bt709_nv12_shader_readback_matches_reference_colors() {
        let (device, queue, pipeline, bgl, sampler) = setup_gpu_yuv_pipeline();
        let error_scope = device.push_error_scope(wgpu::ErrorFilter::Validation);

        let swatches: [(&str, [u8; 3]); 5] = [
            ("red", [255, 0, 0]),
            ("green", [0, 255, 0]),
            ("blue", [0, 0, 255]),
            ("white", [255, 255, 255]),
            ("black", [0, 0, 0]),
        ];

        for range in [VideoColorRange::LimitedBt709, VideoColorRange::FullBt709] {
            for (name, expected_rgb) in swatches {
                let frame = Nv12Frame::solid_rgb_bt709(16, 16, expected_rgb, range, 0.0, 1);
                let rgba = render_nv12_frame_on_gpu(
                    &device,
                    &queue,
                    &pipeline,
                    &bgl,
                    &sampler,
                    &frame,
                    true,
                    VideoStereoLayout::Mono,
                    0,
                    false,
                );
                for ch in 0..3 {
                    let diff = (rgba[ch] as i32 - expected_rgb[ch] as i32).abs();
                    assert!(
                        diff <= 3,
                        "BT.709 {range:?} swatch '{name}' channel {ch}: got {}, expected {} (full rgba={rgba:?})",
                        rgba[ch],
                        expected_rgb[ch]
                    );
                }
                assert_eq!(rgba[3], 255);
            }
        }

        // Verify idle slate (has_frame = false) renders calm dark neutral instead of YUV green.
        let zero_frame = Nv12Frame {
            width: 16,
            height: 16,
            pts_secs: 0.0,
            generation: 1,
            color_range: VideoColorRange::LimitedBt709,
            y_plane: vec![0; 256],
            uv_plane: vec![0; 128],
        };
        let idle_rgba = render_nv12_frame_on_gpu(
            &device,
            &queue,
            &pipeline,
            &bgl,
            &sampler,
            &zero_frame,
            false,
            VideoStereoLayout::Mono,
            0,
            false,
        );
        assert!(
            idle_rgba[0] < 12 && idle_rgba[1] < 12 && idle_rgba[2] < 16 && idle_rgba[3] == 255,
            "expected calm dark slate before first frame, got {idle_rgba:?}"
        );

        let validation_err = futures_lite::future::block_on(error_scope.pop());
        assert!(
            validation_err.is_none(),
            "unexpected wgpu validation error: {validation_err:?}"
        );
    }

    #[test]
    fn gpu_stereo_sbs_and_tb_select_distinct_left_right_eye_halves() {
        let (device, queue, pipeline, bgl, sampler) = setup_gpu_yuv_pipeline();
        let error_scope = device.push_error_scope(wgpu::ErrorFilter::Validation);

        // 1. Build a 32x16 SBS NV12 frame: Left half = pure Red, Right half = pure Blue.
        let red =
            Nv12Frame::solid_rgb_bt709(32, 16, [255, 0, 0], VideoColorRange::LimitedBt709, 0.0, 1);
        let blue =
            Nv12Frame::solid_rgb_bt709(32, 16, [0, 0, 255], VideoColorRange::LimitedBt709, 0.0, 1);
        let mut sbs_frame = red.clone();
        for y in 0..16usize {
            for x in 16..32usize {
                sbs_frame.y_plane[y * 32 + x] = blue.y_plane[y * 32 + x];
            }
        }
        for y in 0..8usize {
            for x in 8..16usize {
                let idx = y * 32 + x * 2;
                sbs_frame.uv_plane[idx] = blue.uv_plane[idx];
                sbs_frame.uv_plane[idx + 1] = blue.uv_plane[idx + 1];
            }
        }

        let sbs_left = render_nv12_frame_on_gpu(
            &device,
            &queue,
            &pipeline,
            &bgl,
            &sampler,
            &sbs_frame,
            true,
            VideoStereoLayout::SideBySide,
            0,
            false,
        );
        let sbs_right = render_nv12_frame_on_gpu(
            &device,
            &queue,
            &pipeline,
            &bgl,
            &sampler,
            &sbs_frame,
            true,
            VideoStereoLayout::SideBySide,
            1,
            false,
        );
        let sbs_swapped_left = render_nv12_frame_on_gpu(
            &device,
            &queue,
            &pipeline,
            &bgl,
            &sampler,
            &sbs_frame,
            true,
            VideoStereoLayout::SideBySide,
            0,
            true,
        );
        assert!(
            sbs_left[0] > 250 && sbs_left[2] < 5,
            "SBS left eye must be Red, got {sbs_left:?}"
        );
        assert!(
            sbs_right[2] > 250 && sbs_right[0] < 5,
            "SBS right eye must be Blue, got {sbs_right:?}"
        );
        assert!(
            sbs_swapped_left[2] > 250 && sbs_swapped_left[0] < 5,
            "Swapped SBS left eye must be Blue, got {sbs_swapped_left:?}"
        );

        // 2. Build a 16x32 TB NV12 frame: Top half = pure Green, Bottom half = pure White.
        let green =
            Nv12Frame::solid_rgb_bt709(16, 32, [0, 255, 0], VideoColorRange::LimitedBt709, 0.0, 1);
        let white = Nv12Frame::solid_rgb_bt709(
            16,
            32,
            [255, 255, 255],
            VideoColorRange::LimitedBt709,
            0.0,
            1,
        );
        let mut tb_frame = green.clone();
        for y in 16..32usize {
            for x in 0..16usize {
                tb_frame.y_plane[y * 16 + x] = white.y_plane[y * 16 + x];
            }
        }
        for y in 8..16usize {
            for x in 0..8usize {
                let idx = y * 16 + x * 2;
                tb_frame.uv_plane[idx] = white.uv_plane[idx];
                tb_frame.uv_plane[idx + 1] = white.uv_plane[idx + 1];
            }
        }

        let tb_left = render_nv12_frame_on_gpu(
            &device,
            &queue,
            &pipeline,
            &bgl,
            &sampler,
            &tb_frame,
            true,
            VideoStereoLayout::TopBottom,
            0,
            false,
        );
        let tb_right = render_nv12_frame_on_gpu(
            &device,
            &queue,
            &pipeline,
            &bgl,
            &sampler,
            &tb_frame,
            true,
            VideoStereoLayout::TopBottom,
            1,
            false,
        );
        assert!(
            tb_left[1] > 250 && tb_left[0] < 5 && tb_left[2] < 5,
            "TB top/left eye must be Green, got {tb_left:?}"
        );
        assert!(
            tb_right[0] > 250 && tb_right[1] > 250 && tb_right[2] > 250,
            "TB bottom/right eye must be White, got {tb_right:?}"
        );

        let validation_err = futures_lite::future::block_on(error_scope.pop());
        assert!(
            validation_err.is_none(),
            "unexpected wgpu validation error: {validation_err:?}"
        );
    }

    #[test]
    fn double_buffered_nv12_upload_swaps_slots_and_handles_resolution_change() {
        let mut app = App::new();
        app.insert_resource(ProfilePath(None))
            .add_plugins((AssetPlugin::default(), ComplySafetyPlugin))
            .init_asset::<Mesh>()
            .init_asset::<Image>()
            .init_asset::<YuvVideoMaterial>()
            .init_resource::<MediaClock>()
            .init_resource::<VideoFrameChannel>()
            .init_resource::<VideoProjectionConfig>()
            .init_resource::<VideoBorderColorState>()
            .add_systems(
                Update,
                sync_video_frames_to_gpu.in_set(ComplySet::MediaSync),
            );

        let surface_entity = {
            let world = app.world_mut();
            let mut meshes = world.remove_resource::<Assets<Mesh>>().unwrap();
            let mut images = world.remove_resource::<Assets<Image>>().unwrap();
            let mut mats = world.remove_resource::<Assets<YuvVideoMaterial>>().unwrap();
            let vis_config = VisualizerConfig::default();
            let proj_config = VideoProjectionConfig::default();

            let mut queue = bevy::ecs::world::CommandQueue::default();
            let mut cmds = Commands::new(&mut queue, world);
            let entity = spawn_focal_video_surface(
                &mut cmds,
                &mut meshes,
                &mut images,
                &mut mats,
                &vis_config,
                &proj_config,
            );
            queue.apply(world);

            world.insert_resource(meshes);
            world.insert_resource(images);
            world.insert_resource(mats);
            entity
        };

        let clock = app.world().resource::<MediaClock>().clone();
        let generation = clock.bump_generation();
        clock.set_state(PlaybackState::Playing);
        clock.advance_frames(800); // ~16.67ms @ 48 kHz

        // Push a 16x16 Red frame -> uploads into slot 1, updates both eye materials & border colors.
        let frame_hd = Nv12Frame::solid_rgb_bt709(
            16,
            16,
            [255, 0, 0],
            VideoColorRange::LimitedBt709,
            0.016,
            generation,
        );
        let expected_y_1 = frame_hd.y_plane[0];
        assert!(
            app.world()
                .resource::<VideoFrameChannel>()
                .queue
                .try_push(frame_hd)
        );
        app.update();

        {
            let surf = app
                .world()
                .get::<DoubleBufferedNv12Surface>(surface_entity)
                .unwrap();
            assert_eq!(surf.active_slot, 1);
            assert_eq!(surf.uploaded_frames, 1);
            assert_eq!(surf.active_pair().width, 16);
            assert_eq!(surf.active_pair().height, 16);

            let images = app.world().resource::<Assets<Image>>();
            let y_img = images.get(&surf.active_pair().y_handle).unwrap();
            assert_eq!(y_img.texture_descriptor.size.width, 16);
            assert_eq!(y_img.data.as_ref().unwrap()[0], expected_y_1);

            let mats = app.world().resource::<Assets<YuvVideoMaterial>>();
            let left_mat = mats.get(&surf.material).unwrap();
            assert_eq!(left_mat.uniform.params.y, 1.0);
            assert_eq!(left_mat.y_texture, surf.active_pair().y_handle);

            let right_mat = mats.get(surf.right_eye_material.as_ref().unwrap()).unwrap();
            assert_eq!(right_mat.uniform.params.y, 1.0);
            assert_eq!(right_mat.y_texture, surf.active_pair().y_handle);

            // Border colors should now reflect pure Red.
            let border = app.world().resource::<VideoBorderColorState>();
            assert!(border.active);
            assert!(border.target_zones[0].red > 0.9 && border.target_zones[0].blue < 0.05);
        }

        // Advance MediaClock and push a resized 32x16 Full-range Green frame -> swaps back to slot 0!
        clock.advance_frames(800);
        let frame_4k_like = Nv12Frame::solid_rgb_bt709(
            32,
            16,
            [0, 255, 0],
            VideoColorRange::FullBt709,
            0.033,
            generation,
        );
        let expected_y_2 = frame_4k_like.y_plane[0];
        assert!(
            app.world()
                .resource::<VideoFrameChannel>()
                .queue
                .try_push(frame_4k_like)
        );
        app.update();

        {
            let surf = app
                .world()
                .get::<DoubleBufferedNv12Surface>(surface_entity)
                .unwrap();
            assert_eq!(surf.active_slot, 0);
            assert_eq!(surf.uploaded_frames, 2);
            assert_eq!(surf.active_pair().width, 32);
            assert_eq!(surf.active_pair().height, 16);

            let images = app.world().resource::<Assets<Image>>();
            let y_img = images.get(&surf.active_pair().y_handle).unwrap();
            assert_eq!(y_img.texture_descriptor.size.width, 32);
            assert_eq!(y_img.texture_descriptor.size.height, 16);
            assert_eq!(y_img.data.as_ref().unwrap()[0], expected_y_2);

            let mats = app.world().resource::<Assets<YuvVideoMaterial>>();
            let mat = mats.get(&surf.material).unwrap();
            assert_eq!(
                mat.uniform.params.x,
                VideoColorRange::FullBt709.as_shader_flag()
            );
            assert_eq!(mat.y_texture, surf.active_pair().y_handle);
        }

        // Stopping playback clears has_frame back to 0.0 and deactivates border colors.
        clock.set_state(PlaybackState::Stopped);
        app.update();
        let surf = app
            .world()
            .get::<DoubleBufferedNv12Surface>(surface_entity)
            .unwrap();
        let mats = app.world().resource::<Assets<YuvVideoMaterial>>();
        assert_eq!(mats.get(&surf.material).unwrap().uniform.params.y, 0.0);
        assert!(!app.world().resource::<VideoBorderColorState>().active);
    }

    #[test]
    fn gpu_rgba_web_video_mode_renders_srgb_and_stereo_sbs_accurately() {
        // Exercise production `yuv_video.wgsl` with `stereo_params.w = 1.0` (Browser RGBA mode).
        let instance =
            wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle_from_env());
        let Ok(adapter) = futures_lite::future::block_on(instance.request_adapter(
            &wgpu::RequestAdapterOptions {
                power_preference: wgpu::PowerPreference::HighPerformance,
                compatible_surface: None,
                force_fallback_adapter: false,
            },
        )) else {
            return;
        };
        let Ok((device, queue)) =
            futures_lite::future::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
                label: Some("rgba_shader_test_device"),
                ..Default::default()
            }))
        else {
            return;
        };

        let mut rgba = vec![0u8; 4 * 4 * 4];
        for y in 0..4usize {
            for x in 0..4usize {
                let idx = (y * 4 + x) * 4;
                let px = if x < 2 {
                    [240, 24, 24, 255]
                } else {
                    [24, 24, 240, 255]
                };
                rgba[idx..idx + 4].copy_from_slice(&px);
            }
        }

        let rgba_tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("test_web_rgba"),
            size: wgpu::Extent3d {
                width: 4,
                height: 4,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &rgba_tex,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            &rgba,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(4 * 4),
                rows_per_image: Some(4),
            },
            wgpu::Extent3d {
                width: 4,
                height: 4,
                depth_or_array_layers: 1,
            },
        );

        // Dummy 2x2 Rg8Unorm UV texture required by bind group layout even when rgba_mode == 1.0.
        let dummy_uv = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("test_dummy_uv"),
            size: wgpu::Extent3d {
                width: 2,
                height: 2,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rg8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });

        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("yuv_video_rgba_test_shader"),
            source: wgpu::ShaderSource::Wgsl(build_standalone_yuv_wgsl().into()),
        });
        let bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("rgba_bgl"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 3,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 4,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });
        let entry_vertex = "vertex";
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("rgba_pipeline"),
            layout: Some(
                &device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                    label: None,
                    bind_group_layouts: &[Some(&bgl)],
                    immediate_size: 0,
                }),
            ),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some(entry_vertex),
                buffers: &[],
                compilation_options: Default::default(),
            },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fragment"),
                targets: &[Some(wgpu::ColorTargetState {
                    format: wgpu::TextureFormat::Rgba8Unorm,
                    blend: None,
                    write_mask: wgpu::ColorWrites::ALL,
                })],
                compilation_options: Default::default(),
            }),
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            multiview_mask: None,
            cache: None,
        });

        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            mag_filter: wgpu::FilterMode::Nearest,
            min_filter: wgpu::FilterMode::Nearest,
            ..Default::default()
        });
        let uniform_floats: [f32; 12] = [
            0.0,
            0.0,
            1.0,
            1.0, // uv_rect
            0.0,
            1.0,
            0.0,
            1.0, // has_frame=1, raw srgb output=0, brightness=1
            VideoStereoLayout::SideBySide.as_shader_flag(),
            1.0, // right eye -> Blue half
            0.0,
            1.0, // rgba_mode=1.0
        ];
        let uniform_bytes: Vec<u8> = uniform_floats
            .iter()
            .flat_map(|f| f.to_le_bytes())
            .collect();
        let uniform_buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("test_rgba_uniform"),
            size: uniform_bytes.len() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        queue.write_buffer(&uniform_buf, 0, &uniform_bytes);

        let rgba_view = rgba_tex.create_view(&Default::default());
        let uv_view = dummy_uv.create_view(&Default::default());
        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &bgl,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: uniform_buf.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(&rgba_view),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::Sampler(&sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: wgpu::BindingResource::TextureView(&uv_view),
                },
                wgpu::BindGroupEntry {
                    binding: 4,
                    resource: wgpu::BindingResource::Sampler(&sampler),
                },
            ],
        });

        let target = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("rgba_out"),
            size: wgpu::Extent3d {
                width: 4,
                height: 4,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let target_view = target.create_view(&Default::default());
        let readback = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("rgba_readback"),
            size: 256 * 4,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });

        let mut encoder = device.create_command_encoder(&Default::default());
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: None,
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &target_view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                occlusion_query_set: None,
                timestamp_writes: None,
                multiview_mask: None,
            });
            pass.set_pipeline(&pipeline);
            pass.set_bind_group(0, &bind_group, &[]);
            pass.draw(0..3, 0..1);
        }
        encoder.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo {
                texture: &target,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::TexelCopyBufferInfo {
                buffer: &readback,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(256),
                    rows_per_image: Some(4),
                },
            },
            wgpu::Extent3d {
                width: 4,
                height: 4,
                depth_or_array_layers: 1,
            },
        );
        queue.submit(Some(encoder.finish()));

        let slice = readback.slice(..);
        let (tx, rx) = std::sync::mpsc::channel();
        slice.map_async(wgpu::MapMode::Read, move |res| {
            let _ = tx.send(res);
        });
        let _ = device.poll(wgpu::PollType::wait_indefinitely());
        rx.recv().unwrap().unwrap();
        let data = slice.get_mapped_range();
        // Right eye SBS must sample Blue half [24, 24, 240].
        assert!(
            data[2] > 210 && data[0] < 40,
            "expected right-eye blue pixel, got {:?}",
            &data[0..4]
        );
    }
}
