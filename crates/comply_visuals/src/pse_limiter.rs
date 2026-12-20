use std::sync::atomic::{AtomicBool, Ordering};

use bevy::app::{App, Plugin, Update};
use bevy::asset::{Assets, Handle};
use bevy::camera::Camera3d;
use bevy::core_pipeline::schedule::{Core3d, Core3dSystems};
use bevy::core_pipeline::tonemapping::tonemapping;
use bevy::ecs::component::Component;
use bevy::ecs::entity::Entity;
use bevy::ecs::query::{With, Without};
use bevy::ecs::resource::Resource;
use bevy::ecs::schedule::{IntoScheduleConfigs, SystemSet};
use bevy::ecs::system::{Commands, Query, Res, ResMut};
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
    Texture, TextureAspect, TextureDescriptor, TextureDimension, TextureFormat, TextureSampleType,
    TextureUsages, TextureView, TextureViewDescriptor, VertexState,
};
use bevy::render::renderer::{RenderContext, RenderDevice, RenderQueue, ViewQuery};
use bevy::render::view::ViewTarget;
use bevy::render::{GpuResourceAppExt, Render, RenderApp, RenderStartup, RenderSystems};
use bevy::shader::Shader;
use bevy::state::state::State;
use bevy::time::Time;
use comply_director::SessionState;
use comply_safety::{ComplySet, PSE_HISTORY_GRID_SIZE, SafetyConfig};
use tracing::info;

/// Canonical WGSL shader source for the 2-pass 16x16 PSE temporal luminance limiter.
pub const PSE_LIMITER_WGSL: &str = include_str!("../../../assets/shaders/pse_limiter.wgsl");

/// GPU-extracted per-camera Photosensitivity Limiter uniform settings.
#[derive(Component, ExtractComponent, Clone, Copy, Debug, PartialEq, ShaderType)]
pub struct PseLimiterSettings {
    /// Maximum allowed relative luminance step for the current frame (`max_delta_per_sec * dt`).
    pub max_delta_per_frame: f32,
    /// Temporal EMA smoothing factor (`1 - exp(-dt / tau)`).
    pub ema_alpha: f32,
    /// `1.0` to bypass temporal damping (automatically set in `EmergencySafeRoom`); `0.0` active.
    pub bypass: f32,
    /// Active safety tier regional contrast swing ceiling (`0.0..=1.0`).
    pub max_contrast_swing: f32,
}

impl Default for PseLimiterSettings {
    fn default() -> Self {
        Self::from_safety_and_state(
            &SafetyConfig::default(),
            SessionState::IntakeLobby,
            1.0 / 90.0,
        )
    }
}

impl PseLimiterSettings {
    /// Computes exact GPU uniform parameters from [`SafetyConfig`], [`SessionState`], and frame `dt`.
    pub fn from_safety_and_state(safety: &SafetyConfig, state: SessionState, dt_secs: f32) -> Self {
        let dt = dt_secs.clamp(1.0 / 240.0, 0.10);
        let profile = safety.pse_limiter_profile();

        // Bypass temporal damping on static UI / grounding / safe states so the Reception Lounge,
        // intake form, pause overlay, aftercare room, and emergency safe room never smear on head motion.
        // Enforce strictly across all active conditioning states regardless of optional overrides.
        let bypass = match state {
            SessionState::BootCalibration
            | SessionState::IntakeLobby
            | SessionState::PausedSafeOverlay
            | SessionState::AftercareRoom
            | SessionState::EmergencySafeRoom => true,
            SessionState::LockInSequence
            | SessionState::ConditioningActive
            | SessionState::AwakeningSequence
            | SessionState::SleepFadeOut => false,
        };

        let max_delta_per_frame = (profile.max_luminance_delta_per_sec * dt).clamp(0.0005, 1.0);
        let ema_alpha = (1.0 - (-dt / profile.history_blend_tau_secs).exp()).clamp(0.001, 1.0);

        Self {
            max_delta_per_frame,
            ema_alpha,
            bypass: if bypass { 1.0 } else { 0.0 },
            max_contrast_swing: profile.max_contrast_swing,
        }
    }

