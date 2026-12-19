use std::f32::consts::TAU;

use bevy::asset::{Assets, Handle};
use bevy::camera::visibility::{RenderLayers, Visibility};
use bevy::color::{Alpha, Color, ColorToComponents, LinearRgba};
use bevy::ecs::component::Component;
use bevy::ecs::entity::Entity;
use bevy::ecs::hierarchy::ChildOf;
use bevy::ecs::query::{With, Without};
use bevy::ecs::system::{Commands, Query, Res, ResMut};
use bevy::material::AlphaMode;
use bevy::math::{Quat, Vec3};
use bevy::mesh::{Mesh, Mesh3d};
use bevy::pbr::{MeshMaterial3d, StandardMaterial};
use bevy::text::{FontSize, TextColor, TextFont};
use bevy::transform::components::Transform;
use bevy::ui::widget::Text;
use bevy::ui::{AlignItems, GlobalZIndex, JustifyContent, Node, PositionType, UiRect, Val};
use comply_director::{
    COGNITIVE_OVERLOAD_MAX_DUAL_MANTRA_ALPHA, COGNITIVE_OVERLOAD_MAX_STEREO_ALPHA,
    CognitiveOverloadState, LifecycleProgress,
};
use comply_safety::{ComfortConfig, SafetyConfig, apply_saturated_red_guard};
use comply_xr::{
    DEFAULT_WORLD_EYE_ORIGIN, PostureCalibration, RENDER_LAYER_LEFT_EYE, RENDER_LAYER_RIGHT_EYE,
    RENDER_LAYER_WORLD, XrBackendMode, XrInputSnapshot,
};

use crate::mesh_kit::{build_beveled_cuboid, merge_meshes};
use crate::visualizer::VisualizerConfig;

/// Marker for all 3D and UI entities belonging to `FEAT-36` Dual-Stream Cognitive Overload.
#[derive(Component, Debug, Clone, Copy)]
pub struct CognitiveOverloadVisualEntity;

/// Low-contrast CCW stereo halo routed to `RENDER_LAYER_LEFT_EYE` in VR/SBS (or inner concentric ring in Mono).
#[derive(Component, Debug, Clone)]
pub struct CognitiveOverloadLeftEyeHalo {
    pub material: Handle<StandardMaterial>,
}

/// Low-contrast CW stereo halo routed to `RENDER_LAYER_RIGHT_EYE` in VR/SBS (or outer concentric ring in Mono).
#[derive(Component, Debug, Clone)]
pub struct CognitiveOverloadRightEyeHalo {
    pub material: Handle<StandardMaterial>,
}

/// Left-offset peripheral mantra text node (`Intense`, alternating on opposite breath half-cycles).
#[derive(Component, Debug, Clone, Copy)]
pub struct CognitiveOverloadLeftMantraText;

/// Right-offset peripheral mantra text node (`Intense`, alternating on opposite breath half-cycles).
#[derive(Component, Debug, Clone, Copy)]
pub struct CognitiveOverloadRightMantraText;

/// Smooth raised-cosine breath-trough single-word imprint text node (`Subtle` & `Intense`).
#[derive(Component, Debug, Clone, Copy)]
pub struct CognitiveOverloadImprintText;

/// Builds a sleek, low-triangle segmented orbital halo mesh (8 gentle curved/canted arcs)
/// so counter-rotation between left & right eyes is immediately readable without flicker.
fn build_split_halo_mesh(radius: f32, spoke_count: usize, cant_sign: f32) -> Mesh {
    let mut parts = Vec::with_capacity(spoke_count);
    for i in 0..spoke_count {
        let angle = (i as f32 / spoke_count as f32) * TAU;
        let pos = Vec3::new(angle.cos() * radius, angle.sin() * radius, 0.0);
        let rot = Quat::from_rotation_z(angle + cant_sign * 0.42);
        let arc = build_beveled_cuboid(Vec3::new(0.016, 0.21, 0.004), 0.002);
        parts.push((arc, Transform::from_translation(pos).with_rotation(rot)));
    }
    merge_meshes(&parts)
}

