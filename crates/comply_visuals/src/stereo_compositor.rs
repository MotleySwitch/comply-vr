use bevy::app::{App, Plugin, PreUpdate, Startup, Update};
use bevy::asset::{Assets, Handle, RenderAssetUsages};
use bevy::camera::visibility::{InheritedVisibility, RenderLayers};
use bevy::camera::{
    Camera, Camera2d, ClearColorConfig, ImageRenderTarget, Projection, RenderTarget,
};
use bevy::color::Color;
use bevy::core_pipeline::schedule::{Core2d, Core2dSystems};
use bevy::core_pipeline::tonemapping::{Tonemapping, tonemapping};
use bevy::ecs::change_detection::DetectChangesMut;
use bevy::ecs::component::Component;
use bevy::ecs::entity::Entity;
use bevy::ecs::query::{With, Without};
use bevy::ecs::resource::Resource;
use bevy::ecs::schedule::IntoScheduleConfigs;
use bevy::ecs::system::{Commands, Query, Res, ResMut};
use bevy::image::{Image, ImageAddressMode, ImageFilterMode, ImageSampler, ImageSamplerDescriptor};
use bevy::input::ButtonInput;
use bevy::input::keyboard::KeyCode;
use bevy::input::mouse::MouseButton;
use bevy::math::{UVec2, Vec2, Vec4};
use bevy::render::camera::ExtractedCamera;
use bevy::render::extract_component::{
    ComponentUniforms, DynamicUniformIndex, ExtractComponent, ExtractComponentPlugin,
    UniformComponentPlugin,
};
use bevy::render::render_asset::RenderAssets;
use bevy::render::render_resource::binding_types::{sampler, texture_2d, uniform_buffer};
use bevy::render::render_resource::{
    BindGroupEntries, BindGroupLayoutDescriptor, BindGroupLayoutEntries, CachedRenderPipelineId,
    ColorTargetState, ColorWrites, Extent3d, FilterMode, FragmentState, MipmapFilterMode,
    Operations, PipelineCache, PrimitiveState, RenderPassColorAttachment, RenderPassDescriptor,
    RenderPipelineDescriptor, Sampler, SamplerBindingType, SamplerDescriptor, ShaderStages,
    ShaderType, SpecializedRenderPipeline, SpecializedRenderPipelines, TextureDimension,
    TextureFormat, TextureSampleType, TextureUsages, VertexState,
};
use bevy::render::renderer::{RenderContext, RenderDevice, ViewQuery};
use bevy::render::texture::GpuImage;
use bevy::render::view::ViewTarget;
use bevy::render::view::window::create_surfaces;
use bevy::render::{GpuResourceAppExt, Render, RenderApp, RenderStartup, RenderSystems};
use bevy::shader::Shader;
use bevy::ui::widget::Button;
use bevy::ui::{
    CalculatedClip, ComputedNode, Interaction, IsDefaultUiCamera, UiGlobalTransform, UiStack,
    UiSystems,
};
use bevy::window::{CursorOptions, MonitorSelection, PrimaryWindow, Window, WindowMode, WindowRef};
use comply_safety::{ComfortConfig, ComplySet, StereoDesktopMode};
use comply_xr::{
    DesktopMonoCamera, DesktopStereoEye, HandSide, XrBackendMode, compute_stereo_eye_aspect,
};
use tracing::info;

/// Embedded WGSL source for `assets/shaders/sbs_compositor.wgsl`.
pub const SBS_COMPOSITOR_WGSL: &str = include_str!("../../../assets/shaders/sbs_compositor.wgsl");

/// Default offscreen per-eye & UI texture resolution (`1920x1080` matching RayNeo `3840x1080` Full-SBS).
pub const DEFAULT_STEREO_EYE_WIDTH: u32 = 1920;
pub const DEFAULT_STEREO_EYE_HEIGHT: u32 = 1080;

/// GPU uniform layout matching `assets/shaders/sbs_compositor.wgsl`.
#[derive(Component, Debug, Clone, Copy, ShaderType, PartialEq, ExtractComponent)]
pub struct SbsCompositorUniform {
    /// `x = mode (1 FullSbs, 2 HalfSbs, 3 TopBottom)`, `y = swap_eyes`, `z = disparity_uv`, `w = cursor_visible`
    pub mode_params: Vec4,
    /// `x = cursor_u`, `y = cursor_v`, `z = eye_aspect`, `w = reserved`
    pub cursor_params: Vec4,
}

impl Default for SbsCompositorUniform {
    fn default() -> Self {
        Self {
            mode_params: Vec4::new(1.0, 0.0, 8.0 / 1920.0, 1.0),
            cursor_params: Vec4::new(0.5, 0.5, 16.0 / 9.0, 0.0),
        }
    }
}

/// Extracted image handles referenced by the Core2d SBS compositor render pass.
#[derive(Component, Debug, Clone, ExtractComponent)]
pub struct SbsCompositorTargets {
    pub left_eye_image: Handle<Image>,
    pub right_eye_image: Handle<Image>,
    pub ui_image: Handle<Image>,
}

/// Main-world resource owning the offscreen per-eye and UI render target textures.
#[derive(Resource, Debug, Clone)]
pub struct StereoDesktopTargets {
    pub left_eye_image: Handle<Image>,
    pub right_eye_image: Handle<Image>,
    pub ui_image: Handle<Image>,
    pub eye_size: UVec2,
    pub ui_size: UVec2,
}

/// Marker on the offscreen `Camera2d` receiving all `bevy_ui` screens while SBS mode is active.
#[derive(Component, Debug, Clone, Copy)]
pub struct StereoUiCamera;

/// Marker on the final window `Camera2d` executing `sbs_compositor.wgsl`.
#[derive(Component, Debug, Clone, Copy)]
pub struct StereoCompositorCamera;

/// Live remapped pointer state in stereoscopic UI space (`0..1` UV + physical pixels of `ui_image`).
#[derive(Resource, Debug, Clone, Copy, Default)]
pub struct StereoUiCursorState {
    pub normalized_uv: Vec2,
    pub ui_physical_pos: Vec2,
    pub visible: bool,
    /// Button entity currently held down by the left mouse button in SBS UI space
    /// (persists across frames without re-triggering single-click `Changed<Interaction>`).
    pub pressed_button: Option<Entity>,
}

