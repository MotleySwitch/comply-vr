use std::f32::consts::{PI, TAU};

use bevy::app::{App, Plugin, Update};
use bevy::asset::{Assets, Handle};
use bevy::camera::Camera3d;
use bevy::camera::visibility::{RenderLayers, Visibility};
use bevy::color::{Color, ColorToComponents, LinearRgba};
use bevy::core_pipeline::schedule::{Core3d, Core3dSystems};
use bevy::ecs::component::Component;
use bevy::ecs::entity::Entity;
use bevy::ecs::query::{With, Without};
use bevy::ecs::resource::Resource;
use bevy::ecs::schedule::{IntoScheduleConfigs, SystemSet};
use bevy::ecs::system::{Commands, Query, Res, ResMut};
use bevy::math::Quat;
use bevy::mesh::Mesh;
use bevy::pbr::{MeshMaterial3d, StandardMaterial};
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
use bevy::transform::components::Transform;
use comply_director::{ConditioningState, LifecycleProgress, SessionState};
use comply_dsp::ChamberAmbienceConfig;
use comply_safety::{
    ComplySet, EntrainmentHeadsetConfig, EntrainmentUnlockState, EntrainmentVisorStyle,
    PHOTIC_RAMP_IN_SECS, PhoticDisplayMode, SafetyConfig, apply_saturated_red_guard,
};
use comply_xr::{DEFAULT_WORLD_EYE_ORIGIN, DesktopStereoEye, HandSide, RigHead, RigRoot};
use tracing::info;

use crate::procedural_materials::ProceduralSurfaceTextures;
use crate::pse_limiter::PseLimiterPassSet;
use crate::restraint_models::{
    EntrainmentHeadsetRig, EntrainmentLightSealCowl, EntrainmentVisorPart,
    populate_entrainment_visor_geometry,
};
use crate::visualizer::VisualizerConfig;

/// Canonical WGSL shader source for the opt-in post-PSE AVE Photic Entrainment Visor (`FEAT-31`).
pub const PHOTIC_VISOR_WGSL: &str = include_str!("../../../assets/shaders/photic_visor.wgsl");

/// Default rounded-goggle aperture half-width/height in NDC `[-1, 1]` space when `EntrainmentHeadsetConfig.block_peripheral_vision` is active (`FEAT-59`).
pub const PHOTIC_APERTURE_RX: f32 = 0.76;
pub const PHOTIC_APERTURE_RY: f32 = 0.68;
pub const PHOTIC_APERTURE_EDGE_SOFTNESS: f32 = 0.045;
/// Fade-in duration (seconds) for the peripheral mask when entering `ConditioningActive` directly or re-enabling the seal.
pub const PHOTIC_MASK_FADE_IN_SECS: f32 = 0.85;

/// Gas mask circular eyepiece optical aperture defaults in NDC `[-1, 1]` space (`FEAT-60`).
pub const GAS_MASK_MONO_LENS_SEP_X: f32 = 0.32;
pub const GAS_MASK_MONO_LENS_RADIUS: f32 = 0.58;
pub const GAS_MASK_STEREO_LENS_RADIUS: f32 = 0.66;

/// `Core3d` system set for the opt-in post-PSE photic visor pass.
/// Strictly ordered `.after(PseLimiterPassSet)` and inside `Core3dSystems::PostProcess` (before `UiPass`).
#[derive(SystemSet, Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct PhoticVisorPassSet;

/// GPU-extracted per-camera uniform settings for `assets/shaders/photic_visor.wgsl`.
#[derive(Component, ExtractComponent, Clone, Copy, Debug, PartialEq, ShaderType)]
pub struct PhoticVisorSettings {
    pub intensity: f32,
    pub mode: f32,
    pub left_pulse: f32,
    pub right_pulse: f32,
    pub tint_r: f32,
    pub tint_g: f32,
    pub tint_b: f32,
    pub stereo_eye_flag: f32,
    pub occlusion_strength: f32,
    pub aperture_rx: f32,
    pub aperture_ry: f32,
    pub edge_softness: f32,
    pub visor_style_index: f32,
    pub lens_separation_x: f32,
    pub lens_radius: f32,
    pub breath_condensation: f32,
}

impl Default for PhoticVisorSettings {
    fn default() -> Self {
        Self {
            intensity: 0.0,
            mode: 0.0,
            left_pulse: 0.0,
            right_pulse: 0.0,
            tint_r: 0.0,
            tint_g: 0.85,
            tint_b: 1.0,
            stereo_eye_flag: 0.0,
            occlusion_strength: 0.0,
            aperture_rx: PHOTIC_APERTURE_RX,
            aperture_ry: PHOTIC_APERTURE_RY,
            edge_softness: PHOTIC_APERTURE_EDGE_SOFTNESS,
            visor_style_index: 0.0,
            lens_separation_x: GAS_MASK_MONO_LENS_SEP_X,
            lens_radius: GAS_MASK_MONO_LENS_RADIUS,
            breath_condensation: 0.0,
        }
    }
}

/// Live main-world runtime state for the AVE Photic Entrainment Visor (8s soft ramp-in + phase).
#[derive(Resource, Debug, Default, Clone, Copy)]
pub struct PhoticVisorRuntime {
    pub active: bool,
    pub ramp_in_secs: f32,
    pub session_elapsed_secs: f32,
    pub phase_rad: f32,
    pub effective_hz: f32,
    pub left_pulse: f32,
    pub right_pulse: f32,
    pub effective_intensity: f32,
    pub mask_fade: f32,
    pub mask_occlusion: f32,
}

#[derive(Resource, Clone)]
struct PhoticVisorShaderHandle(Handle<Shader>);

#[derive(Resource)]
struct PhoticVisorPipeline {
    layout: BindGroupLayoutDescriptor,
    sampler: Sampler,
    shader: Handle<Shader>,
}

#[derive(Component)]
struct PhoticVisorPipelineId(CachedRenderPipelineId);

/// Opt-in post-PSE Audio-Visual Entrainment (AVE) Photic Visor plugin (`FEAT-31`).
#[derive(Default)]
pub struct PhoticVisorPlugin;

impl Plugin for PhoticVisorPlugin {
    fn build(&self, app: &mut App) {
        let shader_handle =
            if let Some(mut shaders) = app.world_mut().get_resource_mut::<Assets<Shader>>() {
                Some(shaders.add(Shader::from_wgsl(
                    PHOTIC_VISOR_WGSL,
                    "assets/shaders/photic_visor.wgsl",
                )))
            } else {
                None
            };

        app.init_resource::<PhoticVisorRuntime>()
            .add_plugins((
                ExtractComponentPlugin::<PhoticVisorSettings>::default(),
                UniformComponentPlugin::<PhoticVisorSettings>::default(),
            ))
            .add_systems(
                Update,
                (
                    attach_photic_visor_to_cameras,
                    sync_photic_visor_settings,
                    sync_entrainment_headset_style,
                    sync_entrainment_headset_rig,
                )
                    .chain()
                    .in_set(ComplySet::VisualAndHaptics),
            );

        let (Some(shader_handle), Some(render_app)) =
            (shader_handle, app.get_sub_app_mut(RenderApp))
        else {
            return;
        };

        render_app
            .insert_resource(PhoticVisorShaderHandle(shader_handle))
            .init_gpu_resource::<SpecializedRenderPipelines<PhoticVisorPipeline>>()
            .add_systems(RenderStartup, init_photic_visor_pipeline)
            .add_systems(
                Render,
                prepare_photic_visor_views.in_set(RenderSystems::Prepare),
            )
            .add_systems(
                Core3d,
                photic_visor_post_process
                    .in_set(Core3dSystems::PostProcess)
                    .in_set(PhoticVisorPassSet)
                    .after(PseLimiterPassSet),
            );

        info!(
            target: "comply::visuals",
            "Initialized opt-in PhoticVisorPlugin (post-PSE AVE visor, locked by default)"
        );
    }
}

fn attach_photic_visor_to_cameras(
    mut commands: Commands,
    cameras: Query<Entity, (With<Camera3d>, Without<PhoticVisorSettings>)>,
) {
    for entity in &cameras {
        commands
            .entity(entity)
            .insert(PhoticVisorSettings::default());
    }
}