    pub fn is_bypassed(&self) -> bool {
        self.bypass > 0.5
    }
}

#[derive(Resource, Clone)]
struct PseLimiterShaderHandle(Handle<Shader>);

#[derive(Resource)]
struct PseLimiterPipeline {
    layout: BindGroupLayoutDescriptor,
    sampler: Sampler,
    shader: Handle<Shader>,
    history_pipeline_id: CachedRenderPipelineId,
}

#[derive(Component)]
struct PseApplyPipelineId(CachedRenderPipelineId);

/// Per-view ping-pong pair of `16x16` `Rgba16Float` temporal luminance history textures.
#[derive(Component)]
struct PseHistoryBuffers {
    _textures: [Texture; 2],
    views: [TextureView; 2],
    /// `false` => read 0, write 1; `true` => read 1, write 0.
    read_index_is_one: AtomicBool,
}

fn pse_history_texture_format() -> TextureFormat {
    #[cfg(target_arch = "wasm32")]
    {
        TextureFormat::Rgba8Unorm
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        TextureFormat::Rgba16Float
    }
}

fn pse_history_bytes_per_pixel() -> usize {
    #[cfg(target_arch = "wasm32")]
    {
        4 // Rgba8Unorm
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        8 // Rgba16Float
    }
}

impl PseHistoryBuffers {
    fn new(render_device: &RenderDevice, render_queue: &RenderQueue) -> Self {
        let size = Extent3d {
            width: PSE_HISTORY_GRID_SIZE,
            height: PSE_HISTORY_GRID_SIZE,
            depth_or_array_layers: 1,
        };
        let desc = TextureDescriptor {
            label: Some("pse_limiter_history_16x16"),
            size,
            mip_level_count: 1,
            sample_count: 1,
            dimension: TextureDimension::D2,
            format: pse_history_texture_format(),
            usage: TextureUsages::TEXTURE_BINDING
                | TextureUsages::RENDER_ATTACHMENT
                | TextureUsages::COPY_DST,
            view_formats: &[],
        };

        let tex0 = render_device.create_texture(&desc);
        let tex1 = render_device.create_texture(&desc);

        // Zero-initialize both history textures so G == 0.0 triggers clean frame-0 seeding.
        let bytes_per_pixel = pse_history_bytes_per_pixel();
        let row_bytes = (PSE_HISTORY_GRID_SIZE as usize) * bytes_per_pixel;
        let zeros = vec![0u8; row_bytes * (PSE_HISTORY_GRID_SIZE as usize)];
        let layout = TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(row_bytes as u32),
            rows_per_image: Some(PSE_HISTORY_GRID_SIZE),
        };
        for tex in [&tex0, &tex1] {
            render_queue.write_texture(tex.as_image_copy(), &zeros, layout, size);
        }

        let view0 = tex0.create_view(&TextureViewDescriptor {
            aspect: TextureAspect::All,
            ..Default::default()
        });
        let view1 = tex1.create_view(&TextureViewDescriptor {
            aspect: TextureAspect::All,
            ..Default::default()
        });

        Self {
            _textures: [tex0, tex1],
            views: [view0, view1],
            read_index_is_one: AtomicBool::new(false),
        }
    }
}

/// `Core3d` system set for the mandatory PSE temporal luminance limiter pass.
/// Any custom post-process (such as `chamber_vignette`) orders `.before(PseLimiterPassSet)`.
#[derive(SystemSet, Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct PseLimiterPassSet;

/// Mandatory Bevy post-processing plugin enforcing hardware-level temporal luminance limits.
#[derive(Default)]
pub struct PseLimiterPlugin;

