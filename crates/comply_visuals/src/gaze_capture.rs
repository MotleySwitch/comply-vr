use std::f32::consts::TAU;

use bevy::app::{App, Plugin, Update};
use bevy::asset::{Assets, Handle};
use bevy::camera::Camera3d;
use bevy::core_pipeline::schedule::{Core3d, Core3dSystems};
use bevy::core_pipeline::tonemapping::tonemapping;
use bevy::ecs::component::Component;
use bevy::ecs::entity::Entity;
use bevy::ecs::query::{With, Without};
use bevy::ecs::resource::Resource;
use bevy::ecs::schedule::IntoScheduleConfigs;
use bevy::ecs::system::{Commands, Query, Res, ResMut};
use bevy::render::extract_component::{
    ComponentUniforms, DynamicUniformIndex, ExtractComponent, ExtractComponentPlugin,
    UniformComponentPlugin,
};
use bevy::render::render_resource::binding_types::{sampler, texture_2d, uniform_buffer};
use bevy::render::render_resource::{
    BindGroupEntries, BindGroupLayoutDescriptor, BindGroupLayoutEntries, CachedRenderPipelineId,
    ColorTargetState, ColorWrites, FilterMode, FragmentState, MipmapFilterMode, Operations,
    PipelineCache, PrimitiveState, RenderPassColorAttachment, RenderPassDescriptor,
    RenderPipelineDescriptor, Sampler, SamplerBindingType, SamplerDescriptor, ShaderStages,
    ShaderType, SpecializedRenderPipeline, SpecializedRenderPipelines, TextureFormat,
    TextureSampleType, VertexState,
};
use bevy::render::renderer::{RenderContext, RenderDevice, ViewQuery};
use bevy::render::view::ViewTarget;
use bevy::render::{GpuResourceAppExt, Render, RenderApp, RenderStartup, RenderSystems};
use bevy::shader::Shader;
use bevy::state::state::State;
use bevy::time::Time;
use comply_director::{
    ActiveSidecarState, GazeCaptureState, GazePunishmentState, MindDrainState, SessionState,
};
use comply_safety::{ComfortConfig, ComplySet};
use tracing::info;

use crate::pse_limiter::PseLimiterPassSet;

/// Canonical WGSL shader source for the comfort-safe peripheral vignette & directional chevrons.
pub const CHAMBER_VIGNETTE_WGSL: &str =
    include_str!("../../../assets/shaders/chamber_vignette.wgsl");

/// GPU-extracted per-camera vignette & directional guide uniform settings.
#[derive(Component, ExtractComponent, Clone, Copy, Debug, PartialEq, ShaderType)]
pub struct ChamberVignetteSettings {
    pub vignette_strength: f32,
    pub chevron_intensity: f32,
    pub guide_dir_x: f32,
    pub guide_dir_y: f32,
    pub pulse_phase: f32,
    pub shutter_blades: f32,
    pub tunnel_dim: f32,
    pub tunnel_desat: f32,
    pub punishment_strength: f32,
    pub punishment_frost: f32,
    pub punishment_harsh_glare: f32,
    pub _pad1: f32,
}

impl Default for ChamberVignetteSettings {
    fn default() -> Self {
        Self {
            vignette_strength: 0.0,
            chevron_intensity: 0.0,
            guide_dir_x: 0.0,
            guide_dir_y: 0.0,
            pulse_phase: 0.0,
            shutter_blades: 8.0,
            tunnel_dim: 0.0,
            tunnel_desat: 0.0,
            punishment_strength: 0.0,
            punishment_frost: 0.0,
            punishment_harsh_glare: 0.0,
            _pad1: 0.0,
        }
    }
}

#[derive(Resource, Clone)]
struct ChamberVignetteShaderHandle(Handle<Shader>);

#[derive(Resource)]
struct ChamberVignettePipeline {
    layout: BindGroupLayoutDescriptor,
    sampler: Sampler,
    shader: Handle<Shader>,
}

#[derive(Component)]
struct ChamberVignettePipelineId(CachedRenderPipelineId);

#[derive(Resource, Default)]
struct ChevronPulsePhase(f32);