/// Spawns the lightweight 3D counter-rotating per-eye stereo halos and dual peripheral mantra /
/// breath-trough imprint UI nodes upon entering `SessionState::ConditioningActive`.
pub fn enter_cognitive_overload_visuals(
    mut commands: Commands,
    existing: Query<Entity, With<CognitiveOverloadVisualEntity>>,
    mut meshes: Option<ResMut<Assets<Mesh>>>,
    mut materials: Option<ResMut<Assets<StandardMaterial>>>,
) {
    if !existing.is_empty() {
        return;
    }

    if let (Some(meshes), Some(materials)) = (meshes.as_deref_mut(), materials.as_deref_mut()) {
        let left_mat = materials.add(StandardMaterial {
            base_color: Color::srgba(0.22, 0.84, 0.96, 0.0),
            emissive: LinearRgba::new(0.16, 0.64, 0.78, 1.0),
            alpha_mode: AlphaMode::Blend,
            unlit: true,
            ..Default::default()
        });
        let right_mat = materials.add(StandardMaterial {
            base_color: Color::srgba(0.68, 0.44, 0.96, 0.0),
            emissive: LinearRgba::new(0.52, 0.34, 0.78, 1.0),
            alpha_mode: AlphaMode::Blend,
            unlit: true,
            ..Default::default()
        });

        let left_mesh = meshes.add(build_split_halo_mesh(0.46, 8, 1.0));
        let right_mesh = meshes.add(build_split_halo_mesh(0.56, 8, -1.0));

        commands.spawn((
            CognitiveOverloadVisualEntity,
            CognitiveOverloadLeftEyeHalo {
                material: left_mat.clone(),
            },
            Mesh3d(left_mesh),
            MeshMaterial3d(left_mat),
            Transform::from_xyz(
                DEFAULT_WORLD_EYE_ORIGIN.x,
                DEFAULT_WORLD_EYE_ORIGIN.y,
                DEFAULT_WORLD_EYE_ORIGIN.z - 2.082,
            ),
            RenderLayers::layer(RENDER_LAYER_LEFT_EYE),
            Visibility::Hidden,
        ));

        commands.spawn((
            CognitiveOverloadVisualEntity,
            CognitiveOverloadRightEyeHalo {
                material: right_mat.clone(),
            },
            Mesh3d(right_mesh),
            MeshMaterial3d(right_mat),
            Transform::from_xyz(
                DEFAULT_WORLD_EYE_ORIGIN.x,
                DEFAULT_WORLD_EYE_ORIGIN.y,
                DEFAULT_WORLD_EYE_ORIGIN.z - 2.080,
            ),
            RenderLayers::layer(RENDER_LAYER_RIGHT_EYE),
            Visibility::Hidden,
        ));
    }

    // Dual offset peripheral mantra overlay + centered breath-trough single-word imprint.
    let root = commands
        .spawn((
            CognitiveOverloadVisualEntity,
            GlobalZIndex(10),
            Node {
                position_type: PositionType::Absolute,
                width: Val::Percent(100.0),
                height: Val::Percent(100.0),
                ..Default::default()
            },
        ))
        .id();

    let left_wrap = commands
        .spawn((
            CognitiveOverloadVisualEntity,
            ChildOf(root),
            Node {
                position_type: PositionType::Absolute,
                left: Val::Percent(7.0),
                top: Val::Percent(38.0),
                max_width: Val::Percent(36.0),
                ..Default::default()
            },
        ))
        .id();
    commands.spawn((
        CognitiveOverloadVisualEntity,
        CognitiveOverloadLeftMantraText,
        ChildOf(left_wrap),
        Text::new(""),
        TextFont {
            font_size: FontSize::Px(22.0),
            ..Default::default()
        },
        TextColor(Color::srgba(0.84, 0.94, 1.0, 0.0)),
        Visibility::Hidden,
    ));

    let right_wrap = commands
        .spawn((
            CognitiveOverloadVisualEntity,
            ChildOf(root),
            Node {
                position_type: PositionType::Absolute,
                right: Val::Percent(7.0),
                bottom: Val::Percent(34.0),
                max_width: Val::Percent(36.0),
                ..Default::default()
            },
        ))
        .id();
    commands.spawn((
        CognitiveOverloadVisualEntity,
        CognitiveOverloadRightMantraText,
        ChildOf(right_wrap),
        Text::new(""),
        TextFont {
            font_size: FontSize::Px(22.0),
            ..Default::default()
        },
        TextColor(Color::srgba(0.92, 0.84, 1.0, 0.0)),
        Visibility::Hidden,
    ));

    let imprint_wrap = commands
        .spawn((
            CognitiveOverloadVisualEntity,
            ChildOf(root),
            Node {
                position_type: PositionType::Absolute,
                width: Val::Percent(100.0),
                height: Val::Percent(100.0),
                align_items: AlignItems::Center,
                justify_content: JustifyContent::Center,
                padding: UiRect::bottom(Val::Px(120.0)),
                ..Default::default()
            },
        ))
        .id();
    commands.spawn((
        CognitiveOverloadVisualEntity,
        CognitiveOverloadImprintText,
        ChildOf(imprint_wrap),
        Text::new(""),
        TextFont {
            font_size: FontSize::Px(42.0),
            ..Default::default()
        },
        TextColor(Color::srgba(0.94, 0.96, 1.0, 0.0)),
        Visibility::Hidden,
    ));
}