impl Plugin for PseLimiterPlugin {
    fn build(&self, app: &mut App) {
        let shader_handle =
            if let Some(mut shaders) = app.world_mut().get_resource_mut::<Assets<Shader>>() {
                Some(shaders.add(Shader::from_wgsl(
                    PSE_LIMITER_WGSL,
                    "assets/shaders/pse_limiter.wgsl",
                )))
            } else {
                None
            };

        app.add_plugins((
            ExtractComponentPlugin::<PseLimiterSettings>::default(),
            UniformComponentPlugin::<PseLimiterSettings>::default(),
        ))
        .add_systems(
            Update,
            (attach_pse_limiter_to_cameras, sync_pse_limiter_settings)
                .chain()
                .in_set(ComplySet::VisualAndHaptics),
        );

        let (Some(shader_handle), Some(render_app)) =
            (shader_handle, app.get_sub_app_mut(RenderApp))
        else {
            return;
        };

        render_app
            .insert_resource(PseLimiterShaderHandle(shader_handle))
            .init_gpu_resource::<SpecializedRenderPipelines<PseLimiterPipeline>>()
            .add_systems(RenderStartup, init_pse_limiter_pipeline)
            .add_systems(
                Render,
                prepare_pse_limiter_views.in_set(RenderSystems::Prepare),
            )
            .add_systems(
                Core3d,
                pse_limiter_post_process
                    .in_set(Core3dSystems::PostProcess)
                    .in_set(PseLimiterPassSet)
                    .after(tonemapping),
            );

        info!(
            target: "comply::visuals",
            grid = PSE_HISTORY_GRID_SIZE,
            "Initialized mandatory PseLimiterPlugin post-process"
        );
    }
}

fn attach_pse_limiter_to_cameras(
    mut commands: Commands,
    cameras: Query<Entity, (With<Camera3d>, Without<PseLimiterSettings>)>,
    safety: Res<SafetyConfig>,
    state: Res<State<SessionState>>,
    time: Option<Res<Time>>,
) {
    let dt = time.map(|t| t.delta_secs()).unwrap_or(1.0 / 90.0);
    let initial = PseLimiterSettings::from_safety_and_state(&safety, *state.get(), dt);
    for entity in &cameras {
        commands.entity(entity).insert(initial);
    }
}

fn sync_pse_limiter_settings(
    safety: Res<SafetyConfig>,
    state: Res<State<SessionState>>,
    time: Option<Res<Time>>,
    mut query: Query<&mut PseLimiterSettings>,
) {
    let dt = time.map(|t| t.delta_secs()).unwrap_or(1.0 / 90.0);
    let updated = PseLimiterSettings::from_safety_and_state(&safety, *state.get(), dt);
    for mut settings in &mut query {
        *settings = updated;
    }
}

