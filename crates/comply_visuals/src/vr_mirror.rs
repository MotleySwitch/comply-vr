use std::sync::atomic::{AtomicBool, Ordering};

use bevy::app::{App, Plugin, Startup, Update};
use bevy::asset::{Assets, Handle};
use bevy::camera::visibility::RenderLayers;
use bevy::camera::{Camera, Camera2d, ClearColorConfig, RenderTarget};
use bevy::color::Color;
use bevy::core_pipeline::schedule::{Core2d, Core2dSystems, Core3d, Core3dSystems};
use bevy::core_pipeline::tonemapping::{Tonemapping, tonemapping};
use bevy::ecs::component::Component;
use bevy::ecs::entity::Entity;
use bevy::ecs::query::With;
use bevy::ecs::resource::Resource;
use bevy::ecs::schedule::IntoScheduleConfigs;
use bevy::ecs::system::{Commands, Query, Res, ResMut};
use bevy::input::ButtonInput;
use bevy::input::keyboard::KeyCode;
use bevy::math::{UVec2, Vec2, Vec4};
use bevy::render::extract_component::{
    ComponentUniforms, DynamicUniformIndex, ExtractComponent, ExtractComponentPlugin,
    UniformComponentPlugin,
};
use bevy::render::render_resource::binding_types::{sampler, texture_2d, uniform_buffer};
use bevy::render::render_resource::{
    BindGroupEntries, BindGroupLayoutDescriptor, BindGroupLayoutEntries, CachedRenderPipelineId,
    ColorTargetState, ColorWrites, Extent3d, FilterMode, FragmentState, MipmapFilterMode,
    Operations, PipelineCache, PrimitiveState, RenderPassColorAttachment, RenderPassDescriptor,
    RenderPipelineDescriptor, Sampler, SamplerBindingType, SamplerDescriptor, ShaderStages,
    ShaderType, SpecializedRenderPipeline, SpecializedRenderPipelines, TexelCopyBufferLayout,
    Texture, TextureDescriptor, TextureDimension, TextureFormat, TextureSampleType, TextureUsages,
    TextureView, TextureViewDescriptor, VertexState,
};
use bevy::render::renderer::{RenderContext, RenderDevice, RenderQueue, ViewQuery};
use bevy::render::view::ViewTarget;
use bevy::render::{GpuResourceAppExt, Render, RenderApp, RenderStartup, RenderSystems};
use bevy::shader::Shader;
use bevy::window::{MonitorSelection, PrimaryWindow, Window, WindowMode, WindowRef};
use comply_safety::{ComfortConfig, ComplySet, VrMirrorFraming, VrMirrorMode};
use comply_xr::{HandSide, XrBackendMode, XrEyeCamera, XrMirrorRuntimeState};
use tracing::info;

use crate::photic_visor::PhoticVisorPassSet;

/// Embedded WGSL source for `assets/shaders/vr_mirror.wgsl`.
pub const VR_MIRROR_WGSL: &str = include_str!("../../../assets/shaders/vr_mirror.wgsl");

const MIRROR_BG_COLOR: Color = Color::srgb(0.025, 0.030, 0.038);

/// GPU uniform layout matching `assets/shaders/vr_mirror.wgsl`.
#[derive(Component, Debug, Clone, Copy, ShaderType, PartialEq, ExtractComponent)]
pub struct VrMirrorUniform {
    /// `x = mode (0 Off, 1 LeftEye, 2 RightEye, 3 StereoBoth)`, `y = framing (0 FillCrop, 1 FitFullEye)`,
    /// `z = eye_aspect`, `w = window_aspect`
    pub mode_params: Vec4,
    /// `x = left_cu`, `y = left_cv`, `z = right_cu`, `w = right_cv`
    pub eye_params: Vec4,
    /// `x = left_ready`, `y = right_ready`, `z = brightness_scale`, `w = reserved`
    pub state_params: Vec4,
}

impl Default for VrMirrorUniform {
    fn default() -> Self {
        Self {
            mode_params: Vec4::new(1.0, 0.0, 1.0, 16.0 / 9.0),
            eye_params: Vec4::new(0.5, 0.5, 0.5, 0.5),
            state_params: Vec4::new(1.0, 1.0, 1.0, 0.0),
        }
    }
}

/// Extracted marker attached to OpenXR [`XrEyeCamera`] entities indicating whether the eye's
/// post-processed `ViewTarget` should be copied into the desktop mirror staging buffer.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq, ExtractComponent)]
pub struct VrMirrorCaptureSource {
    pub hand: HandSide,
    pub active: bool,
}

/// Marker on the `Camera2d` presenting the captured VR eye(s) onto the primary desktop window.
///
/// Never carries `IsDefaultUiCamera` so `VrUiCamera` retains sole ownership of `bevy_ui` onto
/// the 3D world-space `VrWorldUiPanel`.
#[derive(Component, Debug, Clone, Copy)]
pub struct VrMirrorCamera;

/// Main-world privacy blanking countdown state when cycling the mirror `Off`.
#[derive(Resource, Debug, Clone, Copy, Default)]
pub struct VrMirrorCameraState {
    pub prev_mode_active: bool,
    pub blank_frames_remaining: u8,
}

/// Computes the exact source eye UV sampled by `vr_mirror.wgsl::present_mirror`, or `None` when
/// the mirror is `Off` or a `FitFullEye` letterbox/pillarbox region lies outside the eye texture.
pub fn compute_vr_mirror_sample_uv(
    uv: Vec2,
    mode: VrMirrorMode,
    framing: VrMirrorFraming,
    eye_aspect: f32,
    window_aspect: f32,
    left_center: Vec2,
    right_center: Vec2,
) -> Option<(HandSide, Vec2)> {
    if !mode.is_active() {
        return None;
    }

    let sa = eye_aspect.max(0.05);
    let da = window_aspect.max(0.05);

    let (hand, local_uv, effective_win_aspect, optical_center) = match mode {
        VrMirrorMode::Off => return None,
        VrMirrorMode::LeftEye => (
            HandSide::Left,
            uv,
            da,
            left_center.clamp(Vec2::ZERO, Vec2::ONE),
        ),
        VrMirrorMode::RightEye => (
            HandSide::Right,
            uv,
            da,
            right_center.clamp(Vec2::ZERO, Vec2::ONE),
        ),
        VrMirrorMode::StereoBoth => {
            if (uv.x - 0.5).abs() < 0.0012 {
                return None;
            }
            if uv.x < 0.5 {
                (
                    HandSide::Left,
                    Vec2::new(uv.x * 2.0, uv.y),
                    da * 0.5,
                    left_center.clamp(Vec2::ZERO, Vec2::ONE),
                )
            } else {
                (
                    HandSide::Right,
                    Vec2::new((uv.x - 0.5) * 2.0, uv.y),
                    da * 0.5,
                    right_center.clamp(Vec2::ZERO, Vec2::ONE),
                )
            }
        }
    };

    match framing {
        VrMirrorFraming::FillCrop => {
            let (scale_x, scale_y) = if effective_win_aspect >= sa {
                (1.0, sa / effective_win_aspect)
            } else {
                (effective_win_aspect / sa, 1.0)
            };
            let half_x = scale_x * 0.5;
            let half_y = scale_y * 0.5;
            let cx = optical_center.x.clamp(half_x, 1.0 - half_x);
            let cy = optical_center.y.clamp(half_y, 1.0 - half_y);
            let mapped = Vec2::new(
                (cx + (local_uv.x - 0.5) * scale_x).clamp(0.0, 1.0),
                (cy + (local_uv.y - 0.5) * scale_y).clamp(0.0, 1.0),
            );
            Some((hand, mapped))
        }
        VrMirrorFraming::FitFullEye => {
            let (rx, ry) = if effective_win_aspect >= sa {
                (
                    (local_uv.x - 0.5) * (effective_win_aspect / sa) + 0.5,
                    local_uv.y,
                )
            } else {
                (
                    local_uv.x,
                    (local_uv.y - 0.5) * (sa / effective_win_aspect) + 0.5,
                )
            };
            if (0.0..=1.0).contains(&rx) && (0.0..=1.0).contains(&ry) {
                Some((hand, Vec2::new(rx, ry)))
            } else {
                None
            }
        }
    }
}

