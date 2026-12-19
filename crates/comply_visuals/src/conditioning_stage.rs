use bevy::asset::Assets;
use bevy::camera::ClearColor;
use bevy::camera::visibility::Visibility;
use bevy::color::Color;
use bevy::ecs::component::Component;
use bevy::ecs::entity::Entity;
use bevy::ecs::query::With;
use bevy::ecs::system::{Commands, Query, Res, ResMut};
use bevy::image::Image;
use bevy::mesh::Mesh;
use bevy::pbr::StandardMaterial;
use comply_media::MediaSessionHandle;
use tracing::info;

use crate::chamber::ChamberEntity;
use crate::video::{YuvVideoMaterial, spawn_focal_video_surface};
use crate::video_projection::{VideoProjectionConfig, spawn_video_chamber_accent_lights};
use crate::visualizer::{
    CrtOscilloscopeMaterial, HypnoVisualizerMaterial, VisualizerConfig,
    spawn_focal_visualizer_surface,
};

/// Deep dark focus background for active conditioning playback.
pub const CONDITIONING_CLEAR_COLOR: Color = Color::srgb(0.02, 0.025, 0.035);

/// Marker for active conditioning session visual entities (`SessionState::ConditioningActive`).
#[derive(Component, Debug, Clone, Copy)]
pub struct ConditioningSessionEntity;

/// Spawns either the GPU NV12 focal video projection or the procedural audio-reactive focal
/// visualizer surface upon entering `ConditioningActive` (reusing an existing focal surface
/// seamlessly when resuming from `PausedSafeOverlay`).
#[allow(clippy::too_many_arguments)]
pub fn enter_conditioning_visualizer_view(
    mut commands: Commands,
    existing_conditioning: Query<Entity, With<ConditioningSessionEntity>>,
    existing_chamber: Query<Entity, With<ChamberEntity>>,
    mut clear_color: Option<ResMut<ClearColor>>,
    mut meshes: Option<ResMut<Assets<Mesh>>>,
    mut images: Option<ResMut<Assets<Image>>>,
    mut standard_materials: Option<ResMut<Assets<StandardMaterial>>>,
    mut hypno_materials: Option<ResMut<Assets<HypnoVisualizerMaterial>>>,
    mut crt_materials: Option<ResMut<Assets<CrtOscilloscopeMaterial>>>,
    mut yuv_materials: Option<ResMut<Assets<YuvVideoMaterial>>>,
    media_session: Option<Res<MediaSessionHandle>>,
    video_projection: Res<VideoProjectionConfig>,
    visualizer_config: Res<VisualizerConfig>,
) {
    if let Some(clear) = clear_color.as_mut() {
        clear.0 = CONDITIONING_CLEAR_COLOR;
    }

    // Resuming from PausedSafeOverlay -> keep active focal display intact with zero flicker/reset.
    if !existing_conditioning.is_empty() {
        return;
    }

    let is_video = media_session.as_ref().is_some_and(|s| s.kind.is_video());

    if is_video {
        if let (Some(meshes), Some(images), Some(yuv)) = (
            meshes.as_deref_mut(),
            images.as_deref_mut(),
            yuv_materials.as_deref_mut(),
        ) {
            let surface = spawn_focal_video_surface(
                &mut commands,
                meshes,
                images,
                yuv,
                &visualizer_config,
                &video_projection,
            );
            commands.entity(surface).insert(ConditioningSessionEntity);

            // Only spawn standalone accent lights if the chamber isn't already providing its rib lights.
            if existing_chamber.is_empty()
                && !video_projection.spec.projection.is_dome()
                && let Some(std_mats) = standard_materials.as_deref_mut()
            {
                for light_entity in
                    spawn_video_chamber_accent_lights(&mut commands, meshes, std_mats, None)
                {
                    commands
                        .entity(light_entity)
                        .insert(ConditioningSessionEntity);
                }
            }

            info!(
                target: "comply::visuals",
                projection = video_projection.spec.projection.label(),
                stereo = video_projection.spec.stereo.label(),
                "Entered ConditioningActive GPU NV12 video stage"
            );
            return;
        }
    }

    if let (Some(meshes), Some(hypno), Some(crt)) = (
        meshes.as_deref_mut(),
        hypno_materials.as_deref_mut(),
        crt_materials.as_deref_mut(),
    ) {
        let surface =
            spawn_focal_visualizer_surface(&mut commands, meshes, hypno, crt, &visualizer_config);
        commands.entity(surface).insert(ConditioningSessionEntity);
    }

    info!(
        target: "comply::visuals",
        visualizer = visualizer_config.mode.label(),
        "Entered ConditioningActive visualizer stage"
    );
}

pub fn exit_conditioning_visualizer_view(
    mut commands: Commands,
    entities: Query<Entity, With<ConditioningSessionEntity>>,
) {
    for entity in &entities {
        commands.entity(entity).try_despawn();
    }
}

/// Hides active focal display meshes once `SleepFadeOut` reaches pure OLED black low-power idle.
pub fn sync_sleep_idle_focal_visibility(
    lifecycle: Res<comply_director::LifecycleProgress>,
    mut entities: Query<&mut Visibility, With<ConditioningSessionEntity>>,
) {
    let desired = if lifecycle.sleep_low_power_idle {
        Visibility::Hidden
    } else {
        Visibility::Inherited
    };
    for mut vis in &mut entities {
        if *vis != desired {
            *vis = desired;
        }
    }
}