/// Updates the per-eye counter-rotating stereo halos, dual offset peripheral mantras, and
/// breath-trough single-word imprints strictly within `ConditioningActive` and PSE/sleep bounds.
#[allow(clippy::too_many_arguments, clippy::type_complexity)]
pub fn update_cognitive_overload_visuals(
    safety: Res<SafetyConfig>,
    lifecycle: Option<Res<LifecycleProgress>>,
    calibration: Option<Res<PostureCalibration>>,
    snapshot: Option<Res<XrInputSnapshot>>,
    comfort: Option<Res<ComfortConfig>>,
    visualizer: Option<Res<VisualizerConfig>>,
    overload: Option<Res<CognitiveOverloadState>>,
    mut materials: Option<ResMut<Assets<StandardMaterial>>>,
    mut left_halos: Query<
        (
            &CognitiveOverloadLeftEyeHalo,
            &mut Transform,
            &mut RenderLayers,
            &mut Visibility,
        ),
        Without<CognitiveOverloadRightEyeHalo>,
    >,
    mut right_halos: Query<
        (
            &CognitiveOverloadRightEyeHalo,
            &mut Transform,
            &mut RenderLayers,
            &mut Visibility,
        ),
        Without<CognitiveOverloadLeftEyeHalo>,
    >,
    mut left_texts: Query<
        (&mut Text, &mut TextColor, &mut Visibility),
        (
            With<CognitiveOverloadLeftMantraText>,
            Without<CognitiveOverloadRightMantraText>,
            Without<CognitiveOverloadImprintText>,
            Without<CognitiveOverloadLeftEyeHalo>,
            Without<CognitiveOverloadRightEyeHalo>,
        ),
    >,
    mut right_texts: Query<
        (&mut Text, &mut TextColor, &mut Visibility),
        (
            With<CognitiveOverloadRightMantraText>,
            Without<CognitiveOverloadLeftMantraText>,
            Without<CognitiveOverloadImprintText>,
            Without<CognitiveOverloadLeftEyeHalo>,
            Without<CognitiveOverloadRightEyeHalo>,
        ),
    >,
    mut imprint_texts: Query<
        (&mut Text, &mut TextColor, &mut Visibility),
        (
            With<CognitiveOverloadImprintText>,
            Without<CognitiveOverloadLeftMantraText>,
            Without<CognitiveOverloadRightMantraText>,
            Without<CognitiveOverloadLeftEyeHalo>,
            Without<CognitiveOverloadRightEyeHalo>,
        ),
    >,
) {
    let lum = if safety.emergency_triggered {
        0.0
    } else {
        lifecycle
            .as_deref()
            .map(|l| l.luminance_scale.clamp(0.0, 1.0))
            .unwrap_or(1.0)
    };

    let ov = overload
        .as_deref()
        .filter(|s| s.active && !safety.emergency_triggered && lum >= 0.85);

    let is_stereo_split = snapshot
        .as_deref()
        .is_some_and(|s| s.mode == XrBackendMode::OpenXr)
        || comfort
            .as_deref()
            .is_some_and(|c| c.stereo_desktop_mode.is_active());

    let desired_left_layer = if is_stereo_split {
        RenderLayers::layer(RENDER_LAYER_LEFT_EYE)
    } else {
        RenderLayers::layer(RENDER_LAYER_WORLD)
    };
    let desired_right_layer = if is_stereo_split {
        RenderLayers::layer(RENDER_LAYER_RIGHT_EYE)
    } else {
        RenderLayers::layer(RENDER_LAYER_WORLD)
    };

    let Some(s) = ov else {
        for (_, _, _, mut vis) in &mut left_halos {
            if *vis != Visibility::Hidden {
                *vis = Visibility::Hidden;
            }
        }
        for (_, _, _, mut vis) in &mut right_halos {
            if *vis != Visibility::Hidden {
                *vis = Visibility::Hidden;
            }
        }
        for (_, mut color, mut vis) in &mut left_texts {
            color.0 = color.0.with_alpha(0.0);
            if *vis != Visibility::Hidden {
                *vis = Visibility::Hidden;
            }
        }
        for (_, mut color, mut vis) in &mut right_texts {
            color.0 = color.0.with_alpha(0.0);
            if *vis != Visibility::Hidden {
                *vis = Visibility::Hidden;
            }
        }
        for (_, mut color, mut vis) in &mut imprint_texts {
            color.0 = color.0.with_alpha(0.0);
            if *vis != Visibility::Hidden {
                *vis = Visibility::Hidden;
            }
        }
        return;
    };

    // 1. Update 3D per-eye counter-rotating stereo halos (`Intense`, strictly <= 22% alpha).
    let visor_dist = calibration
        .as_deref()
        .map(|c| c.visor_distance_m)
        .unwrap_or(2.1)
        .clamp(1.2, 4.0);
    let plane_z = DEFAULT_WORLD_EYE_ORIGIN.z - visor_dist;
    let raw_primary = visualizer
        .as_deref()
        .map(|v| {
            let a = v.primary_color.to_f32_array();
            [a[0], a[1], a[2]]
        })
        .unwrap_or([0.20, 0.84, 0.96]);
    let left_rgb = apply_saturated_red_guard(raw_primary);
    let right_rgb = apply_saturated_red_guard([
        (left_rgb[2] * 0.85 + 0.15).clamp(0.0, 1.0),
        (left_rgb[1] * 0.65 + 0.12).clamp(0.0, 1.0),
        (left_rgb[0] * 0.45 + 0.55).clamp(0.0, 1.0),
    ]);
    let stereo_alpha = s
        .stereo_blend_alpha
        .clamp(0.0, COGNITIVE_OVERLOAD_MAX_STEREO_ALPHA);
    let show_stereo = s.stereo_drift_enabled && stereo_alpha > 0.005;

    for (halo, mut tf, mut layers, mut vis) in &mut left_halos {
        if *layers != desired_left_layer {
            *layers = desired_left_layer.clone();
        }
        let desired_vis = if show_stereo {
            Visibility::Inherited
        } else {
            Visibility::Hidden
        };
        if *vis != desired_vis {
            *vis = desired_vis;
        }
        if show_stereo {
            tf.translation = Vec3::new(
                DEFAULT_WORLD_EYE_ORIGIN.x,
                DEFAULT_WORLD_EYE_ORIGIN.y,
                plane_z + 0.018,
            );
            tf.rotation = Quat::from_rotation_z(s.left_eye_angle_rad);
            if let Some(mats) = materials.as_deref_mut()
                && let Some(mut mat) = mats.get_mut(&halo.material)
            {
                mat.base_color =
                    Color::srgba(left_rgb[0], left_rgb[1], left_rgb[2], stereo_alpha);
                mat.emissive = LinearRgba::new(
                    left_rgb[0] * stereo_alpha * 1.4,
                    left_rgb[1] * stereo_alpha * 1.4,
                    left_rgb[2] * stereo_alpha * 1.4,
                    1.0,
                );
            }
        }
    }

    for (halo, mut tf, mut layers, mut vis) in &mut right_halos {
        if *layers != desired_right_layer {
            *layers = desired_right_layer.clone();
        }
        let desired_vis = if show_stereo {
            Visibility::Inherited
        } else {
            Visibility::Hidden
        };
        if *vis != desired_vis {
            *vis = desired_vis;
        }
        if show_stereo {
            tf.translation = Vec3::new(
                DEFAULT_WORLD_EYE_ORIGIN.x,
                DEFAULT_WORLD_EYE_ORIGIN.y,
                plane_z + 0.020,
            );
            tf.rotation = Quat::from_rotation_z(s.right_eye_angle_rad);
            if let Some(mats) = materials.as_deref_mut()
                && let Some(mut mat) = mats.get_mut(&halo.material)
            {
                mat.base_color =
                    Color::srgba(right_rgb[0], right_rgb[1], right_rgb[2], stereo_alpha);
                mat.emissive = LinearRgba::new(
                    right_rgb[0] * stereo_alpha * 1.4,
                    right_rgb[1] * stereo_alpha * 1.4,
                    right_rgb[2] * stereo_alpha * 1.4,
                    1.0,
                );
            }
        }
    }

    // 2. Dual offset peripheral mantra streams (`Intense`, <= 45% opacity).
    let l_alpha = if s.dual_mantra_enabled {
        s.left_mantra_alpha
            .clamp(0.0, COGNITIVE_OVERLOAD_MAX_DUAL_MANTRA_ALPHA)
    } else {
        0.0
    };
    for (mut text, mut color, mut vis) in &mut left_texts {
        if l_alpha > 0.01 && !s.left_mantra.is_empty() {
            if text.0 != s.left_mantra {
                text.0 = s.left_mantra.clone();
            }
            color.0 = Color::srgba(0.84, 0.94, 1.0, l_alpha);
            if *vis != Visibility::Inherited {
                *vis = Visibility::Inherited;
            }
        } else {
            color.0 = color.0.with_alpha(0.0);
            if *vis != Visibility::Hidden {
                *vis = Visibility::Hidden;
            }
        }
    }

    let r_alpha = if s.dual_mantra_enabled {
        s.right_mantra_alpha
            .clamp(0.0, COGNITIVE_OVERLOAD_MAX_DUAL_MANTRA_ALPHA)
    } else {
        0.0
    };
    for (mut text, mut color, mut vis) in &mut right_texts {
        if r_alpha > 0.01 && !s.right_mantra.is_empty() {
            if text.0 != s.right_mantra {
                text.0 = s.right_mantra.clone();
            }
            color.0 = Color::srgba(0.92, 0.84, 1.0, r_alpha);
            if *vis != Visibility::Inherited {
                *vis = Visibility::Inherited;
            }
        } else {
            color.0 = color.0.with_alpha(0.0);
            if *vis != Visibility::Hidden {
                *vis = Visibility::Hidden;
            }
        }
    }

    // 3. Smooth raised-cosine breath-trough single-word imprint (`Subtle` & `Intense`).
    let imp_cap = CognitiveOverloadState::imprint_contrast_ceiling(safety.photosensitivity_tier);
    let imp_alpha = s.imprint_alpha.clamp(0.0, imp_cap);
    for (mut text, mut color, mut vis) in &mut imprint_texts {
        if imp_alpha > 0.01 && !s.imprint_word.is_empty() {
            if text.0 != s.imprint_word {
                text.0 = s.imprint_word.clone();
            }
            color.0 = Color::srgba(0.94, 0.96, 1.0, imp_alpha);
            if *vis != Visibility::Inherited {
                *vis = Visibility::Inherited;
            }
        } else {
            color.0 = color.0.with_alpha(0.0);
            if *vis != Visibility::Hidden {
                *vis = Visibility::Hidden;
            }
        }
    }
}