fn init_pse_limiter_pipeline(
    mut commands: Commands,
    render_device: Res<RenderDevice>,
    pipeline_cache: Res<PipelineCache>,
    shader_handle: Res<PseLimiterShaderHandle>,
) {
    let layout = BindGroupLayoutDescriptor::new(
        "pse_limiter_bind_group_layout",
        &BindGroupLayoutEntries::sequential(
            ShaderStages::FRAGMENT,
            (
                texture_2d(TextureSampleType::Float { filterable: true }),
                sampler(SamplerBindingType::Filtering),
                texture_2d(TextureSampleType::Float { filterable: true }),
                uniform_buffer::<PseLimiterSettings>(true),
            ),
        ),
    );

    let sampler = render_device.create_sampler(&SamplerDescriptor {
        label: Some("pse_limiter_linear_sampler"),
        min_filter: FilterMode::Linear,
        mag_filter: FilterMode::Linear,
        mipmap_filter: MipmapFilterMode::Linear,
        ..Default::default()
    });

    let history_pipeline_id = pipeline_cache.queue_render_pipeline(RenderPipelineDescriptor {
        label: Some("pse_limiter_history_16x16_pipeline".into()),
        layout: vec![layout.clone()],
        vertex: VertexState {
            shader: shader_handle.0.clone(),
            entry_point: Some("vertex_fullscreen".into()),
            shader_defs: vec![],
            buffers: vec![],
        },
        fragment: Some(FragmentState {
            shader: shader_handle.0.clone(),
            entry_point: Some("downsample_and_update_history".into()),
            shader_defs: vec![],
            targets: vec![Some(ColorTargetState {
                format: pse_history_texture_format(),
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

    commands.insert_resource(PseLimiterPipeline {
        layout,
        sampler,
        shader: shader_handle.0.clone(),
        history_pipeline_id,
    });
}

impl SpecializedRenderPipeline for PseLimiterPipeline {
    type Key = TextureFormat;

    fn specialize(&self, target_format: Self::Key) -> RenderPipelineDescriptor {
        RenderPipelineDescriptor {
            label: Some("pse_limiter_apply_pipeline".into()),
            layout: vec![self.layout.clone()],
            vertex: VertexState {
                shader: self.shader.clone(),
                entry_point: Some("vertex_fullscreen".into()),
                shader_defs: vec![],
                buffers: vec![],
            },
            fragment: Some(FragmentState {
                shader: self.shader.clone(),
                entry_point: Some("apply_pse_limiter".into()),
                shader_defs: vec![],
                targets: vec![Some(ColorTargetState {
                    format: target_format,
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

fn prepare_pse_limiter_views(
    mut commands: Commands,
    render_device: Res<RenderDevice>,
    render_queue: Res<RenderQueue>,
    pipeline_cache: Res<PipelineCache>,
    mut pipelines: ResMut<SpecializedRenderPipelines<PseLimiterPipeline>>,
    pse_pipeline: Res<PseLimiterPipeline>,
    views: Query<(Entity, &ViewTarget, Option<&PseHistoryBuffers>), With<PseLimiterSettings>>,
) {
    for (entity, view_target, existing_history) in &views {
        let apply_id = pipelines.specialize(
            &pipeline_cache,
            &pse_pipeline,
            view_target.main_texture_format(),
        );
        let mut entity_cmds = commands.entity(entity);
        entity_cmds.insert(PseApplyPipelineId(apply_id));

        if existing_history.is_none() {
            entity_cmds.insert(PseHistoryBuffers::new(&render_device, &render_queue));
        }
    }
}

fn pse_limiter_post_process(
    view: ViewQuery<(
        &ViewTarget,
        &PseApplyPipelineId,
        &DynamicUniformIndex<PseLimiterSettings>,
        &PseHistoryBuffers,
        &PseLimiterSettings,
    )>,
    pipeline_cache: Res<PipelineCache>,
    pse_pipeline: Res<PseLimiterPipeline>,
    uniforms: Res<ComponentUniforms<PseLimiterSettings>>,
    mut ctx: RenderContext,
) {
    let (view_target, apply_pipeline_id, uniform_index, history, settings) = view.into_inner();

    let (Some(history_pipeline), Some(apply_pipeline), Some(uniform_binding)) = (
        pipeline_cache.get_render_pipeline(pse_pipeline.history_pipeline_id),
        pipeline_cache.get_render_pipeline(apply_pipeline_id.0),
        uniforms.uniforms().binding(),
    ) else {
        return;
    };

    let read_idx = usize::from(history.read_index_is_one.load(Ordering::Acquire));
    let write_idx = 1 - read_idx;

    let layout = pipeline_cache.get_bind_group_layout(&pse_pipeline.layout);

    // Pass 1: Sample read-only `main_texture_view()` into 16x16 history grid so state entry into
    // `LockInSequence` is freshly seeded without touching or resampling the eye ViewTarget.
    let history_bind_group = ctx.render_device().create_bind_group(
        Some("pse_limiter_history_bind_group"),
        &layout,
        &BindGroupEntries::sequential((
            view_target.main_texture_view(),
            &pse_pipeline.sampler,
            &history.views[read_idx],
            uniform_binding.clone(),
        )),
    );
    {
        let mut pass = ctx.begin_tracked_render_pass(RenderPassDescriptor {
            label: Some("pse_limiter_history_pass"),
            color_attachments: &[Some(RenderPassColorAttachment {
                view: &history.views[write_idx],
                depth_slice: None,
                resolve_target: None,
                ops: Operations::default(),
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        pass.set_render_pipeline(history_pipeline);
        pass.set_bind_group(0, &history_bind_group, &[uniform_index.index()]);
        pass.draw(0..3, 0..1);
    }

    // Flip ping-pong slot so next frame reads what Pass 1 just wrote.
    history
        .read_index_is_one
        .store(write_idx == 1, Ordering::Release);

    // When bypassed (e.g. Reception IntakeLobby, Pause, Aftercare, SafeRoom), leave the VR eye
    // texture untouched with zero post_process_write() resampling or temporal smearing.
    if settings.is_bypassed() {
        return;
    }

    // Pass 2: Apply damped regional luminance across the full viewport.
    let post_process = view_target.post_process_write();
    let apply_bind_group = ctx.render_device().create_bind_group(
        Some("pse_limiter_apply_bind_group"),
        &layout,
        &BindGroupEntries::sequential((
            post_process.source,
            &pse_pipeline.sampler,
            &history.views[write_idx],
            uniform_binding,
        )),
    );
    {
        let mut pass = ctx.begin_tracked_render_pass(RenderPassDescriptor {
            label: Some("pse_limiter_apply_pass"),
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
        pass.set_render_pipeline(apply_pipeline);
        pass.set_bind_group(0, &apply_bind_group, &[uniform_index.index()]);
        pass.draw(0..3, 0..1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::state::app::StatesPlugin;
    use bevy::state::state::NextState;
    use bevy::time::{TimePlugin, TimeUpdateStrategy};
    use comply_director::ComplyDirectorPlugin;
    use comply_safety::{ComplySafetyPlugin, PhotosensitivityTier, ProfilePath};
    use std::time::Duration;

    #[test]
    fn switching_tiers_and_entering_safe_room_updates_camera_uniforms_immediately() {
        let mut app = App::new();
        app.insert_resource(ProfilePath(None))
            .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_millis(
                16,
            )))
            .add_plugins((
                TimePlugin,
                StatesPlugin,
                ComplySafetyPlugin,
                ComplyDirectorPlugin,
                PseLimiterPlugin,
            ));

        let cam = app.world_mut().spawn(Camera3d::default()).id();
        app.update();

        // Enter ConditioningActive -> limiter enforced under StrictSafe.
        app.world_mut()
            .resource_mut::<NextState<SessionState>>()
            .set(SessionState::ConditioningActive);
        app.update();

        let strict = *app.world().entity(cam).get::<PseLimiterSettings>().unwrap();
        assert!(!strict.is_bypassed());

        // Switch tier dynamically at runtime -> limits update on the very next frame.
        app.world_mut()
            .resource_mut::<SafetyConfig>()
            .photosensitivity_tier = PhotosensitivityTier::ExpandedHypno;
        app.update();

        let expanded = *app.world().entity(cam).get::<PseLimiterSettings>().unwrap();
        assert!(!expanded.is_bypassed());
        assert!(expanded.max_delta_per_frame > strict.max_delta_per_frame);
        assert!(expanded.max_contrast_swing > strict.max_contrast_swing);

        // Enter EmergencySafeRoom -> limiter automatically bypasses for static safe lighting.
        app.world_mut()
            .resource_mut::<NextState<SessionState>>()
            .set(SessionState::EmergencySafeRoom);
        app.update();

        let safe_room = *app.world().entity(cam).get::<PseLimiterSettings>().unwrap();
        assert!(safe_room.is_bypassed());

        // Static non-conditioning UI / grounding states all bypass temporal damping so there is zero
        // blur/smear on the intake form & reception lounge, while all conditioning states enforce it.
        let cfg = app.world().resource::<SafetyConfig>();
        for static_state in [
            SessionState::BootCalibration,
            SessionState::IntakeLobby,
            SessionState::PausedSafeOverlay,
            SessionState::AftercareRoom,
            SessionState::EmergencySafeRoom,
        ] {
            let s = PseLimiterSettings::from_safety_and_state(cfg, static_state, 1.0 / 90.0);
            assert!(
                s.is_bypassed(),
                "{static_state:?} must bypass PSE temporal damping"
            );
        }
        for active_state in [
            SessionState::LockInSequence,
            SessionState::ConditioningActive,
            SessionState::AwakeningSequence,
            SessionState::SleepFadeOut,
        ] {
            let s = PseLimiterSettings::from_safety_and_state(cfg, active_state, 1.0 / 90.0);
            assert!(
                !s.is_bypassed(),
                "{active_state:?} must enforce PSE temporal damping"
            );
        }
    }

    /// Runs the exact production `assets/shaders/pse_limiter.wgsl` shader on the GPU via wgpu,
    /// feeding a 15 Hz full-screen black-to-white strobe quad and verifying via render-target
    /// readback that `StrictSafe` heavily damps flash luminance swings while `bypass` passes through.
    #[test]
    fn gpu_render_target_readback_verifies_15hz_strobe_damping() {
        let instance = wgpu::Instance::default();
        let adapter = futures_lite::future::block_on(instance.request_adapter(
            &wgpu::RequestAdapterOptions {
                power_preference: wgpu::PowerPreference::LowPower,
                compatible_surface: None,
                force_fallback_adapter: false,
            },
        ));

        let Ok(adapter) = adapter else {
            // Skip gracefully on headless runners without any GPU or software rasterizer.
            return;
        };

        let (device, queue) = futures_lite::future::block_on(
            adapter.request_device(&wgpu::DeviceDescriptor::default()),
        )
        .expect("request wgpu device");

        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("pse_limiter_gpu_test"),
            source: wgpu::ShaderSource::Wgsl(PSE_LIMITER_WGSL.into()),
        });

        let bind_group_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("pse_test_bgl"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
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

        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("pse_test_pl"),
            bind_group_layouts: &[Some(&bind_group_layout)],
            immediate_size: 0,
        });

        let make_pipeline = |entry: &str, format: wgpu::TextureFormat| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(entry),
                layout: Some(&pipeline_layout),
                vertex: wgpu::VertexState {
                    module: &shader,
                    entry_point: Some("vertex_fullscreen"),
                    compilation_options: Default::default(),
                    buffers: &[],
                },
                fragment: Some(wgpu::FragmentState {
                    module: &shader,
                    entry_point: Some(entry),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format,
                        blend: None,
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                primitive: wgpu::PrimitiveState::default(),
                depth_stencil: None,
                multisample: wgpu::MultisampleState::default(),
                multiview_mask: None,
                cache: None,
            })
        };

        let history_pipeline = make_pipeline(
            "downsample_and_update_history",
            wgpu::TextureFormat::Rgba16Float,
        );
        let apply_pipeline = make_pipeline("apply_pse_limiter", wgpu::TextureFormat::Rgba8Unorm);

        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });

        let scene_size = wgpu::Extent3d {
            width: 64,
            height: 64,
            depth_or_array_layers: 1,
        };
        let scene_tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("scene_strobe_tex"),
            size: scene_size,
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        let output_tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("output_tex"),
            size: scene_size,
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });

        let hist_size = wgpu::Extent3d {
            width: PSE_HISTORY_GRID_SIZE,
            height: PSE_HISTORY_GRID_SIZE,
            depth_or_array_layers: 1,
        };
        let hist_desc = wgpu::TextureDescriptor {
            label: Some("hist_tex"),
            size: hist_size,
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba16Float,
            usage: wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::RENDER_ATTACHMENT
                | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        };
        let hist0 = device.create_texture(&hist_desc);
        let hist1 = device.create_texture(&hist_desc);
        let zero_hist = vec![0u8; (PSE_HISTORY_GRID_SIZE * PSE_HISTORY_GRID_SIZE * 8) as usize];
        for h in [&hist0, &hist1] {
            queue.write_texture(
                h.as_image_copy(),
                &zero_hist,
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(PSE_HISTORY_GRID_SIZE * 8),
                    rows_per_image: Some(PSE_HISTORY_GRID_SIZE),
                },
                hist_size,
            );
        }

        let scene_view = scene_tex.create_view(&Default::default());
        let output_view = output_tex.create_view(&Default::default());
        let hist_views = [
            hist0.create_view(&Default::default()),
            hist1.create_view(&Default::default()),
        ];

        let uniform_buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("pse_uniform_buf"),
            size: 16,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        // 64 pixels * 4 bytes = 256 bytes/row (already 256-byte aligned for wgpu copy_texture_to_buffer).
        let readback_buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("readback_buf"),
            size: (64 * 64 * 4) as u64,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });

        let black_pixels = vec![0u8; 64 * 64 * 4];
        let mut white_pixels = vec![255u8; 64 * 64 * 4];
        for px in white_pixels.chunks_exact_mut(4) {
            px[3] = 255;
        }

        let mut read_idx = 0usize;
        let run_frame =
            |is_white: bool, settings: PseLimiterSettings, read_idx: &mut usize| -> f32 {
                let pixels = if is_white {
                    &white_pixels
                } else {
                    &black_pixels
                };
                queue.write_texture(
                    scene_tex.as_image_copy(),
                    pixels,
                    wgpu::TexelCopyBufferLayout {
                        offset: 0,
                        bytes_per_row: Some(64 * 4),
                        rows_per_image: Some(64),
                    },
                    scene_size,
                );

                let uniform_bytes: [u8; 16] = unsafe {
                    std::mem::transmute([
                        settings.max_delta_per_frame,
                        settings.ema_alpha,
                        settings.bypass,
                        settings.max_contrast_swing,
                    ])
                };
                queue.write_buffer(&uniform_buf, 0, &uniform_bytes);

                let write_idx = 1 - *read_idx;
                let bg_hist = device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: None,
                    layout: &bind_group_layout,
                    entries: &[
                        wgpu::BindGroupEntry {
                            binding: 0,
                            resource: wgpu::BindingResource::TextureView(&scene_view),
                        },
                        wgpu::BindGroupEntry {
                            binding: 1,
                            resource: wgpu::BindingResource::Sampler(&sampler),
                        },
                        wgpu::BindGroupEntry {
                            binding: 2,
                            resource: wgpu::BindingResource::TextureView(&hist_views[*read_idx]),
                        },
                        wgpu::BindGroupEntry {
                            binding: 3,
                            resource: uniform_buf.as_entire_binding(),
                        },
                    ],
                });
                let bg_apply = device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: None,
                    layout: &bind_group_layout,
                    entries: &[
                        wgpu::BindGroupEntry {
                            binding: 0,
                            resource: wgpu::BindingResource::TextureView(&scene_view),
                        },
                        wgpu::BindGroupEntry {
                            binding: 1,
                            resource: wgpu::BindingResource::Sampler(&sampler),
                        },
                        wgpu::BindGroupEntry {
                            binding: 2,
                            resource: wgpu::BindingResource::TextureView(&hist_views[write_idx]),
                        },
                        wgpu::BindGroupEntry {
                            binding: 3,
                            resource: uniform_buf.as_entire_binding(),
                        },
                    ],
                });

                let mut encoder = device.create_command_encoder(&Default::default());
                {
                    let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                        label: Some("test_hist"),
                        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                            view: &hist_views[write_idx],
                            depth_slice: None,
                            resolve_target: None,
                            ops: wgpu::Operations {
                                load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                                store: wgpu::StoreOp::Store,
                            },
                        })],
                        ..Default::default()
                    });
                    pass.set_pipeline(&history_pipeline);
                    pass.set_bind_group(0, &bg_hist, &[]);
                    pass.draw(0..3, 0..1);
                }
                {
                    let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                        label: Some("test_apply"),
                        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                            view: &output_view,
                            depth_slice: None,
                            resolve_target: None,
                            ops: wgpu::Operations {
                                load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                                store: wgpu::StoreOp::Store,
                            },
                        })],
                        ..Default::default()
                    });
                    pass.set_pipeline(&apply_pipeline);
                    pass.set_bind_group(0, &bg_apply, &[]);
                    pass.draw(0..3, 0..1);
                }
                encoder.copy_texture_to_buffer(
                    output_tex.as_image_copy(),
                    wgpu::TexelCopyBufferInfo {
                        buffer: &readback_buf,
                        layout: wgpu::TexelCopyBufferLayout {
                            offset: 0,
                            bytes_per_row: Some(64 * 4),
                            rows_per_image: Some(64),
                        },
                    },
                    scene_size,
                );
                queue.submit(Some(encoder.finish()));

                let slice = readback_buf.slice(..);
                let (tx, rx) = std::sync::mpsc::channel();
                slice.map_async(wgpu::MapMode::Read, move |res| {
                    let _ = tx.send(res);
                });
                let _ = device.poll(wgpu::PollType::wait_indefinitely());
                rx.recv().unwrap().unwrap();

                let data = slice.get_mapped_range();
                let center_offset = (32 * 64 + 32) * 4;
                let r = data[center_offset] as f32 / 255.0;
                let g = data[center_offset + 1] as f32 / 255.0;
                let b = data[center_offset + 2] as f32 / 255.0;
                drop(data);
                readback_buf.unmap();

                *read_idx = write_idx;
                0.2126 * r + 0.7152 * g + 0.0722 * b
            };

        // 1. Run 32 frames of 15 Hz black/white strobe at 60 Hz (flips every 2 frames) under StrictSafe.
        let strict_cfg = SafetyConfig {
            photosensitivity_tier: PhotosensitivityTier::StrictSafe,
            ..Default::default()
        };
        let strict_settings = PseLimiterSettings::from_safety_and_state(
            &strict_cfg,
            SessionState::ConditioningActive,
            1.0 / 60.0,
        );

        let mut strict_lumas = Vec::new();
        for frame in 0..32 {
            let is_white = (frame / 2) % 2 == 1;
            strict_lumas.push(run_frame(is_white, strict_settings, &mut read_idx));
        }

        // Measure max frame-to-frame luminance swing after frame 0 seeding.
        let max_strict_delta = strict_lumas
            .windows(2)
            .map(|w| (w[1] - w[0]).abs())
            .fold(0.0_f32, f32::max);
        assert!(
            max_strict_delta < 0.02,
            "StrictSafe must severely damp 15 Hz black-to-white strobe (max delta={max_strict_delta:.4}, lumas={strict_lumas:?})"
        );

        // 2. Switch dynamically to EmergencySafeRoom (bypass = 1.0) -> white frame passes straight through!
        let safe_room_settings = PseLimiterSettings::from_safety_and_state(
            &strict_cfg,
            SessionState::EmergencySafeRoom,
            1.0 / 60.0,
        );
        let bypassed_luma = run_frame(true, safe_room_settings, &mut read_idx);
        assert!(
            bypassed_luma > 0.98,
            "Bypassed EmergencySafeRoom should pass full luminance through, got {bypassed_luma}"
        );
    }

    #[test]
    fn core3d_orders_pse_limiter_strictly_before_ui_pass() {
        #[derive(Resource, Default)]
        struct PassOrder(Vec<&'static str>);

        fn mock_tonemapping(mut order: ResMut<PassOrder>) {
            order.0.push("tonemapping");
        }
        fn mock_pse_limiter(mut order: ResMut<PassOrder>) {
            order.0.push("pse_limiter");
        }
        fn mock_ui_pass(mut order: ResMut<PassOrder>) {
            order.0.push("ui_pass");
        }
        fn mock_upscaling(mut order: ResMut<PassOrder>) {
            order.0.push("upscaling");
        }

        let mut schedule = Core3d::base_schedule();
        schedule.add_systems((
            mock_tonemapping.in_set(Core3dSystems::PostProcess),
            mock_pse_limiter
                .in_set(Core3dSystems::PostProcess)
                .after(mock_tonemapping),
            mock_ui_pass
                .after(Core3dSystems::PostProcess)
                .before(mock_upscaling),
            mock_upscaling.after(Core3dSystems::PostProcess),
        ));

        let mut world = bevy::ecs::world::World::new();
        world.insert_resource(PassOrder::default());

        for _ in 0..20 {
            world.resource_mut::<PassOrder>().0.clear();
            schedule.run(&mut world);
            assert_eq!(
                world.resource::<PassOrder>().0,
                vec!["tonemapping", "pse_limiter", "ui_pass", "upscaling"],
                "PSE limiter must run inside Core3dSystems::PostProcess strictly before ui_pass"
            );
        }
    }
}