#[derive(Resource, Clone)]
struct VrMirrorShaderHandle(Handle<Shader>);

#[derive(Resource)]
struct VrMirrorPipeline {
    capture_layout: BindGroupLayoutDescriptor,
    capture_pipeline_id: CachedRenderPipelineId,
    present_layout: BindGroupLayoutDescriptor,
    sampler: Sampler,
    shader: Handle<Shader>,
}

#[derive(Component)]
struct VrMirrorPresentPipelineId(CachedRenderPipelineId);

struct MirrorEyeSlot {
    _texture: Texture,
    view: TextureView,
    size: UVec2,
    has_frame: AtomicBool,
}

#[derive(Resource)]
struct VrMirrorStagingBuffers {
    left: Option<MirrorEyeSlot>,
    right: Option<MirrorEyeSlot>,
    _fallback_texture: Texture,
    fallback_view: TextureView,
}

fn vr_mirror_staging_format() -> TextureFormat {
    #[cfg(target_arch = "wasm32")]
    {
        TextureFormat::Rgba8UnormSrgb
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        TextureFormat::Bgra8UnormSrgb
    }
}

/// Zero-redraw OpenXR desktop companion mirror plugin (`FEAT-57`).
///
/// Completely dormant when `XrBackendMode != XrBackendMode::OpenXr`.
#[derive(Default)]
pub struct VrMirrorPlugin;

impl Plugin for VrMirrorPlugin {
    fn build(&self, app: &mut App) {
        let shader_handle =
            if let Some(mut shaders) = app.world_mut().get_resource_mut::<Assets<Shader>>() {
                Some(shaders.add(Shader::from_wgsl(
                    VR_MIRROR_WGSL,
                    "assets/shaders/vr_mirror.wgsl",
                )))
            } else {
                None
            };

        app.init_resource::<VrMirrorCameraState>()
            .add_plugins((
                ExtractComponentPlugin::<VrMirrorUniform>::default(),
                ExtractComponentPlugin::<VrMirrorCaptureSource>::default(),
                UniformComponentPlugin::<VrMirrorUniform>::default(),
            ))
            .add_systems(Startup, setup_vr_mirror_camera)
            .add_systems(
                Update,
                handle_vr_mirror_hotkeys.before(ComplySet::DirectorLogic),
            )
            .add_systems(
                Update,
                sync_vr_mirror_state.in_set(ComplySet::VisualAndHaptics),
            );

        let (Some(shader_handle), Some(render_app)) =
            (shader_handle, app.get_sub_app_mut(RenderApp))
        else {
            return;
        };

        render_app
            .insert_resource(VrMirrorShaderHandle(shader_handle))
            .init_gpu_resource::<SpecializedRenderPipelines<VrMirrorPipeline>>()
            .add_systems(RenderStartup, init_vr_mirror_pipeline)
            .add_systems(
                Render,
                prepare_vr_mirror_views.in_set(RenderSystems::Prepare),
            )
            .add_systems(
                Core3d,
                vr_mirror_capture_eye_pass
                    .in_set(Core3dSystems::PostProcess)
                    .after(PhoticVisorPassSet),
            )
            .add_systems(
                Core2d,
                vr_mirror_present_post_process
                    .in_set(Core2dSystems::PostProcess)
                    .after(tonemapping),
            );

        info!(
            target: "comply::visuals",
            "Initialized VrMirrorPlugin (OpenXR zero-redraw desktop mirror)"
        );
    }
}

fn setup_vr_mirror_camera(
    mut commands: Commands,
    backend: Option<Res<XrBackendMode>>,
    comfort: Option<Res<ComfortConfig>>,
    mut cam_state: ResMut<VrMirrorCameraState>,
) {
    if !backend.is_some_and(|b| *b == XrBackendMode::OpenXr) {
        return;
    }

    let initial_mode = comfort
        .as_deref()
        .map(|c| c.vr_mirror_mode)
        .unwrap_or(VrMirrorMode::LeftEye);
    let active = initial_mode.is_active();
    cam_state.prev_mode_active = active;
    cam_state.blank_frames_remaining = 0;

    // Never attach `IsDefaultUiCamera` here: `VrUiCamera` owns all `bevy_ui` onto `VrWorldUiPanel`.
    commands.spawn((
        VrMirrorCamera,
        Camera2d,
        Tonemapping::None,
        Camera {
            order: 20,
            is_active: active,
            clear_color: ClearColorConfig::Custom(MIRROR_BG_COLOR),
            ..Default::default()
        },
        RenderTarget::Window(WindowRef::Primary),
        RenderLayers::none(),
        VrMirrorUniform::default(),
    ));
}

/// Desktop companion hotkeys available exclusively while running in OpenXR VR mode:
/// - `[F8]`: Cycle `LeftEye` -> `RightEye` -> `StereoBoth` -> `Off`
/// - `[F7]`: Toggle `FillCrop` (Fill 16:9) <-> `FitFullEye` (Full Eye FOV)
/// - `[F11]`: Toggle Borderless Fullscreen on the desktop mirror window
pub fn handle_vr_mirror_hotkeys(
    keys: Option<Res<ButtonInput<KeyCode>>>,
    backend: Option<Res<XrBackendMode>>,
    mut comfort: Option<ResMut<ComfortConfig>>,
    mut windows: Query<&mut Window, With<PrimaryWindow>>,
) {
    if !backend.is_some_and(|b| *b == XrBackendMode::OpenXr) {
        return;
    }
    let (Some(keys), Some(comfort)) = (keys.as_deref(), comfort.as_deref_mut()) else {
        return;
    };

    if keys.just_pressed(KeyCode::F8) {
        comfort.vr_mirror_mode = comfort.vr_mirror_mode.next();
        info!(
            target: "comply::visuals",
            mode = comfort.vr_mirror_mode.label(),
            "Cycled OpenXR VR desktop mirror mode [F8]"
        );
    }
    if keys.just_pressed(KeyCode::F7) {
        comfort.vr_mirror_framing = comfort.vr_mirror_framing.toggle();
        info!(
            target: "comply::visuals",
            framing = comfort.vr_mirror_framing.label(),
            "Toggled OpenXR VR desktop mirror framing [F7]"
        );
    }
    if keys.just_pressed(KeyCode::F11)
        && let Ok(mut win) = windows.single_mut()
    {
        win.mode = match win.mode {
            WindowMode::Windowed => WindowMode::BorderlessFullscreen(MonitorSelection::Current),
            _ => WindowMode::Windowed,
        };
    }
}