/// Despawns all Dual-Stream Cognitive Overload 3D halos and UI nodes on leaving `ConditioningActive`.
pub fn exit_cognitive_overload_visuals(
    mut commands: Commands,
    entities: Query<Entity, With<CognitiveOverloadVisualEntity>>,
) {
    for entity in &entities {
        commands.entity(entity).try_despawn();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::app::{App, Update};
    use comply_safety::{CognitiveOverloadMode, StereoDesktopMode};

    #[test]
    fn cognitive_overload_separates_stereo_eye_layers_respects_imprint_envelope_and_hides_on_emergency() {
        let mut app = App::new();
        app.init_resource::<SafetyConfig>()
            .init_resource::<LifecycleProgress>()
            .init_resource::<PostureCalibration>()
            .init_resource::<XrInputSnapshot>()
            .init_resource::<ComfortConfig>()
            .init_resource::<VisualizerConfig>()
            .init_resource::<CognitiveOverloadState>()
            .init_resource::<Assets<Mesh>>()
            .init_resource::<Assets<StandardMaterial>>()
            .add_systems(
                Update,
                (
                    enter_cognitive_overload_visuals,
                    update_cognitive_overload_visuals,
                ),
            );

        // Inactive by default -> everything hidden.
        app.update();
        assert_eq!(
            app.world_mut()
                .query_filtered::<&Visibility, With<CognitiveOverloadLeftEyeHalo>>()
                .single(app.world())
                .copied()
                .unwrap(),
            Visibility::Hidden
        );

        // Activate Intense overload in Full-SBS stereo mode -> Left & Right halos separate strictly
        // onto RENDER_LAYER_LEFT_EYE vs RENDER_LAYER_RIGHT_EYE!
        {
            let mut ov = app.world_mut().resource_mut::<CognitiveOverloadState>();
            ov.active = true;
            ov.mode = CognitiveOverloadMode::Intense;
            ov.stereo_drift_enabled = true;
            ov.stereo_blend_alpha = 0.14;
            ov.left_eye_angle_rad = 0.6;
            ov.right_eye_angle_rad = -0.6;
            ov.dual_mantra_enabled = true;
            ov.left_mantra = "LET GO".to_string();
            ov.right_mantra = "KEEP LISTENING".to_string();
            ov.left_mantra_alpha = 0.32;
            ov.right_mantra_alpha = 0.18;
            ov.imprint_word = "OBEY".to_string();
            ov.imprint_alpha = 0.30;
        }
        app.world_mut()
            .resource_mut::<ComfortConfig>()
            .stereo_desktop_mode = StereoDesktopMode::FullSbs;
        app.update();

        let (left_layers, left_vis) = app
            .world_mut()
            .query_filtered::<(&RenderLayers, &Visibility), With<CognitiveOverloadLeftEyeHalo>>()
            .single(app.world())
            .unwrap();
        assert_eq!(*left_layers, RenderLayers::layer(RENDER_LAYER_LEFT_EYE));
        assert_eq!(*left_vis, Visibility::Inherited);

        let (right_layers, right_vis) = app
            .world_mut()
            .query_filtered::<(&RenderLayers, &Visibility), With<CognitiveOverloadRightEyeHalo>>()
            .single(app.world())
            .unwrap();
        assert_eq!(*right_layers, RenderLayers::layer(RENDER_LAYER_RIGHT_EYE));
        assert_eq!(*right_vis, Visibility::Inherited);

        let (imp_text, imp_color, imp_vis) = app
            .world_mut()
            .query_filtered::<(&Text, &TextColor, &Visibility), With<CognitiveOverloadImprintText>>()
            .single(app.world())
            .unwrap();
        assert_eq!(imp_text.0, "OBEY");
        assert_eq!(*imp_vis, Visibility::Inherited);
        assert!(imp_color.0.alpha() <= 0.34 + 1e-4);

        // Mono 2D desktop fallback routes both concentric rings to RENDER_LAYER_WORLD.
        app.world_mut()
            .resource_mut::<ComfortConfig>()
            .stereo_desktop_mode = StereoDesktopMode::Off;
        app.world_mut().resource_mut::<XrInputSnapshot>().mode = XrBackendMode::DesktopSimulator;
        app.update();
        let left_mono = app
            .world_mut()
            .query_filtered::<&RenderLayers, With<CognitiveOverloadLeftEyeHalo>>()
            .single(app.world())
            .unwrap();
        assert_eq!(*left_mono, RenderLayers::layer(RENDER_LAYER_WORLD));

        // Emergency cutoff hides every halo, mantra, and imprint immediately (`0ms`).
        app.world_mut()
            .resource_mut::<SafetyConfig>()
            .emergency_triggered = true;
        app.update();
        assert_eq!(
            app.world_mut()
                .query_filtered::<&Visibility, With<CognitiveOverloadLeftEyeHalo>>()
                .single(app.world())
                .copied()
                .unwrap(),
            Visibility::Hidden
        );
        assert_eq!(
            app.world_mut()
                .query_filtered::<&Visibility, With<CognitiveOverloadImprintText>>()
                .single(app.world())
                .copied()
                .unwrap(),
            Visibility::Hidden
        );
    }
}