/// Computes target offscreen per-eye resolution for the current window size and [`StereoDesktopMode`].
pub fn compute_stereo_target_size(mode: StereoDesktopMode, win_w: u32, win_h: u32) -> UVec2 {
    let w = win_w.max(64);
    let h = win_h.max(64);
    match mode {
        StereoDesktopMode::FullSbs | StereoDesktopMode::HalfSbs => UVec2::new((w / 2).max(32), h),
        StereoDesktopMode::TopBottom => UVec2::new(w, (h / 2).max(32)),
        StereoDesktopMode::Off => UVec2::new(DEFAULT_STEREO_EYE_WIDTH, DEFAULT_STEREO_EYE_HEIGHT),
    }
}

/// Computes target offscreen UI resolution preserving full display aspect ratio so Half-SBS
/// and Top-Bottom modes never stretch or clip `bevy_ui` layouts.
pub fn compute_stereo_ui_size(mode: StereoDesktopMode, win_w: u32, win_h: u32) -> UVec2 {
    let w = win_w.max(64);
    let h = win_h.max(64);
    match mode {
        StereoDesktopMode::FullSbs => UVec2::new((w / 2).max(64), h),
        StereoDesktopMode::HalfSbs | StereoDesktopMode::TopBottom => UVec2::new(w, h),
        StereoDesktopMode::Off => UVec2::new(2, 2),
    }
}

/// Remaps a window-space pointer coordinate `(wx, wy)` from either stereo half into shared UI space.
///
/// Returns `(normalized_uv, ui_physical_pos)` where `normalized_uv` is in `[0..1]^2` and
/// `ui_physical_pos` is in physical pixels of `ui_size`.
pub fn remap_window_cursor_to_stereo_ui(
    mode: StereoDesktopMode,
    window_pos: Vec2,
    window_size: Vec2,
    ui_size: Vec2,
) -> (Vec2, Vec2) {
    let win_w = window_size.x.max(1.0);
    let win_h = window_size.y.max(1.0);
    let (u, v) = match mode {
        StereoDesktopMode::FullSbs | StereoDesktopMode::HalfSbs => {
            let half_w = (win_w * 0.5).max(1.0);
            let local_x = if window_pos.x >= half_w {
                window_pos.x - half_w
            } else {
                window_pos.x
            };
            (
                (local_x / half_w).clamp(0.0, 1.0),
                (window_pos.y / win_h).clamp(0.0, 1.0),
            )
        }
        StereoDesktopMode::TopBottom => {
            let half_h = (win_h * 0.5).max(1.0);
            let local_y = if window_pos.y >= half_h {
                window_pos.y - half_h
            } else {
                window_pos.y
            };
            (
                (window_pos.x / win_w).clamp(0.0, 1.0),
                (local_y / half_h).clamp(0.0, 1.0),
            )
        }
        StereoDesktopMode::Off => (
            (window_pos.x / win_w).clamp(0.0, 1.0),
            (window_pos.y / win_h).clamp(0.0, 1.0),
        ),
    };
    let uv = Vec2::new(u, v);
    let ui_pos = Vec2::new(u * ui_size.x.max(1.0), v * ui_size.y.max(1.0));
    (uv, ui_pos)
}

#[derive(Resource, Clone)]
struct SbsCompositorShaderHandle(Handle<Shader>);

#[derive(Resource)]
struct SbsCompositorPipeline {
    layout: BindGroupLayoutDescriptor,
    sampler: Sampler,
    shader: Handle<Shader>,
}

#[derive(Component)]
struct SbsCompositorPipelineId(CachedRenderPipelineId);

/// Non-VR Side-by-Side / Top-Bottom 3D Desktop Compositor & Stereo UI Remapping plugin (FEAT-23).
#[derive(Default)]
pub struct StereoDesktopCompositorPlugin;

impl Plugin for StereoDesktopCompositorPlugin {
    fn build(&self, app: &mut App) {
        let shader_handle =
            if let Some(mut shaders) = app.world_mut().get_resource_mut::<Assets<Shader>>() {
                Some(shaders.add(Shader::from_wgsl(
                    SBS_COMPOSITOR_WGSL,
                    "assets/shaders/sbs_compositor.wgsl",
                )))
            } else {
                None
            };

        app.init_resource::<StereoUiCursorState>()
            .add_plugins((
                ExtractComponentPlugin::<SbsCompositorUniform>::default(),
                ExtractComponentPlugin::<SbsCompositorTargets>::default(),
                UniformComponentPlugin::<SbsCompositorUniform>::default(),
            ))
            .add_systems(Startup, setup_stereo_desktop_compositor)
            // Run stereo pointer remapping in `PreUpdate` strictly after Bevy's `UiSystems::Focus`
            // (which resets non-window camera `Interaction`s to `None`) so EVERY `Update` UI
            // handler (IntakeLobby, LockIn, Conditioning, Pause, SafeRoom, Aftercare) sees the
            // exact remapped `Hover` / `Pressed` state on the same frame.
            .add_systems(
                PreUpdate,
                remap_stereo_ui_pointer_interactions.after(UiSystems::Focus),
            )
            .add_systems(
                Update,
                handle_stereo_desktop_hotkeys.before(ComplySet::DirectorLogic),
            )
            .add_systems(
                Update,
                sync_stereo_desktop_cameras_and_targets.in_set(ComplySet::VisualAndHaptics),
            );

        let (Some(shader_handle), Some(render_app)) =
            (shader_handle, app.get_sub_app_mut(RenderApp))
        else {
            return;
        };

        render_app
            .insert_resource(SbsCompositorShaderHandle(shader_handle))
            .init_gpu_resource::<SpecializedRenderPipelines<SbsCompositorPipeline>>()
            .add_systems(RenderStartup, init_sbs_compositor_pipeline)
            .add_systems(
                Render,
                (
                    // Bevy's `cleanup_view_targets_for_resize` only inspects entities with
                    // `ExtractedCamera`, leaving stale `ViewTarget` swapchain views on cameras
                    // toggled to `is_active = false` (e.g. `DesktopMonoCamera` in SBS mode or
                    // `StereoCompositorCamera` after toggling back to 2D). Drop those stale
                    // `ViewTarget`s before `create_surfaces` so DX12 `ResizeBuffers` never fails
                    // with `DXGI_ERROR_INVALID_CALL` ("window is in use") on window resize.
                    cleanup_inactive_camera_view_targets
                        .in_set(RenderSystems::PrepareViews)
                        .before(create_surfaces),
                    prepare_sbs_compositor_views.in_set(RenderSystems::Prepare),
                ),
            )
            .add_systems(
                Core2d,
                sbs_compositor_post_process
                    .in_set(Core2dSystems::PostProcess)
                    .after(tonemapping),
            );

        info!(
            target: "comply::visuals",
            "Initialized StereoDesktopCompositorPlugin (Full-SBS / Half-SBS / Top-Bottom AR glasses mode)"
        );
    }
}