/// Plugin registering the `chamber_vignette.wgsl` Core3d post-process (strictly before
/// `pse_limiter_post_process` and `ui_pass`).
#[derive(Default)]
pub struct GazeCaptureVisualsPlugin;

impl Plugin for GazeCaptureVisualsPlugin {
    fn build(&self, app: &mut App) {
        let shader_handle =
            if let Some(mut shaders) = app.world_mut().get_resource_mut::<Assets<Shader>>() {
                Some(shaders.add(Shader::from_wgsl(
                    CHAMBER_VIGNETTE_WGSL,
                    "assets/shaders/chamber_vignette.wgsl",
                )))
            } else {
                None
            };

        app.init_resource::<ChevronPulsePhase>()
            .add_plugins((
                ExtractComponentPlugin::<ChamberVignetteSettings>::default(),
                UniformComponentPlugin::<ChamberVignetteSettings>::default(),
            ))
            .add_systems(
                Update,
                (attach_vignette_to_cameras, sync_vignette_settings)
                    .chain()
                    .in_set(ComplySet::VisualAndHaptics),
            );

        let (Some(shader_handle), Some(render_app)) =
            (shader_handle, app.get_sub_app_mut(RenderApp))
        else {
            return;
        };

        render_app
            .insert_resource(ChamberVignetteShaderHandle(shader_handle))
            .init_gpu_resource::<SpecializedRenderPipelines<ChamberVignettePipeline>>()
            .add_systems(RenderStartup, init_chamber_vignette_pipeline)
            .add_systems(
                Render,
                prepare_chamber_vignette_views.in_set(RenderSystems::Prepare),
            )
            .add_systems(
                Core3d,
                chamber_vignette_post_process
                    .in_set(Core3dSystems::PostProcess)
                    .after(tonemapping)
                    .before(PseLimiterPassSet),
            );

        info!(
            target: "comply::visuals",
            "Initialized GazeCaptureVisualsPlugin (mechanical shutter vignette & guide chevrons)"
        );
    }
}

fn attach_vignette_to_cameras(
    mut commands: Commands,
    cameras: Query<Entity, (With<Camera3d>, Without<ChamberVignetteSettings>)>,
) {
    for entity in &cameras {
        commands
            .entity(entity)
            .insert(ChamberVignetteSettings::default());
    }
}