/// Syncs `VrMirrorCaptureSource` flags on `XrEyeCamera` entities, manages privacy blanking when
/// turning the mirror `Off` or minimizing the window, and updates `VrMirrorUniform`.
#[allow(clippy::too_many_arguments)]
pub fn sync_vr_mirror_state(
    mut commands: Commands,
    backend: Option<Res<XrBackendMode>>,
    comfort: Option<Res<ComfortConfig>>,
    runtime: Option<Res<XrMirrorRuntimeState>>,
    mut cam_state: ResMut<VrMirrorCameraState>,
    windows: Query<&Window, With<PrimaryWindow>>,
    existing_eye_cams: Query<(Entity, &XrEyeCamera, Option<&VrMirrorCaptureSource>)>,
    mut mirror_cams: Query<(&mut Camera, &mut VrMirrorUniform), With<VrMirrorCamera>>,
) {
    if !backend.is_some_and(|b| *b == XrBackendMode::OpenXr) {
        return;
    }

    let (mode, framing) = comfort
        .as_deref()
        .map(|c| (c.vr_mirror_mode, c.vr_mirror_framing))
        .unwrap_or((VrMirrorMode::LeftEye, VrMirrorFraming::FillCrop));

    let (win_w, win_h, minimized) = if let Ok(win) = windows.single() {
        let w = win.physical_width();
        let h = win.physical_height();
        (w, h, w == 0 || h == 0)
    } else {
        (1280, 720, false)
    };

    let rt = runtime.as_deref().copied().unwrap_or_default();
    let present_left =
        !minimized && matches!(mode, VrMirrorMode::LeftEye | VrMirrorMode::StereoBoth);
    let present_right =
        !minimized && matches!(mode, VrMirrorMode::RightEye | VrMirrorMode::StereoBoth);
    let capture_left = rt.should_render && present_left;
    let capture_right = rt.should_render && present_right;

    for (entity, eye, existing) in &existing_eye_cams {
        let active = match eye.0 {
            HandSide::Left => capture_left,
            HandSide::Right => capture_right,
        };
        let desired = VrMirrorCaptureSource {
            hand: eye.0,
            active,
        };
        if existing.is_none_or(|cur| *cur != desired) {
            commands.entity(entity).insert(desired);
        }
    }

    let camera_active = if minimized {
        cam_state.blank_frames_remaining = 0;
        cam_state.prev_mode_active = mode.is_active();
        false
    } else if mode.is_active() {
        cam_state.prev_mode_active = true;
        cam_state.blank_frames_remaining = 0;
        true
    } else {
        if cam_state.prev_mode_active {
            cam_state.prev_mode_active = false;
            cam_state.blank_frames_remaining = 3;
        }
        if cam_state.blank_frames_remaining > 0 {
            cam_state.blank_frames_remaining -= 1;
            true
        } else {
            false
        }
    };

    let eye_aspect = if rt.eye_resolution.x > 0 && rt.eye_resolution.y > 0 {
        (rt.eye_resolution.x as f32 / rt.eye_resolution.y as f32).clamp(0.25, 4.0)
    } else {
        1.0
    };
    let win_aspect = if win_w > 0 && win_h > 0 {
        (win_w as f32 / win_h as f32).clamp(0.25, 6.0)
    } else {
        16.0 / 9.0
    };
    let brightness = if rt.should_render { 1.0 } else { 0.42 };

    let uniform = VrMirrorUniform {
        mode_params: Vec4::new(
            mode.as_shader_mode(),
            framing.as_shader_framing(),
            eye_aspect,
            win_aspect,
        ),
        eye_params: Vec4::new(
            rt.left_optical_center_uv.x,
            rt.left_optical_center_uv.y,
            rt.right_optical_center_uv.x,
            rt.right_optical_center_uv.y,
        ),
        state_params: Vec4::new(
            if present_left { 1.0 } else { 0.0 },
            if present_right { 1.0 } else { 0.0 },
            brightness,
            0.0,
        ),
    };

    for (mut cam, mut settings) in &mut mirror_cams {
        if cam.is_active != camera_active {
            cam.is_active = camera_active;
        }
        if *settings != uniform {
            *settings = uniform;
        }
    }
}

// -----------------------------------------------------------------------------
// Render World: Zero-Redraw Eye Capture (Core3d) & Desktop Present (Core2d)
// -----------------------------------------------------------------------------