fn create_render_target_image(size: UVec2) -> Image {
    #[cfg(target_arch = "wasm32")]
    let target_format = TextureFormat::Rgba8UnormSrgb;
    #[cfg(not(target_arch = "wasm32"))]
    let target_format = TextureFormat::Bgra8UnormSrgb;

    let mut img = Image::new_fill(
        Extent3d {
            width: size.x.max(2),
            height: size.y.max(2),
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        &[0, 0, 0, 0],
        target_format,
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

pub fn setup_stereo_desktop_compositor(
    mut commands: Commands,
    mut images: Option<ResMut<Assets<Image>>>,
    comfort: Option<Res<ComfortConfig>>,
    backend: Option<Res<XrBackendMode>>,
) {
    if backend.is_some_and(|b| *b != XrBackendMode::DesktopSimulator) {
        return;
    }
    let Some(images) = images.as_deref_mut() else {
        return;
    };

    let stereo_active = comfort
        .as_deref()
        .is_some_and(|c| c.stereo_desktop_mode.is_active());
    // Lazily allocate tiny 2x2 placeholders when StereoDesktopMode::Off (~50 MB RAM/VRAM saved).
    let initial_size = if stereo_active {
        UVec2::new(DEFAULT_STEREO_EYE_WIDTH, DEFAULT_STEREO_EYE_HEIGHT)
    } else {
        UVec2::new(2, 2)
    };
    let left_eye_image = images.add(create_render_target_image(initial_size));
    let right_eye_image = images.add(create_render_target_image(initial_size));
    let ui_image = images.add(create_render_target_image(initial_size));

    commands.insert_resource(StereoDesktopTargets {
        left_eye_image: left_eye_image.clone(),
        right_eye_image: right_eye_image.clone(),
        ui_image: ui_image.clone(),
        eye_size: initial_size,
        ui_size: initial_size,
    });

    // Dedicated transparent offscreen UI camera so all existing `bevy_ui` screens render cleanly
    // at 16:9 and get duplicated across both eyes with comfortable parallax depth.
    let mut ui_cam = commands.spawn((
        StereoUiCamera,
        Camera2d,
        Tonemapping::None,
        Camera {
            order: 2,
            is_active: stereo_active,
            clear_color: ClearColorConfig::Custom(Color::NONE),
            ..Default::default()
        },
        RenderTarget::Image(ImageRenderTarget::from(ui_image.clone())),
        RenderLayers::none(),
    ));
    if stereo_active {
        ui_cam.insert(IsDefaultUiCamera);
    }

    // Final fullscreen window compositor blitting Left Eye + Right Eye + Stereo UI + Reticle.
    commands.spawn((
        StereoCompositorCamera,
        Camera2d,
        Tonemapping::None,
        Camera {
            order: 10,
            is_active: stereo_active,
            clear_color: ClearColorConfig::Custom(Color::BLACK),
            ..Default::default()
        },
        RenderTarget::Window(WindowRef::Primary),
        RenderLayers::none(),
        SbsCompositorUniform::default(),
        SbsCompositorTargets {
            left_eye_image,
            right_eye_image,
            ui_image,
        },
    ));
}

/// Live runtime hotkeys for AR glasses tuning without leaving the app:
/// - `F9`: Cycle `Off` -> `FullSbs` -> `HalfSbs` -> `TopBottom`
/// - `[` / `]`: Adjust IPD `-1mm` / `+1mm`
/// - `F10`: Swap Left/Right eyes
/// - `F11`: Toggle Borderless Fullscreen
pub fn handle_stereo_desktop_hotkeys(
    keys: Option<Res<ButtonInput<KeyCode>>>,
    backend: Option<Res<XrBackendMode>>,
    mut comfort: Option<ResMut<ComfortConfig>>,
    mut windows: Query<&mut Window, With<PrimaryWindow>>,
) {
    if backend.is_some_and(|b| *b != XrBackendMode::DesktopSimulator) {
        return;
    }
    let (Some(keys), Some(comfort)) = (keys.as_deref(), comfort.as_deref_mut()) else {
        return;
    };

    if keys.just_pressed(KeyCode::F9) {
        comfort.stereo_desktop_mode = comfort.stereo_desktop_mode.next();
        info!(
            target: "comply::visuals",
            mode = comfort.stereo_desktop_mode.label(),
            "Cycled non-VR stereo desktop mode [F9]"
        );
    }
    if keys.just_pressed(KeyCode::BracketLeft) {
        comfort.ipd_mm = (comfort.ipd_mm - 1.0).clamp(52.0, 76.0);
        info!(target: "comply::visuals", ipd_mm = comfort.ipd_mm, "Decreased stereo IPD [[]");
    }
    if keys.just_pressed(KeyCode::BracketRight) {
        comfort.ipd_mm = (comfort.ipd_mm + 1.0).clamp(52.0, 76.0);
        info!(target: "comply::visuals", ipd_mm = comfort.ipd_mm, "Increased stereo IPD []]");
    }
    if keys.just_pressed(KeyCode::F10) {
        comfort.swap_stereo_eyes = !comfort.swap_stereo_eyes;
        info!(
            target: "comply::visuals",
            swap_eyes = comfort.swap_stereo_eyes,
            "Toggled stereo eye swap [F10]"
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

/// Synchronizes offscreen eye/UI render target sizes, stereo camera targets/aspect ratios,
/// `IsDefaultUiCamera` routing, hardware cursor hiding, and `SbsCompositorUniform`.
#[allow(clippy::too_many_arguments)]
fn sync_stereo_desktop_cameras_and_targets(
    mut commands: Commands,
    comfort: Option<Res<ComfortConfig>>,
    backend: Option<Res<XrBackendMode>>,
    cursor_state: Res<StereoUiCursorState>,
    mut targets: Option<ResMut<StereoDesktopTargets>>,
    mut images: Option<ResMut<Assets<Image>>>,
    mut windows: Query<(&Window, &mut CursorOptions), With<PrimaryWindow>>,
    mono_cams: Query<(Entity, Option<&IsDefaultUiCamera>), With<DesktopMonoCamera>>,
    mut stereo_eyes: Query<
        (
            Entity,
            &DesktopStereoEye,
            &mut Projection,
            Option<&RenderTarget>,
        ),
        (Without<StereoUiCamera>, Without<StereoCompositorCamera>),
    >,
    mut ui_cams: Query<
        (Entity, &mut Camera, Option<&IsDefaultUiCamera>),
        (With<StereoUiCamera>, Without<StereoCompositorCamera>),
    >,
    mut comp_cams: Query<
        (&mut Camera, &mut SbsCompositorUniform),
        (With<StereoCompositorCamera>, Without<StereoUiCamera>),
    >,
) {
    if backend.is_some_and(|b| *b != XrBackendMode::DesktopSimulator) {
        return;
    }
    let (Some(comfort), Some(targets)) = (comfort.as_deref(), targets.as_deref_mut()) else {
        return;
    };

    let mode = comfort.stereo_desktop_mode;
    let stereo_active = mode.is_active();

    let (win_w, win_h) = if let Ok((win, mut cursor_opts)) = windows.single_mut() {
        let want_os_cursor = !stereo_active;
        if cursor_opts.visible != want_os_cursor {
            cursor_opts.visible = want_os_cursor;
        }
        (win.physical_width().max(64), win.physical_height().max(64))
    } else {
        (DEFAULT_STEREO_EYE_WIDTH * 2, DEFAULT_STEREO_EYE_HEIGHT)
    };

    // Resize offscreen render targets lazily whenever window dimensions or stereo mode change.
    if stereo_active {
        let desired_eye = compute_stereo_target_size(mode, win_w, win_h);
        let desired_ui = compute_stereo_ui_size(mode, win_w, win_h);
        if (targets.eye_size != desired_eye || targets.ui_size != desired_ui)
            && let Some(images) = images.as_deref_mut()
        {
            if targets.eye_size != desired_eye {
                let eye_extent = Extent3d {
                    width: desired_eye.x,
                    height: desired_eye.y,
                    depth_or_array_layers: 1,
                };
                for handle in [&targets.left_eye_image, &targets.right_eye_image] {
                    if let Some(mut img) = images.get_mut(handle) {
                        img.resize(eye_extent);
                    }
                }
                targets.eye_size = desired_eye;
            }
            if targets.ui_size != desired_ui {
                let ui_extent = Extent3d {
                    width: desired_ui.x,
                    height: desired_ui.y,
                    depth_or_array_layers: 1,
                };
                if let Some(mut img) = images.get_mut(&targets.ui_image) {
                    img.resize(ui_extent);
                }
                targets.ui_size = desired_ui;
            }
        }
    }

    // Bind offscreen RenderTargets & exact Full-SBS / Half-SBS / TB aspect ratios to Left/Right cameras.
    let eye_aspect = compute_stereo_eye_aspect(mode, win_w as f32, win_h as f32);
    for (entity, eye, mut proj, existing_rt) in &mut stereo_eyes {
        let desired_handle = match eye.0 {
            HandSide::Left => &targets.left_eye_image,
            HandSide::Right => &targets.right_eye_image,
        };
        let needs_attach = existing_rt
            .and_then(|rt| rt.as_image())
            .is_none_or(|h| h != desired_handle);
        if needs_attach {
            commands
                .entity(entity)
                .insert(RenderTarget::Image(ImageRenderTarget::from(
                    desired_handle.clone(),
                )));
        }
        if let Projection::Perspective(ref mut persp) = *proj
            && (persp.aspect_ratio - eye_aspect).abs() > 1e-4
        {
            persp.aspect_ratio = eye_aspect;
        }
    }

    // Route `IsDefaultUiCamera` cleanly between `StereoUiCamera` (SBS active) and `DesktopMonoCamera` (2D).
    for (entity, has_default) in &mono_cams {
        if stereo_active && has_default.is_some() {
            commands.entity(entity).remove::<IsDefaultUiCamera>();
        } else if !stereo_active && has_default.is_none() {
            commands.entity(entity).insert(IsDefaultUiCamera);
        }
    }
    for (entity, mut cam, has_default) in &mut ui_cams {
        if cam.is_active != stereo_active {
            cam.is_active = stereo_active;
        }
        if stereo_active && has_default.is_none() {
            commands.entity(entity).insert(IsDefaultUiCamera);
        } else if !stereo_active && has_default.is_some() {
            commands.entity(entity).remove::<IsDefaultUiCamera>();
        }
    }

    let disparity_uv = (comfort.stereo_ui_disparity_px.clamp(0.0, 24.0)
        / targets.eye_size.x.max(1) as f32)
        .clamp(0.0, 0.05);
    let uniform = SbsCompositorUniform {
        mode_params: Vec4::new(
            mode.as_shader_mode(),
            if comfort.swap_stereo_eyes { 1.0 } else { 0.0 },
            disparity_uv,
            if stereo_active && cursor_state.visible {
                1.0
            } else {
                0.0
            },
        ),
        cursor_params: Vec4::new(
            cursor_state.normalized_uv.x,
            cursor_state.normalized_uv.y,
            eye_aspect,
            0.0,
        ),
    };

    for (mut cam, mut settings) in &mut comp_cams {
        if cam.is_active != stereo_active {
            cam.is_active = stereo_active;
        }
        *settings = uniform;
    }
}

/// Remaps physical window pointer coordinates from either stereo half into `ui_image` space
/// and drives `bevy_ui::Interaction` on visible `Button` entities (since `ui_focus_system` only
/// tracks window-targeted UI cameras).
#[allow(clippy::too_many_arguments)]
pub fn remap_stereo_ui_pointer_interactions(
    comfort: Option<Res<ComfortConfig>>,
    backend: Option<Res<XrBackendMode>>,
    targets: Option<Res<StereoDesktopTargets>>,
    mouse: Option<Res<ButtonInput<MouseButton>>>,
    windows: Query<&Window, With<PrimaryWindow>>,
    ui_stack: Option<Res<UiStack>>,
    mut cursor_state: ResMut<StereoUiCursorState>,
    mut buttons: Query<
        (
            Entity,
            &ComputedNode,
            &UiGlobalTransform,
            &mut Interaction,
            Option<&InheritedVisibility>,
            Option<&CalculatedClip>,
        ),
        With<Button>,
    >,
) {
    if backend.is_some_and(|b| *b != XrBackendMode::DesktopSimulator) {
        return;
    }
    let Some(comfort) = comfort.as_deref() else {
        return;
    };
    let mode = comfort.stereo_desktop_mode;
    if !mode.is_active() {
        cursor_state.visible = false;
        cursor_state.pressed_button = None;
        return;
    }

    let Ok(win) = windows.single() else {
        cursor_state.visible = false;
        cursor_state.pressed_button = None;
        return;
    };
    let Some(physical_cursor) = win.physical_cursor_position() else {
        cursor_state.visible = false;
        cursor_state.pressed_button = None;
        for (_, _, _, mut interaction, _, _) in &mut buttons {
            interaction.set_if_neq(Interaction::None);
        }
        return;
    };

    let win_size = Vec2::new(win.physical_width() as f32, win.physical_height() as f32);
    let ui_size = targets
        .as_deref()
        .map(|t| Vec2::new(t.ui_size.x as f32, t.ui_size.y as f32))
        .unwrap_or(Vec2::new(
            DEFAULT_STEREO_EYE_WIDTH as f32,
            DEFAULT_STEREO_EYE_HEIGHT as f32,
        ));

    let (uv, ui_pos) = remap_window_cursor_to_stereo_ui(mode, physical_cursor, win_size, ui_size);
    cursor_state.normalized_uv = uv;
    cursor_state.ui_physical_pos = ui_pos;
    cursor_state.visible = true;

    let left_just_pressed = mouse
        .as_deref()
        .is_some_and(|m| m.just_pressed(MouseButton::Left));
    let left_pressed = mouse
        .as_deref()
        .is_some_and(|m| m.pressed(MouseButton::Left));

    // Pick topmost hovered visible button following `UiStack` front-to-back order, strictly honoring
    // ancestor `CalculatedClip` (scroll viewport) so clipped scrolled-off buttons never hijack clicks.
    let mut top_hovered: Option<Entity> = None;
    if let Some(stack) = ui_stack.as_deref() {
        for &entity in stack.uinodes.iter().rev() {
            if let Ok((_, node, tf, _, vis, clip)) = buttons.get(entity)
                && vis.is_none_or(|v| v.get())
                && clip.is_none_or(|c| c.clip.contains(ui_pos))
                && node.contains_point(*tf, ui_pos)
            {
                top_hovered = Some(entity);
                break;
            }
        }
    } else {
        for (entity, node, tf, _, vis, clip) in &buttons {
            if vis.is_none_or(|v| v.get())
                && clip.is_none_or(|c| c.clip.contains(ui_pos))
                && node.contains_point(*tf, ui_pos)
            {
                top_hovered = Some(entity);
                break;
            }
        }
    }

    // Track continuous hold on the button originally pressed without re-triggering single-click
    // `Changed<Interaction>` handlers on subsequent frames (after `UiSystems::Focus` wipes `Interaction`).
    if left_just_pressed {
        cursor_state.pressed_button = top_hovered;
    } else if !left_pressed || cursor_state.pressed_button != top_hovered {
        cursor_state.pressed_button = None;
    }

    for (entity, _, _, mut interaction, vis, _) in &mut buttons {
        let visible = vis.is_none_or(|v| v.get());
        if !visible || top_hovered != Some(entity) {
            interaction.set_if_neq(Interaction::None);
        } else if left_just_pressed {
            interaction.set_if_neq(Interaction::Pressed);
        } else {
            interaction.set_if_neq(Interaction::Hovered);
        }
    }
}

// -----------------------------------------------------------------------------
// Render World: Core2d SBS Compositor Pass
// -----------------------------------------------------------------------------

fn init_sbs_compositor_pipeline(
    mut commands: Commands,
    render_device: Res<RenderDevice>,
    shader: Res<SbsCompositorShaderHandle>,
) {
    let layout = BindGroupLayoutDescriptor::new(
        "sbs_compositor_bind_group_layout",
        &BindGroupLayoutEntries::sequential(
            ShaderStages::FRAGMENT,
            (
                texture_2d(TextureSampleType::Float { filterable: true }),
                texture_2d(TextureSampleType::Float { filterable: true }),
                texture_2d(TextureSampleType::Float { filterable: true }),
                sampler(SamplerBindingType::Filtering),
                uniform_buffer::<SbsCompositorUniform>(true),
            ),
        ),
    );

    let sampler = render_device.create_sampler(&SamplerDescriptor {
        label: Some("sbs_compositor_linear_sampler"),
        mag_filter: FilterMode::Linear,
        min_filter: FilterMode::Linear,
        mipmap_filter: MipmapFilterMode::Linear,
        ..Default::default()
    });

    commands.insert_resource(SbsCompositorPipeline {
        layout,
        sampler,
        shader: shader.0.clone(),
    });
}

#[derive(PartialEq, Eq, Hash, Clone, Copy)]
struct SbsCompositorPipelineKey {
    target_format: TextureFormat,
}

impl SpecializedRenderPipeline for SbsCompositorPipeline {
    type Key = SbsCompositorPipelineKey;

    fn specialize(&self, key: Self::Key) -> RenderPipelineDescriptor {
        RenderPipelineDescriptor {
            label: Some("sbs_compositor_pipeline".into()),
            layout: vec![self.layout.clone()],
            vertex: VertexState {
                shader: self.shader.clone(),
                shader_defs: vec![],
                entry_point: Some("vertex_fullscreen".into()),
                buffers: vec![],
            },
            fragment: Some(FragmentState {
                shader: self.shader.clone(),
                shader_defs: vec![],
                entry_point: Some("composite_stereo".into()),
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

fn cleanup_inactive_camera_view_targets(
    mut commands: Commands,
    stale_targets: Query<Entity, (With<ViewTarget>, Without<ExtractedCamera>)>,
) {
    for entity in &stale_targets {
        commands.entity(entity).try_remove::<ViewTarget>();
    }
}

fn prepare_sbs_compositor_views(
    mut commands: Commands,
    pipeline: Res<SbsCompositorPipeline>,
    pipeline_cache: Res<PipelineCache>,
    mut pipelines: ResMut<SpecializedRenderPipelines<SbsCompositorPipeline>>,
    views: Query<(Entity, &ViewTarget), With<SbsCompositorTargets>>,
) {
    for (entity, view_target) in &views {
        let pipeline_id = pipelines.specialize(
            &pipeline_cache,
            &pipeline,
            SbsCompositorPipelineKey {
                target_format: view_target.main_texture_format(),
            },
        );
        commands
            .entity(entity)
            .insert(SbsCompositorPipelineId(pipeline_id));
    }
}

fn sbs_compositor_post_process(
    view: ViewQuery<(
        &ViewTarget,
        &SbsCompositorPipelineId,
        &SbsCompositorTargets,
        &DynamicUniformIndex<SbsCompositorUniform>,
    )>,
    pipeline: Res<SbsCompositorPipeline>,
    pipeline_cache: Res<PipelineCache>,
    uniforms: Res<ComponentUniforms<SbsCompositorUniform>>,
    gpu_images: Res<RenderAssets<GpuImage>>,
    mut ctx: RenderContext,
) {
    let (view_target, pipeline_id, targets, uniform_index) = view.into_inner();
    let Some(render_pipeline) = pipeline_cache.get_render_pipeline(pipeline_id.0) else {
        return;
    };
    let Some(uniform_binding) = uniforms.uniforms().binding() else {
        return;
    };
    let (Some(left_gpu), Some(right_gpu), Some(ui_gpu)) = (
        gpu_images.get(&targets.left_eye_image),
        gpu_images.get(&targets.right_eye_image),
        gpu_images.get(&targets.ui_image),
    ) else {
        return;
    };

    let post_process = view_target.post_process_write();
    let bind_group = ctx.render_device().create_bind_group(
        "sbs_compositor_bind_group",
        &pipeline_cache.get_bind_group_layout(&pipeline.layout),
        &BindGroupEntries::sequential((
            &left_gpu.texture_view,
            &right_gpu.texture_view,
            &ui_gpu.texture_view,
            &pipeline.sampler,
            uniform_binding,
        )),
    );

    let mut render_pass = ctx.begin_tracked_render_pass(RenderPassDescriptor {
        label: Some("sbs_compositor_pass"),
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

    render_pass.set_render_pipeline(render_pipeline);
    render_pass.set_bind_group(0, &bind_group, &[uniform_index.index()]);
    render_pass.draw(0..3, 0..1);
}

#[cfg(test)]
mod tests {
    use super::*;
    use comply_xr::{compute_stereo_eye_aspect, compute_stereo_eye_offset_x};

    #[test]
    fn stereo_eye_offsets_aspect_ratios_and_cursor_remapping_are_accurate() {
        // 1. Symmetric ±IPD/2 offsets (64mm -> -0.032m / +0.032m).
        let lx = compute_stereo_eye_offset_x(HandSide::Left, 64.0);
        let rx = compute_stereo_eye_offset_x(HandSide::Right, 64.0);
        assert!((lx + 0.032).abs() < 1e-6);
        assert!((rx - 0.032).abs() < 1e-6);

        // 2. RayNeo Full-SBS (3840x1080) -> 16:9 per eye; Half-SBS (1920x1080) -> 16:9 anamorphic!
        let full_aspect = compute_stereo_eye_aspect(StereoDesktopMode::FullSbs, 3840.0, 1080.0);
        let half_aspect = compute_stereo_eye_aspect(StereoDesktopMode::HalfSbs, 1920.0, 1080.0);
        assert!((full_aspect - (16.0 / 9.0)).abs() < 1e-4);
        assert!((half_aspect - (16.0 / 9.0)).abs() < 1e-4);

        // 3. Remapping left-half and right-half window cursors produces identical UI coordinates!
        let win = Vec2::new(3840.0, 1080.0);
        let ui = Vec2::new(1920.0, 1080.0);
        let (uv_l, pos_l) = remap_window_cursor_to_stereo_ui(
            StereoDesktopMode::FullSbs,
            Vec2::new(480.0, 270.0),
            win,
            ui,
        );
        let (uv_r, pos_r) = remap_window_cursor_to_stereo_ui(
            StereoDesktopMode::FullSbs,
            Vec2::new(1920.0 + 480.0, 270.0),
            win,
            ui,
        );
        assert!((uv_l - Vec2::new(0.25, 0.25)).length() < 1e-5);
        assert!((uv_r - uv_l).length() < 1e-5);
        assert!((pos_l - Vec2::new(480.0, 270.0)).length() < 1e-4);
        assert!((pos_r - pos_l).length() < 1e-4);

        // Top-Bottom remapping maps top & bottom halves identically.
        let (uv_t, _) = remap_window_cursor_to_stereo_ui(
            StereoDesktopMode::TopBottom,
            Vec2::new(960.0, 270.0),
            Vec2::new(1920.0, 1080.0),
            Vec2::new(1920.0, 540.0),
        );
        let (uv_b, _) = remap_window_cursor_to_stereo_ui(
            StereoDesktopMode::TopBottom,
            Vec2::new(960.0, 540.0 + 270.0),
            Vec2::new(1920.0, 1080.0),
            Vec2::new(1920.0, 540.0),
        );
        assert!((uv_t - Vec2::new(0.5, 0.5)).length() < 1e-5);
        assert!((uv_b - uv_t).length() < 1e-5);
    }

    #[test]
    fn gpu_sbs_compositor_renders_distinct_eyes_swap_eyes_and_ui_disparity() {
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
            label: Some("sbs_compositor_test_wgsl"),
            source: wgpu::ShaderSource::Wgsl(SBS_COMPOSITOR_WGSL.into()),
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
        let bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("sbs_test_bgl"),
            entries: &[
                tex_entry(0),
                tex_entry(1),
                tex_entry(2),
                wgpu::BindGroupLayoutEntry {
                    binding: 3,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 4,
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
        let pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("sbs_test_pl"),
            bind_group_layouts: &[Some(&bgl)],
            immediate_size: 0,
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("sbs_test_pipe"),
            layout: Some(&pl),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vertex_fullscreen"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("composite_stereo"),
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
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });

        let eye_size = wgpu::Extent3d {
            width: 32,
            height: 16,
            depth_or_array_layers: 1,
        };
        let make_tex = |rgba: [u8; 4]| {
            let tex = device.create_texture(&wgpu::TextureDescriptor {
                label: None,
                size: eye_size,
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba8Unorm,
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
            });
            let mut data = Vec::with_capacity((32 * 16 * 4) as usize);
            for _ in 0..(32 * 16) {
                data.extend_from_slice(&rgba);
            }
            queue.write_texture(
                wgpu::TexelCopyTextureInfo {
                    texture: &tex,
                    mip_level: 0,
                    origin: wgpu::Origin3d::ZERO,
                    aspect: wgpu::TextureAspect::All,
                },
                &data,
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(32 * 4),
                    rows_per_image: Some(16),
                },
                eye_size,
            );
            tex
        };

        // Left eye = pure Red, Right eye = pure Blue, UI = green vertical stripe at x = 16 (center).
        let left_tex = make_tex([255, 0, 0, 255]);
        let right_tex = make_tex([0, 0, 255, 255]);
        let ui_tex = device.create_texture(&wgpu::TextureDescriptor {
            label: None,
            size: eye_size,
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        let mut ui_data = vec![0u8; (32 * 16 * 4) as usize];
        for y in 0..16usize {
            for x in 15..17usize {
                let idx = (y * 32 + x) * 4;
                ui_data[idx] = 0;
                ui_data[idx + 1] = 255;
                ui_data[idx + 2] = 0;
                ui_data[idx + 3] = 255;
            }
        }
        queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &ui_tex,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            &ui_data,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(32 * 4),
                rows_per_image: Some(16),
            },
            eye_size,
        );

        let out_size = wgpu::Extent3d {
            width: 64,
            height: 16,
            depth_or_array_layers: 1,
        };
        let out_tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("sbs_out"),
            size: out_size,
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let uniform_buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("sbs_uniform"),
            size: 32,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let readback = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("sbs_readback"),
            size: (256 * 16) as u64,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });

        let lv = left_tex.create_view(&Default::default());
        let rv = right_tex.create_view(&Default::default());
        let uv = ui_tex.create_view(&Default::default());
        let ov = out_tex.create_view(&Default::default());

        let bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &bgl,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&lv),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(&rv),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::TextureView(&uv),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: wgpu::BindingResource::Sampler(&sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 4,
                    resource: uniform_buf.as_entire_binding(),
                },
            ],
        });

        let render_and_sample = |mode: f32, swap: f32, disparity_uv: f32| -> Vec<[u8; 4]> {
            let floats = [mode, swap, disparity_uv, 0.0_f32, 0.5, 0.5, 2.0, 0.0];
            let bytes: Vec<u8> = floats.iter().flat_map(|f| f.to_le_bytes()).collect();
            queue.write_buffer(&uniform_buf, 0, &bytes);

            let mut enc = device.create_command_encoder(&Default::default());
            {
                let mut rp = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: None,
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: &ov,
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
                rp.set_pipeline(&pipeline);
                rp.set_bind_group(0, &bg, &[]);
                rp.draw(0..3, 0..1);
            }
            enc.copy_texture_to_buffer(
                wgpu::TexelCopyTextureInfo {
                    texture: &out_tex,
                    mip_level: 0,
                    origin: wgpu::Origin3d::ZERO,
                    aspect: wgpu::TextureAspect::All,
                },
                wgpu::TexelCopyBufferInfo {
                    buffer: &readback,
                    layout: wgpu::TexelCopyBufferLayout {
                        offset: 0,
                        bytes_per_row: Some(256),
                        rows_per_image: Some(16),
                    },
                },
                out_size,
            );
            queue.submit(Some(enc.finish()));

            let slice = readback.slice(..);
            let (tx, rx) = std::sync::mpsc::channel();
            slice.map_async(wgpu::MapMode::Read, move |r| {
                let _ = tx.send(r);
            });
            let _ = device.poll(wgpu::PollType::wait_indefinitely());
            rx.recv().unwrap().unwrap();
            let mapped = slice.get_mapped_range();
            let mut row = Vec::with_capacity(64);
            let y_row = 8 * 256;
            for x in 0..64 {
                let i = y_row + x * 4;
                row.push([mapped[i], mapped[i + 1], mapped[i + 2], mapped[i + 3]]);
            }
            drop(mapped);
            readback.unmap();
            row
        };

        // 1. Full-SBS normal (swap=0, disparity=0.0625 = 2px): Left half red, Right half blue!
        let row_norm = render_and_sample(1.0, 0.0, 0.0625);
        assert!(
            row_norm[4][0] > 240 && row_norm[4][2] < 10,
            "left half must show left eye (red)"
        );
        assert!(
            row_norm[60][2] > 240 && row_norm[60][0] < 10,
            "right half must show right eye (blue)"
        );

        // Verify inward UI parallax shift: green UI stripe shifts right (+2px -> x~18) in left eye
        // and left (-2px -> x~32+14=46) in right eye!
        assert!(
            row_norm[18][1] > 180,
            "left eye UI stripe should shift inward (+2px); px={:?}",
            row_norm[18]
        );
        assert!(
            row_norm[46][1] > 180,
            "right eye UI stripe should shift inward (-2px); px={:?}",
            row_norm[46]
        );

        // 2. Full-SBS swapped (swap=1): Left half blue, Right half red!
        let row_swap = render_and_sample(1.0, 1.0, 0.0);
        assert!(
            row_swap[4][2] > 240 && row_swap[4][0] < 10,
            "swapped left half must show right eye"
        );
        assert!(
            row_swap[60][0] > 240 && row_swap[60][2] < 10,
            "swapped right half must show left eye"
        );
    }

    #[test]
    fn safe_room_button_clicks_succeed_in_sbs_mode_after_ui_focus_wipe() {
        use crate::safe_room::{SafeRoomAction, handle_safe_room_interactions};
        use bevy::app::AppExit;
        use bevy::ecs::message::Messages;
        use bevy::math::Affine2;
        use bevy::ui::BackgroundColor;
        use bevy::window::WindowResolution;
        use comply_director::{RequestSessionTransition, SessionState};

        fn simulate_bevy_ui_focus_wipe(mut q: Query<&mut Interaction>) {
            for mut interaction in &mut q {
                interaction.set_if_neq(Interaction::None);
            }
        }

        let mut app = App::new();
        app.insert_resource(ComfortConfig {
            stereo_desktop_mode: StereoDesktopMode::FullSbs,
            ..Default::default()
        })
        .insert_resource(XrBackendMode::DesktopSimulator)
        .insert_resource(StereoDesktopTargets {
            left_eye_image: Handle::default(),
            right_eye_image: Handle::default(),
            ui_image: Handle::default(),
            eye_size: UVec2::new(1920, 1080),
            ui_size: UVec2::new(1920, 1080),
        })
        .init_resource::<StereoUiCursorState>()
        .init_resource::<ButtonInput<MouseButton>>()
        .init_resource::<ButtonInput<KeyCode>>()
        .add_message::<RequestSessionTransition>()
        .add_message::<AppExit>()
        .add_systems(
            PreUpdate,
            (
                simulate_bevy_ui_focus_wipe.in_set(UiSystems::Focus),
                remap_stereo_ui_pointer_interactions.after(UiSystems::Focus),
            ),
        )
        .add_systems(
            Update,
            handle_safe_room_interactions.before(ComplySet::DirectorLogic),
        );

        // Spawn a 3840x1080 Full-SBS primary window with cursor in the RIGHT half at (1920 + 960, 540)
        // -> remaps to exact center (960, 540) of the 1920x1080 UI target.
        let mut window = Window {
            resolution: WindowResolution::new(3840, 1080).with_scale_factor_override(1.0),
            ..Default::default()
        };
        window.set_physical_cursor_position(Some(Vec2::new(1920.0 + 960.0, 540.0).as_dvec2()));
        app.world_mut().spawn((window, PrimaryWindow));

        // Spawn a Safe Room ReturnToLobby button centered at (960, 540) with size 220x60.
        let mut computed = ComputedNode::default();
        computed.size = Vec2::new(220.0, 60.0);
        app.world_mut().spawn((
            Button,
            SafeRoomAction::ReturnToLobby,
            BackgroundColor(Color::srgb(0.15, 0.42, 0.35)),
            computed,
            UiGlobalTransform::from(Affine2::from_translation(Vec2::new(960.0, 540.0))),
            InheritedVisibility::VISIBLE,
        ));

        // Frame 1: Hover (no click yet) -> no transition.
        app.update();
        assert_eq!(
            app.world()
                .resource::<Messages<RequestSessionTransition>>()
                .len(),
            0
        );

        // Frame 2: Left-click in the right stereo half -> must trigger ReturnToLobby on the same frame!
        app.world_mut()
            .resource_mut::<ButtonInput<MouseButton>>()
            .press(MouseButton::Left);
        app.update();

        let transitions: Vec<_> = app
            .world()
            .resource::<Messages<RequestSessionTransition>>()
            .iter_current_update_messages()
            .copied()
            .collect();
        assert_eq!(transitions.len(), 1);
        assert_eq!(transitions[0].target, SessionState::IntakeLobby);
    }

    #[test]
    fn photic_hold_to_unlock_works_in_sbs_mode_across_held_frames() {
        use crate::reception::{
            IntakeButtonAction, IntakeConsentState, handle_intake_photic_controls,
        };
        use bevy::math::Affine2;
        use bevy::time::{TimePlugin, TimeUpdateStrategy};
        use bevy::window::WindowResolution;
        use comply_safety::{EntrainmentHeadsetConfig, EntrainmentUnlockState};
        use std::time::Duration;

        fn simulate_bevy_ui_focus_wipe(mut q: Query<&mut Interaction>) {
            for mut interaction in &mut q {
                interaction.set_if_neq(Interaction::None);
            }
        }

        let mut app = App::new();
        app.insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_millis(
            100,
        )))
        .add_plugins(TimePlugin)
        .insert_resource(ComfortConfig {
            stereo_desktop_mode: StereoDesktopMode::FullSbs,
            ..Default::default()
        })
        .insert_resource(XrBackendMode::DesktopSimulator)
        .insert_resource(StereoDesktopTargets {
            left_eye_image: Handle::default(),
            right_eye_image: Handle::default(),
            ui_image: Handle::default(),
            eye_size: UVec2::new(1920, 1080),
            ui_size: UVec2::new(1920, 1080),
        })
        .init_resource::<StereoUiCursorState>()
        .init_resource::<ButtonInput<MouseButton>>()
        .init_resource::<EntrainmentHeadsetConfig>()
        .insert_resource(EntrainmentUnlockState {
            waiver_acknowledged: true,
            ..Default::default()
        })
        .init_resource::<IntakeConsentState>()
        .add_systems(
            PreUpdate,
            (
                simulate_bevy_ui_focus_wipe.in_set(UiSystems::Focus),
                remap_stereo_ui_pointer_interactions.after(UiSystems::Focus),
            ),
        )
        .add_systems(Update, handle_intake_photic_controls);

        let mut window = Window {
            resolution: WindowResolution::new(3840, 1080).with_scale_factor_override(1.0),
            ..Default::default()
        };
        window.set_physical_cursor_position(Some(Vec2::new(1920.0 + 960.0, 540.0).as_dvec2()));
        app.world_mut().spawn((window, PrimaryWindow));

        let mut computed = ComputedNode::default();
        computed.size = Vec2::new(260.0, 48.0);
        let hold_btn = app
            .world_mut()
            .spawn((
                Button,
                IntakeButtonAction::HoldPhoticUnlock,
                computed,
                UiGlobalTransform::from(Affine2::from_translation(Vec2::new(960.0, 540.0))),
                InheritedVisibility::VISIBLE,
            ))
            .id();

        // Press left mouse button on frame 1, then hold (`clear_just_pressed` simulates subsequent frames).
        app.world_mut()
            .resource_mut::<ButtonInput<MouseButton>>()
            .press(MouseButton::Left);
        app.update();
        assert_eq!(
            app.world().resource::<StereoUiCursorState>().pressed_button,
            Some(hold_btn)
        );

        // Hold for 15 more 0.1s frames (= 1.6s total) while `just_pressed` is false.
        for _ in 0..15 {
            app.world_mut()
                .resource_mut::<ButtonInput<MouseButton>>()
                .clear_just_pressed(MouseButton::Left);
            app.update();
        }
        assert!(
            app.world()
                .resource::<EntrainmentUnlockState>()
                .unlocked_for_session,
            "Holding HoldPhoticUnlock in SBS mode for 1.5s must unlock session waiver"
        );

        // Releasing left mouse button clears `pressed_button` immediately.
        app.world_mut()
            .resource_mut::<ButtonInput<MouseButton>>()
            .release(MouseButton::Left);
        app.update();
        assert_eq!(
            app.world().resource::<StereoUiCursorState>().pressed_button,
            None
        );
    }
}