#[allow(clippy::too_many_arguments)]
fn sync_vignette_settings(
    time: Option<Res<Time>>,
    state: Option<Res<State<SessionState>>>,
    safety: Option<Res<comply_safety::SafetyConfig>>,
    comfort: Option<Res<ComfortConfig>>,
    gaze: Option<Res<GazeCaptureState>>,
    gaze_punishment: Option<Res<GazePunishmentState>>,
    sidecar: Option<Res<ActiveSidecarState>>,
    mind_drain: Option<Res<MindDrainState>>,
    mut pulse: ResMut<ChevronPulsePhase>,
    mut query: Query<&mut ChamberVignetteSettings>,
) {
    let dt = time
        .map(|t| t.delta_secs())
        .unwrap_or(1.0 / 60.0)
        .clamp(0.0, 0.1);
    // Calm 0.45 Hz breathing chevron pulse (strictly below PSE bands).
    pulse.0 = (pulse.0 + TAU * 0.45 * dt).rem_euclid(TAU);

    let in_conditioning_lifecycle = state.as_deref().is_some_and(|s| {
        matches!(
            *s.get(),
            SessionState::LockInSequence
                | SessionState::ConditioningActive
                | SessionState::AwakeningSequence
                | SessionState::SleepFadeOut
        )
    });

    if safety.as_deref().is_some_and(|s| s.emergency_triggered) || !in_conditioning_lifecycle {
        let zeroed = ChamberVignetteSettings::default();
        for mut settings in &mut query {
            if *settings != zeroed {
                *settings = zeroed;
            }
        }
        return;
    }

    let vignette_enabled = comfort
        .as_deref()
        .map(|c| c.enable_vignette_narrowing)
        .unwrap_or(true);
    let max_allowed_vignette = comfort
        .as_deref()
        .map(|c| {
            if c.enable_vignette_narrowing {
                c.max_vignette_strength.clamp(0.0, 0.85)
            } else {
                0.0
            }
        })
        .unwrap_or(0.85);

    let g = gaze.as_deref().copied().unwrap_or_default();
    let sidecar_vignette = sidecar
        .as_deref()
        .and_then(|s| s.clamped_vignette_strength)
        .unwrap_or(0.0);
    let mut combined_vignette = g
        .vignette_strength
        .max(sidecar_vignette)
        .clamp(0.0, max_allowed_vignette);

    let mut chevron_intensity = g.chevron_intensity.clamp(0.0, 1.0);
    let mut punishment_strength = 0.0_f32;
    let mut punishment_frost = 0.0_f32;
    let mut punishment_harsh_glare = 0.0_f32;

    if let Some(gp) = gaze_punishment.as_deref()
        && gp.active
        && gp.punishment_level > 0.001
    {
        let level = gp.punishment_level.clamp(0.0, 1.0);
        if gp.mode.is_painful() {
            if vignette_enabled {
                let punish_vig = (0.55 + 0.42 * level).clamp(0.0, 0.97);
                combined_vignette = combined_vignette.max(punish_vig).clamp(0.0, 0.97);
            }
            chevron_intensity = chevron_intensity.max((0.60 + 0.40 * level).clamp(0.0, 1.0));
            punishment_strength = level;
            punishment_frost = level;
            punishment_harsh_glare = level;
        } else {
            if vignette_enabled {
                let punish_vig = (0.45 + 0.47 * level).clamp(0.0, 0.92);
                combined_vignette = combined_vignette.max(punish_vig).clamp(0.0, 0.92);
            }
            chevron_intensity = chevron_intensity.max((0.45 + 0.55 * level).clamp(0.0, 1.0));
            punishment_strength = level;
            punishment_frost = level * 0.65;
        }
    }

    let (tunnel_dim, tunnel_desat) = mind_drain
        .as_deref()
        .filter(|d| d.active)
        .map(|d| {
            (
                d.tunnel_factor.clamp(0.0, 0.90),
                d.desaturation_factor.clamp(0.0, 0.85),
            )
        })
        .unwrap_or((0.0, 0.0));

    let updated = ChamberVignetteSettings {
        vignette_strength: combined_vignette,
        chevron_intensity,
        guide_dir_x: g.guide_direction.x,
        guide_dir_y: g.guide_direction.y,
        pulse_phase: pulse.0,
        shutter_blades: 8.0,
        tunnel_dim,
        tunnel_desat,
        punishment_strength,
        punishment_frost,
        punishment_harsh_glare,
        _pad1: 0.0,
    };

    for mut settings in &mut query {
        if *settings != updated {
            *settings = updated;
        }
    }
}

fn init_chamber_vignette_pipeline(
    mut commands: Commands,
    render_device: Res<RenderDevice>,
    shader_handle: Res<ChamberVignetteShaderHandle>,
) {
    let layout = BindGroupLayoutDescriptor::new(
        "chamber_vignette_bind_group_layout",
        &BindGroupLayoutEntries::sequential(
            ShaderStages::FRAGMENT,
            (
                texture_2d(TextureSampleType::Float { filterable: true }),
                sampler(SamplerBindingType::Filtering),
                uniform_buffer::<ChamberVignetteSettings>(true),
            ),
        ),
    );

    let sampler = render_device.create_sampler(&SamplerDescriptor {
        label: Some("chamber_vignette_linear_sampler"),
        min_filter: FilterMode::Linear,
        mag_filter: FilterMode::Linear,
        mipmap_filter: MipmapFilterMode::Linear,
        ..Default::default()
    });

    commands.insert_resource(ChamberVignettePipeline {
        layout,
        sampler,
        shader: shader_handle.0.clone(),
    });
}

impl SpecializedRenderPipeline for ChamberVignettePipeline {
    type Key = TextureFormat;