fn init_vr_mirror_pipeline(
    mut commands: Commands,
    render_device: Res<RenderDevice>,
    render_queue: Res<RenderQueue>,
    pipeline_cache: Res<PipelineCache>,
    shader: Res<VrMirrorShaderHandle>,
) {
    let capture_layout = BindGroupLayoutDescriptor::new(
        "vr_mirror_capture_bind_group_layout",
        &BindGroupLayoutEntries::sequential(
            ShaderStages::FRAGMENT,
            (
                texture_2d(TextureSampleType::Float { filterable: true }),
                sampler(SamplerBindingType::Filtering),
            ),
        ),
    );

    let present_layout = BindGroupLayoutDescriptor::new(
        "vr_mirror_present_bind_group_layout",
        &BindGroupLayoutEntries::sequential(
            ShaderStages::FRAGMENT,
            (
                texture_2d(TextureSampleType::Float { filterable: true }),
                sampler(SamplerBindingType::Filtering),
                texture_2d(TextureSampleType::Float { filterable: true }),
                uniform_buffer::<VrMirrorUniform>(true),
            ),
        ),
    );

    let sampler = render_device.create_sampler(&SamplerDescriptor {
        label: Some("vr_mirror_linear_sampler"),
        mag_filter: FilterMode::Linear,
        min_filter: FilterMode::Linear,
        mipmap_filter: MipmapFilterMode::Linear,
        ..Default::default()
    });

    let capture_pipeline_id = pipeline_cache.queue_render_pipeline(RenderPipelineDescriptor {
        label: Some("vr_mirror_capture_pipeline".into()),
        layout: vec![capture_layout.clone()],
        vertex: VertexState {
            shader: shader.0.clone(),
            shader_defs: vec![],
            entry_point: Some("vertex_fullscreen".into()),
            buffers: vec![],
        },
        fragment: Some(FragmentState {
            shader: shader.0.clone(),
            shader_defs: vec![],
            entry_point: Some("capture_eye".into()),
            targets: vec![Some(ColorTargetState {
                format: vr_mirror_staging_format(),
                blend: None,
                write_mask: ColorWrites::ALL,
            })],
        }),
        primitive: PrimitiveState::default(),
        depth_stencil: None,
        multisample: Default::default(),
        immediate_size: 0,
        zero_initialize_workgroup_memory: false,
    });

    // Allocate a 2x2 matte dark standby texture so `present_mirror` always binds valid views.
    let fallback_size = Extent3d {
        width: 2,
        height: 2,
        depth_or_array_layers: 1,
    };
    let fallback_texture = render_device.create_texture(&TextureDescriptor {
        label: Some("vr_mirror_standby_fallback"),
        size: fallback_size,
        mip_level_count: 1,
        sample_count: 1,
        dimension: TextureDimension::D2,
        format: vr_mirror_staging_format(),
        usage: TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_DST,
        view_formats: &[],
    });
    let standby_pixel: [u8; 4] = if vr_mirror_staging_format() == TextureFormat::Bgra8UnormSrgb {
        [10, 8, 6, 255]
    } else {
        [6, 8, 10, 255]
    };
    let mut pixels = [0u8; 16];
    for chunk in pixels.chunks_exact_mut(4) {
        chunk.copy_from_slice(&standby_pixel);
    }
    render_queue.write_texture(
        fallback_texture.as_image_copy(),
        &pixels,
        TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(8),
            rows_per_image: Some(2),
        },
        fallback_size,
    );
    let fallback_view = fallback_texture.create_view(&TextureViewDescriptor::default());

    commands.insert_resource(VrMirrorStagingBuffers {
        left: None,
        right: None,
        _fallback_texture: fallback_texture,
        fallback_view,
    });
    commands.insert_resource(VrMirrorPipeline {
        capture_layout,
        capture_pipeline_id,
        present_layout,
        sampler,
        shader: shader.0.clone(),
    });
}

#[derive(PartialEq, Eq, Hash, Clone, Copy)]
struct VrMirrorPresentPipelineKey {
    target_format: TextureFormat,
}

impl SpecializedRenderPipeline for VrMirrorPipeline {
    type Key = VrMirrorPresentPipelineKey;

    fn specialize(&self, key: Self::Key) -> RenderPipelineDescriptor {
        RenderPipelineDescriptor {
            label: Some("vr_mirror_present_pipeline".into()),
            layout: vec![self.present_layout.clone()],
            vertex: VertexState {
                shader: self.shader.clone(),
                shader_defs: vec![],
                entry_point: Some("vertex_fullscreen".into()),
                buffers: vec![],
            },
            fragment: Some(FragmentState {
                shader: self.shader.clone(),
                shader_defs: vec![],
                entry_point: Some("present_mirror".into()),
                targets: vec![Some(ColorTargetState {
                    format: key.target_format,
                    blend: None,
                    write_mask: ColorWrites::ALL,
                })],
            }),
            primitive: PrimitiveState::default(),
            depth_stencil: None,
            multisample: Default::default(),
            immediate_size: 0,
            zero_initialize_workgroup_memory: false,
        }
    }
}