fn resolve_camera_stereo_eye_flag(
    stereo_eye: Option<&DesktopStereoEye>,
    mono_cam: Option<&comply_xr::DesktopMonoCamera>,
    layers: Option<&RenderLayers>,
) -> f32 {
    match stereo_eye {
        Some(DesktopStereoEye(HandSide::Left)) => -1.0,
        Some(DesktopStereoEye(HandSide::Right)) => 1.0,
        None => {
            // OpenXR VR eye cameras route via RenderLayers (RENDER_LAYER_LEFT_EYE / RIGHT_EYE).
            if mono_cam.is_none()
                && let Some(l) = layers
            {
                let has_l = l.intersects(&RenderLayers::layer(comply_xr::RENDER_LAYER_LEFT_EYE));
                let has_r = l.intersects(&RenderLayers::layer(comply_xr::RENDER_LAYER_RIGHT_EYE));
                if has_l && !has_r {
                    -1.0
                } else if has_r && !has_l {
                    1.0
                } else {
                    0.0
                }
            } else {
                0.0
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn sync_photic_visor_settings(
    time: Option<Res<Time>>,
    state: Res<State<SessionState>>,
    safety: Res<SafetyConfig>,
    cfg: Res<EntrainmentHeadsetConfig>,
    unlock: Res<EntrainmentUnlockState>,
    lifecycle: Option<Res<LifecycleProgress>>,
    conditioning: Option<Res<ConditioningState>>,
    ambience: Option<Res<ChamberAmbienceConfig>>,
    visualizer: Option<Res<VisualizerConfig>>,
    mut runtime: ResMut<PhoticVisorRuntime>,
    mut cameras: Query<
        (
            &mut PhoticVisorSettings,
            Option<&DesktopStereoEye>,
            Option<&comply_xr::DesktopMonoCamera>,
            Option<&RenderLayers>,
        ),
        With<Camera3d>,
    >,
) {
    let dt = time
        .map(|t| t.delta_secs())
        .unwrap_or(1.0 / 90.0)
        .clamp(0.0, 0.10);
    let prog = lifecycle.as_deref().copied().unwrap_or_default();
    let lum = prog.luminance_scale.clamp(0.0, 1.0);
    let current = *state.get();

    let can_seal = !safety.emergency_triggered
        && unlock.unlocked_for_session
        && cfg.enabled
        && cfg.block_peripheral_vision
        && lum > 0.01;
    let occlusion_strength = if !can_seal {
        runtime.mask_fade = 0.0;
        0.0
    } else {
        match current {
            SessionState::LockInSequence => {
                // Visor finishes lowering at `lock_in_progress == 0.80`; mask fades in strictly afterward.
                let fade = smoothstep(0.82, 0.99, prog.lock_in_progress);
                runtime.mask_fade = fade;
                fade
            }
            SessionState::ConditioningActive => {
                runtime.mask_fade = (runtime.mask_fade + dt / PHOTIC_MASK_FADE_IN_SECS).min(1.0);
                smoothstep(0.0, 1.0, runtime.mask_fade)
            }
            SessionState::SleepFadeOut => {
                if prog.sleep_low_power_idle {
                    runtime.mask_fade = 0.0;
                    0.0
                } else {
                    runtime.mask_fade = 1.0;
                    1.0
                }
            }
            SessionState::AwakeningSequence => {
                // Fade the mask out smoothly before the visor begins lifting at `0.25`.
                let fade = 1.0 - smoothstep(0.0, 0.22, prog.awakening_progress);
                runtime.mask_fade = fade;
                fade
            }
            _ => {
                runtime.mask_fade = 0.0;
                0.0
            }
        }
    };
    runtime.mask_occlusion = occlusion_strength;

    let visor_style_index = cfg.visor_style.shader_style_index();
    let breath_condensation = if cfg.visor_style == EntrainmentVisorStyle::GasMaskRespirator
        && occlusion_strength > 0.01
        && lum > 0.01
        && current == SessionState::ConditioningActive
    {
        let phase = conditioning
            .as_deref()
            .map(|c| c.breath_phase.rem_euclid(1.0))
            .unwrap_or(0.0);
        let exhale_pulse = (0.5 - 0.5 * (phase * TAU).cos()).powf(1.5);
        (exhale_pulse * lum).clamp(0.0, 1.0)
    } else {
        0.0
    };

    let should_run = current == SessionState::ConditioningActive
        && !safety.emergency_triggered
        && unlock.unlocked_for_session
        && cfg.enabled
        && lum > 0.01;

    if !should_run {
        runtime.active = false;
        runtime.ramp_in_secs = 0.0;
        runtime.effective_intensity = 0.0;
        runtime.left_pulse = 0.0;
        runtime.right_pulse = 0.0;
        if current != SessionState::PausedSafeOverlay {
            runtime.session_elapsed_secs = 0.0;
        }
        for (mut settings, stereo_eye, mono_cam, layers) in &mut cameras {
            let stereo_flag = resolve_camera_stereo_eye_flag(stereo_eye, mono_cam, layers);
            let target_lens_radius = if stereo_flag.abs() > 0.5 {
                GAS_MASK_STEREO_LENS_RADIUS
            } else {
                GAS_MASK_MONO_LENS_RADIUS
            };
            if settings.intensity != 0.0
                || settings.left_pulse != 0.0
                || settings.right_pulse != 0.0
                || (settings.occlusion_strength - occlusion_strength).abs() > 1e-4
                || (settings.visor_style_index - visor_style_index).abs() > 1e-4
                || (settings.lens_radius - target_lens_radius).abs() > 1e-4
                || (settings.breath_condensation - breath_condensation).abs() > 1e-4
            {
                settings.intensity = 0.0;
                settings.left_pulse = 0.0;
                settings.right_pulse = 0.0;
                settings.occlusion_strength = occlusion_strength;
                settings.aperture_rx = PHOTIC_APERTURE_RX;
                settings.aperture_ry = PHOTIC_APERTURE_RY;
                settings.edge_softness = PHOTIC_APERTURE_EDGE_SOFTNESS;
                settings.stereo_eye_flag = stereo_flag;
                settings.visor_style_index = visor_style_index;
                settings.lens_separation_x = GAS_MASK_MONO_LENS_SEP_X;
                settings.lens_radius = target_lens_radius;
                settings.breath_condensation = breath_condensation;
            }
        }
        return;
    }

    runtime.active = true;
    runtime.ramp_in_secs = (runtime.ramp_in_secs + dt).min(PHOTIC_RAMP_IN_SECS);
    runtime.session_elapsed_secs += dt;

    let binaural_hz = if cfg.lock_to_binaural_beat {
        ambience
            .as_deref()
            .and_then(|a| a.binaural_preset.beat_frequency_hz())
    } else {
        None
    };
    let effective_hz = binaural_hz.unwrap_or_else(|| {
        cfg.program
            .target_hz(runtime.session_elapsed_secs, cfg.custom_hz)
    });
    runtime.effective_hz = effective_hz;
    runtime.phase_rad = (runtime.phase_rad + TAU * effective_hz * dt).rem_euclid(TAU);

    let left_p = cfg.waveform.evaluate(runtime.phase_rad);
    let right_p = match cfg.display_mode {
        PhoticDisplayMode::DualHemisphereAlternating => {
            cfg.waveform.evaluate(runtime.phase_rad + PI)
        }
        _ => left_p,
    };
    let ramp_t = (runtime.ramp_in_secs / PHOTIC_RAMP_IN_SECS).clamp(0.0, 1.0);
    let smooth_ramp = ramp_t * ramp_t * (3.0 - 2.0 * ramp_t);
    let eff_intensity = cfg.clamped_brightness() * smooth_ramp * lum;

    runtime.left_pulse = left_p;
    runtime.right_pulse = right_p;
    runtime.effective_intensity = eff_intensity;

    let raw_rgb = visualizer
        .as_deref()
        .map(|v| {
            let a = v.primary_color.to_f32_array();
            [a[0], a[1], a[2]]
        })
        .unwrap_or([0.10, 0.86, 0.96]);
    let safe_rgb = apply_saturated_red_guard(raw_rgb);

    for (mut settings, stereo_eye, mono_cam, layers) in &mut cameras {
        let stereo_flag = resolve_camera_stereo_eye_flag(stereo_eye, mono_cam, layers);
        settings.intensity = eff_intensity;
        settings.mode = cfg.display_mode.shader_index();
        settings.left_pulse = left_p;
        settings.right_pulse = right_p;
        settings.tint_r = safe_rgb[0];
        settings.tint_g = safe_rgb[1];
        settings.tint_b = safe_rgb[2];
        settings.occlusion_strength = occlusion_strength;
        settings.aperture_rx = PHOTIC_APERTURE_RX;
        settings.aperture_ry = PHOTIC_APERTURE_RY;
        settings.edge_softness = PHOTIC_APERTURE_EDGE_SOFTNESS;
        settings.stereo_eye_flag = stereo_flag;
        settings.visor_style_index = visor_style_index;
        settings.lens_separation_x = GAS_MASK_MONO_LENS_SEP_X;
        settings.lens_radius = if stereo_flag.abs() > 0.5 {
            GAS_MASK_STEREO_LENS_RADIUS
        } else {
            GAS_MASK_MONO_LENS_RADIUS
        };
        settings.breath_condensation = breath_condensation;
    }
}

#[inline]
fn smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    let t = ((x - edge0) / (edge1 - edge0).max(1e-5)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Swaps the spawned 3D visor mesh hierarchy cleanly whenever `EntrainmentHeadsetConfig.visor_style`
/// changes mid-session (e.g., switched from `PausedSafeOverlay`) without replacing the rig root
/// entity or orphaned LED handles (`FEAT-60`).
#[allow(clippy::too_many_arguments)]
fn sync_entrainment_headset_style(
    mut commands: Commands,
    cfg: Res<EntrainmentHeadsetConfig>,
    mut meshes: Option<ResMut<Assets<Mesh>>>,
    mut materials: Option<ResMut<Assets<StandardMaterial>>>,
    proc_tex: Option<Res<ProceduralSurfaceTextures>>,
    mut rigs: Query<(Entity, &mut EntrainmentHeadsetRig)>,
    parts: Query<(Entity, &EntrainmentVisorPart)>,
) {
    let (Some(meshes), Some(materials)) = (meshes.as_deref_mut(), materials.as_deref_mut()) else {
        return;
    };

    for (rig_entity, mut rig) in &mut rigs {
        if rig.active_style == cfg.visor_style {
            continue;
        }
        for (part_entity, owner) in &parts {
            if owner.0 == rig_entity {
                commands.entity(part_entity).try_despawn();
            }
        }
        populate_entrainment_visor_geometry(
            &mut commands,
            rig_entity,
            meshes,
            materials,
            proc_tex.as_deref(),
            rig.theme,
            cfg.visor_style,
            &rig.left_led_material,
            &rig.right_led_material,
            &rig.trim_emissive_material,
            false,
        );
        rig.active_style = cfg.visor_style;
    }
}

/// Shows/hides, smoothly lowers/lifts, and illuminates the sculpted head-mounted 3D AVE
/// `EntrainmentHeadsetRig` visor across `LockInSequence`, `ConditioningActive`, `PausedSafeOverlay`,
/// `AwakeningSequence`, and `SleepFadeOut` (`FEAT-31`).
#[allow(clippy::too_many_arguments, clippy::type_complexity)]
fn sync_entrainment_headset_rig(
    state: Option<Res<State<SessionState>>>,
    progress: Option<Res<LifecycleProgress>>,
    cfg: Res<EntrainmentHeadsetConfig>,
    unlock: Res<EntrainmentUnlockState>,
    runtime: Res<PhoticVisorRuntime>,
    visualizer: Option<Res<VisualizerConfig>>,
    mut materials: Option<ResMut<Assets<StandardMaterial>>>,
    root_q: Query<
        &Transform,
        (
            With<RigRoot>,
            Without<RigHead>,
            Without<EntrainmentHeadsetRig>,
        ),
    >,
    head_q: Query<
        &Transform,
        (
            With<RigHead>,
            Without<RigRoot>,
            Without<EntrainmentHeadsetRig>,
        ),
    >,
    mut rigs: Query<
        (&EntrainmentHeadsetRig, &mut Transform, &mut Visibility),
        (Without<RigRoot>, Without<RigHead>),
    >,
    mut cowls: Query<
        (&mut Visibility, &MeshMaterial3d<StandardMaterial>),
        (
            With<EntrainmentLightSealCowl>,
            Without<EntrainmentHeadsetRig>,
            Without<RigRoot>,
            Without<RigHead>,
        ),
    >,
) {
    let current = state
        .as_deref()
        .map(|s| *s.get())
        .unwrap_or(SessionState::IntakeLobby);
    let prog = progress.as_deref().copied().unwrap_or_default();
    let hide_for_sleep = current == SessionState::SleepFadeOut && prog.sleep_low_power_idle;
    let show = unlock.unlocked_for_session && cfg.enabled && !hide_for_sleep;
    let lum = prog.luminance_scale.clamp(0.0, 1.0);

    let root_tf = root_q.single().copied().unwrap_or(Transform::IDENTITY);
    let head_tf = head_q
        .single()
        .map(|h| root_tf.mul_transform(*h))
        .unwrap_or_else(|_| Transform::from_translation(DEFAULT_WORLD_EYE_ORIGIN));

    let descent_t = match current {
        SessionState::LockInSequence => smoothstep(0.20, 0.80, prog.lock_in_progress),
        SessionState::ConditioningActive
        | SessionState::PausedSafeOverlay
        | SessionState::SleepFadeOut => 1.0,
        SessionState::AwakeningSequence => 1.0 - smoothstep(0.25, 0.88, prog.awakening_progress),
        _ => 0.0,
    };

    let raw_rgb = visualizer
        .as_deref()
        .map(|v| {
            let a = v.primary_color.to_f32_array();
            [a[0], a[1], a[2]]
        })
        .unwrap_or([0.10, 0.86, 0.96]);
    let safe_rgb = apply_saturated_red_guard(raw_rgb);

    let (left_glow, right_glow, trim_glow) = if !show {
        (0.0, 0.0, 0.0)
    } else if runtime.active {
        let scale = (runtime.effective_intensity / 0.30).clamp(0.0, 2.2);
        let l = ((0.22 + 1.55 * runtime.left_pulse * scale) * lum).clamp(0.0, 2.4);
        let r = ((0.22 + 1.55 * runtime.right_pulse * scale) * lum).clamp(0.0, 2.4);
        (l, r, (0.38 * lum).clamp(0.0, 0.6))
    } else if current == SessionState::LockInSequence {
        // Calm steady standby glow while the visor visibly lowers into position.
        (0.45 * lum, 0.45 * lum, 0.35 * lum)
    } else {
        // Darkened immediately during PausedSafeOverlay / AwakeningSequence / SleepFadeOut.
        (0.0, 0.0, 0.0)
    };

    let cowl_alpha =
        if show && cfg.block_peripheral_vision && current != SessionState::PausedSafeOverlay {
            runtime.mask_occlusion.clamp(0.0, 1.0)
        } else {
            0.0
        };
    let desired_cowl_vis = if cowl_alpha > 0.005 {
        Visibility::Inherited
    } else {
        Visibility::Hidden
    };
    for (mut cowl_vis, cowl_mat) in &mut cowls {
        if *cowl_vis != desired_cowl_vis {
            *cowl_vis = desired_cowl_vis;
        }
        if let Some(mats) = materials.as_deref_mut()
            && let Some(mut mat) = mats.get_mut(&cowl_mat.0)
        {
            mat.base_color = Color::srgba(0.010, 0.012, 0.016, cowl_alpha);
        }
    }

    for (rig, mut tf, mut vis) in &mut rigs {
        let desired = if show {
            Visibility::Inherited
        } else {
            Visibility::Hidden
        };
        let vis_changed = *vis != desired;
        if vis_changed {
            *vis = desired;
        }
        if !show {
            if vis_changed && let Some(mats) = materials.as_deref_mut() {
                for handle in [
                    &rig.left_led_material,
                    &rig.right_led_material,
                    &rig.trim_emissive_material,
                ] {
                    if let Some(mut mat) = mats.get_mut(handle) {
                        mat.emissive = LinearRgba::BLACK;
                    }
                }
            }
            continue;
        }
        let local_pos = rig.retracted_offset.lerp(rig.lowered_offset, descent_t);
        let local_pitch =
            rig.retracted_pitch_rad + (rig.lowered_pitch_rad - rig.retracted_pitch_rad) * descent_t;
        let local_tf = Transform::from_translation(local_pos)
            .with_rotation(Quat::from_rotation_x(local_pitch));
        *tf = head_tf.mul_transform(local_tf);

        if let Some(mats) = materials.as_deref_mut() {
            if let Some(mut mat) = mats.get_mut(&rig.left_led_material) {
                mat.emissive = LinearRgba::new(
                    safe_rgb[0] * left_glow,
                    safe_rgb[1] * left_glow,
                    safe_rgb[2] * left_glow,
                    1.0,
                );
            }
            if let Some(mut mat) = mats.get_mut(&rig.right_led_material) {
                mat.emissive = LinearRgba::new(
                    safe_rgb[0] * right_glow,
                    safe_rgb[1] * right_glow,
                    safe_rgb[2] * right_glow,
                    1.0,
                );
            }
            if let Some(mut mat) = mats.get_mut(&rig.trim_emissive_material) {
                mat.emissive = LinearRgba::new(
                    safe_rgb[0] * trim_glow,
                    safe_rgb[1] * trim_glow,
                    safe_rgb[2] * trim_glow,
                    1.0,
                );
            }
        }
    }
}

fn init_photic_visor_pipeline(
    mut commands: Commands,
    render_device: Res<RenderDevice>,
    shader_handle: Res<PhoticVisorShaderHandle>,
) {
    let layout = BindGroupLayoutDescriptor::new(
        "photic_visor_bind_group_layout",
        &BindGroupLayoutEntries::sequential(
            ShaderStages::FRAGMENT,
            (
                texture_2d(TextureSampleType::Float { filterable: true }),
                sampler(SamplerBindingType::Filtering),
                uniform_buffer::<PhoticVisorSettings>(true),
            ),
        ),
    );
    let sampler = render_device.create_sampler(&SamplerDescriptor {
        label: Some("photic_visor_sampler"),
        min_filter: FilterMode::Linear,
        mag_filter: FilterMode::Linear,
        mipmap_filter: MipmapFilterMode::Linear,
        ..Default::default()
    });
    commands.insert_resource(PhoticVisorPipeline {
        layout,
        sampler,
        shader: shader_handle.0.clone(),
    });
}

impl SpecializedRenderPipeline for PhoticVisorPipeline {
    type Key = TextureFormat;

    fn specialize(&self, target_format: Self::Key) -> RenderPipelineDescriptor {
        RenderPipelineDescriptor {
            label: Some("photic_visor_pipeline".into()),
            layout: vec![self.layout.clone()],
            vertex: VertexState {
                shader: self.shader.clone(),
                entry_point: Some("vertex_fullscreen".into()),
                shader_defs: vec![],
                buffers: vec![],
            },
            fragment: Some(FragmentState {
                shader: self.shader.clone(),
                entry_point: Some("apply_photic_visor".into()),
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

fn prepare_photic_visor_views(
    mut commands: Commands,
    pipeline_cache: Res<PipelineCache>,
    mut pipelines: ResMut<SpecializedRenderPipelines<PhoticVisorPipeline>>,
    visor_pipeline: Res<PhoticVisorPipeline>,
    views: Query<(Entity, &ViewTarget), With<PhoticVisorSettings>>,
) {
    for (entity, view_target) in &views {
        let pipeline_id = pipelines.specialize(
            &pipeline_cache,
            &visor_pipeline,
            view_target.main_texture_format(),
        );
        commands
            .entity(entity)
            .insert(PhoticVisorPipelineId(pipeline_id));
    }
}

fn photic_visor_post_process(
    view: ViewQuery<(
        &ViewTarget,
        &PhoticVisorPipelineId,
        &DynamicUniformIndex<PhoticVisorSettings>,
        &PhoticVisorSettings,
    )>,
    pipeline_cache: Res<PipelineCache>,
    visor_pipeline: Res<PhoticVisorPipeline>,
    uniforms: Res<ComponentUniforms<PhoticVisorSettings>>,
    mut ctx: RenderContext,
) {
    let (view_target, pipeline_id, uniform_index, settings) = view.into_inner();
    if settings.intensity <= 0.0005 && settings.occlusion_strength <= 0.0005 {
        return;
    }

    let (Some(pipeline), Some(uniform_binding)) = (
        pipeline_cache.get_render_pipeline(pipeline_id.0),
        uniforms.uniforms().binding(),
    ) else {
        return;
    };

    let post_process = view_target.post_process_write();
    let layout = pipeline_cache.get_bind_group_layout(&visor_pipeline.layout);

    let bind_group = ctx.render_device().create_bind_group(
        Some("photic_visor_bind_group"),
        &layout,
        &BindGroupEntries::sequential((
            post_process.source,
            &visor_pipeline.sampler,
            uniform_binding,
        )),
    );

    let mut pass = ctx.begin_tracked_render_pass(RenderPassDescriptor {
        label: Some("photic_visor_pass"),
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
    use bevy::state::app::StatesPlugin;
    use bevy::state::state::NextState;
    use bevy::time::TimePlugin;
    use bevy::time::TimeUpdateStrategy;
    use comply_director::ComplyDirectorPlugin;
    use comply_dsp::BinauralBeatPreset;
    use comply_safety::{ComplySafetyPlugin, EmergencyEjectEvent, ProfilePath};
    use std::time::Duration;

    #[test]
    fn photic_visor_enforces_waiver_ramp_in_binaural_lock_and_zero_ms_emergency_cutoff() {
        let mut app = App::new();
        app.insert_resource(ProfilePath(None))
            .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_millis(
                100,
            )))
            .init_resource::<ChamberAmbienceConfig>()
            .init_resource::<VisualizerConfig>()
            .add_plugins((
                TimePlugin,
                StatesPlugin,
                ComplySafetyPlugin,
                ComplyDirectorPlugin,
                PhoticVisorPlugin,
            ));

        let cam_l = app
            .world_mut()
            .spawn((Camera3d::default(), DesktopStereoEye(HandSide::Left)))
            .id();
        let cam_r = app
            .world_mut()
            .spawn((Camera3d::default(), DesktopStereoEye(HandSide::Right)))
            .id();
        app.update();

        // Enter ConditioningActive with enabled=true BUT locked waiver -> MUST stay exact 0.0!
        app.world_mut()
            .resource_mut::<NextState<SessionState>>()
            .set(SessionState::ConditioningActive);
        app.world_mut()
            .resource_mut::<EntrainmentHeadsetConfig>()
            .enabled = true;
        app.update();
        app.update();
        assert_eq!(
            app.world()
                .entity(cam_l)
                .get::<PhoticVisorSettings>()
                .unwrap()
                .intensity,
            0.0,
            "locked waiver must keep photic visor intensity at exact 0.0"
        );
        assert_eq!(
            app.world()
                .entity(cam_l)
                .get::<PhoticVisorSettings>()
                .unwrap()
                .occlusion_strength,
            0.0,
            "locked waiver must keep peripheral occlusion at exact 0.0"
        );

        // Complete 2-step waiver unlock + enable Alpha 10 Hz binaural beat lock + DualHemisphere mode.
        {
            let mut u = app.world_mut().resource_mut::<EntrainmentUnlockState>();
            u.waiver_acknowledged = true;
            u.unlocked_for_session = true;
        }
        {
            let mut cfg = app.world_mut().resource_mut::<EntrainmentHeadsetConfig>();
            cfg.display_mode = PhoticDisplayMode::DualHemisphereAlternating;
            cfg.lock_to_binaural_beat = true;
        }
        app.world_mut()
            .resource_mut::<ChamberAmbienceConfig>()
            .binaural_preset = BinauralBeatPreset::Alpha10Hz;

        // 1s into the 8s ramp-in -> gently ramping (< full brightness_cap=0.30), locked to 10.0 Hz.
        for _ in 0..10 {
            app.update();
        }
        let mid_l = *app
            .world()
            .entity(cam_l)
            .get::<PhoticVisorSettings>()
            .unwrap();
        let mid_r = *app
            .world()
            .entity(cam_r)
            .get::<PhoticVisorSettings>()
            .unwrap();
        assert!(
            mid_l.intensity > 0.0 && mid_l.intensity < 0.06,
            "8s soft ramp-in active: {}",
            mid_l.intensity
        );
        assert_eq!(
            mid_l.occlusion_strength, 1.0,
            "peripheral block stays 1.0 immediately in ConditioningActive"
        );
        assert_eq!(mid_l.stereo_eye_flag, -1.0);
        assert_eq!(mid_r.stereo_eye_flag, 1.0);
        assert!(
            (app.world().resource::<PhoticVisorRuntime>().effective_hz - 10.0).abs() < 1e-4,
            "must phase-lock to BinauralBeatPreset::Alpha10Hz"
        );
        assert!(
            (mid_l.left_pulse + mid_l.right_pulse - 1.0).abs() < 1e-4,
            "DualHemisphereAlternating must invert L/R phases 180 deg"
        );

        // Full 8s ramp-in reached -> hits brightness_cap (0.30).
        for _ in 0..80 {
            app.update();
        }
        let full = *app
            .world()
            .entity(cam_l)
            .get::<PhoticVisorSettings>()
            .unwrap();
        assert!((full.intensity - 0.30).abs() < 1e-4);

        // Toggling block_peripheral_vision off disables occlusion immediately while keeping visor active;
        // re-enabling smoothly fades the mask back in over PHOTIC_MASK_FADE_IN_SECS.
        app.world_mut()
            .resource_mut::<EntrainmentHeadsetConfig>()
            .block_peripheral_vision = false;
        app.update();
        assert_eq!(
            app.world()
                .entity(cam_l)
                .get::<PhoticVisorSettings>()
                .unwrap()
                .occlusion_strength,
            0.0
        );
        app.world_mut()
            .resource_mut::<EntrainmentHeadsetConfig>()
            .block_peripheral_vision = true;
        app.update();
        let reenable_mid = app
            .world()
            .entity(cam_l)
            .get::<PhoticVisorSettings>()
            .unwrap()
            .occlusion_strength;
        assert!(
            reenable_mid > 0.0 && reenable_mid < 1.0,
            "re-enabling peripheral seal should fade in smoothly; got {reenable_mid}"
        );
        for _ in 0..10 {
            app.update();
        }
        assert_eq!(
            app.world()
                .entity(cam_l)
                .get::<PhoticVisorSettings>()
                .unwrap()
                .occlusion_strength,
            1.0
        );

        // LockInSequence keeps mask at exact 0.0 while visor lowers (`progress = 0.7`),
        // then fades mask in strictly after visor settles (`progress = 0.9`).
        app.world_mut()
            .resource_mut::<comply_director::LockInConfig>()
            .duration_secs = 1.0;
        app.world_mut()
            .resource_mut::<NextState<SessionState>>()
            .set(SessionState::LockInSequence);
        for _ in 0..7 {
            app.update();
        }
        let lock_lowering_occ = app
            .world()
            .entity(cam_l)
            .get::<PhoticVisorSettings>()
            .unwrap()
            .occlusion_strength;
        assert_eq!(
            lock_lowering_occ, 0.0,
            "mask must stay off while visor is still lowering; got {lock_lowering_occ}"
        );
        for _ in 0..2 {
            app.update();
        }
        let lock_occ = app
            .world()
            .entity(cam_l)
            .get::<PhoticVisorSettings>()
            .unwrap()
            .occlusion_strength;
        assert!(
            lock_occ > 0.1 && lock_occ < 0.9,
            "mask should fade in smoothly after visor finishes lowering: {lock_occ}"
        );

        // Pause -> exact 0.0 on frame 1!
        app.world_mut()
            .resource_mut::<NextState<SessionState>>()
            .set(SessionState::PausedSafeOverlay);
        app.update();
        app.update();
        assert_eq!(
            app.world()
                .entity(cam_l)
                .get::<PhoticVisorSettings>()
                .unwrap()
                .intensity,
            0.0
        );
        assert_eq!(
            app.world()
                .entity(cam_l)
                .get::<PhoticVisorSettings>()
                .unwrap()
                .occlusion_strength,
            0.0
        );

        // Resume, allow fade-in to complete, then fire EmergencyEjectEvent -> exact 0.0 AND waiver immediately re-locked!
        app.world_mut()
            .resource_mut::<NextState<SessionState>>()
            .set(SessionState::ConditioningActive);
        for _ in 0..10 {
            app.update();
        }
        assert_eq!(
            app.world()
                .entity(cam_l)
                .get::<PhoticVisorSettings>()
                .unwrap()
                .occlusion_strength,
            1.0
        );
        app.world_mut().write_message(EmergencyEjectEvent);
        app.update();
        assert_eq!(
            app.world()
                .entity(cam_l)
                .get::<PhoticVisorSettings>()
                .unwrap()
                .intensity,
            0.0
        );
        assert_eq!(
            app.world()
                .entity(cam_l)
                .get::<PhoticVisorSettings>()
                .unwrap()
                .occlusion_strength,
            0.0
        );
        assert!(
            !app.world()
                .resource::<EntrainmentUnlockState>()
                .unlocked_for_session,
            "EmergencyEjectEvent must revoke session photic waiver"
        );
        assert!(
            !app.world().resource::<EntrainmentHeadsetConfig>().enabled,
            "EmergencyEjectEvent must disable photic headset"
        );
    }

    #[test]
    fn gpu_photic_visor_shader_readback_verifies_ring_ganzfeld_and_dual_eye_alternating() {
        let instance = wgpu::Instance::default();
        let Ok(adapter) = futures_lite::future::block_on(instance.request_adapter(
            &wgpu::RequestAdapterOptions {
                power_preference: wgpu::PowerPreference::LowPower,
                compatible_surface: None,
                force_fallback_adapter: false,
            },
        )) else {
            return;
        };
        let (device, queue) = futures_lite::future::block_on(
            adapter.request_device(&wgpu::DeviceDescriptor::default()),
        )
        .expect("request wgpu device");

        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("photic_visor_test"),
            source: wgpu::ShaderSource::Wgsl(PHOTIC_VISOR_WGSL.into()),
        });
        let bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("photic_test_bgl"),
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
        let pl_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("photic_test_pl"),
            bind_group_layouts: &[Some(&bgl)],
            immediate_size: 0,
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("photic_test_pipeline"),
            layout: Some(&pl_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vertex_fullscreen"),
                buffers: &[],
                compilation_options: Default::default(),
            },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("apply_photic_visor"),
                targets: &[Some(wgpu::ColorTargetState {
                    format: wgpu::TextureFormat::Rgba8Unorm,
                    blend: None,
                    write_mask: wgpu::ColorWrites::ALL,
                })],
                compilation_options: Default::default(),
            }),
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: Default::default(),
            multiview_mask: None,
            cache: None,
        });

        let size = 64u32;
        let extent = wgpu::Extent3d {
            width: size,
            height: size,
            depth_or_array_layers: 1,
        };
        let src_tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("photic_src"),
            size: extent,
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        // Dark neutral scene (RGB = 16/255).
        let src_pixels = vec![16u8; (size * size * 4) as usize];
        queue.write_texture(
            src_tex.as_image_copy(),
            &src_pixels,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(size * 4),
                rows_per_image: Some(size),
            },
            extent,
        );
        let dst_tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("photic_dst"),
            size: extent,
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor::default());

        let render_image = |settings: PhoticVisorSettings| -> Vec<u8> {
            let uniform_bytes: [f32; 16] = [
                settings.intensity,
                settings.mode,
                settings.left_pulse,
                settings.right_pulse,
                settings.tint_r,
                settings.tint_g,
                settings.tint_b,
                settings.stereo_eye_flag,
                settings.occlusion_strength,
                settings.aperture_rx,
                settings.aperture_ry,
                settings.edge_softness,
                settings.visor_style_index,
                settings.lens_separation_x,
                settings.lens_radius,
                settings.breath_condensation,
            ];
            let raw_bytes: Vec<u8> = uniform_bytes.iter().flat_map(|f| f.to_le_bytes()).collect();
            let ubuf = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("photic_ubuf"),
                size: raw_bytes.len() as u64,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            queue.write_buffer(&ubuf, 0, &raw_bytes);
            let bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("photic_bg"),
                layout: &bgl,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::TextureView(
                            &src_tex.create_view(&Default::default()),
                        ),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::Sampler(&sampler),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: ubuf.as_entire_binding(),
                    },
                ],
            });
            let readback = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("photic_rb"),
                size: (size * size * 4) as u64,
                usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                mapped_at_creation: false,
            });
            let mut enc = device.create_command_encoder(&Default::default());
            {
                let mut rp = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("photic_rp"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: &dst_tex.create_view(&Default::default()),
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations::default(),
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
                dst_tex.as_image_copy(),
                wgpu::TexelCopyBufferInfo {
                    buffer: &readback,
                    layout: wgpu::TexelCopyBufferLayout {
                        offset: 0,
                        bytes_per_row: Some(size * 4),
                        rows_per_image: Some(size),
                    },
                },
                extent,
            );
            queue.submit(Some(enc.finish()));
            let slice = readback.slice(..);
            slice.map_async(wgpu::MapMode::Read, |_| {});
            let _ = device.poll(wgpu::PollType::Wait {
                submission_index: None,
                timeout: None,
            });
            let data = slice.get_mapped_range().to_vec();
            readback.unmap();
            data
        };
        let px_at = |data: &[u8], x: u32, y: u32| -> [u8; 4] {
            let idx = (y * size + x) as usize * 4;
            [data[idx], data[idx + 1], data[idx + 2], data[idx + 3]]
        };
        let render_and_sample = |settings: PhoticVisorSettings| -> ([u8; 4], [u8; 4]) {
            let data = render_image(settings);
            (px_at(&data, size / 2, size / 2), px_at(&data, 2, 2))
        };

        // 1. PeripheralRing (open frame): center stays unchanged (~16), outer periphery glows brightly!
        let (ring_center, ring_corner) = render_and_sample(PhoticVisorSettings {
            intensity: 0.50,
            mode: 0.0,
            left_pulse: 1.0,
            right_pulse: 1.0,
            tint_r: 0.1,
            tint_g: 0.85,
            tint_b: 1.0,
            stereo_eye_flag: 0.0,
            ..Default::default()
        });
        assert_eq!(
            ring_center[1], 16,
            "PeripheralRing must leave center completely clear"
        );
        assert!(
            ring_corner[1] > 80,
            "PeripheralRing outer halo should glow; got {}",
            ring_corner[1]
        );

        // 2. GanzfeldWash (open frame): center also glows softly.
        let (ganz_center, _) = render_and_sample(PhoticVisorSettings {
            intensity: 0.50,
            mode: 1.0,
            left_pulse: 1.0,
            right_pulse: 1.0,
            tint_r: 0.1,
            tint_g: 0.85,
            tint_b: 1.0,
            stereo_eye_flag: 0.0,
            ..Default::default()
        });
        assert!(
            ganz_center[1] > 80,
            "GanzfeldWash must illuminate center; got {}",
            ganz_center[1]
        );

        // 3. DualHemisphereAlternating: Left eye bright (left_pulse=1.0), Right eye dark (right_pulse=0.0)!
        let (_, left_eye_px) = render_and_sample(PhoticVisorSettings {
            intensity: 0.50,
            mode: 2.0,
            left_pulse: 1.0,
            right_pulse: 0.0,
            tint_r: 0.1,
            tint_g: 0.85,
            tint_b: 1.0,
            stereo_eye_flag: -1.0,
            ..Default::default()
        });
        let (_, right_eye_px) = render_and_sample(PhoticVisorSettings {
            intensity: 0.50,
            mode: 2.0,
            left_pulse: 1.0,
            right_pulse: 0.0,
            tint_r: 0.1,
            tint_g: 0.85,
            tint_b: 1.0,
            stereo_eye_flag: 1.0,
            ..Default::default()
        });
        assert!(
            left_eye_px[1] > right_eye_px[1] + 50,
            "DualHemisphereAlternating must produce distinct L ({}) vs R ({}) eye luminance",
            left_eye_px[1],
            right_eye_px[1]
        );

        // 4. Peripheral Light-Seal (`occlusion_strength: 1.0`): blocks outer corner to pure black even when
        // photic intensity is 0.0 (ramp start / trough), and restricts ring glow strictly inside aperture!
        let (sealed_idle_center, sealed_idle_corner) = render_and_sample(PhoticVisorSettings {
            intensity: 0.0,
            occlusion_strength: 1.0,
            ..Default::default()
        });
        assert_eq!(
            sealed_idle_center[1], 16,
            "Light-seal must keep visor aperture center open"
        );
        assert!(
            sealed_idle_corner[0] <= 1 && sealed_idle_corner[1] <= 1 && sealed_idle_corner[2] <= 1,
            "Light-seal must black out peripheral pixels outside visor aperture even at intensity=0; got {sealed_idle_corner:?}"
        );

        let (sealed_glow_center, sealed_glow_corner) = render_and_sample(PhoticVisorSettings {
            intensity: 0.50,
            mode: 0.0,
            left_pulse: 1.0,
            right_pulse: 1.0,
            tint_r: 0.1,
            tint_g: 0.85,
            tint_b: 1.0,
            stereo_eye_flag: 0.0,
            occlusion_strength: 1.0,
            ..Default::default()
        });
        assert_eq!(
            sealed_glow_center[1], 16,
            "Sealed PeripheralRing must still leave center clear"
        );
        assert!(
            sealed_glow_corner[1] <= 2,
            "Sealed visor must not bleed glow outside matte-black peripheral seal; got {sealed_glow_corner:?}"
        );

        // 5. GasMaskRespirator (`visor_style_index: 1.0`):
        //    Mono twin-eyepiece mode blacks out corners & nose-bridge notches while leaving center/lenses clear,
        //    and anchors PeripheralRing glow cleanly around each circular eyepiece rim.
        let gas_mono_idle = render_image(PhoticVisorSettings {
            intensity: 0.0,
            occlusion_strength: 1.0,
            visor_style_index: 1.0,
            stereo_eye_flag: 0.0,
            lens_separation_x: GAS_MASK_MONO_LENS_SEP_X,
            lens_radius: GAS_MASK_MONO_LENS_RADIUS,
            ..Default::default()
        });
        assert_eq!(
            px_at(&gas_mono_idle, 32, 32)[1],
            16,
            "Gas mask mono center remains clear"
        );
        assert_eq!(
            px_at(&gas_mono_idle, 22, 31)[1],
            16,
            "Gas mask left lens center remains clear"
        );
        assert!(
            px_at(&gas_mono_idle, 2, 2)[1] <= 1,
            "Gas mask outer corner must black out"
        );
        assert!(
            px_at(&gas_mono_idle, 32, 6)[1] <= 2,
            "Gas mask top nose-bridge notch must black out"
        );

        let gas_mono_ring = render_image(PhoticVisorSettings {
            intensity: 0.50,
            mode: 0.0,
            left_pulse: 1.0,
            right_pulse: 1.0,
            tint_r: 0.1,
            tint_g: 0.85,
            tint_b: 1.0,
            stereo_eye_flag: 0.0,
            occlusion_strength: 1.0,
            visor_style_index: 1.0,
            lens_separation_x: GAS_MASK_MONO_LENS_SEP_X,
            lens_radius: GAS_MASK_MONO_LENS_RADIUS,
            ..Default::default()
        });
        assert_eq!(
            px_at(&gas_mono_ring, 22, 31)[1],
            16,
            "Gas mask PeripheralRing leaves lens interior crisp"
        );
        assert!(
            px_at(&gas_mono_ring, 5, 31)[1] > 60,
            "Gas mask PeripheralRing glows along outer circular eyepiece rim; got {:?}",
            px_at(&gas_mono_ring, 5, 31)
        );
        assert!(
            px_at(&gas_mono_ring, 2, 2)[1] <= 2,
            "Gas mask ring must not bleed past seal"
        );

        // Stereo VR Gas Mask (`±1.0`): asymmetrical medial nose-bridge shadow on inner lower quadrant,
        // and immediate restoration when `occlusion_strength: 0.0`.
        let gas_stereo_l = render_image(PhoticVisorSettings {
            intensity: 0.0,
            occlusion_strength: 1.0,
            visor_style_index: 1.0,
            stereo_eye_flag: -1.0,
            lens_radius: GAS_MASK_STEREO_LENS_RADIUS,
            ..Default::default()
        });
        let gas_stereo_r = render_image(PhoticVisorSettings {
            intensity: 0.0,
            occlusion_strength: 1.0,
            visor_style_index: 1.0,
            stereo_eye_flag: 1.0,
            lens_radius: GAS_MASK_STEREO_LENS_RADIUS,
            ..Default::default()
        });
        assert_eq!(px_at(&gas_stereo_l, 32, 32)[1], 16);
        assert!(px_at(&gas_stereo_l, 2, 2)[1] <= 1);
        // Bottom-right inner quadrant (x=47, y=43) is blocked on Left eye's medial nose bridge, open on Right eye!
        assert!(
            px_at(&gas_stereo_r, 47, 43)[1] > px_at(&gas_stereo_l, 47, 43)[1] + 8,
            "Stereo gas mask medial nasal cutout must differ L ({:?}) vs R ({:?})",
            px_at(&gas_stereo_l, 47, 43),
            px_at(&gas_stereo_r, 47, 43)
        );
        let gas_open = render_image(PhoticVisorSettings {
            intensity: 0.0,
            occlusion_strength: 0.0,
            visor_style_index: 1.0,
            stereo_eye_flag: 0.0,
            ..Default::default()
        });
        assert_eq!(
            px_at(&gas_open, 2, 2)[1],
            16,
            "occlusion=0 restores full scene immediately"
        );
    }

    #[test]
    fn entrainment_headset_rig_lowers_over_eyes_pulses_bilaterally_and_hides_on_eject() {
        use crate::procedural_materials::RestraintTheme;
        use crate::restraint_models::spawn_entrainment_headset_rig;
        use bevy::math::Vec3;
        use bevy::mesh::Mesh;
        use bevy::state::app::AppExtStates;
        use bevy::state::app::StatesPlugin;
        use bevy::state::state::NextState;
        use bevy::time::{TimePlugin, TimeUpdateStrategy};
        use comply_safety::{ComplySafetyPlugin, EmergencyEjectEvent};
        use std::time::Duration;

        let mut app = App::new();
        app.insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_millis(
            100,
        )))
        .add_plugins((TimePlugin, StatesPlugin, ComplySafetyPlugin))
        .init_state::<SessionState>()
        .init_resource::<LifecycleProgress>()
        .init_resource::<PhoticVisorRuntime>()
        .init_resource::<VisualizerConfig>()
        .init_resource::<ChamberAmbienceConfig>()
        .init_resource::<Assets<Mesh>>()
        .init_resource::<Assets<StandardMaterial>>()
        .add_systems(
            Update,
            (sync_photic_visor_settings, sync_entrainment_headset_rig).chain(),
        );

        let eye = Vec3::new(0.0, 1.35, 0.0);
        app.world_mut().spawn((RigRoot, Transform::IDENTITY));
        app.world_mut()
            .spawn((RigHead, Transform::from_translation(eye)));

        let rig_entity = {
            let world = app.world_mut();
            let mut meshes = world.remove_resource::<Assets<Mesh>>().unwrap();
            let mut materials = world.remove_resource::<Assets<StandardMaterial>>().unwrap();
            let mut commands = world.commands();
            let e = spawn_entrainment_headset_rig(
                &mut commands,
                &mut meshes,
                &mut materials,
                None,
                RestraintTheme::ClinicalGunmetal,
                eye,
                EntrainmentVisorStyle::ClinicalVisor,
            );
            world.flush();
            world.insert_resource(meshes);
            world.insert_resource(materials);
            e
        };

        // Locked by default -> visor and cowl stay hidden.
        app.update();
        assert_eq!(
            *app.world().entity(rig_entity).get::<Visibility>().unwrap(),
            Visibility::Hidden
        );

        // Unlock & arm + enter LockInSequence (0.0 -> 0.55 -> 0.90):
        // Visor lowers while cowl mask stays hidden, then cowl fades in ONLY after visor settles at 0.80!
        app.world_mut()
            .resource_mut::<EntrainmentUnlockState>()
            .unlocked_for_session = true;
        app.world_mut()
            .resource_mut::<EntrainmentHeadsetConfig>()
            .enabled = true;
        app.world_mut()
            .resource_mut::<NextState<SessionState>>()
            .set(SessionState::LockInSequence);
        app.world_mut()
            .resource_mut::<LifecycleProgress>()
            .lock_in_progress = 0.0;
        app.update();
        app.update();
        assert_eq!(
            *app.world().entity(rig_entity).get::<Visibility>().unwrap(),
            Visibility::Inherited
        );
        let top_y = app
            .world()
            .entity(rig_entity)
            .get::<Transform>()
            .unwrap()
            .translation
            .y;
        assert!((top_y - (eye.y + 0.28)).abs() < 1e-4);
        assert_eq!(
            *app.world_mut()
                .query_filtered::<&Visibility, With<EntrainmentLightSealCowl>>()
                .single(app.world())
                .unwrap(),
            Visibility::Hidden,
            "cowl mask must be hidden before lowering finishes"
        );

        app.world_mut()
            .resource_mut::<LifecycleProgress>()
            .lock_in_progress = 0.55;
        app.update();
        let mid_y = app
            .world()
            .entity(rig_entity)
            .get::<Transform>()
            .unwrap()
            .translation
            .y;
        assert!(mid_y < top_y - 0.05 && mid_y > eye.y + 0.05);
        assert_eq!(
            *app.world_mut()
                .query_filtered::<&Visibility, With<EntrainmentLightSealCowl>>()
                .single(app.world())
                .unwrap(),
            Visibility::Hidden,
            "cowl mask must stay hidden while visor is mid-descent"
        );

        app.world_mut()
            .resource_mut::<LifecycleProgress>()
            .lock_in_progress = 0.90;
        app.update();
        let lowered_tf = *app.world().entity(rig_entity).get::<Transform>().unwrap();
        assert!((lowered_tf.translation.y - eye.y).abs() < 1e-4);
        assert!((lowered_tf.translation.z - (eye.z - 0.26)).abs() < 1e-4);
        let (cowl_vis_fade, cowl_mat_handle) = {
            let mut q = app
                .world_mut()
                .query_filtered::<(&Visibility, &MeshMaterial3d<StandardMaterial>), With<EntrainmentLightSealCowl>>();
            let (v, m) = q.single(app.world()).unwrap();
            (*v, m.0.clone())
        };
        assert_eq!(cowl_vis_fade, Visibility::Inherited);
        let fade_alpha = app
            .world()
            .resource::<Assets<StandardMaterial>>()
            .get(&cowl_mat_handle)
            .unwrap()
            .base_color
            .to_srgba()
            .alpha;
        assert!(
            fade_alpha > 0.1 && fade_alpha < 0.9,
            "cowl alpha should smoothly fade in after visor lowers; got {fade_alpha}"
        );

        // ConditioningActive -> completes fade to opaque (alpha ~ 1.0) and L/R LEDs diverge.
        app.world_mut()
            .resource_mut::<NextState<SessionState>>()
            .set(SessionState::ConditioningActive);
        {
            let mut cfg = app.world_mut().resource_mut::<EntrainmentHeadsetConfig>();
            cfg.display_mode = PhoticDisplayMode::DualHemisphereAlternating;
            cfg.program = comply_safety::EntrainmentProgram::CustomHz;
            cfg.custom_hz = 5.0;
            cfg.lock_to_binaural_beat = false;
        }
        for _ in 0..10 {
            app.update();
        }
        {
            let mut rt = app.world_mut().resource_mut::<PhoticVisorRuntime>();
            rt.ramp_in_secs = PHOTIC_RAMP_IN_SECS;
            rt.phase_rad = 0.0;
        }
        app.update();
        let rig_comp = app
            .world()
            .entity(rig_entity)
            .get::<EntrainmentHeadsetRig>()
            .unwrap()
            .clone();
        let mats = app.world().resource::<Assets<StandardMaterial>>();
        let left_em = mats.get(&rig_comp.left_led_material).unwrap().emissive;
        let right_em = mats.get(&rig_comp.right_led_material).unwrap().emissive;
        assert!(
            (left_em.green - right_em.green).abs() > 0.5,
            "Left ({:?}) and Right ({:?}) LEDs must diverge bilaterally",
            left_em,
            right_em
        );
        assert!(
            mats.get(&cowl_mat_handle)
                .unwrap()
                .base_color
                .to_srgba()
                .alpha
                >= 0.99,
            "cowl reaches full opaque alpha after fade-in"
        );

        // AwakeningSequence (progress = 0.25) -> cowl fades out completely BEFORE visor begins lifting!
        app.world_mut()
            .resource_mut::<NextState<SessionState>>()
            .set(SessionState::AwakeningSequence);
        app.world_mut()
            .resource_mut::<LifecycleProgress>()
            .awakening_progress = 0.25;
        app.update();
        app.update();
        assert_eq!(
            *app.world_mut()
                .query_filtered::<&Visibility, With<EntrainmentLightSealCowl>>()
                .single(app.world())
                .unwrap(),
            Visibility::Hidden,
            "cowl must finish fading out before visor starts lifting in AwakeningSequence"
        );

        // ConditioningActive + disabling `block_peripheral_vision` hides cowl immediately while visor stays visible.
        app.world_mut()
            .resource_mut::<NextState<SessionState>>()
            .set(SessionState::ConditioningActive);
        for _ in 0..10 {
            app.update();
        }
        app.world_mut()
            .resource_mut::<EntrainmentHeadsetConfig>()
            .block_peripheral_vision = false;
        app.update();
        let cowl_vis_open = *app
            .world_mut()
            .query_filtered::<&Visibility, With<EntrainmentLightSealCowl>>()
            .single(app.world())
            .expect("cowl present");
        assert_eq!(cowl_vis_open, Visibility::Hidden);
        app.world_mut()
            .resource_mut::<EntrainmentHeadsetConfig>()
            .block_peripheral_vision = true;
        for _ in 0..10 {
            app.update();
        }

        // EmergencyEjectEvent -> immediately hides visor & cowl and zeroes LED emissives!
        app.world_mut().write_message(EmergencyEjectEvent);
        app.update();
        assert_eq!(
            *app.world().entity(rig_entity).get::<Visibility>().unwrap(),
            Visibility::Hidden
        );
        let cowl_vis_eject = *app
            .world_mut()
            .query_filtered::<&Visibility, With<EntrainmentLightSealCowl>>()
            .single(app.world())
            .expect("cowl present");
        assert_eq!(cowl_vis_eject, Visibility::Hidden);
        let mats = app.world().resource::<Assets<StandardMaterial>>();
        assert_eq!(
            mats.get(&rig_comp.left_led_material)
                .unwrap()
                .emissive
                .green,
            0.0
        );
    }

    #[test]
    fn entrainment_headset_switches_styles_mid_session_and_stays_in_triangle_budget() {
        use crate::chamber::MAX_CHAMBER_TRIANGLE_BUDGET;
        use crate::procedural_materials::RestraintTheme;
        use crate::restraint_models::spawn_entrainment_headset_rig;
        use bevy::math::Vec3;
        use bevy::mesh::{Mesh, Mesh3d};
        use bevy::state::app::AppExtStates;
        use bevy::state::app::StatesPlugin;
        use bevy::state::state::NextState;
        use bevy::time::{TimePlugin, TimeUpdateStrategy};
        use comply_safety::ComplySafetyPlugin;
        use std::time::Duration;

        let mut app = App::new();
        app.insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_millis(
            100,
        )))
        .add_plugins((TimePlugin, StatesPlugin, ComplySafetyPlugin))
        .init_state::<SessionState>()
        .init_resource::<LifecycleProgress>()
        .init_resource::<PhoticVisorRuntime>()
        .init_resource::<VisualizerConfig>()
        .init_resource::<Assets<Mesh>>()
        .init_resource::<Assets<StandardMaterial>>()
        .add_systems(
            Update,
            (
                attach_photic_visor_to_cameras,
                sync_photic_visor_settings,
                sync_entrainment_headset_style,
                sync_entrainment_headset_rig,
            )
                .chain(),
        );

        let eye = Vec3::new(0.0, 1.35, 0.0);
        let cam = app.world_mut().spawn(Camera3d::default()).id();
        app.world_mut().spawn((RigRoot, Transform::IDENTITY));
        app.world_mut()
            .spawn((RigHead, Transform::from_translation(eye)));

        let rig_entity = {
            let world = app.world_mut();
            let mut meshes = world.remove_resource::<Assets<Mesh>>().unwrap();
            let mut materials = world.remove_resource::<Assets<StandardMaterial>>().unwrap();
            let mut commands = world.commands();
            let e = spawn_entrainment_headset_rig(
                &mut commands,
                &mut meshes,
                &mut materials,
                None,
                RestraintTheme::LatexHiveChrome,
                eye,
                EntrainmentVisorStyle::ClinicalVisor,
            );
            world.flush();
            world.insert_resource(meshes);
            world.insert_resource(materials);
            e
        };

        app.world_mut()
            .resource_mut::<EntrainmentUnlockState>()
            .unlocked_for_session = true;
        {
            let mut cfg = app.world_mut().resource_mut::<EntrainmentHeadsetConfig>();
            cfg.enabled = true;
            cfg.visor_style = EntrainmentVisorStyle::GasMaskRespirator;
        }
        app.world_mut()
            .resource_mut::<NextState<SessionState>>()
            .set(SessionState::ConditioningActive);
        app.update();
        app.update();

        // Rig switched cleanly to GasMaskRespirator with exactly 1 cowl and budget-safe triangles.
        let rig = app
            .world()
            .entity(rig_entity)
            .get::<EntrainmentHeadsetRig>()
            .unwrap()
            .clone();
        assert_eq!(rig.active_style, EntrainmentVisorStyle::GasMaskRespirator);
        assert_eq!(
            app.world()
                .entity(cam)
                .get::<PhoticVisorSettings>()
                .unwrap()
                .visor_style_index,
            1.0
        );

        let cowl_count = app
            .world_mut()
            .query_filtered::<Entity, With<EntrainmentLightSealCowl>>()
            .iter(app.world())
            .count();
        assert_eq!(
            cowl_count, 1,
            "style switch must leave exactly one cowl entity"
        );

        let part_tris: usize = {
            let mut q = app.world_mut().query::<(&EntrainmentVisorPart, &Mesh3d)>();
            let handles: Vec<_> = q
                .iter(app.world())
                .filter(|(owner, _)| owner.0 == rig_entity)
                .map(|(_, m)| m.0.clone())
                .collect();
            let meshes = app.world().resource::<Assets<Mesh>>();
            handles
                .iter()
                .map(|h| meshes.get(h).map(|mesh| mesh.count_vertices()).unwrap_or(0) / 3)
                .sum()
        };
        assert!(
            part_tris > 200 && part_tris < MAX_CHAMBER_TRIANGLE_BUDGET / 4,
            "GasMaskRespirator triangle estimate {part_tris} must stay compact within budget"
        );

        // Switching back mid-session despawns GasMask parts without leaving orphaned entities.
        let gas_parts_before = app
            .world_mut()
            .query::<&EntrainmentVisorPart>()
            .iter(app.world())
            .count();
        app.world_mut()
            .resource_mut::<EntrainmentHeadsetConfig>()
            .visor_style = EntrainmentVisorStyle::ClinicalVisor;
        app.update();
        assert_eq!(
            app.world()
                .entity(rig_entity)
                .get::<EntrainmentHeadsetRig>()
                .unwrap()
                .active_style,
            EntrainmentVisorStyle::ClinicalVisor
        );
        assert_eq!(
            app.world()
                .entity(cam)
                .get::<PhoticVisorSettings>()
                .unwrap()
                .visor_style_index,
            0.0
        );
        let cowl_count_after = app
            .world_mut()
            .query_filtered::<Entity, With<EntrainmentLightSealCowl>>()
            .iter(app.world())
            .count();
        assert_eq!(cowl_count_after, 1);
        let clinical_parts_after = app
            .world_mut()
            .query::<&EntrainmentVisorPart>()
            .iter(app.world())
            .count();
        assert_eq!(gas_parts_before, clinical_parts_after);
    }
}