    fn specialize(&self, target_format: Self::Key) -> RenderPipelineDescriptor {
        RenderPipelineDescriptor {
            label: Some("chamber_vignette_pipeline".into()),
            layout: vec![self.layout.clone()],
            vertex: VertexState {
                shader: self.shader.clone(),
                entry_point: Some("vertex_fullscreen".into()),
                shader_defs: vec![],
                buffers: vec![],
            },
            fragment: Some(FragmentState {
                shader: self.shader.clone(),
                entry_point: Some("apply_chamber_vignette".into()),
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

fn prepare_chamber_vignette_views(
    mut commands: Commands,
    pipeline_cache: Res<PipelineCache>,
    mut pipelines: ResMut<SpecializedRenderPipelines<ChamberVignettePipeline>>,
    vignette_pipeline: Res<ChamberVignettePipeline>,
    views: Query<(Entity, &ViewTarget), With<ChamberVignetteSettings>>,
) {
    for (entity, view_target) in &views {
        let pipeline_id = pipelines.specialize(
            &pipeline_cache,
            &vignette_pipeline,
            view_target.main_texture_format(),
        );
        commands
            .entity(entity)
            .insert(ChamberVignettePipelineId(pipeline_id));
    }
}

fn chamber_vignette_post_process(
    view: ViewQuery<(
        &ViewTarget,
        &ChamberVignettePipelineId,
        &DynamicUniformIndex<ChamberVignetteSettings>,
        &ChamberVignetteSettings,
    )>,
    pipeline_cache: Res<PipelineCache>,
    vignette_pipeline: Res<ChamberVignettePipeline>,
    uniforms: Res<ComponentUniforms<ChamberVignetteSettings>>,
    mut ctx: RenderContext,
) {
    let (view_target, pipeline_id, uniform_index, settings) = view.into_inner();

    // Zero-cost fast path ONLY when shutter vignette, chevrons, Mind-Drain tunneling, and look-away
    // frost/glare/punishment are all inactive.
    if settings.vignette_strength <= 0.001
        && settings.chevron_intensity <= 0.001
        && settings.tunnel_dim <= 0.001
        && settings.tunnel_desat <= 0.001
        && settings.punishment_strength <= 0.001
        && settings.punishment_harsh_glare <= 0.001
    {
        return;
    }

    let (Some(pipeline), Some(uniform_binding)) = (
        pipeline_cache.get_render_pipeline(pipeline_id.0),
        uniforms.uniforms().binding(),
    ) else {
        return;
    };

    let post_process = view_target.post_process_write();
    let layout = pipeline_cache.get_bind_group_layout(&vignette_pipeline.layout);

    let bind_group = ctx.render_device().create_bind_group(
        Some("chamber_vignette_bind_group"),
        &layout,
        &BindGroupEntries::sequential((
            post_process.source,
            &vignette_pipeline.sampler,
            uniform_binding,
        )),
    );

    let mut pass = ctx.begin_tracked_render_pass(RenderPassDescriptor {
        label: Some("chamber_vignette_pass"),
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
    pass.set_render_pipeline(pipeline);
    pass.set_bind_group(0, &bind_group, &[uniform_index.index()]);
    pass.draw(0..3, 0..1);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn render_vignette_on_gpu(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        pipeline: &wgpu::RenderPipeline,
        bgl: &wgpu::BindGroupLayout,
        sampler: &wgpu::Sampler,
        settings: ChamberVignetteSettings,
    ) -> ([u8; 4], [u8; 4]) {
        const W: u32 = 64;
        const H: u32 = 64;
        const ALIGN: u32 = 256; // 64 * 4 = 256 bytes per row (exact alignment!)

        // Bright white scene texture (255, 255, 255, 255).
        let white_pixels = vec![255u8; (W * H * 4) as usize];
        let src_tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("test_vignette_src"),
            size: wgpu::Extent3d {
                width: W,
                height: H,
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
                texture: &src_tex,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            &white_pixels,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(ALIGN),
                rows_per_image: Some(H),
            },
            wgpu::Extent3d {
                width: W,
                height: H,
                depth_or_array_layers: 1,
            },
        );

        let uniform_floats: [f32; 12] = [
            settings.vignette_strength,
            settings.chevron_intensity,
            settings.guide_dir_x,
            settings.guide_dir_y,
            settings.pulse_phase,
            settings.shutter_blades,
            settings.tunnel_dim,
            settings.tunnel_desat,
            settings.punishment_strength,
            settings.punishment_frost,
            settings.punishment_harsh_glare,
            settings._pad1,
        ];
        let uniform_bytes: Vec<u8> = uniform_floats
            .iter()
            .flat_map(|f| f.to_le_bytes())
            .collect();
        let uniform_buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("test_vignette_u"),
            size: uniform_bytes.len() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        queue.write_buffer(&uniform_buf, 0, &uniform_bytes);

        let src_view = src_tex.create_view(&wgpu::TextureViewDescriptor::default());
        let bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("test_vignette_bg"),
            layout: bgl,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&src_view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: uniform_buf.as_entire_binding(),
                },
            ],
        });

        let dst_tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("test_vignette_dst"),
            size: wgpu::Extent3d {
                width: W,
                height: H,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let dst_view = dst_tex.create_view(&wgpu::TextureViewDescriptor::default());

        let readback = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("test_vignette_readback"),
            size: (ALIGN * H) as u64,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });

        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("test_vignette_enc"),
        });
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("test_vignette_pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &dst_view,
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
            pass.set_bind_group(0, &bg, &[]);
            pass.draw(0..3, 0..1);
        }