fn ensure_eye_staging_slot(
    slot: &mut Option<MirrorEyeSlot>,
    render_device: &RenderDevice,
    size: UVec2,
    label: &'static str,
) {
    let clamped = UVec2::new(size.x.max(2), size.y.max(2));
    if slot.as_ref().is_some_and(|s| s.size == clamped) {
        return;
    }
    let texture = render_device.create_texture(&TextureDescriptor {
        label: Some(label),
        size: Extent3d {
            width: clamped.x,
            height: clamped.y,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: TextureDimension::D2,
        format: vr_mirror_staging_format(),
        usage: TextureUsages::TEXTURE_BINDING | TextureUsages::RENDER_ATTACHMENT,
        view_formats: &[],
    });
    let view = texture.create_view(&TextureViewDescriptor::default());
    *slot = Some(MirrorEyeSlot {
        _texture: texture,
        view,
        size: clamped,
        has_frame: AtomicBool::new(false),
    });
}

fn prepare_vr_mirror_views(
    mut commands: Commands,
    render_device: Res<RenderDevice>,
    pipeline: Res<VrMirrorPipeline>,
    pipeline_cache: Res<PipelineCache>,
    mut pipelines: ResMut<SpecializedRenderPipelines<VrMirrorPipeline>>,
    mut staging: ResMut<VrMirrorStagingBuffers>,
    eye_views: Query<(&ViewTarget, &VrMirrorCaptureSource)>,
    present_views: Query<(Entity, &ViewTarget), With<VrMirrorUniform>>,
) {
    for (view_target, source) in &eye_views {
        if !source.active {
            continue;
        }
        let extent = view_target.main_texture().size();
        let eye_size = UVec2::new(extent.width, extent.height);
        match source.hand {
            HandSide::Left => ensure_eye_staging_slot(
                &mut staging.left,
                &render_device,
                eye_size,
                "vr_mirror_left_staging",
            ),
            HandSide::Right => ensure_eye_staging_slot(
                &mut staging.right,
                &render_device,
                eye_size,
                "vr_mirror_right_staging",
            ),
        }
    }

    for (entity, view_target) in &present_views {
        let pipeline_id = pipelines.specialize(
            &pipeline_cache,
            &pipeline,
            VrMirrorPresentPipelineKey {
                target_format: view_target.main_texture_format(),
            },
        );
        commands
            .entity(entity)
            .insert(VrMirrorPresentPipelineId(pipeline_id));
    }
}

fn vr_mirror_capture_eye_pass(
    view: ViewQuery<(&ViewTarget, &VrMirrorCaptureSource)>,
    pipeline: Res<VrMirrorPipeline>,
    pipeline_cache: Res<PipelineCache>,
    staging: Res<VrMirrorStagingBuffers>,
    mut ctx: RenderContext,
) {
    let (view_target, source) = view.into_inner();
    if !source.active {
        return;
    }
    let Some(capture_pipeline) = pipeline_cache.get_render_pipeline(pipeline.capture_pipeline_id)
    else {
        return;
    };
    let slot = match source.hand {
        HandSide::Left => staging.left.as_ref(),
        HandSide::Right => staging.right.as_ref(),
    };
    let Some(slot) = slot else {
        return;
    };

    // Sample `main_texture_view()` WITHOUT calling `post_process_write()` so the XR eye ViewTarget
    // stays intact for OpenXR upscaling while capturing all post-processing (Vignette, PSE, Photic).
    let bind_group = ctx.render_device().create_bind_group(
        "vr_mirror_capture_bind_group",
        &pipeline_cache.get_bind_group_layout(&pipeline.capture_layout),
        &BindGroupEntries::sequential((view_target.main_texture_view(), &pipeline.sampler)),
    );

    let mut pass = ctx.begin_tracked_render_pass(RenderPassDescriptor {
        label: Some("vr_mirror_capture_eye_pass"),
        color_attachments: &[Some(RenderPassColorAttachment {
            view: &slot.view,
            depth_slice: None,
            resolve_target: None,
            ops: Operations::default(),
        })],
        depth_stencil_attachment: None,
        timestamp_writes: None,
        occlusion_query_set: None,
        multiview_mask: None,
    });
    pass.set_render_pipeline(capture_pipeline);
    pass.set_bind_group(0, &bind_group, &[]);
    pass.draw(0..3, 0..1);
    slot.has_frame.store(true, Ordering::Release);
}

fn vr_mirror_present_post_process(
    view: ViewQuery<(
        &ViewTarget,
        &VrMirrorPresentPipelineId,
        &DynamicUniformIndex<VrMirrorUniform>,
    )>,
    pipeline: Res<VrMirrorPipeline>,
    pipeline_cache: Res<PipelineCache>,
    uniforms: Res<ComponentUniforms<VrMirrorUniform>>,
    staging: Res<VrMirrorStagingBuffers>,
    mut ctx: RenderContext,
) {
    let (view_target, pipeline_id, uniform_index) = view.into_inner();
    let (Some(present_pipeline), Some(uniform_binding)) = (
        pipeline_cache.get_render_pipeline(pipeline_id.0),
        uniforms.uniforms().binding(),
    ) else {
        return;
    };

    let left_view = staging
        .left
        .as_ref()
        .filter(|s| s.has_frame.load(Ordering::Acquire))
        .map(|s| &s.view)
        .unwrap_or(&staging.fallback_view);
    let right_view = staging
        .right
        .as_ref()
        .filter(|s| s.has_frame.load(Ordering::Acquire))
        .map(|s| &s.view)
        .unwrap_or(&staging.fallback_view);

    let post_process = view_target.post_process_write();
    let bind_group = ctx.render_device().create_bind_group(
        "vr_mirror_present_bind_group",
        &pipeline_cache.get_bind_group_layout(&pipeline.present_layout),
        &BindGroupEntries::sequential((left_view, &pipeline.sampler, right_view, uniform_binding)),
    );

    let mut pass = ctx.begin_tracked_render_pass(RenderPassDescriptor {
        label: Some("vr_mirror_present_pass"),
        color_attachments: &[Some(RenderPassColorAttachment {
            view: post_process.destination,
            depth_slice: None,
            resolve_target: None,
            ops: Operations::default(),
        })],
        depth_stencil_attachment: None,
        timestamp_writes: None,
        occlusion_query_set: None,
        multiview_mask: None,
    });
    pass.set_render_pipeline(present_pipeline);
    pass.set_bind_group(0, &bind_group, &[uniform_index.index()]);
    pass.draw(0..3, 0..1);
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::camera::Camera3d;
    use bevy::ecs::system::RunSystemOnce;
    use bevy::math::UVec2;
    use bevy::ui::IsDefaultUiCamera;
    use bevy::window::WindowResolution;

    #[test]
    fn vr_mirror_framing_uv_math_handles_fill_fit_stereo_and_bounds() {
        // FillCrop on wider 16:9 window from 1:1 eye texture crops top/bottom around optical center.
        let (_, center) = compute_vr_mirror_sample_uv(
            Vec2::new(0.5, 0.5),
            VrMirrorMode::LeftEye,
            VrMirrorFraming::FillCrop,
            1.0,
            16.0 / 9.0,
            Vec2::new(0.5, 0.5),
            Vec2::new(0.5, 0.5),
        )
        .expect("center valid");
        assert!((center - Vec2::new(0.5, 0.5)).length() < 1e-5);

        // Extreme optical center clamps inside crop window without exceeding [0, 1].
        let (_, top_edge) = compute_vr_mirror_sample_uv(
            Vec2::new(0.0, 0.0),
            VrMirrorMode::LeftEye,
            VrMirrorFraming::FillCrop,
            1.0,
            16.0 / 9.0,
            Vec2::new(0.5, 0.02),
            Vec2::new(0.5, 0.5),
        )
        .expect("top edge valid");
        assert!(top_edge.y >= 0.0 && top_edge.y < 0.05);

        // FitFullEye on 16:9 window with 1:1 eye has pillarboxes on far left/right and maps middle [0..1].
        assert!(
            compute_vr_mirror_sample_uv(
                Vec2::new(0.05, 0.5),
                VrMirrorMode::LeftEye,
                VrMirrorFraming::FitFullEye,
                1.0,
                16.0 / 9.0,
                Vec2::new(0.5, 0.5),
                Vec2::new(0.5, 0.5),
            )
            .is_none()
        );
        let (hand_mid, fit_mid) = compute_vr_mirror_sample_uv(
            Vec2::new(0.5, 0.5),
            VrMirrorMode::RightEye,
            VrMirrorFraming::FitFullEye,
            1.0,
            16.0 / 9.0,
            Vec2::new(0.5, 0.5),
            Vec2::new(0.5, 0.5),
        )
        .expect("fit mid valid");
        assert_eq!(hand_mid, HandSide::Right);
        assert!((fit_mid - Vec2::new(0.5, 0.5)).length() < 1e-5);

        // StereoBoth selects Left for u < 0.5, Right for u > 0.5, and seam around 0.5 -> None.
        let (h_l, _) = compute_vr_mirror_sample_uv(
            Vec2::new(0.25, 0.5),
            VrMirrorMode::StereoBoth,
            VrMirrorFraming::FillCrop,
            1.0,
            16.0 / 9.0,
            Vec2::new(0.5, 0.5),
            Vec2::new(0.5, 0.5),
        )
        .expect("left half");
        let (h_r, _) = compute_vr_mirror_sample_uv(
            Vec2::new(0.75, 0.5),
            VrMirrorMode::StereoBoth,
            VrMirrorFraming::FillCrop,
            1.0,
            16.0 / 9.0,
            Vec2::new(0.5, 0.5),
            Vec2::new(0.5, 0.5),
        )
        .expect("right half");
        assert_eq!(h_l, HandSide::Left);
        assert_eq!(h_r, HandSide::Right);
        assert!(
            compute_vr_mirror_sample_uv(
                Vec2::new(0.5, 0.5),
                VrMirrorMode::StereoBoth,
                VrMirrorFraming::FillCrop,
                1.0,
                16.0 / 9.0,
                Vec2::new(0.5, 0.5),
                Vec2::new(0.5, 0.5),
            )
            .is_none()
        );
        assert!(
            compute_vr_mirror_sample_uv(
                Vec2::new(0.5, 0.5),
                VrMirrorMode::Off,
                VrMirrorFraming::FillCrop,
                1.0,
                16.0 / 9.0,
                Vec2::new(0.5, 0.5),
                Vec2::new(0.5, 0.5),
            )
            .is_none()
        );
    }

    #[test]
    fn vr_mirror_remains_dormant_in_desktop_mode_and_cycles_cleanly_in_openxr() {
        // 1. DesktopSimulator -> zero VrMirrorCamera spawned, F8/F7 ignored.
        let mut desktop_app = App::new();
        desktop_app
            .insert_resource(XrBackendMode::DesktopSimulator)
            .init_resource::<ComfortConfig>()
            .init_resource::<VrMirrorCameraState>()
            .init_resource::<ButtonInput<KeyCode>>()
            .add_systems(Startup, setup_vr_mirror_camera)
            .add_systems(
                Update,
                (handle_vr_mirror_hotkeys, sync_vr_mirror_state).chain(),
            );
        desktop_app.update();
        assert_eq!(
            desktop_app
                .world_mut()
                .query_filtered::<Entity, With<VrMirrorCamera>>()
                .iter(desktop_app.world())
                .count(),
            0
        );
        desktop_app
            .world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .press(KeyCode::F8);
        desktop_app.update();
        assert_eq!(
            desktop_app
                .world()
                .resource::<ComfortConfig>()
                .vr_mirror_mode,
            VrMirrorMode::LeftEye
        );

        // 2. OpenXR -> spawns VrMirrorCamera WITHOUT IsDefaultUiCamera, selectively captures eye(s),
        // blanks for 3 frames then deactivates on Off, and skips cleanly when minimized.
        let mut xr_app = App::new();
        xr_app
            .insert_resource(XrBackendMode::OpenXr)
            .init_resource::<ComfortConfig>()
            .insert_resource(XrMirrorRuntimeState {
                should_render: true,
                left_optical_center_uv: Vec2::new(0.54, 0.46),
                right_optical_center_uv: Vec2::new(0.46, 0.46),
                eye_resolution: UVec2::new(2048, 2048),
            })
            .init_resource::<VrMirrorCameraState>()
            .init_resource::<ButtonInput<KeyCode>>()
            .add_systems(Startup, setup_vr_mirror_camera)
            .add_systems(
                Update,
                (handle_vr_mirror_hotkeys, sync_vr_mirror_state).chain(),
            );

        let win_entity = xr_app
            .world_mut()
            .spawn((
                PrimaryWindow,
                Window {
                    resolution: WindowResolution::new(1280, 720),
                    ..Default::default()
                },
            ))
            .id();
        let eye_l = xr_app
            .world_mut()
            .spawn((Camera3d::default(), XrEyeCamera(HandSide::Left)))
            .id();
        let eye_r = xr_app
            .world_mut()
            .spawn((Camera3d::default(), XrEyeCamera(HandSide::Right)))
            .id();

        xr_app.update();

        let (mirror_entity, mirror_cam, is_default_ui) = xr_app
            .world_mut()
            .query_filtered::<(Entity, &Camera, Option<&IsDefaultUiCamera>), With<VrMirrorCamera>>()
            .single(xr_app.world())
            .map(|(e, c, d)| (e, c.is_active, d.is_some()))
            .expect("VrMirrorCamera spawned in OpenXR mode");
        assert!(mirror_cam);
        assert!(
            !is_default_ui,
            "VrMirrorCamera must NEVER carry IsDefaultUiCamera"
        );
        assert!(
            xr_app
                .world()
                .get::<VrMirrorCaptureSource>(eye_l)
                .expect("left capture")
                .active
        );
        assert!(
            !xr_app
                .world()
                .get::<VrMirrorCaptureSource>(eye_r)
                .expect("right capture")
                .active
        );

        // Toggle F7 framing -> FitFullEye.
        {
            let mut keys = xr_app.world_mut().resource_mut::<ButtonInput<KeyCode>>();
            keys.press(KeyCode::F7);
        }
        xr_app.update();
        assert_eq!(
            xr_app.world().resource::<ComfortConfig>().vr_mirror_framing,
            VrMirrorFraming::FitFullEye
        );
        xr_app
            .world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .reset_all();

        // Cycle F8: LeftEye -> RightEye -> StereoBoth -> Off -> LeftEye.
        let press_f8 = |app: &mut App| {
            app.world_mut()
                .resource_mut::<ButtonInput<KeyCode>>()
                .press(KeyCode::F8);
            app.update();
            app.world_mut()
                .resource_mut::<ButtonInput<KeyCode>>()
                .reset_all();
        };

        press_f8(&mut xr_app);
        assert_eq!(
            xr_app.world().resource::<ComfortConfig>().vr_mirror_mode,
            VrMirrorMode::RightEye
        );
        assert!(
            !xr_app
                .world()
                .get::<VrMirrorCaptureSource>(eye_l)
                .unwrap()
                .active
        );
        assert!(
            xr_app
                .world()
                .get::<VrMirrorCaptureSource>(eye_r)
                .unwrap()
                .active
        );

        press_f8(&mut xr_app);
        assert_eq!(
            xr_app.world().resource::<ComfortConfig>().vr_mirror_mode,
            VrMirrorMode::StereoBoth
        );
        assert!(
            xr_app
                .world()
                .get::<VrMirrorCaptureSource>(eye_l)
                .unwrap()
                .active
        );
        assert!(
            xr_app
                .world()
                .get::<VrMirrorCaptureSource>(eye_r)
                .unwrap()
                .active
        );

        // Off -> captures stop immediately, camera flushes 3 privacy blank frames then deactivates.
        press_f8(&mut xr_app);
        assert_eq!(
            xr_app.world().resource::<ComfortConfig>().vr_mirror_mode,
            VrMirrorMode::Off
        );
        assert!(
            !xr_app
                .world()
                .get::<VrMirrorCaptureSource>(eye_l)
                .unwrap()
                .active
        );
        assert!(
            !xr_app
                .world()
                .get::<VrMirrorCaptureSource>(eye_r)
                .unwrap()
                .active
        );
        for _ in 0..3 {
            xr_app.update();
        }
        assert!(
            !xr_app
                .world()
                .get::<Camera>(mirror_entity)
                .unwrap()
                .is_active
        );

        // Back to LeftEye, then minimize window (0x0) -> both capture & mirror camera pause cleanly.
        press_f8(&mut xr_app);
        assert_eq!(
            xr_app.world().resource::<ComfortConfig>().vr_mirror_mode,
            VrMirrorMode::LeftEye
        );
        assert!(
            xr_app
                .world()
                .get::<Camera>(mirror_entity)
                .unwrap()
                .is_active
        );
        let _ = xr_app
            .world_mut()
            .run_system_once(move |mut w: Query<&mut Window>| {
                if let Ok(mut win) = w.get_mut(win_entity) {
                    win.resolution.set_physical_resolution(0, 0);
                }
            });
        xr_app.update();
        assert!(
            !xr_app
                .world()
                .get::<VrMirrorCaptureSource>(eye_l)
                .unwrap()
                .active
        );
        assert!(
            !xr_app
                .world()
                .get::<Camera>(mirror_entity)
                .unwrap()
                .is_active
        );
    }

    #[test]
    fn vr_mirror_pauses_eye_capture_during_headset_suspend_and_resumes_cleanly() {
        let mut app = App::new();
        app.insert_resource(XrBackendMode::OpenXr)
            .init_resource::<ComfortConfig>()
            .insert_resource(XrMirrorRuntimeState {
                should_render: true,
                left_optical_center_uv: Vec2::new(0.5, 0.5),
                right_optical_center_uv: Vec2::new(0.5, 0.5),
                eye_resolution: UVec2::new(2048, 2048),
            })
            .init_resource::<VrMirrorCameraState>()
            .add_systems(Startup, setup_vr_mirror_camera)
            .add_systems(Update, sync_vr_mirror_state);

        app.world_mut().spawn((
            PrimaryWindow,
            Window {
                resolution: WindowResolution::new(1280, 720),
                ..Default::default()
            },
        ));
        let eye_l = app
            .world_mut()
            .spawn((Camera3d::default(), XrEyeCamera(HandSide::Left)))
            .id();

        app.update();
        assert!(
            app.world()
                .get::<VrMirrorCaptureSource>(eye_l)
                .unwrap()
                .active
        );

        // Headset removed -> should_render becomes false: eye capture stops immediately while mirror
        // remains active in dimmed 0.42x standby showing the last valid frame.
        app.world_mut()
            .resource_mut::<XrMirrorRuntimeState>()
            .should_render = false;
        app.update();

        assert!(
            !app.world()
                .get::<VrMirrorCaptureSource>(eye_l)
                .unwrap()
                .active,
            "mirror eye capture must pause while HMD is suspended"
        );
        let standby_uniform = app
            .world_mut()
            .query_filtered::<&VrMirrorUniform, With<VrMirrorCamera>>()
            .single(app.world())
            .copied()
            .expect("mirror uniform");
        assert!((standby_uniform.state_params.x - 1.0).abs() < 1e-5);
        assert!((standby_uniform.state_params.z - 0.42).abs() < 1e-5);

        // Headset placed back on -> capture resumes cleanly at full brightness.
        app.world_mut()
            .resource_mut::<XrMirrorRuntimeState>()
            .should_render = true;
        app.update();
        assert!(
            app.world()
                .get::<VrMirrorCaptureSource>(eye_l)
                .unwrap()
                .active
        );
    }

    #[test]
    fn gpu_vr_mirror_capture_and_present_render_all_modes_accurately() {
        let instance =
            wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle_from_env());
        let Some(adapter) = futures_lite::future::block_on(instance.request_adapter(
            &wgpu::RequestAdapterOptions {
                power_preference: wgpu::PowerPreference::HighPerformance,
                compatible_surface: None,
                force_fallback_adapter: false,
            },
        ))
        .ok() else {
            return;
        };

        let (device, queue) = futures_lite::future::block_on(
            adapter.request_device(&wgpu::DeviceDescriptor::default()),
        )
        .expect("wgpu device");

        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("vr_mirror_test_wgsl"),
            source: wgpu::ShaderSource::Wgsl(VR_MIRROR_WGSL.into()),
        });

        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });

        let tex_entry = |binding: u32| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable: true },
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
            count: None,
        };

        let capture_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("capture_bgl"),
            entries: &[
                tex_entry(0),
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });
        let present_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("present_bgl"),
            entries: &[
                tex_entry(0),
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
                tex_entry(2),
                wgpu::BindGroupLayoutEntry {
                    binding: 3,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
            ],
        });

        let capture_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("capture_layout"),
            bind_group_layouts: &[Some(&capture_bgl)],
            immediate_size: 0,
        });
        let present_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("present_layout"),
            bind_group_layouts: &[Some(&present_bgl)],
            immediate_size: 0,
        });

        let format = wgpu::TextureFormat::Rgba8UnormSrgb;
        let capture_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("capture_pipeline"),
            layout: Some(&capture_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vertex_fullscreen"),
                buffers: &[],
                compilation_options: Default::default(),
            },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("capture_eye"),
                targets: &[Some(wgpu::ColorTargetState {
                    format,
                    blend: None,
                    write_mask: wgpu::ColorWrites::ALL,
                })],
                compilation_options: Default::default(),
            }),
            primitive: Default::default(),
            depth_stencil: None,
            multisample: Default::default(),
            multiview_mask: None,
            cache: None,
        });

        let present_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("present_pipeline"),
            layout: Some(&present_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vertex_fullscreen"),
                buffers: &[],
                compilation_options: Default::default(),
            },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("present_mirror"),
                targets: &[Some(wgpu::ColorTargetState {
                    format,
                    blend: None,
                    write_mask: wgpu::ColorWrites::ALL,
                })],
                compilation_options: Default::default(),
            }),
            primitive: Default::default(),
            depth_stencil: None,
            multisample: Default::default(),
            multiview_mask: None,
            cache: None,
        });

        let make_tex = |rgba: Option<[u8; 4]>, width: u32, height: u32| {
            let tex = device.create_texture(&wgpu::TextureDescriptor {
                label: None,
                size: wgpu::Extent3d {
                    width,
                    height,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage: wgpu::TextureUsages::TEXTURE_BINDING
                    | wgpu::TextureUsages::COPY_DST
                    | wgpu::TextureUsages::COPY_SRC
                    | wgpu::TextureUsages::RENDER_ATTACHMENT,
                view_formats: &[],
            });
            if let Some(px) = rgba {
                let mut data = Vec::with_capacity((width * height * 4) as usize);
                for _ in 0..(width * height) {
                    data.extend_from_slice(&px);
                }
                queue.write_texture(
                    tex.as_image_copy(),
                    &data,
                    wgpu::TexelCopyBufferLayout {
                        offset: 0,
                        bytes_per_row: Some(width * 4),
                        rows_per_image: Some(height),
                    },
                    wgpu::Extent3d {
                        width,
                        height,
                        depth_or_array_layers: 1,
                    },
                );
            }
            tex
        };

        // Raw red left eye source & blue right eye source copied via `capture_eye` into staging!
        let src_left = make_tex(Some([230, 30, 30, 255]), 16, 16);
        let src_right = make_tex(Some([30, 40, 235, 255]), 16, 16);
        let stage_left = make_tex(None, 16, 16);
        let stage_right = make_tex(None, 16, 16);

        for (src, dst) in [(&src_left, &stage_left), (&src_right, &stage_right)] {
            let src_view = src.create_view(&Default::default());
            let dst_view = dst.create_view(&Default::default());
            let bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: None,
                layout: &capture_bgl,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::TextureView(&src_view),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::Sampler(&sampler),
                    },
                ],
            });
            let mut enc = device.create_command_encoder(&Default::default());
            {
                let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: None,
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: &dst_view,
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    ..Default::default()
                });
                pass.set_pipeline(&capture_pipeline);
                pass.set_bind_group(0, &bg, &[]);
                pass.draw(0..3, 0..1);
            }
            queue.submit([enc.finish()]);
        }

        let stage_l_view = stage_left.create_view(&Default::default());
        let stage_r_view = stage_right.create_view(&Default::default());

        let render_and_read = |uniform: VrMirrorUniform| -> Vec<u8> {
            let w = 64u32;
            let h = 16u32;
            let out_tex = make_tex(None, w, h);
            let out_view = out_tex.create_view(&Default::default());
            let uniform_bytes: [u8; 48] = [
                uniform.mode_params.x,
                uniform.mode_params.y,
                uniform.mode_params.z,
                uniform.mode_params.w,
                uniform.eye_params.x,
                uniform.eye_params.y,
                uniform.eye_params.z,
                uniform.eye_params.w,
                uniform.state_params.x,
                uniform.state_params.y,
                uniform.state_params.z,
                uniform.state_params.w,
            ]
            .into_iter()
            .flat_map(f32::to_le_bytes)
            .collect::<Vec<_>>()
            .try_into()
            .unwrap();

            let ubo = device.create_buffer(&wgpu::BufferDescriptor {
                label: None,
                size: 48,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            queue.write_buffer(&ubo, 0, &uniform_bytes);

            let bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: None,
                layout: &present_bgl,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::TextureView(&stage_l_view),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::Sampler(&sampler),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: wgpu::BindingResource::TextureView(&stage_r_view),
                    },
                    wgpu::BindGroupEntry {
                        binding: 3,
                        resource: ubo.as_entire_binding(),
                    },
                ],
            });

            let read_buf = device.create_buffer(&wgpu::BufferDescriptor {
                label: None,
                size: (w * h * 4) as u64,
                usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                mapped_at_creation: false,
            });

            let mut enc = device.create_command_encoder(&Default::default());
            {
                let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: None,
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: &out_view,
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    ..Default::default()
                });
                pass.set_pipeline(&present_pipeline);
                pass.set_bind_group(0, &bg, &[]);
                pass.draw(0..3, 0..1);
            }
            enc.copy_texture_to_buffer(
                out_tex.as_image_copy(),
                wgpu::TexelCopyBufferInfo {
                    buffer: &read_buf,
                    layout: wgpu::TexelCopyBufferLayout {
                        offset: 0,
                        bytes_per_row: Some(w * 4),
                        rows_per_image: Some(h),
                    },
                },
                wgpu::Extent3d {
                    width: w,
                    height: h,
                    depth_or_array_layers: 1,
                },
            );
            queue.submit([enc.finish()]);
            let slice = read_buf.slice(..);
            slice.map_async(wgpu::MapMode::Read, |_| {});
            let _ = device.poll(wgpu::PollType::Wait {
                submission_index: None,
                timeout: None,
            });
            let data = slice.get_mapped_range().to_vec();
            read_buf.unmap();
            data
        };

        let sample_px = |buf: &[u8], x: usize, y: usize| -> [u8; 3] {
            let idx = (y * 64 + x) * 4;
            [buf[idx], buf[idx + 1], buf[idx + 2]]
        };

        // StereoBoth: left quarter red, right quarter blue.
        let stereo = render_and_read(VrMirrorUniform {
            mode_params: Vec4::new(3.0, 0.0, 1.0, 16.0 / 9.0),
            ..Default::default()
        });
        let left_px = sample_px(&stereo, 16, 8);
        let right_px = sample_px(&stereo, 48, 8);
        assert!(
            left_px[0] > 180 && left_px[2] < 60,
            "expected red left eye: {left_px:?}"
        );
        assert!(
            right_px[2] > 180 && right_px[0] < 60,
            "expected blue right eye: {right_px:?}"
        );

        // RightEye + FitFullEye on wide aspect -> edge pillarbox matte dark, center blue.
        let fit = render_and_read(VrMirrorUniform {
            mode_params: Vec4::new(2.0, 1.0, 1.0, 2.0),
            ..Default::default()
        });
        let pillar = sample_px(&fit, 2, 8);
        let center_r = sample_px(&fit, 32, 8);
        assert!(pillar[2] < 30, "expected dark pillarbox: {pillar:?}");
        assert!(
            center_r[2] > 180,
            "expected blue eye in center: {center_r:?}"
        );

        // Off mode -> uniform dark privacy matte across entire frame.
        let off = render_and_read(VrMirrorUniform {
            mode_params: Vec4::new(0.0, 0.0, 1.0, 16.0 / 9.0),
            ..Default::default()
        });
        let off_px = sample_px(&off, 32, 8);
        assert!(
            off_px[0] < 20 && off_px[1] < 20 && off_px[2] < 25,
            "expected dark privacy matte when Off: {off_px:?}"
        );
    }

    #[test]
    fn pause_overlay_exposes_vr_mirror_toggle_only_in_openxr_mode() {
        use crate::pause_overlay::{
            PauseLabel, PauseOverlayAction, enter_pause_overlay, handle_pause_photic_controls,
        };
        use bevy::ui::Interaction;
        use bevy::ui::widget::Text;

        // 1. DesktopSimulator -> CycleVrMirrorMode button is NOT spawned in PausedSafeOverlay.
        let mut desktop_app = App::new();
        desktop_app
            .insert_resource(XrBackendMode::DesktopSimulator)
            .init_resource::<ComfortConfig>()
            .add_systems(Startup, enter_pause_overlay);
        desktop_app.update();
        assert_eq!(
            desktop_app
                .world_mut()
                .query::<&PauseOverlayAction>()
                .iter(desktop_app.world())
                .filter(|a| **a == PauseOverlayAction::CycleVrMirrorMode)
                .count(),
            0
        );

        // 2. OpenXR -> spawns CycleVrMirrorMode button and clicking it cycles ComfortConfig + label.
        let mut xr_app = App::new();
        xr_app
            .insert_resource(XrBackendMode::OpenXr)
            .init_resource::<ComfortConfig>()
            .add_systems(Startup, enter_pause_overlay)
            .add_systems(Update, handle_pause_photic_controls);
        xr_app.update();

        let btn_entity = xr_app
            .world_mut()
            .query::<(Entity, &PauseOverlayAction)>()
            .iter(xr_app.world())
            .find_map(|(e, a)| (*a == PauseOverlayAction::CycleVrMirrorMode).then_some(e))
            .expect("CycleVrMirrorMode button in OpenXR Pause Overlay");

        *xr_app
            .world_mut()
            .entity_mut(btn_entity)
            .get_mut::<Interaction>()
            .expect("Interaction") = Interaction::Pressed;
        xr_app.update();
        assert_eq!(
            xr_app.world().resource::<ComfortConfig>().vr_mirror_mode,
            VrMirrorMode::RightEye
        );
        let label = xr_app
            .world_mut()
            .query::<(&PauseLabel, &Text)>()
            .iter(xr_app.world())
            .find_map(|(tag, t)| (*tag == PauseLabel::VrMirrorMode).then(|| t.0.clone()))
            .expect("VrMirrorMode label");
        assert!(label.contains("Right Eye"), "got label: {label}");
    }
}