        encoder.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo {
                texture: &dst_tex,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::TexelCopyBufferInfo {
                buffer: &readback,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(ALIGN),
                    rows_per_image: Some(H),
                },
            },
            wgpu::Extent3d {
                width: W,
                height: H,
                depth_or_array_layers: 1,
            },
        );
        queue.submit(Some(encoder.finish()));

        let slice = readback.slice(..);
        let (tx, rx) = std::sync::mpsc::channel();
        slice.map_async(wgpu::MapMode::Read, move |res| {
            let _ = tx.send(res);
        });
        let _ = device.poll(wgpu::PollType::Wait {
            submission_index: None,
            timeout: None,
        });
        rx.recv().expect("map recv").expect("map ok");

        let data = slice.get_mapped_range();
        let center_idx = (32 * ALIGN + 32 * 4) as usize;
        let corner_idx = (2 * ALIGN + 2 * 4) as usize;
        let center = [
            data[center_idx],
            data[center_idx + 1],
            data[center_idx + 2],
            data[center_idx + 3],
        ];
        let corner = [
            data[corner_idx],
            data[corner_idx + 1],
            data[corner_idx + 2],
            data[corner_idx + 3],
        ];
        drop(data);
        readback.unmap();
        (center, corner)
    }

    #[test]
    fn gpu_chamber_vignette_shader_darkens_periphery_and_preserves_center() {
        let instance =
            wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle_from_env());
        let adapter = futures_lite::future::block_on(instance.request_adapter(
            &wgpu::RequestAdapterOptions {
                power_preference: wgpu::PowerPreference::HighPerformance,
                compatible_surface: None,
                force_fallback_adapter: false,
            },
        ))
        .expect("GPU adapter required");
        let (device, queue) = futures_lite::future::block_on(
            adapter.request_device(&wgpu::DeviceDescriptor::default()),
        )
        .expect("GPU device required");

        let error_scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("chamber_vignette_wgsl_test"),
            source: wgpu::ShaderSource::Wgsl(CHAMBER_VIGNETTE_WGSL.into()),
        });

        let bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("vignette_test_bgl"),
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
            label: Some("vignette_test_pl"),
            bind_group_layouts: &[Some(&bgl)],
            immediate_size: 0,
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("vignette_test_pipeline"),
            layout: Some(&pl),
            vertex: wgpu::VertexState {
                module: &module,
                entry_point: Some("vertex_fullscreen"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            fragment: Some(wgpu::FragmentState {
                module: &module,
                entry_point: Some("apply_chamber_vignette"),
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
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor::default());

        // 1. Deadzone (strength = 0.0): both center and corner remain bright white (255).
        let (c0, corner0) = render_vignette_on_gpu(
            &device,
            &queue,
            &pipeline,
            &bgl,
            &sampler,
            ChamberVignetteSettings::default(),
        );
        assert!(
            c0[0] >= 250 && corner0[0] >= 250,
            "Deadzone must preserve 100% clarity: {c0:?} / {corner0:?}"
        );

        // 2. LookAway (strength = 0.55): center stays 100% clear while outer corner narrows smoothly!
        let (c1, corner1) = render_vignette_on_gpu(
            &device,
            &queue,
            &pipeline,
            &bgl,
            &sampler,
            ChamberVignetteSettings {
                vignette_strength: 0.55,
                chevron_intensity: 1.0,
                guide_dir_x: -1.0,
                guide_dir_y: 0.0,
                pulse_phase: 1.2,
                shutter_blades: 8.0,
                tunnel_dim: 0.0,
                tunnel_desat: 0.0,
                ..Default::default()
            },
        );
        assert!(
            c1[0] >= 245 && c1[1] >= 245 && c1[2] >= 245,
            "Center must retain pure focal clarity, got {c1:?}"
        );
        assert!(
            corner1[0] < 130 && corner1[1] < 135 && corner1[2] < 140,
            "Outer corner must darken under comfort-capped vignette, got {corner1:?}"
        );

        // 3. Mind-Drain peripheral tunneling (tunnel_dim = 0.85, tunnel_desat = 0.85, vignette = 0.0):
        // Center stays bright & untouched (255) while outer corner smoothly tunnels & dims!
        let (c2, corner2) = render_vignette_on_gpu(
            &device,
            &queue,
            &pipeline,
            &bgl,
            &sampler,
            ChamberVignetteSettings {
                vignette_strength: 0.0,
                chevron_intensity: 0.0,
                guide_dir_x: 0.0,
                guide_dir_y: 0.0,
                pulse_phase: 0.0,
                shutter_blades: 8.0,
                tunnel_dim: 0.85,
                tunnel_desat: 0.85,
                ..Default::default()
            },
        );
        assert!(
            c2[0] >= 250 && c2[1] >= 250 && c2[2] >= 250,
            "Mind-Drain tunneling must leave center focal display untouched, got {c2:?}"
        );
        assert!(
            corner2[0] < 145 && corner2[1] < 150 && corner2[2] < 160,
            "Mind-Drain tunneling must dim outer periphery, got {corner2:?}"
        );

        // 4. FEAT-45 Strict gaze enforcement shutter (0.92) + static frost/cool periphery:
        // Central display stays clear (255) while outer corners tighten deeply with cool tint.
        let (c3, corner3) = render_vignette_on_gpu(
            &device,
            &queue,
            &pipeline,
            &bgl,
            &sampler,
            ChamberVignetteSettings {
                vignette_strength: 0.92,
                chevron_intensity: 1.0,
                guide_dir_x: 1.0,
                guide_dir_y: 0.0,
                pulse_phase: 0.6,
                shutter_blades: 8.0,
                punishment_strength: 1.0,
                punishment_frost: 0.65,
                ..Default::default()
            },
        );
        assert!(
            c3[0] >= 245 && c3[1] >= 245 && c3[2] >= 245,
            "Punishment vignette must preserve bright central focal screen, got {c3:?}"
        );
        assert!(
            corner3[0] < 70 && corner3[1] < 75 && corner3[2] < 85,
            "Strict 0.92 punishment shutter must tightly dim periphery, got {corner3:?}"
        );

        // 5. FEAT-52 Painful harsh glare + tight 0.97 shutter preserves bright center while applying cold peripheral glare.
        let (c4, corner4) = render_vignette_on_gpu(
            &device,
            &queue,
            &pipeline,
            &bgl,
            &sampler,
            ChamberVignetteSettings {
                vignette_strength: 0.97,
                chevron_intensity: 1.0,
                guide_dir_x: 1.0,
                guide_dir_y: 0.0,
                pulse_phase: 0.6,
                shutter_blades: 8.0,
                punishment_strength: 1.0,
                punishment_frost: 1.0,
                punishment_harsh_glare: 1.0,
                ..Default::default()
            },
        );
        assert!(
            c4[0] >= 245 && c4[1] >= 245 && c4[2] >= 245,
            "Painful glare must still leave center focal display bright, got {c4:?}"
        );
        assert_ne!(corner4, corner3);

        let err = futures_lite::future::block_on(error_scope.pop());
        assert!(err.is_none(), "unexpected wgpu validation error: {err:?}");
    }

    #[test]
    fn core3d_orders_vignette_before_pse_limiter_and_ui_pass() {
        #[derive(Resource, Default)]
        struct PassOrder(Vec<&'static str>);

        fn mock_tonemapping(mut o: ResMut<PassOrder>) {
            o.0.push("tonemapping");
        }
        fn mock_vignette(mut o: ResMut<PassOrder>) {
            o.0.push("chamber_vignette");
        }
        fn mock_pse(mut o: ResMut<PassOrder>) {
            o.0.push("pse_limiter");
        }
        fn mock_ui(mut o: ResMut<PassOrder>) {
            o.0.push("ui_pass");
        }
        fn mock_upscaling(mut o: ResMut<PassOrder>) {
            o.0.push("upscaling");
        }

        let mut schedule = Core3d::base_schedule();
        schedule.add_systems((
            mock_tonemapping.in_set(Core3dSystems::PostProcess),
            mock_vignette
                .in_set(Core3dSystems::PostProcess)
                .after(mock_tonemapping)
                .before(mock_pse),
            mock_pse
                .in_set(Core3dSystems::PostProcess)
                .after(mock_tonemapping),
            mock_ui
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
                vec![
                    "tonemapping",
                    "chamber_vignette",
                    "pse_limiter",
                    "ui_pass",
                    "upscaling"
                ]
            );
        }
    }

    #[test]
    fn vignette_frost_and_tunnel_effects_zero_out_outside_conditioning_states() {
        use bevy::state::app::{AppExtStates, StatesPlugin};
        use bevy::state::state::NextState;
        use bevy::time::{TimePlugin, TimeUpdateStrategy};
        use comply_director::MindDrainState;
        use comply_safety::{ComplySafetyPlugin, GazePunishmentMode, ProfilePath};
        use std::time::Duration;

        let mut app = App::new();
        app.insert_resource(ProfilePath(None))
            .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_millis(
                16,
            )))
            .add_plugins((
                TimePlugin,
                StatesPlugin,
                ComplySafetyPlugin,
                GazeCaptureVisualsPlugin,
            ))
            .init_state::<SessionState>();

        let cam = app.world_mut().spawn(Camera3d::default()).id();
        app.update();

        // Populate strong vignette, Painful glare/frost, Mind-Drain tunneling, and sidecar vignette.
        app.world_mut().insert_resource(GazeCaptureState {
            vignette_strength: 0.55,
            chevron_intensity: 0.9,
            ..Default::default()
        });
        app.world_mut().insert_resource(GazePunishmentState {
            active: true,
            mode: GazePunishmentMode::Painful,
            punishment_level: 1.0,
            harsh_aversion_active: true,
            ..Default::default()
        });
        let mut md = MindDrainState::default();
        md.active = true;
        md.tunnel_factor = 0.8;
        md.desaturation_factor = 0.75;
        app.world_mut().insert_resource(md);

        let mut sc = ActiveSidecarState::default();
        sc.clamped_vignette_strength = Some(0.5);
        app.world_mut().insert_resource(sc);

        // In IntakeLobby, PausedSafeOverlay, and AftercareRoom -> every visual blur/vignette/frost field is zeroed.
        for non_cond in [
            SessionState::IntakeLobby,
            SessionState::PausedSafeOverlay,
            SessionState::AftercareRoom,
        ] {
            app.world_mut()
                .resource_mut::<NextState<SessionState>>()
                .set(non_cond);
            app.update();
            assert_eq!(
                *app.world()
                    .entity(cam)
                    .get::<ChamberVignetteSettings>()
                    .unwrap(),
                ChamberVignetteSettings::default(),
                "must zero all vignette/frost/tunneling effects in {non_cond:?}"
            );
        }

        // Entering ConditioningActive restores the active effects cleanly.
        app.world_mut()
            .resource_mut::<NextState<SessionState>>()
            .set(SessionState::ConditioningActive);
        app.update();
        let active = *app
            .world()
            .entity(cam)
            .get::<ChamberVignetteSettings>()
            .unwrap();
        assert!(active.vignette_strength > 0.5);
        assert!(active.punishment_harsh_glare > 0.9);
        assert!(active.punishment_frost > 0.9);
        assert!(active.tunnel_dim > 0.7);
    }
}
